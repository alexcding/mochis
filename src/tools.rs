//! The command-line tools that bots run on. The engine knows many and finds them by itself. This
//! has it look again for one that was installed or signed in to since, and adds any other tool that
//! speaks the Agent Client Protocol.
use crate::api::Api;
use crate::engine;
use crate::state::State;
use crate::types::{Model, Provider, Tool};
use anyhow::{Result, bail};
use rune::TextEdit;
use serde::Deserialize;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The tools the engine finds, by its name for them and the command. Those that need an API key or
/// a copy of the engine's own aren't here.
const KNOWN: [(&str, &str); 12] = [
    ("claude", "claude"),
    ("codex", "codex"),
    ("grok", "grok"),
    ("opencode", "opencode"),
    ("cursor", "cursor-agent"),
    ("copilot", "copilot"),
    ("kimi", "kimi"),
    ("devin", "devin"),
    ("mistral", "vibe-acp"),
    ("cline", "cline"),
    ("hermes", "hermes"),
    ("pi", "pi"),
];

/// A tool being added, by its command.
#[derive(Default)]
pub struct Adding {
    pub command: TextEdit,
    pub busy: bool,
    pub fault: Option<String>,
    /// The tool the engine found, if this is one.
    found: Option<Tool>,
    left: Left,
}

/// Set once the user has left, so that a tool still being checked isn't added after all.
#[derive(Default)]
struct Left(Arc<AtomicBool>);

impl Drop for Left {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst)
    }
}

#[derive(Deserialize)]
struct Saved {
    agents: Vec<Tool>,
}

#[derive(Deserialize)]
struct Scan {
    agents: Vec<Tool>,
}

/// Whether there is a reason to look for the tool again.
fn is_away(p: &Provider) -> bool {
    !matches!(p.state.as_str(), "available" | "checking" | "not-started" | "starting")
}

/// Has the engine start a tool again, which is when it looks for the command and its login. It
/// refuses for a tool that a bot uses, and looks again by itself at that bot's next message.
fn wake(api: &Api, id: &str) -> Result<()> {
    let set = |on: bool| api.post::<Value>("/v1/admin/provider-use/set", json!({"provider": id, "on": on}));
    if set(false).is_err() {
        return Ok(());
    }
    // Off is worse than away, so this gets a second try.
    set(true).or_else(|_| set(true)).map(|_| ())
}

/// Waits until the engine lists a tool's models, which it asks for after it has started the tool.
fn listed(api: &Api, theirs: impl Fn(&Model) -> bool) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if api.get::<Vec<Model>>("/v1/agents/models").is_ok_and(|all| all.iter().any(&theirs)) {
            return;
        }
        std::thread::sleep(Duration::from_millis(400))
    }
}

/// Whether the model is one of an added tool's.
fn is_of(m: &Model, id: &str) -> bool {
    m.provider == "acp" && m.id.split_once('/').is_some_and(|(tool, _)| tool == id)
}

/// The words of a command. Quotes keep a path with spaces together.
fn words(text: &str) -> Vec<String> {
    let (mut all, mut word, mut quote) = (vec![], None::<String>, None);
    for c in text.chars() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            None if c.is_whitespace() => all.extend(word.take()),
            _ => word.get_or_insert_default().push(c),
        }
    }
    all.extend(word);
    all
}

fn base(command: &str) -> &str {
    command.rsplit('/').next().unwrap_or(command)
}

/// What to call a tool: its command, without the ending that says what it speaks.
fn title(command: &str) -> String {
    let name = base(command);
    let name = ["-acp", "-cli"].iter().find_map(|end| name.strip_suffix(end)).filter(|n| !n.is_empty()).unwrap_or(name);
    name.split(['-', '_']).filter(|w| !w.is_empty()).map(crate::ui::capital).collect::<Vec<_>>().join(" ")
}

/// The engine's name for an added tool: short, plain, and no other tool's.
fn slug(command: &str, taken: &[Tool]) -> String {
    let plain: String = base(command).to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let plain: String = plain.trim_matches('-').chars().take(30).collect();
    let plain = if plain.is_empty() { "tool".into() } else { plain };
    (1..).map(|n| if n == 1 { format!("{plain}-cli") } else { format!("{plain}-cli-{n}") }).find(|id| !taken.iter().any(|t| t.id == *id)).unwrap_or_default()
}

fn locate(command: &str, path: &str) -> Option<PathBuf> {
    if !command.contains('/') {
        return engine::find(command, path);
    }
    let full = command.strip_prefix("~/").map_or(command.into(), |rest| Path::new(&std::env::var("HOME").unwrap_or_default()).join(rest));
    full.is_file().then_some(full)
}

/// Whether the command answers as an agent. It is asked who it is, and nothing else.
fn speaks(program: &Path, args: &[String], path: &str, patience: Duration) -> bool {
    let mut command = Command::new(program);
    for (key, _) in std::env::vars_os() {
        if !engine::inherited(&key.to_string_lossy()) {
            command.env_remove(key);
        }
    }
    let child = command.args(args).env("PATH", path).current_dir(std::env::temp_dir()).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
    let Ok(mut child) = child else { return false };
    let hello = json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": 1, "clientCapabilities": {}}});
    let mut input = child.stdin.take();
    if let Some(input) = &mut input {
        writeln!(input, "{hello}").and_then(|_| input.flush()).ok();
    }
    let (send, heard) = std::sync::mpsc::channel();
    if let Some(output) = child.stdout.take() {
        std::thread::spawn(move || {
            let agrees = |line: String| serde_json::from_str::<Value>(&line).is_ok_and(|v| v["id"] == 0 && v["result"]["protocolVersion"].is_number());
            send.send(BufReader::new(output).lines().map_while(Result::ok).take(200).any(agrees)).ok()
        });
    }
    let answer = heard.recv_timeout(patience).unwrap_or(false);
    // SAFETY: this only sends a signal, to the group the child was started in. It isn't reaped yet.
    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
    child.wait().ok();
    answer
}

/// How to start the tool so that it speaks. A command alone is tried in the usual ways.
fn way(program: &Path, args: &[String], path: &str, left: &AtomicBool) -> Option<Vec<String>> {
    let mut ways = vec![args.to_vec()];
    if args.is_empty() {
        let usual = ["--acp", "acp"].map(|arg| vec![arg.to_owned()]);
        let at = if program.to_string_lossy().contains("acp") { 1 } else { 0 };
        ways.splice(at..at, usual);
    }
    ways.into_iter().take_while(|_| !left.load(Ordering::SeqCst)).find(|args| speaks(program, args, path, Duration::from_secs(12)))
}

/// Adds the tool that a command starts. `name` is what the engine calls it, if it found it.
fn add(api: &Api, text: &str, name: Option<String>, taken: &[Tool], left: &AtomicBool) -> Result<Vec<Tool>> {
    let mut words = words(text);
    if words.is_empty() {
        bail!("Type the command that starts it.")
    }
    let (command, args) = (words.remove(0), words);
    let path = engine::search_path();
    let Some(program) = locate(&command, &path) else { bail!("“{command}” isn't on this Mac. Install it first.") };
    if args.is_empty() && let Some((id, _)) = KNOWN.iter().find(|(_, known)| *known == command) {
        wake(api, id)?;
        listed(api, |m| m.provider == *id);
        return Ok(taken.to_vec());
    }
    let Some(args) = way(&program, &args, &path, left) else {
        bail!("“{command}” started, but doesn't answer as an agent. Its help says how to start it for the Agent Client Protocol (ACP).")
    };
    if left.load(Ordering::SeqCst) {
        return Ok(taken.to_vec());
    }
    // The engine doesn't know what "~" stands for.
    let command = if command.starts_with("~/") { program.to_string_lossy().into_owned() } else { command };
    let id = slug(name.as_deref().unwrap_or(&command), taken);
    let body = json!({"id": id, "name": name.unwrap_or_else(|| title(&command)), "command": command, "args": args, "env": [], "usagePrompt": null});
    let now = api.post::<Saved>("/v1/admin/custom-agents/save", body)?.agents;
    if left.load(Ordering::SeqCst) {
        return Ok(api.post::<Saved>("/v1/admin/custom-agents/delete", json!({"id": id}))?.agents);
    }
    listed(api, |m| is_of(m, &id));
    Ok(now)
}

impl Tool {
    /// The command that starts it, as it would be typed.
    pub fn start(&self) -> String {
        let quoted = |word: &String| if word.contains(' ') || word.is_empty() { format!("\"{word}\"") } else { word.clone() };
        std::iter::once(&self.command).chain(&self.args).map(quoted).collect::<Vec<_>>().join(" ")
    }

    /// Whether both start the same tool, wherever it is. One command, such as npx, can start many. A
    /// command alone is the same as with the words that were found to make it answer.
    pub fn is(&self, other: &Self) -> bool {
        base(&self.command) == base(&other.command) && (self.args == other.args || self.args.is_empty() || other.args.is_empty())
    }
}

/// Whether the engine finds this tool, and it runs on the user's own login.
pub fn is_known(id: &str) -> bool {
    KNOWN.iter().any(|(known, _)| *known == id)
}

impl State {
    /// Finds out which tools there are, and how much of their plans is used.
    pub fn look_for_tools(&mut self) {
        self.load_tools();
        // The Mac that runs the bots looks for its own.
        if !self.is_gateway() {
            return;
        }
        // Each look starts a tool that is away, so they aren't one after another.
        if self.looked.is_some_and(|at| at.elapsed() < Duration::from_secs(10)) {
            return;
        }
        self.looked = Some(Instant::now());
        let away: Vec<_> = KNOWN.iter().filter(|(id, _)| self.providers.iter().any(|p| p.id == *id && is_away(p))).collect();
        self.ask(
            move |api| {
                let path = engine::search_path();
                let there: Vec<_> = away.into_iter().filter(|(_, command)| engine::find(command, &path).is_some()).collect();
                there.iter().try_for_each(|(id, _)| wake(api, id))?;
                let tools = api.post::<Vec<Tool>>("/v1/admin/custom-agents/list", json!({}))?;
                Ok((!there.is_empty(), tools, api.post::<Scan>("/v1/admin/provider-detection/scan-agents", json!({}))?.agents))
            },
            |s, answer, _| match answer {
                Ok((woke, tools, found)) => {
                    (s.tools, s.found) = (tools, found);
                    if woke {
                        s.load_tools()
                    }
                }
                Err(e) => s.fail(e),
            },
        )
    }

    /// Shows where a tool's command is typed.
    pub fn start_adding(&mut self) {
        let mut adding = Adding::default();
        adding.command.focused = true;
        self.adding = Some(adding)
    }

    /// Adds the tool whose command was typed, once it has answered.
    pub fn add_tool(&mut self) {
        let Some(adding) = self.adding.as_mut().filter(|a| !a.busy && !a.command.text.trim().is_empty()) else { return };
        (adding.busy, adding.fault) = (true, None);
        let (text, taken, left) = (adding.command.text.clone(), self.tools.clone(), adding.left.0.clone());
        // The name goes with the command it was found with, not with one typed since.
        let name = adding.found.as_ref().filter(|t| t.start() == text && !t.name.is_empty()).map(|t| t.name.clone());
        let mine = left.clone();
        self.ask(
            move |api| add(api, &text, name, &taken, &left),
            move |s, answer, _| {
                let here = s.adding.as_mut().filter(|a| Arc::ptr_eq(&a.left.0, &mine));
                match (answer, here) {
                    (Ok(tools), Some(_)) => {
                        (s.tools, s.adding, s.looked) = (tools, None, None);
                        s.look_for_tools()
                    }
                    (Err(e), Some(adding)) => (adding.busy, adding.fault) = (false, Some(format!("{e:#}"))),
                    // The user left. What the engine has now is all that counts.
                    (_, None) => {
                        s.looked = None;
                        s.look_for_tools()
                    }
                }
            },
        )
    }

    /// Adds a tool the engine found.
    pub fn add_found(&mut self, tool: &Tool) {
        self.adding = Some(Adding { command: TextEdit::new(tool.start()), found: Some(tool.clone()), ..Default::default() });
        self.add_tool()
    }

    /// Takes an added tool out. The engine moves its bots to another model.
    pub fn remove_tool(&mut self, id: &str) {
        let body = json!({"id": id});
        self.ask(
            move |api| api.post::<Saved>("/v1/admin/custom-agents/delete", body),
            |s, answer, _| match answer {
                Ok(now) => {
                    s.tools = now.agents;
                    s.refresh()
                }
                Err(e) => s.fail(e),
            },
        )
    }

    /// The models a bot can have. The engine goes on listing those of the last tool that was removed.
    pub fn choices(&self) -> impl Iterator<Item = &Model> {
        self.models.iter().filter(|m| m.provider != "acp" || self.tools.iter().any(|t| is_of(m, &t.id)))
    }

    /// The models of an added tool.
    pub fn models_of(&self, id: &str) -> usize {
        self.choices().filter(|m| is_of(m, id)).count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_read_and_named() {
        assert_eq!(words(" gemini  --acp "), ["gemini", "--acp"]);
        assert_eq!(words("\"/My Tools/x\" 'a b' \"\""), ["/My Tools/x", "a b", ""]);
        assert!(words("  ").is_empty());
        assert_eq!(["gemini", "/opt/qwen-code-acp", "kiro-cli"].map(title), ["Gemini", "Qwen Code", "Kiro"]);
        let first = Tool { id: slug("~/bin/Gemini", &[]), ..Default::default() };
        assert_eq!((first.id.as_str(), slug("gemini", std::slice::from_ref(&first)).as_str()), ("gemini-cli", "gemini-cli-2"));
        assert!(slug(&"é".repeat(90), &[]).len() <= 40)
    }

    #[test]
    fn one_command_can_start_many_tools() {
        let tool = |command: &str, args: &[&str]| Tool { command: command.into(), args: args.iter().map(|a| a.to_string()).collect(), ..Default::default() };
        assert!(tool("/opt/bin/gemini", &["--acp"]).is(&tool("gemini", &["--acp"])));
        assert!(tool("gemini", &["--acp"]).is(&tool("gemini", &[])));
        assert!(!tool("npx", &["one"]).is(&tool("npx", &["two"])));
    }

    #[test]
    fn leaving_stops_what_is_being_added() {
        let mut s = State::new();
        s.add_found(&Tool { name: "One".into(), command: "npx".into(), args: vec!["one".into()], ..Default::default() });
        let adding = s.adding.as_ref().unwrap();
        assert!(adding.busy && adding.command.text == "npx one" && adding.found.as_ref().is_some_and(|t| t.name == "One"));
        let left = adding.left.0.clone();
        assert!(!left.load(Ordering::SeqCst));
        s.adding = None;
        assert!(left.load(Ordering::SeqCst));
    }

    #[test]
    fn only_an_agent_is_added() {
        let folder = std::env::temp_dir().join(format!("bots-tools-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let write = |name: &str, script: &str| {
            use std::os::unix::fs::PermissionsExt;
            let file = folder.join(name);
            std::fs::write(&file, format!("#!/bin/sh\n{script}\n")).unwrap();
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
            file
        };
        let answer = r#"read line; echo starting; echo '{"jsonrpc":"2.0","id":0,"result":{"protocolVersion":1}}'; sleep 60"#;
        let path = "/usr/bin:/bin";
        let plain = write("plain-acp", answer);
        let picky = write("picky", &format!("[ \"$1\" = acp ] || exit 2\n{answer}"));
        let chatty = write("chatty", "echo hello; exec cat");
        let silent = write("silent", "sleep 60");
        let here = AtomicBool::new(false);
        assert_eq!(way(&plain, &[], path, &here), Some(vec![]));
        assert_eq!(way(&picky, &[], path, &here), Some(vec!["acp".into()]));
        assert_eq!(way(&picky, &["serve".into()], path, &here), None);
        assert_eq!(way(&plain, &[], path, &AtomicBool::new(true)), None, "nothing is started once the user has left");
        let start = Instant::now();
        for file in [chatty, silent, folder.join("gone")] {
            assert!(!speaks(&file, &[], path, Duration::from_millis(400)), "{file:?}")
        }
        assert!(start.elapsed() < Duration::from_secs(5));
        std::fs::remove_dir_all(folder).unwrap()
    }
}
