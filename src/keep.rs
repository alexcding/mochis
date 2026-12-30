//! A copy of the gateway's chats on a Mac that uses its bots, to read while the gateway is away.
//!
//! It holds the engine's own answers, each in a file, so the window reads the copy as it reads the engine.
//! Only the gateway writes chats, so nothing here ever has to be merged. What the user writes meanwhile is kept
//! beside it, for `outbox`.
use crate::api::{Api, encode};
use crate::find::cursor;
use anyhow::Result;
use chrono::{DateTime, Local};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How much of each chat is kept, in pages of 50 messages.
const PAGES: usize = 4;
/// A chat is copied once it has been quiet for this long, or has been busy for a while.
const QUIET: Duration = Duration::from_secs(3);
const BUSY: Duration = Duration::from_secs(30);
/// What a window needs whichever chat it shows. The first two are needed to show any.
const BASICS: [&str; 6] =
    ["/v1/agents", "/v1/channels", "/v1/agents/conversation-reads", "/v1/agents/status", "/v1/agents/usage", "/v1/agents/models"];

/// The messages that still have to go out. They aren't part of the copy.
const UNSENT: &str = "unsent";

/// The copy doesn't have this.
#[derive(Debug)]
pub struct Missing;

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("This isn't in the copy on this Mac.")
    }
}

impl std::error::Error for Missing {}

/// Since when something has been waiting to be copied, and when the last change came.
#[derive(Default)]
struct Waiting(Option<(Instant, Instant)>);

pub struct Kept {
    folder: PathBuf,
    /// The Mac it is a copy of.
    pub name: String,
    waiting: Mutex<Waiting>,
}

fn file(path: &str, body: &Value) -> String {
    let digest = Sha256::digest(format!("{path} {body}"));
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

impl Kept {
    /// The copy of the gateway with this id. All copies are in `root`, one folder each.
    pub fn new(root: &Path, id: &str, name: &str) -> Self {
        Self { folder: root.join(file(id, &Value::Null)), name: name.into(), waiting: Mutex::default() }
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&self.folder)?;
        // The window and the copying may write at the same time.
        let new = self.folder.join(format!("{name}.new"));
        fs::remove_file(&new).ok();
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?.write_all(bytes)?;
        Ok(fs::rename(new, self.folder.join(name))?)
    }

    pub fn read(&self, path: &str, body: &Value) -> Option<Vec<u8>> {
        fs::read(self.folder.join(file(path, body))).ok()
    }

    /// When it was last the same as the gateway, if it is whole.
    pub fn at(&self) -> Option<DateTime<Local>> {
        crate::ui::time::read(fs::read_to_string(self.folder.join("at")).ok()?.trim())
    }

    pub fn unsent(&self) -> Option<Vec<u8>> {
        fs::read(self.folder.join(UNSENT)).ok()
    }

    pub fn keep_unsent(&self, bytes: &[u8]) -> Result<()> {
        self.write(UNSENT, bytes)
    }

    /// Keeps a file for a message that waits, and says what to call it.
    pub fn keep_file(&self, bytes: &[u8]) -> Result<String> {
        let id = uuid::Uuid::new_v4().to_string();
        self.write(&format!("{UNSENT}-{id}"), bytes)?;
        Ok(id)
    }

    pub fn read_file(&self, id: &str) -> Result<Vec<u8>> {
        Ok(fs::read(self.folder.join(format!("{UNSENT}-{id}")))?)
    }

    /// Deletes the files of messages that `wanted` doesn't know.
    pub fn sweep(&self, wanted: impl Fn(&str) -> bool) {
        for file in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let name = file.file_name().to_string_lossy().into_owned();
            if name.strip_prefix(UNSENT).and_then(|rest| rest.strip_prefix('-')).is_some_and(|id| !wanted(id)) {
                fs::remove_file(file.path()).ok();
            }
        }
    }

    /// Notes that it is the same as the gateway now.
    fn stamp(&self) -> Result<()> {
        self.write("at", Local::now().to_rfc3339().as_bytes())
    }

    pub fn delete(&self) {
        fs::remove_dir_all(&self.folder).ok();
    }

    /// Something changed on the gateway.
    pub fn changed(&self) {
        let mut waiting = self.waiting.lock().unwrap_or_else(|broken| broken.into_inner());
        let now = Instant::now();
        waiting.0 = Some((waiting.0.map_or(now, |(first, _)| first), now))
    }

    /// Whether to copy now. It is asked for once: what changes from here on waits for the next time.
    fn is_due(&self) -> bool {
        let mut waiting = self.waiting.lock().unwrap_or_else(|broken| broken.into_inner());
        let due = waiting.0.is_some_and(|(first, last)| last.elapsed() >= QUIET || first.elapsed() >= BUSY);
        if due {
            waiting.0 = None
        }
        due
    }

    fn is_waiting(&self) -> bool {
        self.waiting.lock().unwrap_or_else(|broken| broken.into_inner()).0.is_some()
    }

    /// Keeps the copy up to date for as long as `on` says.
    pub fn follow(self: Arc<Self>, api: Api, on: impl Fn() -> bool + Send + 'static) {
        std::thread::spawn(move || {
            let mut stamped = Instant::now();
            let mut whole = false;
            // The first copy doesn't wait for a change.
            let mut due = true;
            while on() {
                if due {
                    match self.copy(&api, &on) {
                        Ok(done) => (whole, stamped) = (done, Instant::now()),
                        Err(e) => {
                            eprintln!("Couldn't copy the chats. {e:#}");
                            // It is tried again, but not at once.
                            whole = false;
                            self.changed()
                        }
                    }
                } else if whole && !self.is_waiting() && stamped.elapsed() > Duration::from_secs(30) {
                    self.stamp().ok();
                    stamped = Instant::now()
                }
                std::thread::sleep(Duration::from_millis(500));
                due = self.is_due()
            }
        });
    }

    /// Makes the copy the same as the gateway. Says whether it got to the end.
    fn copy(&self, api: &Api, on: &impl Fn() -> bool) -> Result<bool> {
        let mut kept = HashSet::from(["at".to_owned()]);
        let mut keep = |path: &str, body: Value, answer: &Value| -> Result<bool> {
            let (name, bytes) = (file(path, &body), answer.to_string().into_bytes());
            let same = fs::read(self.folder.join(&name)).is_ok_and(|old| old == bytes);
            kept.insert(name.clone());
            if !same && on() {
                self.write(&name, &bytes)?
            }
            Ok(same)
        };
        let mut basics = vec![];
        for path in BASICS {
            let answer = api.get::<Value>(path)?;
            keep(path, Value::Null, &answer)?;
            basics.push(answer)
        }
        let ids = |of: &Value| of.as_array().into_iter().flatten().filter_map(|one| one["id"].as_str().map(str::to_owned)).collect::<Vec<_>>();
        for bot in ids(&basics[0]) {
            let of = format!("/v1/agents/{}", encode(&bot));
            for what in ["memories", "routines", "queue"] {
                let path = format!("{of}/{what}");
                keep(&path, Value::Null, &api.get(&path)?)?;
            }
            let mut path = format!("{of}/conversation-page?limit=50");
            // Once a page is as it was, so are the ones before it.
            let mut same = false;
            for _ in 0..PAGES {
                if !on() {
                    return Ok(false);
                }
                let old = same.then(|| self.read(&path, &Value::Null)).flatten().and_then(|bytes| serde_json::from_slice(&bytes).ok());
                let page: Value = old.map_or_else(|| api.get(&path), Ok)?;
                same = keep(&path, Value::Null, &page)?;
                if page["pageInfo"]["hasOlder"] != true {
                    break;
                }
                path = format!("{of}/conversation-page?limit=50&before={}", encode(&cursor(&page["pageInfo"]["olderCursor"])))
            }
        }
        for channel in ids(&basics[1]) {
            let body = json!({"channelId": channel});
            let page = api.post("/v1/channels/read", body.clone())?;
            keep("/v1/channels/read", body, &page)?;
        }
        if !on() {
            return Ok(false);
        }
        // Chats that are gone there go here too.
        for old in fs::read_dir(&self.folder)?.flatten().filter(|f| {
            let name = f.file_name().to_string_lossy().into_owned();
            !kept.contains(&name) && !name.starts_with(UNSENT)
        }) {
            fs::remove_file(old.path())?
        }
        self.stamp()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Page;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader, Read};
    use std::net::TcpListener;

    type Answers = Arc<Mutex<HashMap<String, Value>>>;

    /// Stands in for the engine, and notes what it is asked.
    fn engine(answers: Answers, asked: Arc<Mutex<Vec<String>>>) -> Api {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (answers, asked) = (answers.clone(), asked.clone());
                std::thread::spawn(move || {
                    let mut from = BufReader::new(stream.try_clone().unwrap());
                    let mut to = stream;
                    loop {
                        let (mut first, mut length) = (String::new(), 0);
                        if from.read_line(&mut first).unwrap_or(0) == 0 {
                            return;
                        }
                        loop {
                            let mut line = String::new();
                            from.read_line(&mut line).unwrap();
                            if line.trim().is_empty() {
                                break;
                            }
                            if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                                length = size.trim().parse().unwrap()
                            }
                        }
                        from.read_exact(&mut vec![0; length]).unwrap();
                        let path = first.split(' ').nth(1).unwrap().to_owned();
                        let answer = match path.as_str() {
                            "/v1/compatibility" => json!({"appVersion": "1", "capabilities": []}),
                            "/v1/auth/login" => json!({"sessionToken": "t"}),
                            _ => answers.lock().unwrap().get(&path).cloned().unwrap_or(json!([])),
                        }
                        .to_string();
                        asked.lock().unwrap().push(path);
                        write!(to, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{answer}", answer.len()).unwrap()
                    }
                });
            }
        });
        Api::connect(&url, "secret").unwrap()
    }

    fn page(text: &str, older: Option<&str>) -> Value {
        json!({"agentId": "a", "messages": [{"id": text, "text": text}], "pageInfo": {"hasOlder": older.is_some(), "olderCursor": older}})
    }

    #[test]
    fn a_copy_follows_the_gateway_and_answers_without_it() {
        let root = std::env::temp_dir().join(format!("mochis-keep-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        let first = "/v1/agents/a/conversation-page?limit=50";
        let answers: Answers = Arc::new(Mutex::new(HashMap::from([
            ("/v1/agents".into(), json!([{"id": "a", "name": "Ada"}, {"id": "b", "name": "Bo"}])),
            ("/v1/channels".into(), json!([{"id": "c", "name": "Team"}])),
            ("/v1/channels/read".into(), json!({"channel": {"id": "c"}, "messages": []})),
            (first.into(), page("new", Some("x"))),
            (format!("{first}&before=x"), page("old", None)),
        ])));
        let asked = Arc::new(Mutex::new(vec![]));
        let api = engine(answers.clone(), asked.clone());
        let kept = Arc::new(Kept::new(&root, "studio", "Studio"));
        assert!(kept.at().is_none());
        kept.keep_unsent(b"[]").unwrap();
        assert!(kept.copy(&api, &|| true).unwrap() && kept.at().is_some());
        assert_eq!(kept.unsent().unwrap(), b"[]", "it isn't the gateway's to clear");

        let away = Api::away(kept.clone());
        let text = |path: &str| away.get::<Page>(path).unwrap().messages[0].text.clone();
        assert_eq!((text(first), text(&format!("{first}&before=x"))), ("new".into(), "old".into()));
        assert_eq!(away.post::<Value>("/v1/channels/read", json!({"channelId": "c"})).unwrap()["channel"]["id"], "c");
        assert!(away.get::<Value>("/v1/browser/display").unwrap_err().is::<Missing>());
        let why = away.post::<Value>("/v1/agents/a/messages", json!({"text": "hi"})).unwrap_err().to_string();
        assert!(why.starts_with("Studio is away"), "{why}");
        assert!(away.socket("/v1/events").is_err());

        // What is as it was isn't fetched again beyond the newest page.
        asked.lock().unwrap().clear();
        kept.copy(&api, &|| true).unwrap();
        assert!(!asked.lock().unwrap().iter().any(|path| path.contains("before=")));

        // A new message moves the pages along, and a deleted bot takes its chat with it.
        let count = || fs::read_dir(&kept.folder).unwrap().count();
        let before = count();
        {
            let mut now = answers.lock().unwrap();
            now.insert("/v1/agents".into(), json!([{"id": "a", "name": "Ada"}]));
            now.insert(first.into(), page("newer", Some("y")));
            now.insert(format!("{first}&before=y"), page("new", None));
        }
        kept.copy(&api, &|| true).unwrap();
        assert_eq!((text(first), text(&format!("{first}&before=y"))), ("newer".into(), "new".into()));
        assert!(away.get::<Page>(&format!("{first}&before=x")).is_err());
        assert_eq!(count(), before - 4, "the other bot's four answers");

        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&kept.folder), mode(&kept.folder.join("at"))), (0o700, 0o600));
        // One that is told to stop leaves the last whole copy's time.
        let at = kept.at();
        assert!(!kept.copy(&api, &|| false).unwrap() && kept.at() == at);
        kept.delete();
        assert!(kept.at().is_none() && !kept.folder.exists());
        fs::remove_dir_all(root).ok();
    }

    #[test]
    fn changes_are_copied_once_it_is_quiet() {
        let kept = Kept::new(Path::new("/nowhere"), "a", "Studio");
        assert!(!kept.is_due() && !kept.is_waiting());
        kept.changed();
        assert!(!kept.is_due() && kept.is_waiting());
        let ago = |seconds| Instant::now().checked_sub(Duration::from_secs(seconds)).unwrap();
        kept.waiting.lock().unwrap().0 = Some((ago(4), ago(4)));
        assert!(kept.is_due() && !kept.is_due());
        // A chat that never rests is copied now and then.
        kept.waiting.lock().unwrap().0 = Some((ago(31), ago(0)));
        assert!(kept.is_due());
    }
}
