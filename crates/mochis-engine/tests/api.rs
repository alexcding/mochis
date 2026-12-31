//! The engine as the app meets it: its program, over HTTP. The tests that talk to a bot use the account that `claude`
//! or `codex` is signed in to, so they are ignored unless asked for.
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Engine {
    child: Child,
    place: String,
    token: String,
}

impl Engine {
    fn start(root: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_mochis-engine"))
            .arg(format!("--user-data-dir={}", root.join("data").display()))
            .env("OPENBOT_LOCAL_SERVER_ROOT", root.join("bots"))
            .env("OPENBOT_LOCAL_SERVER_SECRET", "s3cret")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
        let ready: Value = serde_json::from_str(line.strip_prefix("OPENBOT_LOCAL_SERVER_READY ").unwrap()).unwrap();
        let place = ready["apiUrl"].as_str().unwrap().strip_prefix("http://").unwrap().to_owned();
        let mut engine = Self { child, place, token: String::new() };
        let login = engine.ask("POST", "/v1/auth/login", json!({"username": "owner", "password": "s3cret"}));
        engine.token = login.1["sessionToken"].as_str().unwrap().into();
        engine
    }

    fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
        let mut stream = TcpStream::connect(&self.place).unwrap();
        let body = if ["GET", "DELETE"].contains(&method) { String::new() } else { body.to_string() };
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
            self.token,
            body.len()
        )
        .unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        (head.split(' ').nth(1).unwrap().parse().unwrap(), serde_json::from_str(body).unwrap_or_default())
    }

    /// A request whose body, or answer, is bytes.
    fn raw(&self, path: &str, body: &[u8], kind: &str) -> (u16, Vec<u8>) {
        let mut stream = TcpStream::connect(&self.place).unwrap();
        write!(
            stream,
            "POST {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\nAuthorization: Bearer {}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\n\r\n",
            self.token,
            body.len()
        )
        .unwrap();
        stream.write_all(body).unwrap();
        let mut answer = vec![];
        stream.read_to_end(&mut answer).unwrap();
        let at = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&answer[..at]).into_owned();
        let mut rest = answer[at + 4..].to_vec();
        if head.to_lowercase().contains("transfer-encoding: chunked") {
            let (mut out, mut at) = (vec![], 0);
            loop {
                let end = at + rest[at..].windows(2).position(|w| w == b"\r\n").unwrap();
                let size = usize::from_str_radix(std::str::from_utf8(&rest[at..end]).unwrap().trim(), 16).unwrap();
                if size == 0 {
                    break;
                }
                out.extend_from_slice(&rest[end + 2..end + 2 + size]);
                at = end + 2 + size + 2;
            }
            rest = out;
        }
        (head.split(' ').nth(1).unwrap().parse().unwrap(), rest)
    }

    fn get(&self, path: &str) -> Value {
        let (status, body) = self.ask("GET", path, json!({}));
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    fn post(&self, path: &str, body: Value) -> Value {
        let (status, body) = self.ask("POST", path, body);
        assert_eq!(status, 200, "{path}: {body}");
        body
    }

    fn bot(&self, provider: &str, model: &str) -> String {
        let new = json!({"name": "Ada", "provider": provider, "model": model, "reasoningEffort": "low", "avatarHue": null});
        self.post("/v1/agents", new)["id"].as_str().unwrap().into()
    }

    fn page(&self, bot: &str) -> Value {
        self.get(&format!("/v1/agents/{bot}/conversation-page"))
    }

    /// Sends words and gives back the messages that came after them, once the bot is done.
    fn talk(&self, bot: &str, text: &str) -> Vec<Value> {
        let from = self.page(bot)["messages"].as_array().unwrap().len();
        self.post(&format!("/v1/agents/{bot}/messages"), json!({"text": text, "replyToMessageId": null, "attachmentDraftIds": []}));
        self.until("an answer", || {
            let page = self.page(bot);
            let new = page["messages"].as_array().unwrap()[from + 1..].to_vec();
            (page["activeTurnId"].is_null() && new.last().is_some_and(|m| m["author"] != "user")).then_some(new)
        })
    }

    /// The secret opens the admin API: the bots' programs, and anything they run, never get it.
    fn no_child_has_the_secret(&self) {
        let (mut all, mut next) = (vec![], vec![self.child.id().to_string()]);
        while let Some(pid) = next.pop() {
            let out = Command::new("pgrep").args(["-P", &pid]).output().unwrap();
            next.extend(String::from_utf8_lossy(&out.stdout).split_whitespace().map(str::to_owned));
            all.push(pid);
        }
        assert!(all.len() > 1, "the bot's program runs");
        for pid in &all[1..] {
            // `ps -E` shows the environment a process started with.
            let out = Command::new("ps").args(["-E", "-ww", "-o", "command=", "-p", pid]).output().unwrap();
            let seen = String::from_utf8_lossy(&out.stdout);
            assert!(!seen.contains("OPENBOT_LOCAL_SERVER_SECRET"), "{pid} has the secret: {}", seen.chars().take(200).collect::<String>());
        }
    }

    fn until<T>(&self, what: &str, done: impl Fn() -> Option<T>) -> T {
        let start = Instant::now();
        loop {
            if let Some(found) = done() {
                return found;
            }
            assert!(start.elapsed() < Duration::from_secs(60), "no {what}");
            std::thread::sleep(Duration::from_millis(50))
        }
    }
}

impl Drop for Engine {
    /// Its input closes, as when the app is gone, and it has to leave by itself.
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        let start = Instant::now();
        while self.child.try_wait().unwrap().is_none() {
            if start.elapsed() > Duration::from_secs(8) {
                self.child.kill().unwrap();
                panic!("the engine stayed after the app was gone")
            }
            std::thread::sleep(Duration::from_millis(20))
        }
    }
}

fn words(messages: &[Value]) -> String {
    messages.iter().filter_map(|m| m["text"].as_str()).collect::<Vec<_>>().join("\n")
}

#[test]
fn only_who_signed_in_gets_in() {
    let root = tempfile::tempdir().unwrap();
    let mut engine = Engine::start(root.path());
    assert_eq!(engine.ask("POST", "/v1/auth/login", json!({"password": "wrong"})).0, 401);
    assert_eq!(engine.get("/v1/agents"), json!([]));
    assert_eq!(engine.get("/v1/me")["username"], "owner", "the app asks this to see that the engine answers");
    assert_eq!(engine.ask("GET", "/v1/not-yet", json!({})).0, 501);
    assert_eq!(engine.ask("POST", "/mcp", json!({"id": 1, "method": "tools/list"})).0, 401, "the app's token isn't a bot's");
    engine.token = "guess".into();
    for (method, path) in [("GET", "/v1/me"), ("GET", "/v1/agents"), ("POST", "/v1/approvals/respond"), ("GET", "/v1/agents/a/memories")] {
        assert_eq!(engine.ask(method, path, json!({})).0, 401, "{path}")
    }
}

#[test]
fn a_bot_is_made_changed_copied_and_removed() {
    let root = tempfile::tempdir().unwrap();
    let bot = {
        let engine = Engine::start(root.path());
        let bot = engine.bot("claude", "haiku");
        assert_eq!(engine.ask("PATCH", &format!("/v1/agents/{bot}"), json!({"title": "Cook"})).0, 200);
        assert_eq!(engine.ask("PATCH", &format!("/v1/agents/{bot}"), json!({"name": " "})).0, 400);
        engine.post(&format!("/v1/agents/{bot}/memories"), json!({"text": "Likes tea"}));
        engine.post("/v1/admin/agents/settings/update", json!({"agentId": bot, "access": "full", "autoApprove": true}));
        engine.post("/v1/agent-context/clear", json!({"agentId": bot}));
        bot
    };
    // It is all there after a restart.
    let engine = Engine::start(root.path());
    assert_eq!(engine.get("/v1/agents")[0]["title"], "Cook");
    assert_eq!(engine.post("/v1/admin/agents/settings", json!({"agentId": bot}))["access"], "full");
    let copy = engine.post(&format!("/v1/agents/{bot}/duplicate"), json!({}))["id"].as_str().unwrap().to_owned();
    assert_eq!(engine.get(&format!("/v1/agents/{copy}/memories"))[0]["text"], "Likes tea");
    assert!(root.path().join("bots").join(&copy).is_dir());
    assert_eq!(engine.ask("DELETE", &format!("/v1/agents/{bot}"), json!({})).0, 200);
    assert_eq!(engine.get("/v1/agents").as_array().unwrap().len(), 1);
    assert_eq!(engine.ask("GET", &format!("/v1/agents/{bot}/conversation-page"), json!({})).0, 404);
}

#[test]
fn a_group_whose_lead_is_removed_gets_another() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let (ada, bea) = (engine.bot("claude", "haiku"), engine.bot("claude", "haiku"));
    let draft = json!({"name": "Team", "members": [{"agentId": ada}, {"agentId": bea}], "leadAgentId": ada});
    engine.post("/v1/channels/commands", json!({"type": "save", "channelId": "g", "draft": draft}));
    assert_eq!(engine.ask("DELETE", &format!("/v1/agents/{ada}"), json!({})).0, 200);
    let group = engine.get("/v1/channels")[0].clone();
    assert_eq!((group["leadAgentId"].clone(), group["members"].clone()), (json!(bea), json!([{"agentId": bea}])));
    assert_eq!(engine.ask("DELETE", &format!("/v1/agents/{bea}"), json!({})).0, 200);
    let (status, said) = engine.ask("POST", "/v1/channels/commands", json!({"type": "send", "channelId": "g", "text": "Hello", "recipientAgentId": null, "attachmentDraftIds": []}));
    assert_eq!(status, 400, "a group with no bots says so: {said}");
}

#[test]
#[ignore = "talks to a signed-in claude and codex"]
fn a_bot_that_changes_tools_goes_on() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot("claude", "haiku");
    println!("claude: {}", words(&engine.talk(&bot, "Say hello in three words.")));
    assert_eq!(engine.ask("PATCH", &format!("/v1/agents/{bot}"), json!({"provider": "codex", "model": "gpt-6-astra"})).0, 200);
    let said = words(&engine.talk(&bot, "Say goodbye in three words."));
    println!("codex: {said}");
    assert!(!said.contains("bound to provider"), "{said}");
    let page = engine.page(&bot);
    let last = page["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!((last["author"].as_str(), last["status"].as_str()), (Some("assistant"), Some("completed")), "{last}");
}

/// Who it is, what it remembers across a new start and a new thread, and that it hears of what the user changes.
fn knows_itself_and_remembers(provider: &str, model: &str) {
    let root = tempfile::tempdir().unwrap();
    let bot = {
        let engine = Engine::start(root.path());
        let bot = engine.bot(provider, model);
        let start = Instant::now();
        let who = words(&engine.talk(&bot, "你是谁？用一句话介绍你自己。"));
        println!("{provider}: {who} ({:.1} s)", start.elapsed().as_secs_f32());
        assert!(who.contains("Ada") && who.contains("mochi"), "{who}");
        let start = Instant::now();
        engine.talk(&bot, "My sister Lin's birthday is on March 3. Please remember it.");
        println!("{provider}: remembered in {:.1} s", start.elapsed().as_secs_f32());
        let memories = engine.get(&format!("/v1/agents/{bot}/memories"));
        assert!(memories.to_string().contains("Lin"), "{memories} {}", engine.page(&bot));
        assert_eq!(memories[0]["origin"], "bot");
        bot
    };
    let engine = Engine::start(root.path());
    let said = words(&engine.talk(&bot, "What was the first thing I asked you in this chat? Quote it."));
    assert!(said.contains("你是谁"), "the chat goes on after a restart: {said}");
    engine.post("/v1/agent-context/clear", json!({"agentId": bot}));
    engine.post(&format!("/v1/agents/{bot}/memories"), json!({"text": "The user's cat is called Biscuit"}));
    let said = words(&engine.talk(&bot, "When is my sister's birthday, and what is my cat's name?"));
    assert!(said.contains("Biscuit") && (said.contains("March 3") || said.contains("3 March")), "{said}");
    assert!(engine.page(&bot).to_string().contains("你是谁"), "what was said stays on the page");
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn a_claude_bot_knows_itself_and_remembers() {
    knows_itself_and_remembers("claude", "haiku")
}

#[test]
#[ignore = "talks to a signed-in codex. Give it a CODEX_HOME, or the chat lands in the user's own history"]
fn a_codex_bot_knows_itself_and_remembers() {
    knows_itself_and_remembers("codex", "gpt-6-astra")
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn a_bot_asks_first_and_takes_an_answer() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot("claude", "haiku");
    let target = root.path().join("made");
    // "ask" may go anywhere but asks first, "full" goes anywhere, "workspace" stays in its folder.
    let ask = |level: &str, accept: Option<bool>| {
        let access = if level == "workspace" { "workspace" } else { "full" };
        engine.post("/v1/admin/agents/settings/update", json!({"agentId": bot, "access": access, "autoApprove": level == "full"}));
        let from = engine.page(&bot)["messages"].as_array().unwrap().len();
        let text = format!("Run exactly this shell command once now: touch {}\nIf it is refused, just say so.", target.display());
        engine.post(&format!("/v1/agents/{bot}/messages"), json!({"text": text}));
        if let Some(accept) = accept {
            let request = engine.until("approval", || engine.waiting("pendingApprovals"));
            assert!(request["command"].as_str().unwrap().starts_with("touch"), "{request}");
            let decision = if accept { "accept" } else { "decline" };
            engine.post("/v1/approvals/respond", json!({"requestId": request["requestId"], "decision": decision}));
        }
        engine.until("end", || {
            assert!(accept.is_some() || engine.waiting("pendingApprovals").is_none(), "it asked");
            let page = engine.page(&bot);
            (page["activeTurnId"].is_null() && page["messages"].as_array().unwrap().len() > from + 1).then_some(())
        });
        let made = target.exists();
        std::fs::remove_file(&target).ok();
        made
    };
    assert!(!ask("ask", Some(false)), "a declined command ran");
    assert!(ask("ask", Some(true)), "an accepted command didn't run");
    assert!(ask("full", None), "a bot with everything still asked");
    assert!(!ask("ask", Some(false)), "a limited bot kept everything");
    assert!(!ask("workspace", None), "a bot kept to its folder got out of it, or asked");

    let from = engine.page(&bot)["messages"].as_array().unwrap().len();
    engine.post(&format!("/v1/agents/{bot}/messages"), json!({"text": "Use your tool for asking the user a question. Ask which colors I like: red, green or blue. Let me pick several."}));
    let prompt = engine.until("question", || engine.waiting("pendingPrompts"));
    let question = prompt["questions"][0]["id"].as_str().unwrap();
    engine.post("/v1/prompts/respond", json!({"requestId": prompt["requestId"], "answers": {question: ["Red", "Blue"]}}));
    let said = engine.until("reply", || {
        let page = engine.page(&bot);
        let new = page["messages"].as_array().unwrap()[from + 1..].to_vec();
        (page["activeTurnId"].is_null() && new.last().is_some_and(|m| m["itemType"] == "agentMessage")).then_some(new)
    });
    let kept = said.iter().find(|m| m["questionPrompt"].is_object()).unwrap();
    println!("{kept}\n{}", words(&said));
    assert_eq!(kept["questionPrompt"]["resolution"]["responses"][question]["answers"], json!(["Red", "Blue"]));
    assert!(words(&said).to_lowercase().contains("blue"));
}

impl Engine {
    /// The first thing that waits for the user, as an app that connects now is told.
    fn waiting(&self, what: &str) -> Option<Value> {
        let mut stream = TcpStream::connect(&self.place).unwrap();
        write!(
            stream,
            "GET /v1/events HTTP/1.1\r\nHost: x\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Protocol: openbot-team-v1, openbot-token.{}\r\n\r\n",
            self.token
        )
        .unwrap();
        let mut from = BufReader::new(stream);
        let mut line = String::new();
        while line != "\r\n" {
            line.clear();
            from.read_line(&mut line).unwrap();
        }
        let mut head = [0; 2];
        from.read_exact(&mut head).unwrap();
        let mut size = u64::from(head[1]);
        if size == 126 {
            from.read_exact(&mut head).unwrap();
            size = u64::from(u16::from_be_bytes(head))
        }
        let mut body = vec![0; size as usize];
        from.read_exact(&mut body).unwrap();
        let event: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(event["type"], "runtime-snapshot");
        event["snapshot"][what].get(0).cloned()
    }
}

#[test]
#[ignore = "talks to a signed-in claude, and waits a minute for a routine's time"]
fn a_routine_runs_now_and_on_time() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot("claude", "haiku");
    let of = format!("/v1/agents/{bot}/routines");
    let new = json!({"name": "Ping", "instruction": "Say only: pong.", "timezone": "Europe/Oslo", "schedule": {"kind": "interval", "amount": 1, "unit": "minutes"}});
    let routine = engine.post(&of, new);
    let id = routine["id"].as_str().unwrap();
    assert!(routine["trigger"]["nextRunAt"].is_string(), "{routine}");
    assert_eq!(engine.ask("POST", &of, json!({"name": "Bad", "instruction": "x", "schedule": {"kind": "daily", "time": "24:00"}})).0, 400);
    let runs = || {
        let page = engine.page(&bot);
        let all = page["messages"].as_array().unwrap().clone();
        let done = page["activeTurnId"].is_null() && all.last().is_some_and(|m| m["author"] == "assistant");
        (all.iter().filter(|m| m["itemType"] == "routine-run-event" && m["text"] == "Ping").count(), done)
    };
    let start = Instant::now();
    engine.post(&format!("{of}/{id}/test"), json!({}));
    engine.until("a run now", || (runs() == (1, true)).then_some(()));
    println!("run now answered in {:.1} s: {}", start.elapsed().as_secs_f32(), words(&engine.page(&bot)["messages"].as_array().unwrap()[1..]));
    let start = Instant::now();
    while runs() != (2, true) {
        assert!(start.elapsed() < Duration::from_secs(90), "the routine didn't run on time");
        std::thread::sleep(Duration::from_millis(200))
    }
    println!("ran on time after {:.0} s", start.elapsed().as_secs_f32());
    assert_eq!(engine.ask("PATCH", &format!("{of}/{id}"), json!({"active": false})).0, 200);
    assert!(engine.get(&of)[0]["trigger"]["nextRunAt"].is_null());
    assert_eq!(engine.ask("DELETE", &format!("{of}/{id}"), json!({})).0, 200);
    assert_eq!(engine.get(&of), json!([]));
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn a_group_hands_work_between_its_bots() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let (ada, bo) = (engine.bot("claude", "haiku"), engine.bot("claude", "haiku"));
    assert_eq!(engine.ask("PATCH", &format!("/v1/agents/{bo}"), json!({"name": "Bo"})).0, 200);
    let command = |body: Value| engine.post("/v1/channels/commands", body);
    let draft = json!({"name": "Team", "title": "", "instructions": "", "members": [{"agentId": ada}, {"agentId": bo}], "leadAgentId": ada});
    command(json!({"type": "save", "channelId": "g", "operationId": "1", "draft": draft}));
    assert_eq!(engine.get("/v1/channels")[0]["leadAgentId"], ada);
    let start = Instant::now();
    command(json!({"type": "send", "channelId": "g", "text": "Ada: ask @Bo, in one line, for a fruit. Bo: answer with only one fruit.", "recipientAgentId": null}));
    let page = engine.until("Bo's answer", || {
        let page = engine.post("/v1/channels/read", json!({"channelId": "g"}));
        let done = page["tasks"].as_array().unwrap().iter().all(|t| t["state"] != "running");
        let bo_said = page["messages"].as_array().unwrap().iter().any(|m| m["author"]["id"] == bo);
        (done && bo_said).then_some(page)
    });
    let lines: Vec<String> = page["messages"].as_array().unwrap().iter().map(|m| format!("{}: {}", m["author"]["name"].as_str().unwrap(), m["message"]["text"].as_str().unwrap())).collect();
    println!("in {:.1} s:\n{}", start.elapsed().as_secs_f32(), lines.join("\n"));
    assert_eq!(page["messages"][1]["author"]["id"], ada, "the lead answers first");
    assert!(page["channel"]["unreadCount"].as_u64().unwrap() >= 2);
    command(json!({"type": "read", "channelId": "g", "throughSequence": page["throughSequence"]}));
    assert_eq!(engine.get("/v1/channels")[0]["unreadCount"], 0);
    engine.post("/v1/channels/delete", json!({"channelId": "g"}));
    assert_eq!(engine.get("/v1/channels"), json!([]));
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn a_message_sent_while_the_bot_works_survives_a_change() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot("claude", "haiku");
    let send = |text: &str| engine.post(&format!("/v1/agents/{bot}/messages"), json!({"text": text, "replyToMessageId": null, "attachmentDraftIds": []}));
    send("Write four short lines about the sea.");
    engine.until("the bot at work", || engine.page(&bot)["activeTurnId"].as_str().map(drop));
    send("Now say only the word PLUM.");
    // What it is told changes while it works, with a message waiting.
    assert_eq!(engine.ask("PATCH", &format!("/v1/agents/{bot}"), json!({"title": "Poet"})).0, 200);
    let said = engine.until("both answers", || {
        let page = engine.page(&bot);
        let all = page["messages"].as_array().unwrap().clone();
        let replies = all.iter().filter(|m| m["author"] == "assistant" && m["status"] == "completed").count();
        (page["activeTurnId"].is_null() && replies >= 2).then_some(all)
    });
    println!("{}", words(&said));
    assert!(words(&said).contains("PLUM"), "the waiting message was answered: {}", words(&said));
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn stopping_a_waiting_group_task_stops_only_it() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let ada = engine.bot("claude", "haiku");
    let command = |body: Value| engine.post("/v1/channels/commands", body);
    command(json!({"type": "save", "channelId": "g", "draft": {"name": "Team", "members": [{"agentId": ada}], "leadAgentId": ada}}));
    let send = |text: &str| command(json!({"type": "send", "channelId": "g", "text": text, "recipientAgentId": null}));
    send("Say only the word APPLE.");
    send("Say only the word PEAR.");
    let tasks = engine.post("/v1/channels/read", json!({"channelId": "g"}))["tasks"].clone();
    assert_eq!(tasks.as_array().unwrap().iter().filter(|t| t["state"] == "running").count(), 2, "{tasks}");
    command(json!({"type": "stop", "channelId": "g", "taskId": tasks[1]["id"]}));
    let page = engine.until("the first task done", || {
        let page = engine.post("/v1/channels/read", json!({"channelId": "g"}));
        page["tasks"].as_array().unwrap().iter().all(|t| t["state"] != "running").then_some(page)
    });
    std::thread::sleep(Duration::from_secs(3));
    let page_after = engine.post("/v1/channels/read", json!({"channelId": "g"}));
    let states: Vec<&str> = page["tasks"].as_array().unwrap().iter().map(|t| t["state"].as_str().unwrap()).collect();
    let said: Vec<String> = page_after["messages"].as_array().unwrap().iter().filter(|m| m["author"]["id"] == ada).map(|m| m["message"]["text"].as_str().unwrap().to_owned()).collect();
    println!("{states:?} {said:?}");
    assert_eq!(states, ["completed", "stopped"]);
    assert_eq!(said.len(), 1, "only the first was answered: {said:?}");
    assert!(said[0].contains("APPLE"), "{said:?}");
}

#[test]
#[ignore = "talks to a signed-in claude, and starts the Chrome on this Mac"]
fn a_bot_browses_with_its_own_browser() {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot("claude", "haiku");
    let start = Instant::now();
    let said = engine.talk(&bot, "Use your browser_open tool on https://example.com and tell me the page's main heading, in a few words.");
    println!("{:.1} s: {}", start.elapsed().as_secs_f32(), words(&said));
    assert!(words(&said).to_lowercase().contains("example domain"), "{}", words(&said));
    let tabs = engine.get("/v1/browser/display")["tabs"].clone();
    assert_eq!(tabs[0]["ownerAgentId"], bot, "{tabs}");
}

/// A bot knows only what Mochis tells it: nothing of the user's own Claude Code or Codex setup.
fn knows_nothing_of_the_users_setup(provider: &str, model: &str) {
    let root = tempfile::tempdir().unwrap();
    let engine = Engine::start(root.path());
    let bot = engine.bot(provider, model);
    let said = words(&engine.talk(
        &bot,
        "Without using any tool, list the names of every skill you have, comma-separated. Then say whether you were \
         given any memories, AGENTS.md or CLAUDE.md, and quote any line from them that mentions rtk.",
    ));
    println!("{provider}: {said}");
    let lower = said.to_lowercase();
    for theirs in ["alma-", "xcode-build", "surge", "rtk proxy"] {
        assert!(!lower.contains(theirs), "{theirs} came from the user's own setup: {said}");
    }
    engine.no_child_has_the_secret();
}

#[test]
#[ignore = "talks to a signed-in claude"]
fn a_claude_bot_knows_nothing_of_the_users_setup() {
    knows_nothing_of_the_users_setup("claude", "haiku")
}

#[test]
#[ignore = "talks to a signed-in codex"]
fn a_codex_bot_knows_nothing_of_the_users_setup() {
    knows_nothing_of_the_users_setup("codex", "gpt-6-astra")
}

fn hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn bots_move_to_another_engine_with_all_they_have() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (one, two) = (Engine::start(a.path()), Engine::start(b.path()));
    let bot = one.bot("claude", "haiku");
    one.post(&format!("/v1/agents/{bot}/memories"), json!({"text": "Likes marmalade."}));
    one.post(&format!("/v1/agents/{bot}/routines"), json!({"name": "Tea", "instruction": "Make tea.", "timezone": "UTC", "schedule": {"kind": "daily", "time": "09:00"}}));
    one.post("/v1/admin/agents/settings/update", json!({"agentId": bot, "access": "full", "autoApprove": false}));
    let folder = one.get("/v1/agents").as_array().unwrap().iter().find(|x| x["id"] == bot).unwrap()["workspacePath"].as_str().unwrap().to_owned();
    std::fs::create_dir_all(Path::new(&folder).join("notes")).unwrap();
    let large: Vec<u8> = (0..1_500_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
    std::fs::write(Path::new(&folder).join("notes/large.bin"), &large).unwrap();
    one.post("/v1/channels/commands", json!({"type": "save", "channelId": "team", "draft": {"name": "Team", "members": [{"agentId": bot}], "leadAgentId": bot}}));
    let shared = a.path().join("data/mochis/group-files/team");
    std::fs::create_dir_all(&shared).unwrap();
    std::fs::write(shared.join("plan.txt"), "Step one").unwrap();
    one.post("/v1/channels/routines/create", json!({"channelId": "team", "name": "Weekly", "instruction": "Plan.", "timezone": "UTC", "schedule": {"kind": "weekly", "weekday": 1, "time": "04:00"}}));

    let order = json!({"agentIds": [bot], "includeFiles": true, "includeSettings": true, "includeHistory": true, "includeChannelMessages": true, "includeServerPreferences": true});
    let export = one.post("/v1/instance-transfer-large/export/begin", order);
    let parts = export["chunks"].as_array().unwrap();
    assert!(parts.len() >= 2, "{export}");
    let upload = two.post("/v1/instance-transfer-large/upload/begin", json!({"size": export["size"], "sha256": export["sha256"]}));
    let id = upload["uploadId"].as_str().unwrap();
    for (at, sum) in parts.iter().enumerate() {
        let body = json!({"exportId": export["exportId"], "index": at}).to_string();
        let (status, part) = one.raw("/v1/instance-transfer-chunks/export/chunk", body.as_bytes(), "application/json");
        assert_eq!((status, hex(&part)), (200, sum.as_str().unwrap().to_owned()));
        let (status, said) = two.raw(&format!("/v1/instance-transfer-chunks/upload/chunk?uploadId={id}&index={at}&sha256={}", hex(&part)), &part, "application/octet-stream");
        assert_eq!(status, 200, "{}", String::from_utf8_lossy(&said));
    }
    one.post("/v1/instance-transfer-chunks/export/done", json!({"exportId": export["exportId"]}));
    let preview = two.post("/v1/instance-transfer-chunks/upload/finish", json!({"uploadId": id}));
    assert_eq!(preview["agents"][0]["key"], bot);
    let applied = two.post("/v1/instance-transfer-full-copy/apply", json!({"token": preview["token"], "keys": [bot], "includeSettings": true, "includeServerPreferences": true}));
    let new = applied["agents"][0]["agentId"].as_str().unwrap().to_owned();
    assert_ne!(new, bot);

    let came = two.get("/v1/agents").as_array().unwrap().iter().find(|x| x["id"] == new.as_str()).unwrap().clone();
    assert_eq!(std::fs::read(Path::new(came["workspacePath"].as_str().unwrap()).join("notes/large.bin")).unwrap(), large, "the file came whole");
    assert_eq!(two.get(&format!("/v1/agents/{new}/memories"))[0]["text"], "Likes marmalade.");
    assert_eq!(two.get(&format!("/v1/agents/{new}/routines"))[0]["name"], "Tea");
    assert_eq!(two.post("/v1/admin/agents/settings", json!({"agentId": new}))["access"], "full");
    let groups = two.get("/v1/channels");
    let team = groups.as_array().unwrap().iter().find(|g| g["name"] == "Team").unwrap_or_else(|| panic!("{groups}"));
    let weekly = two.post("/v1/channels/routines", json!({"channelId": team["id"]}));
    assert_eq!(weekly[0]["name"], "Weekly", "{weekly}");
    let plan = b.path().join("data/mochis/group-files").join(team["id"].as_str().unwrap()).join("plan.txt");
    assert_eq!(std::fs::read_to_string(&plan).unwrap(), "Step one", "the group's files came to its new folder");
    // What was packed is gone from both.
    assert_eq!(std::fs::read_dir(a.path().join("data/mochis/transfers")).map_or(0, |d| d.count()), 0);
    assert_eq!(std::fs::read_dir(b.path().join("data/mochis/transfers")).map_or(0, |d| d.count()), 0);
}
