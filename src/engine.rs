//! Installs, starts and watches the OpenBot engine.
//!
//! The engine is OpenBot's own signed release, run without a window. It is the part that runs the
//! bots; this app only talks to it over a loopback address.
use crate::api::Api;
use anyhow::{Context, Result, anyhow, bail};
use serde::Deserialize;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const VERSION: &str = "0.96.9";
const TEAM: &str = "ZTRDTUL87R";
/// What the engine is called on this Mac.
const APP: &str = "Mochis Engine.app";
/// The archive for this Mac: its name, SHA-256 and size.
const ARCHIVE: (&str, &str, u64) = if cfg!(target_arch = "aarch64") {
    ("OpenBot-0.96.9-arm64.zip", "b4592d3b81a015fbe68160687058b0ef5f3d36283d21edd9bd92015f0b7d770d", 304_953_039)
} else {
    ("OpenBot-0.96.9-x64.zip", "bd619a302e9ec78d034e3132f4641d955ab5c1a6e36f643bce994bb81fd29621", 313_994_360)
};
/// The engine's exit code for a database it can't open.
const DAMAGED: i32 = 65;

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    /// Downloaded and total bytes.
    Downloading(u64, u64),
    Checking,
    Starting,
    Ready,
    Failed(String),
    /// The Mac that runs the bots can't be reached, and why.
    Away(String),
}

#[derive(Clone)]
pub struct Paths {
    root: PathBuf,
    /// Another copy of the engine to run, for development.
    engine: Option<PathBuf>,
}

impl Paths {
    pub fn new() -> Self {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        Self {
            root: std::env::var_os("BOTS_DATA").map_or_else(|| home.join("Library/Application Support/Bots"), PathBuf::from),
            engine: std::env::var_os("BOTS_ENGINE").map(PathBuf::from),
        }
    }
    /// The engine to run: one given for development, the one inside this app, or else one downloaded.
    fn app(&self) -> PathBuf {
        let me = std::env::current_exe().unwrap_or_default();
        self.engine.clone().or_else(|| inside(&me)).unwrap_or_else(|| self.root.join("engine").join(VERSION).join(APP))
    }
    pub fn installed(&self) -> bool {
        program(&self.app()).is_file()
    }
    pub fn log(&self) -> PathBuf {
        self.root.join("engine.log")
    }
    /// Where the Marketplace's files are kept.
    pub fn market(&self) -> PathBuf {
        self.root.join("market")
    }
    /// Where the engine makes the bots' workspaces.
    pub fn workspaces(&self) -> PathBuf {
        self.root.join("agents")
    }
    /// Where the computer-use helper listens.
    pub fn computer(&self) -> PathBuf {
        self.root.join("computer-use.sock")
    }
    /// The phones that may use the bots, and their keys.
    pub fn phones(&self) -> PathBuf {
        self.root.join("phones.json")
    }
    /// Whether backups are on, and the code that opens them.
    pub fn backup(&self) -> PathBuf {
        self.root.join("backup.json")
    }
    /// The user's other Macs, or the one whose bots this Mac uses, and their keys.
    pub fn macs(&self) -> PathBuf {
        self.root.join("macs.json")
    }
    /// What a Mac keeps of a gateway's. It has a place of its own, away from the engine and its database,
    /// which belong to the bots that run on this Mac.
    fn remote(&self) -> PathBuf {
        if std::env::var_os("BOTS_DATA").is_some() { self.root.join("remote") } else { self.root.with_file_name("Mochis Remote") }
    }
    /// Copies of the chats on a gateway.
    pub fn copies(&self) -> PathBuf {
        self.remote().join("chats")
    }
    /// The bots' folders, if they work on another Mac, and what is known about their files.
    pub fn shared(&self) -> crate::shared::Places {
        let root = if std::env::var_os("BOTS_DATA").is_some() { self.root.clone() } else { std::env::home_dir().unwrap_or_default() };
        crate::shared::Places { root: root.join("Mochis"), book: self.remote().join("files.json") }
    }
    /// This window's own choices.
    pub fn window(&self) -> PathBuf {
        self.root.join("window.json")
    }
}

/// Downloads the engine, checks it, and only then puts it in place.
pub fn install(paths: &Paths, report: impl Fn(Phase)) -> Result<()> {
    let (name, digest, size) = ARCHIVE;
    let folder = paths.root.join("engine");
    fs::create_dir_all(&folder)?;
    let archive = folder.join(name);
    report(Phase::Downloading(0, size));
    let mut curl = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--proto", "=https", "--retry", "3", "-C", "-", "-o"])
        .arg(&archive)
        .arg(format!("https://github.com/openbot-hub/openbot/releases/download/v{VERSION}/{name}"))
        .stderr(Stdio::piped())
        .spawn()?;
    let status = loop {
        if let Some(status) = curl.try_wait()? {
            break status;
        }
        report(Phase::Downloading(fs::metadata(&archive).map_or(0, |m| m.len()), size));
        std::thread::sleep(Duration::from_millis(300));
    };
    // A finished download asked to continue is an error to curl. The digest settles it either way.
    let complete = fs::metadata(&archive).is_ok_and(|m| m.len() == size);
    if !status.success() && !complete {
        let mut why = String::new();
        if let Some(mut err) = curl.stderr.take() {
            std::io::Read::read_to_string(&mut err, &mut why).ok();
        }
        bail!("The download stopped. {}", why.trim());
    }
    report(Phase::Checking);
    let found = output(Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&archive))?;
    if found.split_whitespace().next() != Some(digest) {
        fs::remove_file(&archive).ok();
        bail!("The download doesn't match the release. Try again.");
    }
    let staging = folder.join("staging");
    fs::remove_dir_all(&staging).ok();
    output(Command::new("/usr/bin/ditto").arg("-xk").arg(&archive).arg(&staging))?;
    let requirement = format!("=anchor apple generic and certificate leaf[subject.OU] = \"{TEAM}\"");
    output(
        Command::new("/usr/bin/codesign").args(["--verify", "--deep", "--strict", "-R", &requirement]).arg(staging.join("OpenBot.app")),
    )
    .context("The engine's signature isn't valid")?;
    fs::rename(staging.join("OpenBot.app"), staging.join(APP))?;
    // It counts as a Dock app until it has started and hides itself, so for a moment its icon shows.
    // This comes before its first run, since macOS guards apps against changes after that.
    crate::mac::dress(&staging.join(APP));
    let place = folder.join(VERSION);
    fs::remove_dir_all(&place).ok();
    fs::rename(&staging, &place)?;
    fs::remove_file(&archive).ok();
    Ok(())
}

/// The engine inside the app this program is in: Contents/Helpers, next to Contents/MacOS.
fn inside(me: &Path) -> Option<PathBuf> {
    let app = me.parent()?.parent()?.join("Helpers").join(APP);
    program(&app).is_file().then_some(app)
}

/// The engine's program: the one in OpenBot's app, or Mochis's own engine, which is a program by itself.
fn program(app: &Path) -> PathBuf {
    if app.is_file() { app.to_owned() } else { app.join("Contents/MacOS/OpenBot") }
}

fn output(command: &mut Command) -> Result<String> {
    let out = command.output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ready {
    api_url: String,
}

#[derive(Debug, PartialEq)]
enum Line {
    Ready(String),
    /// What the engine asks its parent for, with the answer to give.
    Asked(Value),
    Other,
}

/// Reads one line of the engine's output. This app has no OpenBot account, marketplace or shared
/// keys, so each request for one gets a plain "unavailable".
fn read_line(line: &str) -> Line {
    let Some(rest) = line.strip_prefix("OPENBOT_LOCAL_SERVER_") else { return Line::Other };
    if let Some(ready) = rest.strip_prefix("READY ") {
        return serde_json::from_str::<Ready>(ready).map_or(Line::Other, |r| Line::Ready(r.api_url));
    }
    let Some(request) = rest.strip_prefix("REQUEST ") else { return Line::Other };
    let (kind, body) = request.split_once(' ').unwrap_or((request, "{}"));
    let id = serde_json::from_str::<Value>(body).unwrap_or_default()["id"].clone();
    match kind.trim() {
        "members" => Line::Asked(json!({"type": "members-unavailable"})),
        "marketplace" => Line::Asked(json!({"type": "marketplace", "id": id, "error": "Not available in this app."})),
        "key" => Line::Asked(json!({"type": "key-result", "id": id, "result": "unavailable"})),
        _ => Line::Other,
    }
}

/// The running engine, shared with the window so it can stop it on quit.
#[derive(Clone, Default)]
pub struct Engine {
    pid: Arc<AtomicI32>,
    quitting: Arc<AtomicBool>,
}

impl Engine {
    /// Runs the engine until `stop`, starting it again if it exits by itself. `ready` gets each run's
    /// connection, and a way to ask whether that run is still on.
    pub fn supervise(&self, paths: &Paths, report: impl Fn(Phase), ready: impl Fn(Api, &dyn Fn() -> bool) + Clone + Send + 'static) {
        let mut restarts: Vec<Instant> = vec![];
        while !self.quitting.load(Ordering::SeqCst) {
            report(Phase::Starting);
            let result = self.run(paths, ready.clone());
            if self.quitting.load(Ordering::SeqCst) {
                return;
            }
            let (was_ready, code) = match result {
                Ok(end) => end,
                Err(e) => return report(Phase::Failed(format!("{e:#}"))),
            };
            restarts.retain(|t| t.elapsed() < Duration::from_secs(600));
            if code == Some(DAMAGED) {
                return report(Phase::Failed("The engine can't open its database.".into()));
            }
            if !was_ready || restarts.len() >= 3 {
                return report(Phase::Failed(last_line(&paths.log())));
            }
            restarts.push(Instant::now());
            std::thread::sleep(Duration::from_secs(2));
        }
    }

    /// One run: whether it got ready, and its exit code.
    fn run(&self, paths: &Paths, ready: impl Fn(Api, &dyn Fn() -> bool) + Send + 'static) -> Result<(bool, Option<i32>)> {
        let secret = secret(&paths.root)?;
        let mut child = spawn(paths, &secret)?;
        self.pid.store(child.id() as i32, Ordering::SeqCst);
        // A quit that raced the start still has to stop it.
        if self.quitting.load(Ordering::SeqCst) {
            self.signal(libc::SIGTERM);
        }
        let stdin = Arc::new(Mutex::new(child.stdin.take().context("The engine has no input")?));
        for message in [json!({"type": "telemetry", "off": true}), json!({"type": "account", "signedIn": false})] {
            tell(&stdin, &message)?;
        }
        let started = Arc::new(AtomicBool::new(false));
        {
            let (started, engine, pid) = (started.clone(), self.clone(), child.id() as i32);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(90));
                if !started.load(Ordering::SeqCst) && engine.pid.load(Ordering::SeqCst) == pid {
                    engine.signal(libc::SIGKILL)
                }
            });
        }
        let mut ready = Some(ready);
        let stdout = child.stdout.take().context("The engine has no output")?;
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            match read_line(&line) {
                Line::Ready(url) => {
                    started.store(true, Ordering::SeqCst);
                    let Some(ready) = ready.take() else { continue };
                    let secret = secret.clone();
                    // The engine may ask for something while it signs us in, so keep reading.
                    let (engine, run) = (self.clone(), child.id() as i32);
                    std::thread::spawn(move || {
                        let on = || engine.pid.load(Ordering::SeqCst) == run && !engine.quitting.load(Ordering::SeqCst);
                        let start = Instant::now();
                        while on() {
                            match Api::connect(&url, &secret) {
                                Ok(api) => return ready(api, &on),
                                Err(e) => eprintln!("Could not reach the engine. {e:#}"),
                            }
                            // One that never answers is of no use. Another run may do better.
                            if start.elapsed() > Duration::from_secs(60) {
                                return if on() { engine.signal(libc::SIGTERM) };
                            }
                            std::thread::sleep(Duration::from_secs(1))
                        }
                    });
                }
                Line::Asked(answer) => tell(&stdin, &answer)?,
                Line::Other => {}
            }
        }
        let status = child.wait()?;
        self.pid.store(0, Ordering::SeqCst);
        Ok((started.load(Ordering::SeqCst), status.code()))
    }

    fn signal(&self, signal: i32) {
        let pid = self.pid.load(Ordering::SeqCst);
        if pid > 0 {
            // SAFETY: kill only sends a signal. The pid is our own unreaped child.
            unsafe { libc::kill(pid, signal) };
        }
    }

    /// Waits until the engine has exited, if it runs. Says whether it has.
    pub fn wait_gone(&self, patience: Duration) -> bool {
        let start = Instant::now();
        while self.pid.load(Ordering::SeqCst) > 0 {
            if start.elapsed() > patience {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }

    /// Asks the engine to finish, and ends it if it takes too long.
    pub fn stop(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        self.signal(libc::SIGTERM);
        let start = Instant::now();
        while self.pid.load(Ordering::SeqCst) > 0 && start.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(30));
        }
        self.signal(libc::SIGKILL);
    }
}

fn tell(stdin: &Mutex<ChildStdin>, message: &Value) -> Result<()> {
    let mut stdin = stdin.lock().map_err(|_| anyhow!("The engine's input is closed"))?;
    writeln!(stdin, "{message}")?;
    Ok(stdin.flush()?)
}

fn spawn(paths: &Paths, secret: &str) -> Result<Child> {
    let (data, agents, runtimes) = (paths.root.join("data"), paths.root.join("agents"), paths.root.join("runtimes"));
    for folder in [&data, &agents, &runtimes] {
        fs::create_dir_all(folder)?;
    }
    fs::write(data.join("openbot-telemetry-v1.json"), r#"{"version":1,"off":true}"#)?;
    let path = search_path();
    let mut command = Command::new(program(&paths.app()));
    for (key, _) in std::env::vars_os() {
        if !inherited(&key.to_string_lossy()) {
            command.env_remove(key);
        }
    }
    for (key, name) in [("OPENBOT_CLAUDE_PATH", "claude"), ("OPENBOT_CODEX_PATH", "codex")] {
        if let Some(found) = find(name, &path) {
            command.env(key, found);
        }
    }
    if cfg!(test) {
        // Codex saves every chat in the user's own history, which the ChatGPT app lists. With a
        // folder of its own it is signed out, so the bots that tests make run on Claude.
        let codex = paths.root.join("codex");
        fs::create_dir_all(&codex)?;
        command.env("CODEX_HOME", codex);
    }
    command
        .arg(format!("--user-data-dir={}", data.display()))
        .env("PATH", &path)
        .env("OPENBOT_LOCAL_SERVER_CHILD", "1")
        .env("OPENBOT_LOCAL_SERVER_ROOT", &agents)
        // The engine takes names of 6 to 32 characters.
        .env("OPENBOT_LOCAL_SERVER_NAME", "Mochis on this Mac")
        .env("OPENBOT_LOCAL_SERVER_SECRET", secret)
        .env("OPENBOT_LOCAL_SERVER_RUNTIMES", &runtimes)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(fs::File::create(paths.log())?)
        .spawn()
        .context("The engine didn't start")
}

/// Whether the engine sees this variable. API keys and another agent's session would take the place
/// of the accounts the command-line tools are signed in to.
pub fn inherited(key: &str) -> bool {
    matches!(key, "CLAUDE_CONFIG_DIR" | "CODEX_HOME")
        || !["OPENBOT_", "ELECTRON_", "CLAUDE", "ANTHROPIC", "OPENAI", "CODEX_"].iter().any(|p| key.starts_with(p))
}

/// The sign-in secret between this app and its engine. It never leaves this Mac.
fn secret(root: &Path) -> Result<String> {
    let file = root.join("secret");
    if let Ok(text) = fs::read_to_string(&file)
        && text.len() >= 32
    {
        return Ok(text);
    }
    fs::create_dir_all(root)?;
    let text = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let mut out = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&file)?;
    out.write_all(text.as_bytes())?;
    Ok(text)
}

/// The login shell's PATH. An app opened from the Dock gets a short one that misses most tools.
pub fn search_path() -> String {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let out = Command::new(shell).args(["-ilc", "printf '<path>%s</path>' \"$PATH\""]).stdin(Stdio::null()).output();
        send.send(out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()).ok();
    });
    let text = receive.recv_timeout(Duration::from_secs(5)).unwrap_or_default();
    let found = text.split_once("<path>").and_then(|(_, rest)| rest.split_once("</path>")).map(|(path, _)| path.to_owned());
    let mut all: Vec<String> = found.or_else(|| std::env::var("PATH").ok()).unwrap_or_default().split(':').map(Into::into).collect();
    let home = std::env::var("HOME").unwrap_or_default();
    for extra in [format!("{home}/.local/bin"), "/opt/homebrew/bin".into(), "/usr/local/bin".into(), "/usr/bin".into(), "/bin".into()] {
        if !all.contains(&extra) {
            all.push(extra)
        }
    }
    all.retain(|p| !p.is_empty());
    all.join(":")
}

pub fn find(name: &str, path: &str) -> Option<PathBuf> {
    path.split(':').map(|folder| Path::new(folder).join(name)).find(|p| p.is_file())
}

fn last_line(log: &Path) -> String {
    let text = fs::read_to_string(log).unwrap_or_default();
    let line = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("The engine stopped.");
    line.chars().take(300).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_engine_inside_the_app_comes_first() {
        let app = std::env::temp_dir().join(format!("mochis-inside-{}", std::process::id())).join("Mochis.app/Contents");
        let me = app.join("MacOS/Mochis");
        assert_eq!(inside(&me), None, "a build without one downloads it");
        let engine = app.join("Helpers").join(APP);
        fs::create_dir_all(engine.join("Contents/MacOS")).unwrap();
        fs::write(engine.join("Contents/MacOS/OpenBot"), "").unwrap();
        assert_eq!(inside(&me), Some(engine.clone()));
        let own = engine.join("Contents/MacOS/OpenBot");
        assert_eq!(program(&own), own, "an engine that is a program by itself");
        fs::remove_dir_all(app.parent().unwrap().parent().unwrap()).ok();
    }

    #[test]
    fn reads_the_engines_lines() {
        assert_eq!(
            read_line(r#"OPENBOT_LOCAL_SERVER_READY {"serverId":"a","apiUrl":"http://127.0.0.1:5/"}"#),
            Line::Ready("http://127.0.0.1:5/".into())
        );
        assert_eq!(read_line("OPENBOT_LOCAL_SERVER_REQUEST members"), Line::Asked(json!({"type": "members-unavailable"})));
        assert_eq!(
            read_line(r#"OPENBOT_LOCAL_SERVER_REQUEST key {"id":"k1"}"#),
            Line::Asked(json!({"type": "key-result", "id": "k1", "result": "unavailable"}))
        );
        assert_eq!(read_line("OPENBOT_LOCAL_SERVER_WORKING []"), Line::Other);
        assert_eq!(read_line("noise"), Line::Other);
    }

    #[test]
    fn keeps_api_keys_and_agent_sessions_from_the_engine() {
        for key in ["ANTHROPIC_API_KEY", "OPENAI_API_KEY", "CLAUDECODE", "CLAUDE_CODE_ENTRYPOINT", "ELECTRON_RUN_AS_NODE", "OPENBOT_X"] {
            assert!(!inherited(key), "{key}")
        }
        for key in ["HOME", "PATH", "CLAUDE_CONFIG_DIR", "CODEX_HOME"] {
            assert!(inherited(key), "{key}")
        }
    }

    #[test]
    fn the_secret_is_kept_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!("bots-{}", uuid::Uuid::new_v4()));
        let first = secret(&root).unwrap();
        assert_eq!(first, secret(&root).unwrap());
        assert_eq!(fs::metadata(root.join("secret")).unwrap().permissions().mode() & 0o777, 0o600);
        fs::remove_dir_all(root).unwrap();
    }

    /// `BOTS_DATA=<empty folder> cargo test download -- --ignored`
    #[test]
    #[ignore = "downloads 305 MB"]
    fn download() {
        assert!(std::env::var_os("BOTS_DATA").is_some() && std::env::var_os("BOTS_ENGINE").is_none());
        let paths = Paths::new();
        assert!(!paths.installed());
        install(&paths, &|_| {}).unwrap();
        assert!(paths.installed());
    }
}
