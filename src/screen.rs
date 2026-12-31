//! The Mac's screen on a phone, live, with the phone's touches going back as the Mac's own pointer and keyboard.
//! This is Alma's screen session (server-go/internal/screenlive, MIT) over the phone page's WebSocket: JPEG frames
//! paced by the phone's acknowledgements, a pulse each second, the pointer's shape for mouse mode, whether a text
//! field has focus, the scrollbar under the pointer, the clipboard, and one window or the whole display as the
//! target. Alma moves on to WebRTC video after a while; this keeps to its frames.
//!
//! Every message is sealed with the phone's key. The Mac's first message is a challenge, which the rest name, so
//! nothing from one connection works in another, and each side numbers what it sends, so nothing is played twice.
use crate::computer::Client;
use anyhow::{Context, Result, bail};
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use serde_json::{Value, json};
use std::io::Write;
use std::net::TcpStream;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tungstenite::protocol::{Role, WebSocket, WebSocketConfig};
use tungstenite::{Message, handshake::derive_accept_key};

/// Session timings, from screenlive's session.go.
const JPEG_INTERVAL: Duration = Duration::from_millis(125);
const PULSE_EVERY: Duration = Duration::from_secs(1);
const PHONE_SILENT: Duration = Duration::from_secs(20);
const FOCUS_POLL: Duration = Duration::from_millis(1500);
const CLIPBOARD_MAX_CHARS: usize = 64 * 1024;
const WINDOW_THUMB_WIDTH: i64 = 400;
/// A message from the phone is small: a touch, a key, a line of text, the clipboard.
const LARGEST_UP: usize = 256 << 10;
/// From the upgrade to the phone's sealed hello.
const HELLO_WITHIN: Duration = Duration::from_secs(5);

/// What the phone shows and controls.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Target {
    Display,
    Window(i64),
}

/// The sealed messages of one connection.
pub struct Wire {
    cipher: XChaCha20Poly1305,
    challenge: String,
    up: u64,
    down: u64,
}

impl Wire {
    pub fn new(key: &[u8], challenge: &str) -> Option<Self> {
        (key.len() == 32).then(|| Self { cipher: XChaCha20Poly1305::new(key.into()), challenge: challenge.into(), up: 0, down: 0 })
    }

    /// A message: its header, then what it carries (a picture), as the phone reads it.
    pub fn seal(&mut self, mut header: Value, carried: &[u8]) -> Vec<u8> {
        self.down += 1;
        header["n"] = json!(self.down);
        let head = header.to_string();
        let mut plain = Vec::with_capacity(4 + head.len() + carried.len());
        plain.extend((head.len() as u32).to_be_bytes());
        plain.extend(head.as_bytes());
        plain.extend(carried);
        let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
        let about = format!("screen down {}", self.challenge);
        let hidden = self.cipher.encrypt(&nonce, Payload { msg: &plain, aad: about.as_bytes() }).unwrap_or_default();
        [nonce.as_slice(), &hidden].concat()
    }

    /// A message from the phone, if it is one, and newer than the last.
    pub fn open(&mut self, bytes: &[u8]) -> Option<(Value, Vec<u8>)> {
        if bytes.len() < 24 + 16 + 4 {
            return None;
        }
        let (nonce, hidden) = bytes.split_at(24);
        let about = format!("screen up {}", self.challenge);
        let plain = self.cipher.decrypt(XNonce::from_slice(nonce), Payload { msg: hidden, aad: about.as_bytes() }).ok()?;
        let length = u32::from_be_bytes(plain[..4].try_into().ok()?) as usize;
        let header: Value = serde_json::from_slice(plain.get(4..4 + length)?).ok()?;
        let n = header["n"].as_u64()?;
        if n <= self.up {
            return None;
        }
        self.up = n;
        Some((header, plain[4 + length..].to_vec()))
    }
}

pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let value = |c: u8| match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    };
    let bytes: Vec<u8> = text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=').collect();
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for part in bytes.chunks(4) {
        let n = part.iter().try_fold(0u32, |n, c| Some(n << 6 | u32::from(value(*c)?)))? << (6 * (4 - part.len()));
        out.extend(&n.to_be_bytes()[1..part.len()]);
    }
    Some(out)
}

/// What goes down to the phone from the other threads.
enum Down {
    Frame(Value, Vec<u8>),
    Message(Value),
    End(String),
}

/// What the threads share.
struct Shared {
    socket: PathBuf,
    stop: AtomicBool,
    /// The phone has shown the last frame, so another may go.
    acked: AtomicBool,
    target: Mutex<Target>,
    width: AtomicU64,
    /// Data Saver: a lower quality, as the phone's preset says.
    saver: AtomicBool,
    mouse: AtomicBool,
    /// What the phone last put on the Mac's clipboard, which needn't come back.
    pasted: Mutex<String>,
    /// A button the phone pressed and hasn't let go, where it last was: let go when the session ends.
    held: Mutex<Option<Value>>,
    /// HEVC video in place of pictures, for another Mac that can show it.
    video: Option<Video>,
}

/// The helper's video of the display (VideoStream.swift): where acknowledgements go, and whether it is to start
/// again at another size.
#[derive(Default)]
struct Video {
    to: Mutex<Option<UnixStream>>,
    again: AtomicBool,
}

impl Video {
    fn say(&self, words: Value) {
        if let Some(to) = lock(&self.to).as_mut() {
            writeln!(to, "{words}").ok();
        }
    }
}

fn lock<T>(held: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    held.lock().unwrap_or_else(|e| e.into_inner())
}

/// Sends the helper's video while the session lasts, and pictures instead if the video can't go on.
fn videos(shared: Arc<Shared>, down: mpsc::Sender<Down>) {
    let Some(video) = &shared.video else { return };
    static STREAMS: AtomicU64 = AtomicU64::new(0);
    let place = std::env::temp_dir().join(format!("mochis-video-{}-{}.sock", std::process::id(), STREAMS.fetch_add(1, Ordering::SeqCst)));
    let mut client = None;
    // When the video ended without being asked to, lately: another start may have taken the helper's one stream.
    let mut ends: Vec<Instant> = vec![];
    let why = loop {
        video.again.store(false, Ordering::SeqCst);
        std::fs::remove_file(&place).ok();
        let started = (|| -> Result<UnixStream> {
            let listener = UnixListener::bind(&place)?;
            let width = shared.width.load(Ordering::SeqCst).clamp(320, 2400);
            call(&mut client, &shared.socket, "video_start", json!({"socket": place, "max_width": width, "fps": 60, "shows_cursor": true}))?;
            listener.set_nonblocking(true)?;
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                match listener.accept() {
                    Ok((stream, _)) => break Ok(stream),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                    Err(e) => break Err(e.into()),
                }
            }
        })();
        std::fs::remove_file(&place).ok();
        let stream = match started {
            Ok(stream) => stream,
            Err(e) => break format!("{e:#}"),
        };
        stream.set_nonblocking(false).ok();
        *lock(&video.to) = stream.try_clone().ok();
        // A new size asked for while it started: start again at once.
        if video.again.load(Ordering::SeqCst) {
            stream.shutdown(std::net::Shutdown::Both).ok();
        }
        let mut from = std::io::BufReader::new(stream);
        let ended = loop {
            if shared.stop.load(Ordering::SeqCst) {
                break None;
            }
            match read_video(&mut from) {
                Ok((header, body)) => {
                    if down.send(Down::Frame(header, body)).is_err() {
                        break None;
                    }
                }
                Err(e) => break Some(format!("{e:#}")),
            }
        };
        if let Some(to) = lock(&video.to).take() {
            to.shutdown(std::net::Shutdown::Both).ok();
        }
        match ended {
            None => return,
            // A new size: the stream starts again with a keyframe.
            Some(_) if video.again.load(Ordering::SeqCst) => continue,
            // Taken by a start that came late, from a session that had ended: it is taken back, twice at most.
            Some(why) => {
                ends.retain(|at| at.elapsed() < Duration::from_secs(10));
                if ends.len() >= 2 {
                    break why;
                }
                ends.push(Instant::now());
                std::thread::sleep(Duration::from_millis(200));
                if shared.stop.load(Ordering::SeqCst) {
                    return;
                }
            }
        }
    };
    if shared.stop.load(Ordering::SeqCst) {
        return;
    }
    // Another Mac's look may have taken the helper's one stream, or this Mac can't encode: pictures go on.
    eprintln!("The screen's video ended, so pictures follow. {why}");
    down.send(Down::Message(json!({"type": "video", "on": false}))).ok();
    shared.acked.store(true, Ordering::SeqCst);
    pictures(shared, down)
}

/// One frame of the helper's video: a length, a JSON header, and the NAL units.
fn read_video(from: &mut impl std::io::Read) -> Result<(Value, Vec<u8>)> {
    let mut four = [0; 4];
    from.read_exact(&mut four)?;
    let total = u32::from_be_bytes(four) as usize;
    if !(4..=32 << 20).contains(&total) {
        bail!("Not a frame")
    }
    let mut all = vec![0; total];
    from.read_exact(&mut all)?;
    let length = u32::from_be_bytes(all[..4].try_into()?) as usize;
    let mut header: Value = serde_json::from_slice(all.get(4..4 + length).context("Not a frame")?)?;
    header["type"] = json!("video");
    Ok((header, all.split_off(4 + length)))
}

/// However the session ends, even on a write that failed halfway, the threads stop and the Mac's pointer comes back.
struct Ending(Arc<Shared>);

impl Drop for Ending {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::SeqCst);
        // Closing the helper's socket ends its stream: Mochis is the only one listening.
        if let Some(video) = &self.0.video
            && let Some(to) = lock(&video.to).take()
        {
            to.shutdown(std::net::Shutdown::Both).ok();
        }
        let held = self.0.held.lock().unwrap_or_else(|e| e.into_inner()).take();
        if !self.0.mouse.load(Ordering::SeqCst) && held.is_none() {
            return;
        }
        let Ok(mut c) = helper(&self.0.socket) else { return };
        // A drag the phone didn't finish, as it locked or lost its connection, would hold the Mac's button down.
        if let Some(mut up) = held {
            up["action"] = json!("up");
            c.call("remote_input", up, Duration::from_secs(5)).ok();
        }
        if self.0.mouse.load(Ordering::SeqCst) {
            c.call("remote_cursor", json!({"hidden": false}), Duration::from_secs(5)).ok();
        }
    }
}

fn helper(socket: &Path) -> Result<Client> {
    Client::connect(socket)
}

fn call(client: &mut Option<Client>, socket: &Path, command: &str, args: Value) -> Result<Value> {
    if client.is_none() {
        *client = Some(helper(socket)?)
    }
    let result = client.as_mut().unwrap().call(command, args, Duration::from_secs(10));
    if result.is_err() {
        *client = None
    }
    result
}

/// Takes pictures while the phone keeps up, one at most every 125 ms.
fn pictures(shared: Arc<Shared>, down: mpsc::Sender<Down>) {
    let (mut client, mut seq, mut last) = (None, 0u64, Instant::now() - JPEG_INTERVAL);
    // Each session its own, as each removes its folder when it ends.
    static SESSIONS: AtomicU64 = AtomicU64::new(0);
    let folder = std::env::temp_dir().join(format!("mochis-screen-{}-{}", std::process::id(), SESSIONS.fetch_add(1, Ordering::SeqCst)));
    std::fs::create_dir_all(&folder).ok();
    let mut failing = None::<Instant>;
    while !shared.stop.load(Ordering::SeqCst) {
        let wait = JPEG_INTERVAL.saturating_sub(last.elapsed());
        if !shared.acked.load(Ordering::SeqCst) || !wait.is_zero() {
            std::thread::sleep(wait.max(Duration::from_millis(10)));
            continue;
        }
        last = Instant::now();
        let width = shared.width.load(Ordering::SeqCst).clamp(320, 2400);
        let quality = if shared.saver.load(Ordering::SeqCst) { 0.4 } else { 0.6 };
        let target = *shared.target.lock().unwrap_or_else(|e| e.into_inner());
        let shot = match target {
            Target::Display => {
                let out = folder.join("display.jpg");
                let args = json!({"out": out, "max_width": width, "quality": quality, "inline": true, "shows_cursor": !shared.mouse.load(Ordering::SeqCst)});
                call(&mut client, &shared.socket, "shot_display", args).and_then(|s| {
                    let bytes = base64_decode(s["data"].as_str().unwrap_or_default()).context("The picture didn't come")?;
                    Ok((s, bytes))
                })
            }
            Target::Window(id) => {
                let out = folder.join(format!("window-{id}.jpg"));
                let args = json!({"out": out, "window_id": id, "max_width": width, "quality": quality, "inline": true});
                call(&mut client, &shared.socket, "shot_window", args).and_then(|s| {
                    std::fs::remove_file(&out).ok();
                    let bytes = base64_decode(s["data"].as_str().unwrap_or_default()).context("The picture didn't come")?;
                    Ok((s, bytes))
                })
            }
        };
        match shot {
            Ok((s, bytes)) => {
                failing = None;
                seq += 1;
                shared.acked.store(false, Ordering::SeqCst);
                let header = json!({"type": "frame", "seq": seq, "width": s["width"], "height": s["height"], "cursor": s["cursor"]});
                if down.send(Down::Frame(header, bytes)).is_err() {
                    break;
                }
            }
            // An error is said once every two seconds at most.
            Err(e) => {
                if failing.is_none_or(|at| at.elapsed() > Duration::from_secs(2)) {
                    failing = Some(Instant::now());
                    down.send(Down::Message(json!({"type": "error", "message": format!("{e:#}")}))).ok();
                }
                // A window that closed goes back to the whole display.
                if matches!(target, Target::Window(_)) && format!("{e:#}").contains("window") {
                    *shared.target.lock().unwrap_or_else(|e| e.into_inner()) = Target::Display;
                    down.send(Down::Message(json!({"type": "status", "target": "display"}))).ok();
                }
                std::thread::sleep(Duration::from_millis(500))
            }
        }
    }
    std::fs::remove_dir_all(folder).ok();
}

/// What the Mac's clipboard holds, unless a password manager marked it concealed or passing, as they do with
/// passwords.
/// AppKit's pasteboard isn't safe to read from several threads at once, and each screen session watches it from
/// its own: one at a time, or the app crashes.
fn clipboard() -> Option<String> {
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let kinds: Vec<String> = {
        let _held = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        objc2::rc::autoreleasepool(|_| {
            let board = objc2_app_kit::NSPasteboard::generalPasteboard();
            board.types().map(|t| t.iter().map(|k| k.to_string()).collect()).unwrap_or_default()
        })
    };
    if kinds.iter().any(|k| ["org.nspasteboard.ConcealedType", "org.nspasteboard.TransientType", "org.nspasteboard.AutoGeneratedType"].contains(&k.as_str())) {
        return None;
    }
    // An app opened from Finder has no locale, and pbpaste would then give anything but ASCII in another encoding.
    let out = std::process::Command::new("/usr/bin/pbpaste").env("LC_CTYPE", "UTF-8").output().ok()?;
    Some(String::from_utf8_lossy(&out.stdout).chars().take(CLIPBOARD_MAX_CHARS).collect())
}

/// What changes slowly: whether a text field has focus, the pointer's shape in mouse mode, the clipboard, and
/// whether the phone may still have the screen.
fn watch(shared: Arc<Shared>, down: mpsc::Sender<Down>, allowed: impl Fn() -> Result<()>) {
    let (mut client, mut focus, mut shape, mut copied) = (None, Value::Null, String::new(), clipboard());
    while !shared.stop.load(Ordering::SeqCst) {
        std::thread::sleep(FOCUS_POLL);
        if let Err(e) = allowed() {
            down.send(Down::End(format!("{e:#}"))).ok();
            return;
        }
        if let Ok(now) = call(&mut client, &shared.socket, "remote_focus", json!({}))
            && now != focus
        {
            focus = now;
            down.send(Down::Message(json!({"type": "focus", "editable": focus["editable"], "secure": focus["secure"]}))).ok();
        }
        if shared.mouse.load(Ordering::SeqCst) {
            // The Mac's own pointer stays hidden while the phone draws it, renewed or it comes back.
            call(&mut client, &shared.socket, "remote_cursor", json!({"hidden": true})).ok();
            if let Ok(s) = call(&mut client, &shared.socket, "remote_cursor_shape", json!({"known": shape}))
                && s["ok"] == true
                && s["png"].is_string()
            {
                shape = s["id"].as_str().map_or_else(|| s["id"].to_string(), str::to_owned);
                let mut message = s.clone();
                message["type"] = json!("cursor");
                down.send(Down::Message(message)).ok();
            }
        }
        let now = clipboard();
        if now != copied {
            copied = now.clone();
            let pasted = shared.pasted.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(text) = now.filter(|t| !t.is_empty() && *t != pasted) {
                down.send(Down::Message(json!({"type": "clipboard", "text": text}))).ok();
            }
        }
    }
}

/// Answers the upgrade of a phone's /screen request, and runs the session until either side leaves. `key` is the
/// phone's, and `allowed` gives the helper's socket while the user lets phones have the screen.
pub fn run(mut stream: TcpStream, ws_key: &str, key: &[u8], allowed: impl Fn() -> Result<PathBuf> + Send + 'static) -> Result<()> {
    write!(
        stream,
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
        derive_accept_key(ws_key.as_bytes())
    )?;
    let config = WebSocketConfig::default().max_message_size(Some(LARGEST_UP)).max_frame_size(Some(LARGEST_UP));
    let mut ws = WebSocket::from_raw_socket(stream, Role::Server, Some(config));
    let challenge = crate::phone::hex(&XChaCha20Poly1305::generate_nonce(&mut OsRng)[..16]);
    let mut wire = Wire::new(key, &challenge).context("This phone's key is broken")?;
    ws.send(Message::text(json!({"challenge": challenge}).to_string()))?;
    // The phone proves it has the key within a few seconds all told, with its first message, or the connection
    // goes: nobody without a key holds one of the server's few places open, however slowly they send.
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(250)))?;
    let deadline = Instant::now() + HELLO_WITHIN;
    let hello = loop {
        match ws.read() {
            Ok(Message::Binary(bytes)) => break wire.open(&bytes).context("Not this phone")?.0,
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            _ => return Ok(()),
        }
        if Instant::now() > deadline {
            return Ok(());
        }
    };
    if hello["type"] != "hello" {
        bail!("Not a hello")
    }
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(15)))?;
    let mut link = Phone { ws, wire };
    // A phone keeps no connection after its view closes.
    session(&mut link, &hello, 0, allowed);
    link.ws.close(None).ok();
    link.ws.flush().ok();
    Ok(())
}

/// One end of a session: a phone's WebSocket, or another Mac of the user's over their sealed connection.
pub trait Link {
    /// The next message, or None when none came within a moment. An error ends the session.
    fn hear(&mut self) -> Result<Option<Value>>;
    fn tell(&mut self, header: Value, carried: &[u8]) -> Result<()>;
}

struct Phone {
    ws: WebSocket<TcpStream>,
    wire: Wire,
}

impl Link for Phone {
    fn hear(&mut self) -> Result<Option<Value>> {
        match self.ws.read() {
            Ok(Message::Binary(bytes)) => Ok(Some(self.wire.open(&bytes).context("A message wasn't from this phone.")?.0)),
            Ok(Message::Close(_)) => bail!("Closed"),
            Ok(_) => Ok(None),
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn tell(&mut self, header: Value, carried: &[u8]) -> Result<()> {
        Ok(self.ws.send(Message::binary(self.wire.seal(header, carried)))?)
    }
}

/// Runs a session that said hello until either side leaves. `allowed` gives the helper's socket while the user
/// lets this one have the screen.
/// `linger` is how many minutes the other Mac may stay connected after its view of the screen closes.
pub fn session(link: &mut impl Link, hello: &Value, linger: u64, allowed: impl Fn() -> Result<PathBuf> + Send + 'static) {
    // Only now, to this one, why it can't have the screen, rather than a connection that just closes.
    let socket = match allowed() {
        Ok(socket) => socket,
        Err(e) => {
            link.tell(json!({"type": "error", "message": format!("{e:#}"), "final": true}), &[]).ok();
            return;
        }
    };
    let shared = Arc::new(Shared {
        socket,
        stop: AtomicBool::new(false),
        acked: AtomicBool::new(true),
        target: Mutex::new(Target::Display),
        width: AtomicU64::new(hello["width"].as_u64().unwrap_or(1200)),
        saver: AtomicBool::new(hello["saver"] == true),
        mouse: AtomicBool::new(false),
        pasted: Mutex::default(),
        held: Mutex::default(),
        video: (hello["video"] == "hevc").then(Video::default),
    });
    let _ending = Ending(shared.clone());
    let (give, take) = mpsc::channel();
    let (s, g) = (shared.clone(), give.clone());
    match shared.video {
        Some(_) => std::thread::spawn(move || videos(s, g)),
        None => std::thread::spawn(move || pictures(s, g)),
    };
    let (s, g) = (shared.clone(), give.clone());
    std::thread::spawn(move || watch(s, g, move || allowed().map(|_| ())));
    if link.tell(json!({"type": "status", "target": "display", "linger": linger * 60}), &[]).is_err() {
        return;
    }
    let (mut input, mut heard, mut pulse, mut seq) = (None, Instant::now(), Instant::now(), 0u64);
    let ended = (|| -> Result<String> {
        loop {
            match link.hear() {
                Ok(Some(said)) => {
                    heard = Instant::now();
                    if said["type"] == "leave" {
                        return Ok(String::new());
                    }
                    match act(&shared, &mut input, &said, &give) {
                        Ok(Some(answer)) => link.tell(answer, &[])?,
                        Ok(None) => {}
                        Err(e) => link.tell(json!({"type": "error", "message": format!("{e:#}")}), &[])?,
                    }
                }
                Ok(None) => {}
                Err(e) => return Ok(if format!("{e}").contains("wasn't from") { format!("{e:#}") } else { String::new() }),
            }
            let mut end = None;
            while let Ok(next) = take.try_recv() {
                match next {
                    Down::Frame(header, bytes) => {
                        seq = header["seq"].as_u64().unwrap_or(seq);
                        link.tell(header, &bytes)?
                    }
                    Down::Message(message) => link.tell(message, &[])?,
                    Down::End(why) => end = Some(why),
                }
            }
            if let Some(why) = end {
                return Ok(why);
            }
            if pulse.elapsed() >= PULSE_EVERY {
                pulse = Instant::now();
                link.tell(json!({"type": "pulse", "seq": seq}), &[])?
            }
            if heard.elapsed() > PHONE_SILENT {
                return Ok(String::new());
            }
        }
    })()
    .unwrap_or_default();
    if !ended.is_empty() {
        link.tell(json!({"type": "error", "message": ended, "final": true}), &[]).ok();
    }
}

/// A fraction of the display or window, as the phone gives it.
fn fraction(said: &Value, name: &str) -> Result<f64> {
    said[name].as_f64().filter(|v| (0.0..=1.0).contains(v)).with_context(|| format!("Where on the screen? ({name})"))
}

/// Does what the phone says, and gives what goes back to it, if anything.
fn act(shared: &Arc<Shared>, input: &mut Option<Client>, said: &Value, down: &mpsc::Sender<Down>) -> Result<Option<Value>> {
    let text = |name: &str| said[name].as_str().unwrap_or_default();
    let target = *shared.target.lock().unwrap_or_else(|e| e.into_inner());
    let on_target = |mut args: Value| {
        if let Target::Window(id) = target {
            args["window_id"] = json!(id)
        }
        args
    };
    let mut remote = |args: Value| call(input, &shared.socket, "remote_input", on_target(args));
    match text("type") {
        "frame_ack" => {
            shared.acked.store(true, Ordering::SeqCst);
            if let Some(video) = &shared.video {
                video.say(json!({"ack": said["seq"]}))
            }
        }
        // The other Mac lost track of the video, and starts again from a keyframe.
        "video_key" => {
            if let Some(video) = &shared.video {
                video.say(json!({"key": true}))
            }
        }
        "viewport" => {
            if let Some(w) = said["width"].as_u64() {
                let was = shared.width.swap(w, Ordering::SeqCst);
                // The video starts again at the new size, and its end tells the thread so.
                if let Some(video) = shared.video.as_ref().filter(|_| was != w) {
                    video.again.store(true, Ordering::SeqCst);
                    if let Some(to) = lock(&video.to).as_ref() {
                        to.shutdown(std::net::Shutdown::Both).ok();
                    }
                }
            }
            shared.saver.store(said["saver"] == true, Ordering::SeqCst);
            // A frame lost on the way would otherwise hold the next back for good.
            shared.acked.store(true, Ordering::SeqCst)
        }
        "pointer" => {
            let action = text("action");
            if !["move", "down", "up", "click", "double", "right", "middle"].contains(&action) {
                bail!("Mochis doesn't know this touch.")
            }
            let button = if ["left", "right", "middle"].contains(&text("button")) { text("button") } else { "left" };
            let args = json!({"kind": "pointer", "x": fraction(said, "x")?, "y": fraction(said, "y")?, "action": action, "button": button, "fresh": said["fresh"] == true});
            let mut held = shared.held.lock().unwrap_or_else(|e| e.into_inner());
            match action {
                "down" => *held = Some(on_target(args.clone())),
                "move" if held.is_some() => *held = Some(on_target(args.clone())),
                "up" => *held = None,
                _ => {}
            }
            drop(held);
            remote(args)?;
        }
        "scroll" => {
            let delta = |name: &str| said[name].as_f64().unwrap_or(0.0).clamp(-4000.0, 4000.0);
            remote(json!({"kind": "scroll", "x": fraction(said, "x")?, "y": fraction(said, "y")?, "dx": delta("dx"), "dy": delta("dy")}))?;
        }
        "scroll_to" => {
            let done = remote(json!({"kind": "scroll_to", "x": fraction(said, "x")?, "y": fraction(said, "y")?, "value": fraction(said, "value")?}))?;
            return Ok(Some(json!({"type": "scroll_info", "scroll": done["scroll"]})));
        }
        "scroll_info" => {
            let info = call(input, &shared.socket, "remote_scroll_info", on_target(json!({"x": fraction(said, "x")?, "y": fraction(said, "y")?})))?;
            return Ok(Some(json!({"type": "scroll_info", "scroll": info["scroll"]})));
        }
        "key" => {
            let key: String = text("key").chars().take(40).collect();
            let mut args = json!({"kind": "key", "key": key});
            if ["down", "up"].contains(&text("phase")) {
                args["phase"] = json!(text("phase"))
            }
            remote(args)?;
        }
        "text" => {
            remote(json!({"kind": "text", "text": text("text").chars().take(2000).collect::<String>()}))?;
        }
        "mouse_mode" => {
            let on = said["on"] == true;
            shared.mouse.store(on, Ordering::SeqCst);
            call(input, &shared.socket, "remote_cursor", json!({"hidden": on}))?;
        }
        // The list takes a while, with a picture of each window, so it comes back by itself.
        "windows" => {
            let (socket, down) = (shared.socket.clone(), down.clone());
            std::thread::spawn(move || {
                let listed = helper(&socket).and_then(|mut c| c.call("screen_windows", json!({"icons": true, "thumb_width": WINDOW_THUMB_WIDTH}), Duration::from_secs(20)));
                let message = match listed {
                    Ok(l) => json!({"type": "windows", "windows": l["windows"]}),
                    Err(e) => json!({"type": "error", "message": format!("{e:#}")}),
                };
                down.send(Down::Message(message)).ok();
            });
        }
        "focus_window" => {
            let next = said["window_id"].as_i64().map_or(Target::Display, Target::Window);
            *shared.target.lock().unwrap_or_else(|e| e.into_inner()) = next;
            shared.acked.store(true, Ordering::SeqCst);
            let target = match next {
                Target::Display => json!("display"),
                Target::Window(id) => json!({"window_id": id}),
            };
            return Ok(Some(json!({"type": "status", "target": target})));
        }
        "lock" => {
            call(input, &shared.socket, "lock_screen", json!({}))?;
        }
        "clipboard" => {
            let words: String = text("text").chars().take(CLIPBOARD_MAX_CHARS).collect();
            *shared.pasted.lock().unwrap_or_else(|e| e.into_inner()) = words.clone();
            let mut copy = std::process::Command::new("/usr/bin/pbcopy").env("LC_CTYPE", "UTF-8").stdin(std::process::Stdio::piped()).spawn()?;
            copy.stdin.take().context("pbcopy")?.write_all(words.as_bytes())?;
            copy.wait()?;
        }
        "input_ping" => return Ok(Some(json!({"type": "input_ack", "id": said["id"]}))),
        _ => bail!("Mochis on this Mac doesn't know this request. Reload the page."),
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_are_for_one_connection_and_once() {
        let key = [7u8; 32];
        let (mut mac, mut phone) = (Wire::new(&key, "abc").unwrap(), Wire::new(&key, "abc").unwrap());
        // The phone seals as the Mac does, the other way.
        let sealed = mac.seal(json!({"type": "frame"}), b"jpeg");
        let (plain_cipher, about) = (XChaCha20Poly1305::new((&key).into()), "screen down abc");
        let plain = plain_cipher.decrypt(XNonce::from_slice(&sealed[..24]), Payload { msg: &sealed[24..], aad: about.as_bytes() }).unwrap();
        let length = u32::from_be_bytes(plain[..4].try_into().unwrap()) as usize;
        assert_eq!((&plain[4 + length..], serde_json::from_slice::<Value>(&plain[4..4 + length]).unwrap()["n"].as_u64()), (&b"jpeg"[..], Some(1)));
        let up = |n: u64, challenge: &str| {
            let head = json!({"type": "key", "n": n}).to_string();
            let plain = [(head.len() as u32).to_be_bytes().as_slice(), head.as_bytes()].concat();
            let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
            let about = format!("screen up {challenge}");
            [nonce.as_slice(), &plain_cipher.encrypt(&nonce, Payload { msg: &plain, aad: about.as_bytes() }).unwrap()].concat()
        };
        let first = up(1, "abc");
        assert_eq!(phone.open(&first).unwrap().0["type"], "key");
        assert!(phone.open(&first).is_none(), "the same message twice");
        assert!(phone.open(&up(2, "other")).is_none(), "a message from another connection");
        assert!(phone.open(&up(3, "abc")).is_some());
        let mut broken = up(4, "abc");
        broken[30] ^= 1;
        assert!(phone.open(&broken).is_none());
    }

    /// Somebody without the key, sending a little every second, is gone within the deadline all the same.
    #[test]
    fn a_stranger_has_seconds() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let stranger = std::thread::spawn(move || {
            let (mut ws, _) = tungstenite::client::client(format!("ws://{address}/screen?who=x"), std::net::TcpStream::connect(address).unwrap()).unwrap();
            for _ in 0..12 {
                if ws.send(Message::Ping(vec![1].into())).is_err() {
                    return;
                }
                std::thread::sleep(Duration::from_secs(1))
            }
        });
        let (stream, _) = listener.accept().unwrap();
        // The client's upgrade, read as the phone server does before it hands the connection over.
        let mut request = vec![0; 4096];
        let n = std::io::Read::read(&mut &stream, &mut request).unwrap();
        let request = String::from_utf8_lossy(&request[..n]);
        let ws_key = request.lines().find_map(|l| l.strip_prefix("Sec-WebSocket-Key: ")).unwrap().to_owned();
        let start = Instant::now();
        run(stream, &ws_key, &[7; 32], || bail!("not asked")).unwrap();
        assert!(start.elapsed() < HELLO_WITHIN + Duration::from_secs(1), "{:?}", start.elapsed());
        stranger.join().unwrap();
    }

    #[test]
    fn base64_comes_back() {
        for bytes in [&b""[..], b"f", b"fo", b"foo", b"foobar", &[0, 255, 128, 7]] {
            assert_eq!(base64_decode(&crate::computer::base64(bytes)).unwrap(), bytes)
        }
    }
}
