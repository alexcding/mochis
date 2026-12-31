//! Lets the bots use the apps on this Mac, as Alma's agent does: they read a window's accessibility tree and a
//! picture of it, then click, type and scroll, without taking the user's pointer or the window in front.
//!
//! The work is done by a helper that comes from Alma's (MIT, see helper/LICENSE-Alma.txt). Mochis starts it,
//! so that macOS asks the user about Mochis, and the helper uses what they allowed. The bots reach it through
//! a tool server the engine starts: this same program, with `--computer-use`, which speaks MCP on its input
//! and output and passes each call on to the helper.
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// What the tool server is called, in the engine and to the bots.
pub const SERVER: &str = "mochis-computer-use";
/// Its name in the engine's list.
const NAME: &str = "Computer Use";
/// The word that makes this program the tool server.
pub const FLAG: &str = "--computer-use";

/// The helper, next to this program in the app, or where a build of this project puts it.
pub fn helper() -> Option<PathBuf> {
    let me = std::env::current_exe().ok()?;
    let mut places = vec![me.with_file_name("mochis-computer-use")];
    // Another helper, for development only: a release starts only the one inside it.
    if let Some(over) = std::env::var_os("MOCHIS_HELPER").filter(|_| cfg!(debug_assertions)) {
        places.insert(0, over.into())
    }
    // A test or `cargo run` runs from target/<profile>, and the helper is built into target/helper.
    places.extend(me.ancestors().find(|p| p.file_name().is_some_and(|n| n == "target")).map(|t| t.join("helper/mochis-computer-use")));
    places.into_iter().find(|p| p.is_file())
}

/// This program, for the engine to start as the tool server.
pub fn me() -> PathBuf {
    // Tests name the program here, as they run from their own. A release is always itself.
    let over = std::env::var_os("MOCHIS_SELF").filter(|_| cfg!(debug_assertions));
    over.map_or_else(|| std::env::current_exe().unwrap_or_default(), PathBuf::from)
}

/// One connection to the helper. It answers each line with a line.
pub struct Client {
    from: BufReader<UnixStream>,
    to: UnixStream,
    count: u64,
}

impl Client {
    pub fn connect(socket: &Path) -> Result<Self> {
        let to = UnixStream::connect(socket).context("The helper isn't running")?;
        Ok(Self { from: BufReader::new(to.try_clone()?), to, count: 0 })
    }

    pub fn call(&mut self, command: &str, args: Value, patience: Duration) -> Result<Value> {
        self.count += 1;
        let id = self.count.to_string();
        let mut line = serde_json::to_vec(&json!({"id": id, "cmd": command, "args": args}))?;
        line.push(b'\n');
        self.to.write_all(&line)?;
        self.to.set_read_timeout(Some(patience))?;
        loop {
            let mut answer = String::new();
            if self.from.read_line(&mut answer)? == 0 {
                bail!("The helper stopped")
            }
            let answer: Value = serde_json::from_str(&answer)?;
            if answer["id"] != json!(id) {
                continue;
            }
            if answer["ok"] == true {
                return Ok(answer["data"].clone());
            }
            let error = &answer["error"];
            let words = error["message"].as_str().unwrap_or("The helper couldn't do that.");
            return Err(match error["hint"].as_str() {
                Some(hint) => anyhow!("{words} {hint}"),
                None => anyhow!("{words}"),
            });
        }
    }
}

/// What the user allowed Mochis, and so the helper.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Allowed {
    pub accessibility: bool,
    pub screen: bool,
}

/// Taken by each start and stop of any helper.
static LIFECYCLE: Mutex<()> = Mutex::new(());

/// The helper while Mochis runs it.
pub struct Helper {
    socket: PathBuf,
    child: Mutex<Option<Child>>,
    /// Stopped on purpose, so it isn't started again.
    stopped: AtomicBool,
    watched: AtomicBool,
}

impl Helper {
    pub fn new(socket: PathBuf) -> Arc<Self> {
        Arc::new(Self { socket, child: Mutex::new(None), stopped: AtomicBool::new(false), watched: AtomicBool::new(false) })
    }

    /// Starts it again whenever it exits: after a day without a call, when capture wedged, or a crash. It
    /// watches until it is stopped or nobody has it.
    pub fn keep_running(self: &Arc<Self>) {
        if self.watched.swap(true, Ordering::SeqCst) {
            return;
        }
        let helper: Weak<Self> = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(3));
                let Some(helper) = helper.upgrade() else { return };
                if helper.stopped.load(Ordering::SeqCst) {
                    helper.watched.store(false, Ordering::SeqCst);
                    return;
                }
                let exited = helper.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None)));
                if exited {
                    helper.start().ok();
                }
            }
        });
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    fn client(&self) -> Result<Client> {
        Client::connect(&self.socket)
    }

    pub fn call(&self, command: &str, args: Value) -> Result<Value> {
        self.client()?.call(command, args, Duration::from_secs(20))
    }

    fn answers(&self) -> bool {
        self.call("ping", json!({})).is_ok()
    }

    /// Starts it, unless this Mochis runs it already. It waits for its socket a few seconds.
    pub fn start(&self) -> Result<()> {
        // One start or stop at a time, so a helper that was stopped while it started can't come back and take
        // the socket from the one after it.
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        if self.stopped.load(Ordering::SeqCst) {
            bail!("Computer Use was turned off")
        }
        let mine = self.child.lock().unwrap_or_else(|e| e.into_inner()).as_mut().is_some_and(|c| c.try_wait().is_ok_and(|done| done.is_none()));
        if mine && self.answers() {
            return Ok(());
        }
        // Another one, from a Mochis before this one or another build, has what that one was allowed.
        if !mine && self.answers() {
            self.call("shutdown", json!({})).ok();
            let start = Instant::now();
            while self.answers() && start.elapsed() < Duration::from_secs(3) {
                std::thread::sleep(Duration::from_millis(100))
            }
        }
        let program = helper().context("The computer-use helper is missing from this copy of Mochis")?;
        let mut child = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = child.take() {
            old.kill().ok();
            old.wait().ok();
        }
        if let Some(folder) = self.socket.parent() {
            std::fs::create_dir_all(folder)?
        }
        std::fs::remove_file(&self.socket).ok();
        // A day without a call: it stops by itself then, and keep_running starts it again.
        let started = Command::new(program)
            .arg("daemon")
            .arg("--socket")
            .arg(&self.socket)
            .args(["--idle-seconds", "86400", "--with-parent", "--allow"])
            .arg(me())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        *child = Some(started);
        drop(child);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            if self.answers() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(100))
        }
        bail!("The computer-use helper didn't start")
    }

    /// Stops it for good: a helper that is wanted again is a new one. The socket goes only with the child that
    /// had it, so stopping one that never ran leaves another's alone.
    pub fn stop(&self) {
        let _turn = LIFECYCLE.lock().unwrap_or_else(|e| e.into_inner());
        self.stopped.store(true, Ordering::SeqCst);
        if let Some(mut child) = self.child.lock().unwrap_or_else(|e| e.into_inner()).take() {
            child.kill().ok();
            child.wait().ok();
            std::fs::remove_file(&self.socket).ok();
        }
    }

    pub fn allowed(&self) -> Result<Allowed> {
        let now = self.call("permissions", json!({}))?;
        Ok(Allowed { accessibility: now["accessibility"] == true, screen: now["screen_recording"] == true })
    }

    /// Asks macOS to show its question about Accessibility, or Screen Recording.
    pub fn ask_for_access(&self, screen: bool) -> Result<()> {
        self.call("grant", json!({"screen": screen})).map(|_| ())
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        self.stop()
    }
}

/// Whether a tool's settings are the ones Mochis gives the engine on each Mac.
pub fn is_ours(config: &Value) -> bool {
    config["args"][0] == FLAG
}

/// The engine's id of this tool server, if it has it. The engine makes up the id.
fn ours(servers: &Value) -> Option<String> {
    let list = servers.as_array().or(servers["servers"].as_array())?;
    let mine = |s: &&Value| s["config"]["args"][0] == FLAG || s["args"][0] == FLAG;
    list.iter().find(mine).and_then(|s| s["config"]["id"].as_str().or(s["id"].as_str())).map(str::to_owned)
}

/// Gives the bots the tools, or changes how the engine starts them.
pub fn offer(api: &crate::api::Api, socket: &Path) -> Result<()> {
    let id = ours(&api.get("/v1/mcp-servers")?).unwrap_or_default();
    api.post::<Value>("/v1/mcp-servers/save", server_config(&id, socket)).map(|_| ())
}

/// Takes the tools away.
pub fn withdraw(api: &crate::api::Api) -> Result<()> {
    match ours(&api.get("/v1/mcp-servers")?) {
        Some(id) => api.send("POST", "/v1/mcp-servers/delete", Some(json!({"mcpServerId": id}))),
        None => Ok(()),
    }
}

/// How the engine starts the tool server.
pub fn server_config(id: &str, socket: &Path) -> Value {
    // By its real path, as the tool server takes no other.
    let real = socket.parent().and_then(|p| p.canonicalize().ok()).map(|p| p.join(socket.file_name().unwrap_or_default()));
    let socket = real.as_deref().unwrap_or(socket);
    json!({"config": {
        "id": id, "name": NAME, "transport": "stdio", "enabled": true,
        "command": me().to_string_lossy(), "args": [FLAG, socket.to_string_lossy()],
        "env": [], "envPassthrough": [], "workingDirectory": "", "url": "", "headers": [],
    }})
}

// The tool server: Alma's electron/mcp-servers/computer-use.ts and sky-compat.ts, in Rust.

const ABOUT: &str = "Drive native macOS apps via the Accessibility API and CGEvent. \
Start every turn with `get_app_state <bundle|pid>` — it returns a screenshot + AX tree. Subsequent action tools automatically return \
a fresh post-action screenshot so you can see the effect. Prefer element refs (e.g. \"e7\") when the AX tree has them; fall back to \
pixel coordinates when elements is empty (Qt/custom apps). HARD RULE: never take the user's foreground app, key window, or cursor — \
not even momentarily, and never by bringing a window forward and putting it back. Every verb works on a background app; nothing here \
needs the foreground. Never activate, raise, or otherwise front an app on your own initiative. If an action reports it could not be \
delivered, tell the user — do not reach for the foreground to force it through. Ask the user in the chat before anything that sends, \
buys, deletes or posts, and wait for their yes.";

/// Per-app playbooks, from Alma's. They come with the first look at that app.
const PLAYBOOKS: [(&str, &str); 7] = [
    ("com.apple.Music", include_str!("../helper/playbooks/AppleMusic.md")),
    ("com.spotify.client", include_str!("../helper/playbooks/Spotify.md")),
    ("notion.id", include_str!("../helper/playbooks/Notion.md")),
    ("com.apple.clock", include_str!("../helper/playbooks/Clock.md")),
    ("com.apple.iWork.Numbers", include_str!("../helper/playbooks/Numbers.md")),
    ("com.netease.163music", include_str!("../helper/playbooks/NetEaseMusic.md")),
    ("com.apple.ScreenContinuity", include_str!("../helper/playbooks/IPhoneMirroring.md")),
];

fn playbook_for(bundle: &str) -> Option<&'static str> {
    PLAYBOOKS.iter().find(|(id, _)| *id == bundle).map(|(_, book)| *book)
}

// What the user chose, shared by Mochis and the tool server

/// The user's choices about Computer Use, in a file beside the helper's socket. Mochis writes them from its
/// settings; the tool server reads them on every action, and notes the apps it was asked to use.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Choices {
    /// Only apps the user approved may be used.
    pub strict: bool,
    /// Every action is written down.
    pub log: bool,
    /// No picture-in-picture of what a bot does.
    pub hide_mirror: bool,
    pub apps: Vec<AppChoice>,
}

#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct AppChoice {
    pub bundle: String,
    pub approved_at: Option<String>,
    pub revoked_at: Option<String>,
    pub uses: u64,
    pub last_used: Option<String>,
}

impl AppChoice {
    pub fn approved(&self) -> bool {
        self.approved_at.is_some() && self.revoked_at.is_none()
    }
}

/// com.apple.finder is "Finder": a readable name for an app, from its bundle id, as Alma's picture-in-picture does.
pub fn app_name(bundle: &str) -> String {
    let leaf = bundle.rsplit('.').next().unwrap_or(bundle).replace(['-', '_'], " ");
    let mut name = String::new();
    let mut before = ' ';
    for c in leaf.chars() {
        if before.is_lowercase() && c.is_uppercase() {
            name.push(' ')
        }
        name.push(c);
        before = c
    }
    let mut chars = name.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

pub fn choices_file(socket: &Path) -> PathBuf {
    socket.with_file_name("computer-use.json")
}

pub fn log_file(socket: &Path) -> PathBuf {
    socket.with_file_name("computer-use-log.jsonl")
}

impl Choices {
    pub fn read(socket: &Path) -> Self {
        std::fs::read(choices_file(socket)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn write(&self, socket: &Path) -> Result<()> {
        let (file, part) = (choices_file(socket), socket.with_file_name(format!("computer-use.json.{}", std::process::id())));
        std::fs::write(&part, serde_json::to_vec_pretty(self)?)?;
        Ok(std::fs::rename(part, file)?)
    }

    fn app(&mut self, bundle: &str) -> &mut AppChoice {
        if let Some(at) = self.apps.iter().position(|a| a.bundle == bundle) {
            return &mut self.apps[at];
        }
        self.apps.push(AppChoice { bundle: bundle.into(), ..Default::default() });
        self.apps.last_mut().unwrap()
    }

    /// Alma's /api/computer-use/check_approval: whether a bot may use this app now. Without strict
    /// approval, an app is approved the first time it is used.
    /// Changes the file under a lock, as each bot's tool server and the window change it, so one never writes
    /// back an older copy over another's change.
    pub fn update<T>(socket: &Path, change: impl FnOnce(&mut Self) -> T) -> Result<(T, Self)> {
        use std::os::fd::AsRawFd;
        let lock = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(socket.with_file_name("computer-use.lock"))?;
        // SAFETY: flock on a file this function holds open; the lock goes when the file closes.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut choices = Self::read(socket);
        let out = change(&mut choices);
        choices.write(socket)?;
        Ok((out, choices))
    }

    fn check(socket: &Path, bundle: &str) -> (bool, bool) {
        Self::update(socket, |choices| Self::decide(choices, bundle)).map_or((false, true), |(out, _)| out)
    }

    fn decide(choices: &mut Self, bundle: &str) -> (bool, bool) {
        let (strict, now) = (choices.strict, chrono::Utc::now().to_rfc3339());
        let app = choices.app(bundle);
        // An app the user removed stays removed, whether or not new apps need a yes.
        let approved = app.approved() || !strict && app.revoked_at.is_none();
        if approved {
            if !app.approved() {
                (app.approved_at, app.revoked_at) = (Some(now.clone()), None)
            }
            app.uses += 1;
            app.last_used = Some(now);
        }
        // Asked for and refused, it waits in the list for the user's yes.
        (approved, strict)
    }
}

/// Whether the user turned computer use off, as the window's settings beside the socket say.
fn prefs_say_off(socket: &Path) -> bool {
    let file = socket.with_file_name("window.json");
    file.is_file() && !crate::prefs::Prefs::read(&file).computer_use
}

/// One line of the action log.
fn note_action(socket: &Path, entry: Value) {
    if !Choices::read(socket).log {
        return;
    }
    let file = log_file(socket);
    // It keeps the newest thousand.
    if std::fs::metadata(&file).is_ok_and(|m| m.len() > 4 << 20)
        && let Ok(all) = std::fs::read_to_string(&file)
    {
        let lines: Vec<&str> = all.lines().collect();
        std::fs::write(&file, lines[lines.len().saturating_sub(1000)..].join("\n") + "\n").ok();
    }
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        writeln!(out, "{entry}").ok();
    }
}

// The tools' shapes

fn obj(v: Value) -> serde_json::Map<String, Value> {
    match v {
        Value::Object(m) => m,
        _ => Default::default(),
    }
}

fn target_shape() -> Value {
    json!({
        "bundle": {"type": "string", "description": "Bundle id (com.apple.Music). Either bundle or pid is required."},
        "pid": {"type": "integer", "description": "Process id. Either bundle or pid is required."},
        "window_id": {"type": "integer", "description": "Specific CGWindowID (optional)."},
    })
}

fn input(own: Value, required: &[&str], with_target: bool) -> Value {
    let mut properties = obj(own);
    if with_target {
        properties.extend(obj(target_shape()))
    }
    json!({"type": "object", "properties": properties, "required": required})
}

const XY: &str = "coordinate (screenshot pixel by default; see coord_space).";

/// The tools, as Alma's agent has them.
pub fn tools() -> Value {
    let tool = |name: &str, about: &str, input: Value| json!({"name": name, "description": about, "inputSchema": input});
    let s = |about: &str| json!({"type": "string", "description": about});
    let n = |about: &str| json!({"type": "number", "description": about});
    let i = |about: &str| json!({"type": "integer", "description": about});
    let b = |about: &str| json!({"type": "boolean", "description": about});
    let pick = |of: &[&str], about: &str| json!({"type": "string", "enum": of, "description": about});
    let space = || pick(&["screenshot", "screen"], "\"screenshot\" (default) — coords are pixels in the last get_app_state screenshot. \"screen\" — raw screen points.");
    let button = || json!({"type": "string", "enum": ["left", "right", "middle"]});
    let selection = || pick(&["text", "cursor_before", "cursor_after"], "Select the text itself (default), or collapse the cursor before/after it.");
    let plain = |props: Value, required: &[&str]| input(props, required, false);
    json!([
        tool("launch_app", "Launch an app by bundle id WITHOUT bringing it to the foreground. The user's frontmost app stays put; the launched app opens in the background so Mochis can drive it. A running app is NEVER touched: there is no way to make this tool bring an app to the foreground, because Mochis must never take the foreground away from the user. `activates` only reaches macOS's own cold-launch flag, exactly as double-clicking an app would, and does nothing for an app already running. `get_app_state` auto-launches too, so you usually do not need to call this explicitly.",
            plain(json!({"bundle": s("Bundle id, e.g. com.netease.163music."), "activates": b("macOS's own cold-launch activation flag, and only that. Default false. It has no effect on a running app, and nothing here can move the foreground away from the user — do not reach for it to make an action work.")}), &["bundle"])),
        tool("list_apps", "List running apps plus any used in the last N days (default 14), with usage frequency. Use this when picking which app to drive.",
            plain(json!({"days": {"type": "integer", "maximum": 90, "description": "Lookback window for recency (days). Default 14."}}), &[])),
        tool("get_app_state", "Snapshot the target app: returns the AX tree + a window screenshot. Call this at the start of every turn before acting. On apps with no AX tree (Qt / custom-drawn) the elements list is empty but the screenshot is still captured so you can click by pixel. AUTO-LAUNCH: if `bundle` is given and the app is not running, it is launched in the BACKGROUND — the user's frontmost app stays put. Pass `auto_launch: false` to disable.",
            input(json!({"depth": {"type": "integer", "maximum": 20, "description": "AX tree depth. Default 6."}, "interactive_only": b("Limit to interactive elements. Default true."), "screenshot_max_width": i("Downsample width for the screenshot (default 1280)."), "auto_launch": b("Auto-launch the app in the background if not running. Default true.")}), &[], true)),
        tool("click", "Click an element by ref (from get_app_state) or at absolute pixel (x, y) coordinates. Returns a post-action screenshot of the target app so you can see the result.",
            input(json!({"ref": s("Element ref from get_app_state (e.g. \"e7\"). Either ref or {x, y} is required."), "x": n(&format!("X {XY}")), "y": n(&format!("Y {XY}")), "coord_space": space(), "button": pick(&["left", "right", "middle"], "Mouse button. Default left."), "click_count": {"type": "integer", "maximum": 3, "description": "1=single, 2=double, 3=triple. Default 1."}, "strategy": pick(&["auto", "physical", "ax"], "auto (default) prefers CGEvent if bounds known.")}), &[], true)),
        tool("perform_secondary_action", "Right-click / open context menu on an element or at a pixel. Returns a post-action screenshot.",
            input(json!({"ref": {"type": "string"}, "x": n("X coordinate (screenshot pixel by default)."), "y": n("Y coordinate (screenshot pixel by default)."), "coord_space": {"type": "string", "enum": ["screenshot", "screen"]}}), &[], true)),
        tool("drag", "Mouse drag from one point to another. Coordinates default to screenshot pixels; pass coord_space=\"screen\" for raw points. Returns a post-action screenshot.",
            input(json!({"start_x": {"type": "number"}, "start_y": {"type": "number"}, "end_x": {"type": "number"}, "end_y": {"type": "number"}, "coord_space": {"type": "string", "enum": ["screenshot", "screen"]}, "button": button()}), &["start_x", "start_y", "end_x", "end_y"], true)),
        tool("type_text", "Text entry into the target app. By default this uses AX insertion when ref is provided, physical key events translated from the current keyboard layout, and Unicode CGEvents as fallback. Target must already have keyboard focus — click it first. Returns a post-action screenshot.",
            input(json!({"text": {"type": "string"}, "ref": s("Optional text-field ref from get_app_state. When present, auto mode inserts via AX instead of keystrokes."), "input_method": pick(&["auto", "physical", "unicode", "ax"], "auto (default), physical key events, unicode CGEvents, or AX insertion when ref is provided.")}), &["text"], true)),
        tool("press_key", "Press a key or combo in xdotool syntax — cmd+s, ctrl+shift+t, Return, Escape, F1, cmd+opt+esc. Modifiers: cmd|command|meta, ctrl|control, shift, opt|option|alt, fn.",
            input(json!({"key": s("xdotool-style key combo, e.g. \"cmd+s\" or \"Return\"")}), &["key"], true)),
        tool("scroll", "Scroll an element (AX-based). Returns a post-action screenshot.",
            input(json!({"ref": {"type": "string"}, "direction": {"type": "string", "enum": ["up", "down", "left", "right"]}, "pages": {"type": "integer", "maximum": 20}}), &["ref", "direction"], true)),
        tool("set_value", "Directly set AXValue on an element (sliders, steppers, text fields). Skips keystroke simulation. Value can be a string, number, or boolean.",
            input(json!({"ref": {"type": "string"}, "value": {"type": ["string", "number", "boolean"]}}), &["ref", "value"], true)),
        tool("select_text", "Select a run of text inside an editable element — or place the cursor immediately before/after it — without touching the rest of the field. Use this instead of set_value when the user's existing text must survive, and instead of faking a selection with key chords. Pass prefix/suffix when the same text appears more than once.",
            input(json!({"ref": s("Element index/ref from the latest get_app_state."), "text": s("Text to locate within the editable element."), "prefix": s("Text immediately before the target, to disambiguate repeats."), "suffix": s("Text immediately after the target, to disambiguate repeats."), "selection_type": selection()}), &["ref", "text"], true)),
        tool("sky_list_apps", "Codex-compatible: list apps that can be targeted by the window API. Returns {id, displayName, isRunning, lastUsedDate, useCount}.", plain(json!({}), &[])),
        tool("sky_get_app_state", "Codex-compatible: capture the current state, screenshot and accessibility text for an app window. Returns {app, screenshot:{attached}|null, text} with the screenshot as an image; the text numbers each element so you can pass element_index to the other sky_ verbs.",
            plain(json!({"app": s("App id, display name or process name from sky_list_apps."), "disableDiff": b("Return the full accessibility tree instead of a diff from the previous tree.")}), &["app"])),
        tool("sky_click", "Codex-compatible: click an indexed element from the latest sky_get_app_state, or a coordinate in the app window.",
            plain(json!({"app": {"type": "string"}, "element_index": {"type": "integer"}, "x": n("X coordinate in the app-window screenshot."), "y": n("Y coordinate in the app-window screenshot."), "click_count": {"type": "integer"}, "mouse_button": {"type": "string", "enum": ["left", "right", "middle", "l", "r", "m"]}}), &["app"])),
        tool("sky_press_key", "Codex-compatible: press a `+`-separated keysym chord (Return, Tab, Control_L+a, Super_L+d) in an app window.",
            plain(json!({"app": {"type": "string"}, "key": {"type": "string"}}), &["app", "key"])),
        tool("sky_type_text", "Codex-compatible: type text into the current focus in an app window.",
            plain(json!({"app": {"type": "string"}, "text": {"type": "string"}}), &["app", "text"])),
        tool("sky_scroll", "Codex-compatible: scroll an indexed element in an app window.",
            plain(json!({"app": {"type": "string"}, "element_index": {"type": "integer"}, "direction": {"type": "string", "enum": ["up", "down", "left", "right", "u", "d", "l", "r"]}, "pages": {"type": "number"}}), &["app", "element_index", "direction"])),
        tool("sky_set_value", "Codex-compatible: replace the value of an indexed editable element.",
            plain(json!({"app": {"type": "string"}, "element_index": {"type": "integer"}, "value": {"type": "string"}}), &["app", "element_index", "value"])),
        tool("sky_drag", "Codex-compatible: drag from one app-window coordinate to another.",
            plain(json!({"app": {"type": "string"}, "from_x": {"type": "number"}, "from_y": {"type": "number"}, "to_x": {"type": "number"}, "to_y": {"type": "number"}}), &["app", "from_x", "from_y", "to_x", "to_y"])),
        tool("sky_perform_secondary_action", "Codex-compatible: invoke a secondary accessibility action on an indexed element.",
            plain(json!({"app": {"type": "string"}, "element_index": {"type": "integer"}, "action": {"type": "string"}}), &["app", "element_index", "action"])),
        tool("sky_select_text", "Codex-compatible: select matching text in an indexed editable element, or place the cursor before/after it.",
            plain(json!({"app": {"type": "string"}, "element_index": {"type": "integer"}, "text": {"type": "string"}, "prefix": {"type": "string"}, "suffix": {"type": "string"}, "selection_type": {"type": "string", "enum": ["text", "cursor_before", "cursor_after"]}}), &["app", "element_index", "text"])),
        tool("permissions", "Check whether Mochis Computer Use has Accessibility + Screen Recording permissions.", plain(json!({}), &[])),
        tool("grant", "Trigger the macOS Accessibility permission dialog. Caller should poll `permissions` after.", plain(json!({}), &[])),
    ])
}

// sky-compat.ts

fn sky_button(b: &str) -> &'static str {
    match b {
        "r" | "right" => "right",
        "m" | "middle" => "middle",
        _ => "left",
    }
}

fn sky_direction(d: &str) -> &'static str {
    match d {
        "u" | "up" => "up",
        "d" | "down" => "down",
        "l" | "left" => "left",
        _ => "right",
    }
}

/// An X keysym-style chord in the helper's syntax: Control_L+a is ctrl+a.
pub fn sky_chord(key: &str) -> String {
    let word = |part: &str| -> String {
        let lower = part.to_lowercase();
        let same = match lower.as_str() {
            "control_l" | "control_r" | "control" | "ctrl" => "ctrl",
            "alt_l" | "alt_r" | "alt" | "option" | "opt" => "opt",
            "meta_l" | "meta_r" | "super_l" | "super_r" | "super" | "command" | "cmd" => "cmd",
            "shift_l" | "shift_r" | "shift" => "shift",
            "return" | "enter" => "return",
            "escape" | "esc" => "esc",
            "backspace" | "delete" => "delete",
            "prior" | "page_up" => "pageup",
            "next" | "page_down" => "pagedown",
            other => return other.to_owned(),
        };
        same.to_owned()
    };
    key.split('+').map(str::trim).filter(|p| !p.is_empty()).map(word).collect::<Vec<_>>().join("+")
}

/// Alma's snapshot as Codex's flat text, each element numbered. Numbers stay with their element across reads,
/// so a diffed read never moves what the model holds.
pub fn sky_text(elements: &[Value], instructions: Option<&str>, diff_note: Option<&str>, carry: &[String]) -> (String, Vec<String>) {
    let mut refs: Vec<String> = carry.to_vec();
    let mut lines = vec![];
    for el in elements {
        let Some(r) = el["ref"].as_str() else { continue };
        let index = match refs.iter().position(|x| x == r) {
            Some(at) => at,
            None => {
                refs.push(r.to_owned());
                refs.len() - 1
            }
        };
        let role = el["role"].as_str().unwrap_or("AXUnknown").trim_start_matches("AX");
        let label = ["title", "description", "value", "role_description"].iter().filter_map(|k| el[*k].as_str()).map(str::trim).find(|v| !v.is_empty());
        let b = &el["bounds"];
        let at = |k: &str| b[k].as_f64().unwrap_or(0.0).round() as i64;
        let pos = if b.is_object() { format!(" @{},{} {}x{}", at("x"), at("y"), at("w"), at("h")) } else { String::new() };
        let flags: Vec<&str> = [(el["focused"] == true).then_some("focused"), (el["enabled"] == false).then_some("disabled")].into_iter().flatten().collect();
        let label = label.map(|l| format!(" \"{l}\"")).unwrap_or_default();
        let flags = if flags.is_empty() { String::new() } else { format!(" ({})", flags.join(",")) };
        lines.push(format!("[{index}] {role}{label}{pos}{flags}"));
    }
    let mut parts = vec![];
    if let Some(i) = instructions {
        parts.push(format!("<app_specific_instructions>\n{i}\n</app_specific_instructions>"))
    }
    if let Some(d) = diff_note {
        parts.push(d.to_owned())
    }
    parts.push(lines.join("\n"));
    (parts.join("\n"), refs)
}

// Calling the helper

fn text(words: impl Into<String>) -> Value {
    json!({"type": "text", "text": words.into()})
}

pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for part in bytes.chunks(3) {
        let n = part.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - part.len()));
        for at in 0..4 {
            text.push(if at <= part.len() { LETTERS[(n >> (18 - 6 * at) & 63) as usize] as char } else { '=' })
        }
    }
    text
}

/// A picture the helper wrote, as an image for the model. The file goes.
fn picture(path: &str) -> std::io::Result<Value> {
    let bytes = std::fs::read(path);
    std::fs::remove_file(path).ok();
    Ok(json!({"type": "image", "data": base64(&bytes?), "mimeType": "image/jpeg"}))
}

/// A number the model gave, if it means one. Models send 0 or null for "none".
fn pos_int(v: &Value) -> Option<i64> {
    v.as_f64().filter(|n| n.is_finite() && *n > 0.0).map(|n| n as i64)
}

#[derive(Clone, Default, PartialEq)]
struct Target {
    bundle: Option<String>,
    pid: Option<i64>,
    window_id: Option<i64>,
}

impl Target {
    fn of(a: &Value) -> Self {
        Self { bundle: a["bundle"].as_str().filter(|b| !b.is_empty()).map(str::to_owned), pid: pos_int(&a["pid"]), window_id: pos_int(&a["window_id"]) }
    }

    fn app(app: &str) -> Self {
        Self { bundle: Some(app.to_owned()), ..Default::default() }
    }

    fn known(&self) -> bool {
        self.bundle.is_some() || self.pid.is_some()
    }

    /// Into a helper call's arguments, leaving out what isn't known.
    fn put(&self, args: &mut Value) {
        if let Some(b) = &self.bundle {
            args["bundle"] = json!(b)
        }
        if let Some(p) = self.pid {
            args["pid"] = json!(p)
        }
    }
}

/// How long after a bot's last action its picture-in-picture closes.
const MIRROR_IDLE: Duration = Duration::from_secs(90);

/// The picture-in-picture of the app a bot works in, which the helper shows.
#[derive(Default)]
struct Mirror {
    last: Option<Instant>,
    target: Option<Target>,
    /// The window shown, once the helper opened it.
    window: Option<i64>,
}

struct Session {
    socket: PathBuf,
    helper: Option<Client>,
    /// Apps whose playbook the model has.
    told: std::collections::HashSet<String>,
    /// element_index to helper ref, per app, from that app's latest sky read.
    sky: std::collections::HashMap<String, Vec<String>>,
    mirror: Arc<Mutex<Mirror>>,
    guard: (Option<Instant>, bool),
}

const FOCUS_GUARD_WARNING: &str = "WARNING: focus-steal protection is not active on this Mac, so this action may have pulled the user's frontmost window or keyboard focus away from what they were doing. Tell the user, and ask them to re-grant Accessibility for Mochis in Mochis's Settings → Computer Use (macOS resets that grant for each new build).";

impl Session {
    fn new(socket: &Path) -> Self {
        let mirror = Arc::new(Mutex::new(Mirror::default()));
        let (quiet, file) = (mirror.clone(), socket.to_owned());
        // A session ends when the bot has been quiet for a while, and its picture goes.
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(5));
                let mut m = quiet.lock().unwrap_or_else(|e| e.into_inner());
                if m.last.is_some_and(|at| at.elapsed() > MIRROR_IDLE) {
                    // Only this bot's window: another bot may still be working in its own.
                    let window = m.window.filter(|w| *w > 0);
                    *m = Mirror::default();
                    drop(m);
                    if let (Some(w), Ok(mut c)) = (window, Client::connect(&file)) {
                        c.call("pip_close", json!({"window_id": w}), Duration::from_secs(5)).ok();
                    }
                }
            }
        });
        Self { socket: socket.to_owned(), helper: None, told: Default::default(), sky: Default::default(), mirror, guard: (None, false) }
    }

    fn call_for(&mut self, command: &str, args: Value, patience: Duration) -> Result<Value> {
        if self.helper.is_none() {
            let c = Client::connect(&self.socket).map_err(|_| anyhow!("Computer Use is off. The user can turn it on in Mochis, in Settings, Computer Use."))?;
            self.helper = Some(c)
        }
        let result = self.helper.as_mut().unwrap().call(command, args, patience);
        // A helper that went away is found again next time.
        if result.as_ref().is_err_and(|e| e.to_string().contains("stopped") || e.is::<std::io::Error>() || e.is::<serde_json::Error>()) {
            self.helper = None
        }
        result
    }

    fn call(&mut self, command: &str, args: Value) -> Result<Value> {
        self.call_for(command, args, Duration::from_secs(20))
    }

    /// After a mutating action, a fresh picture of the target's window.
    fn screenshot(&mut self, target: &Target) -> Option<Value> {
        if !target.known() {
            return None;
        }
        let mut args = json!({"include_screenshot": true, "interactive_only": true, "depth": 0, "screenshot_max_width": 1280, "picture_only": true, "auto_launch": false});
        target.put(&mut args);
        if let Some(w) = target.window_id {
            args["window_id"] = json!(w)
        }
        Some(match self.call_for("get_app_state", args, Duration::from_secs(30)) {
            Ok(state) => match state["screenshot"]["path"].as_str() {
                Some(path) => picture(path).unwrap_or_else(|e| text(format!("Post-action screenshot failed: {e}"))),
                None => text("Post-action screenshot unavailable."),
            },
            Err(e) => text(format!("Post-action screenshot failed: {e:#}")),
        })
    }

    fn respond(&mut self, summary: String, target: &Target) -> Vec<Value> {
        let mut content = vec![text(summary)];
        content.extend(self.screenshot(target));
        content
    }

    /// Shows the app a bot works in, and keeps it shown while the bot works. Clicks by ref name no app, but the
    /// bot is still in the one before.
    fn note_activity(&mut self, target: &Target) {
        let mut m = self.mirror.lock().unwrap_or_else(|e| e.into_inner());
        m.last = Some(Instant::now());
        if Choices::read(&self.socket).hide_mirror || !target.known() || m.target.as_ref() == Some(target) && m.window.is_some() {
            return;
        }
        let old = m.window.take();
        m.target = Some(target.clone());
        drop(m);
        if let Some(w) = old {
            self.call("pip_close", json!({"window_id": w})).ok();
        }
        let mut args = json!({});
        target.put(&mut args);
        if let Ok(opened) = self.call("pip_open", args) {
            self.mirror.lock().unwrap_or_else(|e| e.into_inner()).window = opened["session"]["window_id"].as_i64().or(Some(0))
        }
    }

    /// A warning when focus-steal prevention isn't on. Asked again every half minute.
    fn focus_warning(&mut self) -> Option<Value> {
        if self.guard.0.is_none_or(|at| at.elapsed() > Duration::from_secs(30)) {
            let failures = self.call("permissions", json!({})).ok().and_then(|p| p["focus_guard"]["arm_failures"].as_i64()).unwrap_or(0);
            self.guard = (Some(Instant::now()), failures > 0)
        }
        self.guard.1.then(|| text(FOCUS_GUARD_WARNING))
    }

    /// Alma's gated(): the user's approval of the app, the picture-in-picture, the log and the focus warning,
    /// around every tool that drives the Mac.
    fn gated(&mut self, name: &str, args: &Value, target: &Target, inner: impl FnOnce(&mut Self) -> Result<Vec<Value>>) -> Result<Vec<Value>> {
        // Bots act only while the user lets them, even through a tool server the engine no longer has.
        if prefs_say_off(&self.socket) {
            return Ok(vec![text("Computer Use is off. The user can turn it on in Mochis, in Settings, Computer Use.".to_owned())]);
        }
        // Every app the call names must be allowed: the one its ref is in, and the one its pid or bundle names,
        // each as the helper finds it, as some tools act on one and some on the other.
        let mut named = vec![];
        if let Some(r) = args["ref"].as_str().filter(|r| !r.is_empty() && !r.starts_with('v')) {
            named.push(json!({"ref": r}))
        }
        if target.known() {
            let mut asked = json!({});
            target.put(&mut asked);
            named.push(asked)
        }
        for asked in named {
            let acts_in = self.call("target_of", asked)?;
            let Some(bundle) = acts_in["bundle"].as_str().filter(|b| !b.is_empty()) else { continue };
            let (approved, strict) = Choices::check(&self.socket, bundle);
            if !approved {
                let why = if strict { "(Strict-approval mode is currently on.)" } else { "(The user removed it from the apps bots may use.)" };
                return Ok(vec![text(format!(
                    "Mochis has not yet been approved to drive {bundle}. Ask the user to open Settings → Computer Use and approve \"{bundle}\", then retry. {why}"
                ))]);
            }
        }
        self.note_activity(target);
        let start = Instant::now();
        let result = inner(self);
        let mut entry = json!({"logged_at": chrono::Utc::now().to_rfc3339(), "tool_name": name, "bundle_id": target.bundle, "pid": target.pid, "args": args, "duration_ms": start.elapsed().as_millis() as u64});
        if let Err(e) = &result {
            entry["error_code"] = json!(format!("{e:#}"))
        }
        note_action(&self.socket, entry);
        let mut content = result?;
        content.extend(self.focus_warning());
        Ok(content)
    }

    fn pressed(&mut self, key: &str, sent: Value, target: &Target) -> Vec<Value> {
        let menu = sent["menu_disabled"].as_str().map(str::to_owned);
        let words = if sent["delivered"] == false && menu.is_some() {
            format!("NOT delivered: {key} was not sent — its menu item \"{}\" is disabled, so the command is unavailable right now. Do not report success.", menu.unwrap())
        } else if sent["delivered"] == false {
            format!("NOT delivered: pressed {key} was suppressed — {}", sent["delivery_note"].as_str().unwrap_or("the target app did not accept the key event"))
        } else if sent["via"] == "menu_ax_press" {
            format!("pressed {key} (invoked its menu item in the background; the user's focus was untouched)")
        } else if let Some(menu) = menu {
            format!("pressed {key}, but its menu item \"{menu}\" is disabled — the app most likely ignored it. Verify the effect (e.g. read the file back) before reporting success.")
        } else {
            format!("pressed {key} (key event sent; the app's reaction is not verified)")
        };
        self.respond(words, target)
    }

    fn sky_ref(&self, app: &str, index: &Value) -> Result<String> {
        let index = index.as_i64().context("element_index is required")?;
        let refs = self.sky.get(app);
        refs.and_then(|r| usize::try_from(index).ok().and_then(|i| r.get(i)).cloned())
            .with_context(|| format!("element_index {index} is not valid for \"{app}\" — call sky_get_app_state first, then use an index from its text."))
    }

    fn tool(&mut self, name: &str, a: &Value) -> Result<Vec<Value>> {
        let target = Target::of(a);
        let s = |k: &str| a[k].as_str();
        let need = |k: &str| a[k].as_str().with_context(|| format!("{name} requires `{k}`"));
        let aim = |payload: &mut Value| -> Result<()> {
            if let Some(r) = s("ref").filter(|r| !r.is_empty()) {
                payload["ref"] = json!(r);
                // An OCR ref (v3) is a place in a window, so the helper needs to know whose.
                target.put(payload)
            } else if let (Some(x), Some(y)) = (a["x"].as_f64(), a["y"].as_f64()) {
                (payload["x"], payload["y"]) = (json!(x), json!(y));
                payload["coord_space"] = json!(s("coord_space").unwrap_or("screenshot"));
                target.put(payload)
            } else {
                bail!("{name} requires either `ref` or both `x` and `y`")
            }
            Ok(())
        };
        let app = s("app").unwrap_or_default().to_owned();
        let sky = Target::app(&app);
        Ok(match name {
            "launch_app" => {
                let bundle = need("bundle")?.to_owned();
                self.gated(name, a, &target, |me| {
                    let res = me.call("launch_app", json!({"bundle": bundle, "activates": a["activates"].as_bool().unwrap_or(false)}))?;
                    Ok(vec![text(serde_json::to_string_pretty(&res)?)])
                })?
            }
            "list_apps" => vec![text(serde_json::to_string_pretty(&self.call("list_apps", json!({"days": pos_int(&a["days"]).unwrap_or(14)}))?)?)],
            "get_app_state" => self.gated(name, a, &target, |me| {
                let mut args = json!({
                    "depth": a["depth"].as_f64().filter(|d| *d >= 0.0).map_or(6, |d| d as i64),
                    "interactive_only": a["interactive_only"].as_bool().unwrap_or(true), "include_screenshot": true,
                    "screenshot_max_width": pos_int(&a["screenshot_max_width"]).unwrap_or(1280), "auto_launch": a["auto_launch"].as_bool().unwrap_or(true),
                    // Several bots share the helper, so a change since somebody else's last look means nothing here.
                    "disable_diff": true,
                });
                target.put(&mut args);
                if let Some(w) = target.window_id {
                    args["window_id"] = json!(w)
                }
                let mut res = me.call_for("get_app_state", args, Duration::from_secs(30))?;
                let mut content = vec![];
                let bundle = target.bundle.clone().or_else(|| res["app"]["bundle"].as_str().map(str::to_owned)).unwrap_or_default();
                if let Some(book) = playbook_for(&bundle) {
                    content.push(text(format!("## App playbook (auto-injected)\n\n{book}")))
                }
                let shot = res.as_object_mut().and_then(|r| r.remove("screenshot"));
                content.push(text(serde_json::to_string_pretty(&res)?));
                if let Some(path) = shot.as_ref().and_then(|s| s["path"].as_str()) {
                    content.push(picture(path).unwrap_or_else(|e| text(format!("screenshot read failed: {e}"))))
                } else if let Some(e) = res["screenshot_error"].as_str() {
                    content.push(text(format!("screenshot error: {e}")))
                }
                Ok(content)
            })?,
            "click" => self.gated(name, a, &target, |me| {
                let mut payload = json!({"button": s("button").unwrap_or("left"), "click_count": pos_int(&a["click_count"]).unwrap_or(1), "strategy": s("strategy").unwrap_or("auto"), "show_cursor": true});
                aim(&mut payload)?;
                me.call("click", payload)?;
                let what = s("ref").map_or_else(|| format!("{},{}", a["x"], a["y"]), str::to_owned);
                Ok(me.respond(format!("click ok ({what})"), &target))
            })?,
            "perform_secondary_action" => self.gated(name, a, &target, |me| {
                let mut payload = json!({"show_cursor": true});
                aim(&mut payload)?;
                me.call("perform_secondary_action", payload)?;
                Ok(me.respond("secondary click ok".into(), &target))
            })?,
            "drag" => self.gated(name, a, &target, |me| {
                let mut payload = json!({"coord_space": s("coord_space").unwrap_or("screenshot"), "button": s("button").unwrap_or("left"), "show_cursor": true});
                for k in ["start_x", "start_y", "end_x", "end_y"] {
                    payload[k] = json!(a[k].as_f64().with_context(|| format!("drag requires `{k}`"))?)
                }
                target.put(&mut payload);
                me.call("drag", payload)?;
                Ok(me.respond(format!("drag ok ({},{} → {},{})", a["start_x"], a["start_y"], a["end_x"], a["end_y"]), &target))
            })?,
            "type_text" => {
                let words = need("text")?.to_owned();
                self.gated(name, a, &target, |me| {
                    let mut payload = json!({"text": words, "input_method": s("input_method").unwrap_or("auto")});
                    if let Some(r) = s("ref") {
                        payload["ref"] = json!(r)
                    }
                    target.put(&mut payload);
                    me.call("type_text", payload)?;
                    Ok(me.respond(format!("typed {} chars", words.encode_utf16().count()), &target))
                })?
            }
            "press_key" => {
                let key = need("key")?.to_owned();
                self.gated(name, a, &target, |me| {
                    let mut payload = json!({"key": key});
                    target.put(&mut payload);
                    let sent = me.call("press_key", payload)?;
                    Ok(me.pressed(&key, sent, &target))
                })?
            }
            "scroll" => {
                let (r, direction) = (need("ref")?.to_owned(), need("direction")?.to_owned());
                self.gated(name, a, &target, |me| {
                    let pages = pos_int(&a["pages"]).unwrap_or(1);
                    me.call("scroll", json!({"ref": r, "direction": direction, "pages": pages, "show_cursor": true}))?;
                    Ok(me.respond(format!("scrolled {direction} ×{pages}"), &target))
                })?
            }
            "set_value" => {
                let r = need("ref")?.to_owned();
                self.gated(name, a, &target, |me| {
                    me.call("set_value", json!({"ref": r, "value": a["value"]}))?;
                    Ok(me.respond(format!("set {r} = {}", a["value"]), &target))
                })?
            }
            "select_text" => {
                let (r, words) = (need("ref")?.to_owned(), need("text")?.to_owned());
                self.gated(name, a, &target, |me| {
                    me.call("select_text", json!({"ref": r, "text": words, "prefix": a["prefix"], "suffix": a["suffix"], "selection_type": s("selection_type").unwrap_or("text")}))?;
                    Ok(me.respond(format!("selected {} in {r}", json!(words)), &target))
                })?
            }
            "sky_list_apps" => {
                let res = self.call("list_apps", json!({}))?;
                let apps: Vec<Value> = res["apps"].as_array().into_iter().flatten().map(|a| {
                    let id = a["bundle"].as_str().filter(|b| !b.is_empty()).or(a["name"].as_str()).unwrap_or("unknown");
                    let running = if a["running"].is_null() { &a["active"] } else { &a["running"] };
                    json!({"id": id, "displayName": a["name"], "isRunning": running, "lastUsedDate": a["last_used_at"], "useCount": a["use_count"]})
                }).collect();
                vec![text(serde_json::to_string_pretty(&apps)?)]
            }
            "sky_get_app_state" => self.gated(name, a, &sky, |me| {
                // The helper's diff baseline is everybody's, so the model starts from the whole tree, and only
                // then gets changes against it.
                let have = me.sky.get(&app).is_some_and(|r| !r.is_empty());
                let raw = me.call("get_app_state", json!({"bundle": app, "disable_diff": a["disableDiff"] == true || !have}))?;
                let elements = raw["elements"].as_array().cloned().unwrap_or_default();
                let bundle = raw["app"]["bundle"].as_str().filter(|b| !b.is_empty()).unwrap_or(&app).to_owned();
                let instructions = if me.told.insert(bundle.clone()) { playbook_for(&bundle) } else { None };
                let diffed = raw["elements_are_diff"] == true;
                let note = diffed.then(|| format!(
                    "(diff: {} changed, {} unchanged. Indices below are stable; elements not listed are unchanged since your last read. Pass disableDiff for the full tree.)",
                    elements.len(), raw["unchanged_element_count"].as_i64().unwrap_or(0)
                ));
                let carry = if diffed { me.sky.get(&app).cloned().unwrap_or_default() } else { vec![] };
                let (words, refs) = sky_text(&elements, instructions, note.as_deref(), &carry);
                me.sky.insert(app.clone(), refs);
                // The picture comes as an image, as get_app_state's does; picture() reads the file and removes it.
                let shot = raw["screenshot"]["path"].as_str().map(|path| picture(path));
                let mut content = vec![text(serde_json::to_string_pretty(&json!({"app": app, "screenshot": shot.as_ref().map(|s| if s.is_ok() { json!({"attached": true}) } else { Value::Null }), "text": words}))?)];
                match shot {
                    Some(Ok(image)) => content.push(image),
                    Some(Err(e)) => content.push(text(format!("screenshot read failed: {e}"))),
                    None => {}
                }
                Ok(content)
            })?,
            "sky_click" => self.gated(name, a, &sky, |me| {
                let button = sky_button(s("mouse_button").unwrap_or("left"));
                let count = a["click_count"].as_i64().unwrap_or(1);
                if a["element_index"].is_number() {
                    let r = me.sky_ref(&app, &a["element_index"])?;
                    me.call("click", json!({"ref": r, "button": button, "click_count": count}))?;
                } else if let (Some(x), Some(y)) = (a["x"].as_f64(), a["y"].as_f64()) {
                    me.call("click", json!({"x": x, "y": y, "bundle": app, "coord_space": "screenshot", "button": button, "click_count": count}))?;
                } else {
                    bail!("sky_click needs element_index, or both x and y.")
                }
                Ok(me.respond("clicked".into(), &sky))
            })?,
            "sky_press_key" => {
                let key = need("key")?.to_owned();
                self.gated(name, a, &sky, |me| {
                    let sent = me.call("press_key", json!({"key": sky_chord(&key), "bundle": app}))?;
                    Ok(me.pressed(&key, sent, &sky))
                })?
            }
            "sky_type_text" => {
                let words = need("text")?.to_owned();
                self.gated(name, a, &sky, |me| {
                    me.call("type_text", json!({"text": words, "bundle": app}))?;
                    Ok(me.respond(format!("typed {} chars", words.encode_utf16().count()), &sky))
                })?
            }
            "sky_scroll" => self.gated(name, a, &sky, |me| {
                let r = me.sky_ref(&app, &a["element_index"])?;
                me.call("scroll", json!({"ref": r, "direction": sky_direction(s("direction").unwrap_or("down")), "pages": a["pages"].as_f64().unwrap_or(1.0)}))?;
                Ok(me.respond("scrolled".into(), &sky))
            })?,
            "sky_set_value" => self.gated(name, a, &sky, |me| {
                let r = me.sky_ref(&app, &a["element_index"])?;
                me.call("set_value", json!({"ref": r, "value": a["value"]}))?;
                Ok(me.respond("set value".into(), &sky))
            })?,
            "sky_drag" => self.gated(name, a, &sky, |me| {
                let mut payload = json!({"bundle": app, "coord_space": "screenshot"});
                for (to, from) in [("start_x", "from_x"), ("start_y", "from_y"), ("end_x", "to_x"), ("end_y", "to_y")] {
                    payload[to] = json!(a[from].as_f64().with_context(|| format!("sky_drag requires `{from}`"))?)
                }
                me.call("drag", payload)?;
                Ok(me.respond("dragged".into(), &sky))
            })?,
            "sky_perform_secondary_action" => self.gated(name, a, &sky, |me| {
                let r = me.sky_ref(&app, &a["element_index"])?;
                let action = s("action").unwrap_or_default();
                me.call("perform_secondary_action", json!({"ref": r, "action": action}))?;
                Ok(me.respond(format!("performed {action}"), &sky))
            })?,
            "sky_select_text" => self.gated(name, a, &sky, |me| {
                let r = me.sky_ref(&app, &a["element_index"])?;
                let words = s("text").context("sky_select_text requires `text`")?;
                me.call("select_text", json!({"ref": r, "text": words, "prefix": a["prefix"], "suffix": a["suffix"], "selection_type": s("selection_type").unwrap_or("text")}))?;
                Ok(me.respond(format!("selected {}", json!(words)), &sky))
            })?,
            "permissions" => vec![text(serde_json::to_string_pretty(&self.call("permissions", json!({}))?)?)],
            "grant" => vec![text(serde_json::to_string_pretty(&self.call("grant", json!({}))?)?)],
            _ => bail!("There is no tool called {name}"),
        })
    }
}

/// Answers one message of the engine. Notifications get no answer.
fn answer(session: &mut Session, asked: &Value) -> Option<Value> {
    let id = asked.get("id")?.clone();
    let reply = |result: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": result}));
    match asked["method"].as_str().unwrap_or_default() {
        "initialize" => reply(json!({
            "protocolVersion": asked["params"]["protocolVersion"].as_str().unwrap_or("2025-03-26"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER, "version": env!("CARGO_PKG_VERSION")},
            "instructions": ABOUT,
        })),
        "ping" => reply(json!({})),
        "tools/list" => reply(json!({"tools": tools()})),
        "tools/call" => {
            let (name, args) = (asked["params"]["name"].as_str().unwrap_or_default(), &asked["params"]["arguments"]);
            match session.tool(name, args) {
                Ok(content) => reply(json!({"content": content})),
                Err(e) => reply(json!({"content": [text(format!("{e:#}"))], "isError": true})),
            }
        }
        method if method.starts_with("notifications/") => None,
        method => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": format!("No method {method}")}})),
    }
}

/// Runs the tool server on this program's input and output, until the engine closes them.
pub fn serve(socket: &Path) {
    // The settings and approvals are read beside the socket, so it must be the real one, not a link to it from
    // a folder with other settings.
    let real = socket.parent().and_then(|p| p.canonicalize().ok()).map(|p| p.join(socket.file_name().unwrap_or_default()));
    if socket.is_relative() || real.as_deref() != Some(socket) || std::fs::symlink_metadata(socket).is_ok_and(|m| m.file_type().is_symlink()) {
        eprintln!("The computer-use socket must be given by its real path.");
        return;
    }
    let (input, mut output) = (std::io::stdin().lock(), std::io::stdout().lock());
    let mut session = Session::new(socket);
    for line in input.lines() {
        let Ok(line) = line else { break };
        let Ok(asked) = serde_json::from_str::<Value>(&line) else { continue };
        if let Some(reply) = answer(&mut session, &asked) {
            let mut bytes = serde_json::to_vec(&reply).unwrap_or_default();
            bytes.push(b'\n');
            if output.write_all(&bytes).and_then(|()| output.flush()).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    /// Stands in for the helper: it answers every call with what `answer` says, and notes the calls.
    fn fake(name: &str, answer: fn(&str, &Value) -> Value) -> (PathBuf, Arc<Mutex<Vec<(String, Value)>>>) {
        let folder = std::env::temp_dir().join(format!("mochis-cu-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&folder).ok();
        std::fs::create_dir_all(&folder).unwrap();
        let socket = folder.join("s.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let calls = Arc::new(Mutex::new(vec![]));
        let noted = calls.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let noted = noted.clone();
                std::thread::spawn(move || {
                    let mut to = stream.try_clone().unwrap();
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let asked: Value = serde_json::from_str(&line).unwrap();
                        let (command, args) = (asked["cmd"].as_str().unwrap().to_owned(), asked["args"].clone());
                        noted.lock().unwrap().push((command.clone(), args.clone()));
                        let data = answer(&command, &args);
                        let reply = if data["error"].is_string() {
                            json!({"id": asked["id"], "ok": false, "error": {"code": "x", "message": data["error"]}})
                        } else {
                            json!({"id": asked["id"], "ok": true, "data": data})
                        };
                        to.write_all(format!("{reply}\n").as_bytes()).unwrap();
                    }
                });
            }
        });
        (socket, calls)
    }

    fn call(session: &mut Session, name: &str, args: Value) -> Value {
        let asked = json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}});
        answer(session, &asked).unwrap()["result"].clone()
    }

    #[test]
    fn codex_shapes_become_the_helpers() {
        assert_eq!([sky_chord("Control_L + a"), sky_chord("Super_L+d"), sky_chord("Return"), sky_chord("Prior")], ["ctrl+a", "cmd+d", "return", "pageup"]);
        assert_eq!((sky_button("r"), sky_direction("u"), sky_direction("x")), ("right", "up", "right"));
        let elements = [json!({"ref": "e1", "role": "AXButton", "title": "Save", "bounds": {"x": 1.4, "y": 2, "w": 30, "h": 20}}), json!({"ref": "e2", "role": "AXTextField", "value": " hi ", "focused": true, "enabled": false})];
        let (words, refs) = sky_text(&elements, Some("Do this."), None, &[]);
        assert_eq!(words, "<app_specific_instructions>\nDo this.\n</app_specific_instructions>\n[0] Button \"Save\" @1,2 30x20\n[1] TextField \"hi\" (focused,disabled)");
        // A diff keeps the numbers it had, and adds new ones at the end.
        let (words, refs) = sky_text(&[json!({"ref": "e9", "role": "AXRow"}), json!({"ref": "e2", "role": "AXTextField"})], None, Some("(diff)"), &refs);
        assert_eq!((words.as_str(), refs.len()), ("(diff)\n[2] Row\n[1] TextField", 3));
    }

    #[test]
    fn base64_is_the_usual_one() {
        assert_eq!([base64(b""), base64(b"f"), base64(b"fo"), base64(b"foo"), base64(b"foobar")], ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYmFy"]);
    }

    #[test]
    fn changes_to_the_approvals_wait_for_each_other() {
        let root = std::env::temp_dir().join(format!("mochis-choices-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let socket = root.join("computer-use.sock");
        let many: Vec<_> = (0..4)
            .map(|_| {
                let socket = socket.clone();
                std::thread::spawn(move || {
                    for _ in 0..50 {
                        Choices::check(&socket, "com.apple.Notes");
                    }
                })
            })
            .collect();
        many.into_iter().for_each(|t| t.join().unwrap());
        assert_eq!(Choices::read(&socket).apps[0].uses, 200, "no change was written over");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn bots_get_the_skill_only_in_their_own_workspaces() {
        let root = std::env::temp_dir().join(format!("mochis-skill-{}", std::process::id()));
        let (home, bot, mine) = (root.join("agents"), root.join("agents/Agents/agent-1"), root.join("Projects/app"));
        for dir in [&bot, &mine] {
            std::fs::create_dir_all(dir).unwrap()
        }
        // The user's own skill of the same name, in Claude's folder, stays theirs.
        std::fs::create_dir_all(bot.join(".claude/skills/mochis-computer-use")).unwrap();
        std::fs::write(bot.join(".claude/skills/mochis-computer-use/SKILL.md"), "theirs").unwrap();
        place_skill(&home, &bot, true).unwrap();
        place_skill(&home, &mine, true).unwrap();
        place_skill(&home, &home.join("../Projects/app"), true).unwrap();
        assert_eq!(std::fs::read_to_string(bot.join(".agents/skills/mochis-computer-use/SKILL.md")).unwrap(), SKILL);
        assert_eq!(std::fs::read_to_string(bot.join(".claude/skills/mochis-computer-use/SKILL.md")).unwrap(), "theirs");
        assert!(!mine.join(".agents").exists() && !mine.join(".claude").exists(), "nothing in the user's own folder");
        assert!(SKILL.starts_with("---\nname: mochis-computer-use\ndescription: \""));
        place_skill(&home, &bot, false).unwrap();
        assert!(!bot.join(".agents/skills/mochis-computer-use").exists());
        assert_eq!(std::fs::read_to_string(bot.join(".claude/skills/mochis-computer-use/SKILL.md")).unwrap(), "theirs");
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn the_engine_learns_the_tools() {
        let socket = Path::new("/nowhere/s.sock");
        let mut session = Session::new(socket);
        let hello = answer(&mut session, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}})).unwrap();
        assert_eq!((&hello["result"]["protocolVersion"], &hello["result"]["serverInfo"]["name"]), (&json!("2025-06-18"), &json!(SERVER)));
        assert!(answer(&mut session, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let listed = answer(&mut session, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        let names: Vec<&str> = listed["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names.len(), 23);
        assert_eq!(names[..11], ["launch_app", "list_apps", "get_app_state", "click", "perform_secondary_action", "drag", "type_text", "press_key", "scroll", "set_value", "select_text"]);
        assert!(names[11..21].iter().all(|n| n.starts_with("sky_")) && names[21..] == ["permissions", "grant"]);
        // Without the helper, the bot is told how to turn it on.
        let off = call(&mut session, "list_apps", json!({}));
        assert!(off["isError"] == true && off["content"][0]["text"].as_str().unwrap().contains("Settings, Computer Use"));
    }

    #[test]
    fn a_click_comes_with_a_new_picture() {
        let shot = std::env::temp_dir().join(format!("mochis-cu-shot-{}.jpg", std::process::id()));
        std::fs::write(&shot, b"jpeg").unwrap();
        let (socket, calls) = fake("click", |command, args| match command {
            "get_app_state" => {
                let path = std::env::temp_dir().join(format!("mochis-cu-shot-{}.jpg", std::process::id()));
                std::fs::write(&path, b"jpeg").unwrap();
                json!({"app": {"bundle": "com.apple.Music"}, "elements": [{"ref": "e1"}], "screenshot": {"path": path, "width": 10, "height": 10}, "depth": args["depth"]})
            }
            "press_key" => json!({"delivered": false, "menu_disabled": "Save"}),
            "scroll" => json!({"error": "No element e9."}),
            // As the helper does: a ref's app, else a pid's, else the bundle. e7 and pid 7 are Mail.
            "target_of" => match (args["ref"].as_str(), args["pid"].as_i64()) {
                (Some("e7"), _) | (None, Some(7)) => json!({"bundle": "com.apple.Mail"}),
                (Some("e2"), _) => json!({"bundle": "com.apple.Notes"}),
                (Some(_), _) => json!({"bundle": "com.apple.Music"}),
                _ => json!({"bundle": args["bundle"]}),
            },
            _ => json!({}),
        });
        let mut session = Session::new(&socket);
        let done = call(&mut session, "click", json!({"x": 10, "y": 20, "bundle": "com.apple.Notes", "pid": 0, "click_count": 0}));
        assert_eq!(done["content"][0]["text"], "click ok (10,20)");
        assert_eq!((&done["content"][1]["type"], &done["content"][1]["data"]), (&json!("image"), &json!("anBlZw==")));
        assert!(!shot.exists(), "the picture is gone once it was read");
        let named = |name: &str| calls.lock().unwrap().iter().filter(|(c, _)| c == name).map(|(_, a)| a.clone()).collect::<Vec<_>>();
        let args = named("click")[0].clone();
        assert_eq!((&args["bundle"], args.get("pid"), &args["click_count"], &args["coord_space"]), (&json!("com.apple.Notes"), None, &json!(1), &json!("screenshot")));
        // The user sees the app it works in, and the app is approved, as strict approval is off.
        assert_eq!(named("pip_open")[0]["bundle"], "com.apple.Notes");
        assert!(Choices::read(&socket).apps.iter().any(|a| a.bundle == "com.apple.Notes" && a.approved() && a.uses == 1));
        assert!(call(&mut session, "click", json!({"bundle": "x"}))["isError"] == true);

        // With strict approval, a new app waits for the user's yes.
        Choices { strict: true, log: true, ..Choices::read(&socket) }.write(&socket).unwrap();
        let refused = |session: &mut Session, tool: &str, args: Value| {
            call(session, tool, args)["content"][0]["text"].as_str().unwrap().starts_with("Mochis has not yet been approved to drive com.apple.Mail")
        };
        assert!(refused(&mut session, "click", json!({"x": 1, "y": 1, "bundle": "com.apple.Mail"})));
        // Mail is named by a ref of its own, or a pid, or only looked at: none of them gets in.
        assert!(refused(&mut session, "click", json!({"ref": "e7"})));
        assert!(refused(&mut session, "press_key", json!({"key": "cmd+shift+d", "pid": 7, "bundle": "com.apple.Notes"})));
        assert!(refused(&mut session, "get_app_state", json!({"bundle": "com.apple.Mail"})));
        // A ref in an allowed app doesn't let a key through to the app the bundle names.
        assert!(refused(&mut session, "press_key", json!({"key": "cmd+shift+d", "bundle": "com.apple.Mail", "ref": "e2"})));
        assert_eq!((named("click").len(), named("press_key").len(), named("get_app_state").len()), (1, 0, 1));
        assert!(Choices::read(&socket).apps.iter().any(|a| a.bundle == "com.apple.Mail" && !a.approved()));
        call(&mut session, "click", json!({"x": 1, "y": 1, "bundle": "com.apple.Notes"}));
        let log = std::fs::read_to_string(log_file(&socket)).unwrap();
        assert!(log.lines().count() == 1 && log.contains("\"tool_name\":\"click\""));

        // Every look at an app brings its playbook. The picture after the click above was only a picture.
        assert_eq!(named("get_app_state").iter().filter(|a| a["picture_only"] == true).count(), 2);
        Choices { strict: false, ..Choices::read(&socket) }.write(&socket).unwrap();
        let state = call(&mut session, "get_app_state", json!({"bundle": "com.apple.Music"}));
        assert!(state["content"][0]["text"].as_str().unwrap().starts_with("## App playbook (auto-injected)"));
        assert!(state["content"][1]["text"].as_str().unwrap().contains("\"elements\"") && !state["content"][1]["text"].as_str().unwrap().contains("screenshot"));
        assert_eq!(state["content"][2]["type"], "image");
        assert_eq!(named("get_app_state").iter().filter(|a| a["disable_diff"] == true).count(), 1);

        // The Codex shapes: numbers for elements, the playbook only once, and the picture.
        let sky = call(&mut session, "sky_get_app_state", json!({"app": "com.apple.Music"}));
        assert!(sky["content"][0]["text"].as_str().unwrap().contains("[0] Unknown"));
        assert_eq!((&sky["content"][1]["type"], &sky["content"][1]["data"]), (&json!("image"), &json!("anBlZw==")));
        assert!(sky["content"][0]["text"].as_str().unwrap().contains("app_specific_instructions"));
        let sky = call(&mut session, "sky_get_app_state", json!({"app": "com.apple.Music"}));
        assert!(!sky["content"][0]["text"].as_str().unwrap().contains("app_specific_instructions"));
        call(&mut session, "sky_click", json!({"app": "com.apple.Music", "element_index": 0}));
        assert_eq!(named("click").last().unwrap()["ref"], "e1");
        assert!(call(&mut session, "sky_click", json!({"app": "com.apple.Music", "element_index": 5}))["content"][0]["text"].as_str().unwrap().contains("not valid"));

        let key = call(&mut session, "press_key", json!({"key": "cmd+s", "bundle": "com.apple.Notes"}));
        assert!(key["content"][0]["text"].as_str().unwrap().starts_with("NOT delivered"));
        // An OCR ref is a place in the app's window, so the helper gets the app too.
        call(&mut session, "click", json!({"ref": "v3", "bundle": "com.apple.Music"}));
        let clicked = named("click").last().unwrap().clone();
        assert_eq!((&clicked["ref"], &clicked["bundle"]), (&json!("v3"), &json!("com.apple.Music")));
        let failed = call(&mut session, "scroll", json!({"ref": "e9", "direction": "down"}));
        assert_eq!((&failed["isError"], &failed["content"][0]["text"]), (&json!(true), &json!("No element e9.")));

        // An app the user removed stays out, even without strict approval.
        let mut choices = Choices::read(&socket);
        choices.app("com.apple.Notes").revoked_at = Some("now".into());
        choices.write(&socket).unwrap();
        let out = call(&mut session, "click", json!({"x": 1, "y": 1, "bundle": "com.apple.Notes"}));
        assert!(out["content"][0]["text"].as_str().unwrap().contains("removed it from the apps"));
        assert!(!Choices::read(&socket).apps.iter().find(|a| a.bundle == "com.apple.Notes").unwrap().approved());

        // Nothing at all once the user turned computer use off, even from a tool server still running.
        std::fs::write(socket.with_file_name("window.json"), r#"{"computer_use": false}"#).unwrap();
        let clicks = named("click").len();
        let off = call(&mut session, "click", json!({"x": 1, "y": 1, "bundle": "com.apple.Music"}));
        assert!(off["content"][0]["text"].as_str().unwrap().starts_with("Computer Use is off"));
        assert_eq!(named("click").len(), clicks);
        std::fs::remove_dir_all(socket.parent().unwrap()).ok();
    }
}

// In the window

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: *const std::ffi::c_void;
    fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> bool;
}
#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFBooleanTrue: *const std::ffi::c_void;
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
    fn CFDictionaryCreate(
        allocator: *const std::ffi::c_void, keys: *const *const std::ffi::c_void, values: *const *const std::ffi::c_void, count: isize,
        key_callbacks: *const u8, value_callbacks: *const u8,
    ) -> *const std::ffi::c_void;
    fn CFRelease(object: *const std::ffi::c_void);
}
#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGRequestScreenCaptureAccess() -> bool;
}

/// Shows macOS's question about Accessibility for Mochis, unless it is allowed already.
fn ask_for_accessibility() {
    // SAFETY: a dictionary of CoreFoundation's own constants, released after the call that reads it.
    unsafe {
        let (key, value) = (kAXTrustedCheckOptionPrompt, kCFBooleanTrue);
        let options = CFDictionaryCreate(std::ptr::null(), &key, &value, 1, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
        AXIsProcessTrustedWithOptions(options);
        if !options.is_null() {
            CFRelease(options)
        }
    }
}

/// Shows macOS's question about Screen Recording for Mochis, which also puts it in that list.
fn ask_for_screen() {
    // SAFETY: takes nothing, and only asks.
    unsafe { CGRequestScreenCaptureAccess() };
}

/// The skill that tells a bot how to use these tools. Claude reads skills from `.claude/skills`, and Codex and
/// the others from `.agents/skills`, so it goes in both.
pub const SKILL: &str = include_str!("../skills/mochis-computer-use/SKILL.md");
const SKILL_NAME: &str = "mochis-computer-use";
const SKILL_FOLDERS: [&str; 2] = [".claude/skills", ".agents/skills"];
/// In a skill's folder, it says Mochis put it there, and may change or remove it.
const SKILL_MARK: &str = ".mochis";

/// Puts the skill in a bot's workspace, or takes it out. Only in the workspaces the engine made under `home`:
/// a bot that works in one of the user's own folders gets nothing written there. A folder of the same name
/// that Mochis didn't make is left as it is.
pub fn place_skill(home: &Path, workspace: &Path, on: bool) -> std::io::Result<()> {
    if !workspace.starts_with(home) || workspace == home || workspace.components().any(|c| c == std::path::Component::ParentDir) {
        return Ok(());
    }
    for folder in SKILL_FOLDERS {
        let dir = workspace.join(folder).join(SKILL_NAME);
        let ours = dir.join(SKILL_MARK).is_file();
        if dir.exists() && !ours {
            continue;
        }
        if !on {
            if ours {
                std::fs::remove_dir_all(&dir)?
            }
            continue;
        }
        if !workspace.is_dir() {
            return Ok(());
        }
        let file = dir.join("SKILL.md");
        if std::fs::read_to_string(&file).ok().as_deref() != Some(SKILL) {
            std::fs::create_dir_all(&dir)?;
            std::fs::write(dir.join(SKILL_MARK), "Mochis keeps this skill while Computer Use is on.\n")?;
            std::fs::write(&file, SKILL)?;
        }
    }
    Ok(())
}

/// What the window knows about Computer Use.
#[derive(Default)]
pub struct Desk {
    pub helper: Option<Arc<Helper>>,
    pub allowed: Option<Allowed>,
    pub fault: Option<String>,
    pub choices: Choices,
}

const ACCESSIBILITY: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
const SCREEN: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_ScreenCapture";

impl crate::state::State {
    /// Whether the helper should run: on the gateway, for the bots or for a phone.
    fn wants_helper(&self) -> bool {
        self.is_gateway() && (self.prefs.computer_use || self.prefs.phone_screen || self.prefs.mac_screen)
    }

    /// On the gateway, starts the helper if the user turned this on, and tells the engine about the tools.
    pub fn start_computer(&mut self) {
        self.place_skills();
        if !self.wants_helper() {
            self.stop_helper()
        }
        if !self.is_gateway() || self.link.is_none() {
            return;
        }
        if !self.prefs.computer_use {
            // The tools go if they were there. An engine without them says so, which is fine.
            self.ask(withdraw, |_, _, _| {});
        }
        if !self.wants_helper() {
            return;
        }
        self.load_choices();
        let Some(app) = self.app.clone() else { return };
        let paths = self.macs.paths.clone().unwrap_or_else(crate::engine::Paths::new);
        let helper = self.computer.helper.get_or_insert_with(|| Helper::new(paths.computer())).clone();
        std::thread::spawn(move || {
            let started = helper.start().and_then(|()| helper.allowed());
            if started.is_ok() {
                helper.keep_running()
            }
            app.update(move |s: &mut crate::state::State, tx| {
                if !s.wants_helper() || !s.computer.helper.as_ref().is_some_and(|h| Arc::ptr_eq(h, &helper)) {
                    return;
                }
                match started {
                    Ok(allowed) if !s.prefs.computer_use => (s.computer.allowed, s.computer.fault) = (Some(allowed), None),
                    Ok(allowed) => {
                        (s.computer.allowed, s.computer.fault) = (Some(allowed), None);
                        let socket = helper.socket().to_owned();
                        s.ask(
                            move |api| offer(api, &socket),
                            |s, answer, _| {
                                if let Err(e) = answer {
                                    s.computer.fault = Some(format!("The bots couldn't be given the tools. {e:#}"))
                                }
                            },
                        )
                    }
                    Err(e) => s.computer.fault = Some(format!("{e:#}")),
                }
                tx.instant()
            })
        });
    }

    fn stop_helper(&mut self) {
        if let Some(helper) = self.computer.helper.take() {
            std::thread::spawn(move || helper.stop());
        }
        self.computer = Desk { choices: std::mem::take(&mut self.computer.choices), ..Desk::default() };
    }

    /// Every bot has the skill while computer use is on, and none has it otherwise. Only on the gateway, where
    /// the workspaces are.
    pub fn place_skills(&self) {
        if !self.is_gateway() {
            return;
        }
        let home = self.macs.paths.clone().unwrap_or_else(crate::engine::Paths::new).workspaces();
        let on = self.prefs.computer_use;
        let workspaces: Vec<PathBuf> = self.bots.iter().filter(|b| !b.workspace_path.is_empty()).map(|b| PathBuf::from(&b.workspace_path)).collect();
        std::thread::spawn(move || {
            for workspace in workspaces {
                place_skill(&home, &workspace, on).ok();
            }
        });
    }

    pub fn flip_computer(&mut self) {
        self.prefs.computer_use = !self.prefs.computer_use;
        self.save_prefs();
        self.start_computer()
    }

    pub fn flip_phone_screen(&mut self) {
        self.prefs.phone_screen = !self.prefs.phone_screen;
        self.save_prefs();
        self.start_computer()
    }

    pub fn flip_mac_screen(&mut self) {
        self.prefs.mac_screen = !self.prefs.mac_screen;
        self.save_prefs();
        self.start_computer()
    }

    /// The helper's socket, for another Mac of the user's that may use the screen.
    pub fn mac_screen_socket(&self) -> Result<PathBuf> {
        if !self.prefs.mac_screen {
            bail!("The gateway doesn't show its screen to your other Macs yet. On the gateway, turn it on in Mochis, in Settings, Computer Use.")
        }
        Ok(self.computer.helper.clone().context("Mochis is still starting the screen. Try again in a moment.")?.socket().to_path_buf())
    }

    /// The helper, for a phone that may use the screen.
    pub fn screen_helper(&self) -> Result<Arc<Helper>> {
        if !self.prefs.phone_screen {
            bail!("Your Mac's screen isn't shared with phones. Turn it on in Mochis, in Settings, Phone.")
        }
        self.computer.helper.clone().context("Mochis is still starting the screen. Try again in a moment.")
    }

    fn computer_socket(&self) -> PathBuf {
        self.macs.paths.clone().unwrap_or_else(crate::engine::Paths::new).computer()
    }

    pub fn load_choices(&mut self) {
        self.computer.choices = Choices::read(&self.computer_socket())
    }

    /// Changes what the user chose, which the bots' tool server reads on its next action.
    pub fn change_choices(&mut self, change: impl FnOnce(&mut Choices)) {
        let socket = self.computer_socket();
        match Choices::update(&socket, change) {
            Ok(((), choices)) => self.computer.choices = choices,
            Err(e) => self.notice = Some(format!("Couldn't save that. {e:#}")),
        }
    }

    pub fn flip_mirror(&mut self) {
        self.change_choices(|c| c.hide_mirror = !c.hide_mirror)
    }

    pub fn flip_strict(&mut self) {
        self.change_choices(|c| c.strict = !c.strict)
    }

    pub fn flip_action_log(&mut self) {
        self.change_choices(|c| c.log = !c.log)
    }

    /// Approves an app for the bots, or takes the approval back.
    pub fn approve_app(&mut self, bundle: &str, yes: bool) {
        let now = chrono::Utc::now().to_rfc3339();
        self.change_choices(|c| {
            let app = c.app(bundle);
            if yes {
                (app.approved_at, app.revoked_at) = (Some(now), None)
            } else {
                app.revoked_at = Some(now)
            }
        })
    }

    pub fn show_action_log(&mut self) {
        let file = log_file(&self.computer_socket());
        if !file.exists() {
            return self.notice = Some("Nothing has been written down yet.".into());
        }
        Command::new("/usr/bin/open").arg("-e").arg(file).status().ok();
    }

    /// Looks again at what the user allowed, as they may have just been to System Settings.
    pub fn check_computer(&mut self) {
        let (Some(helper), Some(app)) = (self.computer.helper.clone(), self.app.clone()) else { return };
        std::thread::spawn(move || {
            let Ok(allowed) = helper.allowed() else { return };
            app.update(move |s: &mut crate::state::State, tx| {
                if s.computer.allowed != Some(allowed) {
                    s.computer.allowed = Some(allowed);
                    tx.instant()
                }
            })
        });
    }

    /// Asks macOS, and opens the page of System Settings where the user says yes. Mochis asks for itself,
    /// which is what puts it in that list. The helper it starts uses what Mochis was allowed.
    pub fn allow_computer(&mut self, screen: bool) {
        let helper = self.computer.helper.clone();
        if screen { ask_for_screen() } else { ask_for_accessibility() }
        std::thread::spawn(move || {
            if let Some(helper) = helper {
                helper.ask_for_access(screen).ok();
            }
            Command::new("/usr/bin/open").arg(if screen { SCREEN } else { ACCESSIBILITY }).status().ok();
        });
    }
}
