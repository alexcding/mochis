//! The bots on the user's phone: a small web server on this Mac, for a page that shows the chats, sends
//! messages and answers questions. There is no account and nothing in between.
//!
//! Everything but the page itself is sealed with a key that never crosses the network. The first key
//! is in the picture the phone scans and works once. It gets the phone a key of its own.
use crate::api::{Api, encode};
use crate::state::{COMMANDS, Chat, State, address};
use crate::sync::{Bell, Following, Now};
use crate::types::{ChannelPage, Message, Page};
use anyhow::{Context, Result, bail};
use chacha20poly1305::aead::{Aead, AeadCore, KeyInit, OsRng, Payload};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use rune::{AppHandle, Pixels};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, mpsc};
use std::time::{Duration, Instant};

/// Where the page is. A phone remembers it by its address, so it stays the same.
const PORT: u16 = 47824;
/// The most connections at once, bytes in a request, and time for one to arrive.
const CROWD: usize = 32;
const LARGEST: usize = 256 << 10;
const PATIENCE: Duration = Duration::from_secs(10);

const PAGE: &[u8] = include_bytes!("../phone/index.html");
const FACES: &[u8] = include_bytes!("../avatars/flat/body.webp");
const MOCHIS: &[u8] = include_bytes!("../avatars/mochi/idle.webp");
/// Loro for the page, packed with gzip.
const LORO: &[u8] = include_bytes!("../phone/loro/loro.js.gz");
const LORO_WASM: &[u8] = include_bytes!("../phone/loro/loro.wasm.gz");

/// A phone that may use the bots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    pub id: String,
    pub name: String,
    pub added: String,
    key: String,
}

/// What is kept between runs. It holds keys, so only the user may read the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub on: bool,
    pub phones: Vec<Phone>,
}

impl Saved {
    fn read(file: &Path) -> Self {
        std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    fn write(&self, file: &Path) -> Result<()> {
        let new = file.with_extension("new");
        // A file left behind keeps its old rights, so it can't be written over.
        std::fs::remove_file(&new).ok();
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        out.write_all(&serde_json::to_vec_pretty(self)?)?;
        Ok(std::fs::rename(new, file)?)
    }
}

/// What the settings show.
#[derive(Default)]
pub struct Desk {
    server: Option<Arc<Server>>,
    /// Tells the phones that wait for news that there may be some.
    pub bell: Bell,
    pub on: bool,
    pub phones: Vec<Phone>,
    /// The picture to scan and the address it holds, while the settings show it.
    pub code: Option<(String, Pixels)>,
    /// Whether the code is for Tailscale, and not for the network at home.
    pub far: bool,
}

type Act = Box<dyn Fn(Value) -> Result<Value> + Send + Sync>;

pub struct Server {
    file: PathBuf,
    saved: Mutex<Saved>,
    /// The key in the picture, which works once.
    code: Mutex<Option<String>>,
    /// Each phone's newest request. An older one is somebody's copy of it.
    seen: Mutex<HashMap<String, u64>>,
    /// This run's name. A request copied from an earlier run has another.
    run: String,
    open: AtomicBool,
    crowd: AtomicUsize,
    /// Live screens open, by phone.
    screens: Mutex<HashMap<String, usize>>,
    act: Act,
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn new_key() -> String {
    hex(&XChaCha20Poly1305::generate_key(&mut OsRng))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len()).step_by(2).map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok()).collect()
}

fn cipher(key: &str) -> Option<XChaCha20Poly1305> {
    let key = unhex(key).filter(|key| key.len() == 32)?;
    Some(XChaCha20Poly1305::new(Key::from_slice(&key)))
}

/// Seals words for whoever has the key. `about` isn't hidden, but has to match when it is opened.
fn seal(key: &str, about: &str, words: &[u8]) -> Option<String> {
    let nonce = XChaCha20Poly1305::generate_nonce(&mut OsRng);
    let hidden = cipher(key)?.encrypt(&nonce, Payload { msg: words, aad: about.as_bytes() }).ok()?;
    Some(hex(&nonce) + &hex(&hidden))
}

fn unseal(key: &str, about: &str, sealed: &str) -> Option<Vec<u8>> {
    let bytes = unhex(sealed).filter(|bytes| bytes.len() > 24)?;
    let (nonce, hidden) = bytes.split_at(24);
    cipher(key)?.decrypt(XNonce::from_slice(nonce), Payload { msg: hidden, aad: about.as_bytes() }).ok()
}

/// Whether an address is at home, on this Mac, or on the user's Tailscale network.
pub fn is_near(from: IpAddr) -> bool {
    match from {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local() || is_tailscale(v4),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn is_tailscale(v4: Ipv4Addr) -> bool {
    let [a, b, ..] = v4.octets();
    a == 100 && (64..128).contains(&b)
}

#[derive(Deserialize)]
struct Letter {
    who: String,
    sealed: String,
}

impl Server {
    pub fn new(file: PathBuf, act: Act) -> Self {
        Self {
            saved: Mutex::new(Saved::read(&file)),
            file,
            code: Mutex::default(),
            seen: Mutex::default(),
            run: uuid::Uuid::new_v4().to_string(),
            open: AtomicBool::new(false),
            crowd: AtomicUsize::new(0),
            screens: Mutex::default(),
            act,
        }
    }

    pub fn saved(&self) -> Saved {
        lock(&self.saved).clone()
    }

    fn save(&self, change: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut saved = lock(&self.saved);
        let mut new = saved.clone();
        change(&mut new);
        new.write(&self.file).context("Couldn't save the list of phones")?;
        *saved = new;
        Ok(())
    }

    /// Takes a phone's key away, and ends what it waits for.
    fn remove(&self, id: &str) -> Result<()> {
        self.save(|saved| saved.phones.retain(|p| p.id != id))?;
        (self.act)(json!({"do": "let-go", "who": id})).map(|_| ())
    }

    /// Makes the key for the next phone. The one before it stops working.
    pub fn new_code(&self) -> String {
        let key = new_key();
        *lock(&self.code) = Some(key.clone());
        key
    }

    pub fn end_code(&self) {
        *lock(&self.code) = None
    }

    /// Answers phones until `close`.
    pub fn listen(self: &Arc<Self>, port: u16) -> Result<u16> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).context("Another app uses the phone page's place on this Mac")?;
        let port = listener.local_addr()?.port();
        self.open.store(true, Ordering::SeqCst);
        let server = self.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if !server.open.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(stream) = stream else { continue };
                let near = stream.peer_addr().is_ok_and(|from| is_near(from.ip()));
                if !near || server.crowd.load(Ordering::SeqCst) >= CROWD {
                    continue;
                }
                server.crowd.fetch_add(1, Ordering::SeqCst);
                let server = server.clone();
                std::thread::spawn(move || {
                    server.serve(stream).ok();
                    server.crowd.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Ok(port)
    }

    pub fn close(&self, port: u16) {
        self.open.store(false, Ordering::SeqCst);
        self.end_code();
        (self.act)(json!({"do": "let-all-go"})).ok();
        // The listener is waiting for a caller, so call it.
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).ok();
    }

    fn serve(self: &Arc<Self>, mut stream: TcpStream) -> Result<()> {
        stream.set_write_timeout(Some(PATIENCE))?;
        let (asked, body, host) = read(&stream)?;
        let (status, kind, body) = match (asked, body) {
            (Asked::Screen { ws_key, who }, _) => {
                let key = lock(&self.saved).phones.iter().find(|p| p.id == who).and_then(|p| unhex(&p.key));
                let Some(key) = key.filter(|_| self.open.load(Ordering::SeqCst)) else {
                    write!(stream, "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                    return Ok(());
                };
                // It stays only while the user lets phones have the screen, and this phone is still theirs.
                // Two at a time for a phone, as a reconnect may overlap the session before it.
                let mut screens = lock(&self.screens);
                if screens.get(&who).is_some_and(|n| *n >= 2) {
                    drop(screens);
                    write!(stream, "HTTP/1.1 429 Too Many Requests\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
                    return Ok(());
                }
                *screens.entry(who.clone()).or_default() += 1;
                drop(screens);
                let (server, leaving) = (self.clone(), who.clone());
                let done = crate::screen::run(stream, &ws_key, &key, move || {
                    if !server.open.load(Ordering::SeqCst) || !lock(&server.saved).phones.iter().any(|p| p.id == who) {
                        bail!("This phone was removed.")
                    }
                    let socket = (server.act)(json!({"do": "screen-socket"}))?;
                    Ok(PathBuf::from(socket.as_str().context("The screen isn't shared.")?))
                });
                if let Some(n) = lock(&self.screens).get_mut(&leaving) {
                    *n = n.saturating_sub(1)
                }
                return done;
            }
            (Asked::Page, _) => ("200 OK", "text/html; charset=utf-8", PAGE.to_vec()),
            (Asked::Faces, _) => ("200 OK", "image/webp", FACES.to_vec()),
            (Asked::Mochis, _) => ("200 OK", "image/webp", MOCHIS.to_vec()),
            (Asked::Loro, _) => ("200 OK", "text/javascript", LORO.to_vec()),
            (Asked::LoroWasm, _) => ("200 OK", "application/wasm", LORO_WASM.to_vec()),
            (Asked::Letter, body) => match self.reply(&body) {
                // Phones were turned off while this one waited. Being refused would tell it that it was
                // removed, so it hears nothing, as from now on.
                _ if !self.open.load(Ordering::SeqCst) => bail!("Closed"),
                Some(sealed) => ("200 OK", "text/plain", sealed.into_bytes()),
                None => ("403 Forbidden", "text/plain", vec![]),
            },
            (Asked::Nothing, _) => ("404 Not Found", "text/plain", vec![]),
        };
        let keep = match kind {
            "image/webp" => "max-age=604800",
            // Their version is in their names.
            "text/javascript" | "application/wasm" => "max-age=31536000, immutable\r\nContent-Encoding: gzip",
            _ => "no-store",
        };
        write!(
            stream,
            "HTTP/1.1 {status}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: {keep}\r\nConnection: close\r\n\
             X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; \
             img-src 'self' data: blob:; style-src 'unsafe-inline'; script-src 'self' 'unsafe-inline' 'wasm-unsafe-eval'; connect-src 'self' ws://{host}; base-uri 'none'; \
             form-action 'none'; frame-ancestors 'none'\r\n\r\n",
            body.len()
        )?;
        stream.write_all(&body)?;
        Ok(stream.shutdown(Shutdown::Write)?)
    }

    /// The sealed answer to a sealed request, or None for somebody without a key.
    fn reply(&self, body: &[u8]) -> Option<String> {
        let Letter { who, sealed } = serde_json::from_slice(body).ok()?;
        // An answer holds only for the request it was made for.
        let about = format!("answer {}", sealed.get(..48)?);
        if who == "new" {
            let key = lock(&self.code).clone()?;
            let asked: Value = serde_json::from_slice(&unseal(&key, "ask new", &sealed)?).ok()?;
            // Two phones can't use one code.
            lock(&self.code).take_if(|code| *code == key)?;
            let name: String = asked["name"].as_str().unwrap_or("Phone").chars().filter(|c| !c.is_control()).take(40).collect();
            let phone = Phone { id: uuid::Uuid::new_v4().to_string(), name, added: chrono::Utc::now().to_rfc3339(), key: new_key() };
            let answer = match self.save(|saved| saved.phones.push(phone.clone())) {
                Ok(()) => json!({"ok": {"id": phone.id, "key": phone.key}}),
                Err(e) => json!({"error": format!("{e:#}")}),
            };
            (self.act)(json!({"do": "phones"})).ok();
            return seal(&key, &about, answer.to_string().as_bytes());
        }
        let key = lock(&self.saved).phones.iter().find(|p| p.id == who)?.key.clone();
        let mut asked: Value = serde_json::from_slice(&unseal(&key, &format!("ask {who}"), &sealed)?).ok()?;
        let answer = if asked["run"] != self.run.as_str() {
            json!({"run": self.run})
        } else {
            let (number, mut seen) = (asked["number"].as_u64()?, lock(&self.seen));
            // A question that waits for news has numbers of its own, since others are asked meanwhile.
            let lane = match asked["do"].as_str() {
                Some(own @ ("follow" | "screen")) => format!("{who} {own}"),
                _ => who.clone(),
            };
            let newest = seen.entry(lane).or_default();
            // It may be late, or the phone's clock was set back. Its own phone can ask again.
            if number <= *newest {
                let seen = json!({"seen": *newest});
                return seal(&key, &about, seen.to_string().as_bytes());
            }
            *newest = number;
            drop(seen);
            asked["who"] = json!(who);
            let done = (self.act)(asked);
            // It may have been removed while it waited.
            lock(&self.saved).phones.iter().find(|p| p.key == key)?;
            match done {
                Ok(answer) => json!({"ok": answer}),
                Err(e) => json!({"error": format!("{e:#}")}),
            }
        };
        seal(&key, &about, answer.to_string().as_bytes())
    }
}

enum Asked {
    /// The live screen, over a WebSocket.
    Screen { ws_key: String, who: String },
    Page,
    Faces,
    Mochis,
    Loro,
    LoroWasm,
    Letter,
    Nothing,
}

/// Reads one request, as long as it is small and doesn't dawdle, with the host it was sent to.
fn read(stream: &TcpStream) -> Result<(Asked, Vec<u8>, String)> {
    let end = Instant::now() + PATIENCE;
    let mut from = BufReader::new(Hurried { stream, end });
    let (mut first, mut length, mut room) = (String::new(), 0, 16 << 10);
    let (mut host, mut ws_key, mut upgrade) = (String::new(), None, false);
    loop {
        let mut line = String::new();
        let count = (&mut from).take(room).read_line(&mut line)?;
        room -= count as u64;
        if count == 0 || !line.ends_with('\n') {
            bail!("Cut off")
        }
        let line = line.trim_end();
        if line.is_empty() {
            break;
        }
        if first.is_empty() {
            first = line.to_owned()
        } else if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse()?
        } else if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            match name.to_ascii_lowercase().as_str() {
                // Only a name and a port: it goes into the page's rules.
                "host" if value.chars().all(|c| c.is_ascii_alphanumeric() || ".:-[]".contains(c)) => host = value.to_owned(),
                "sec-websocket-key" => ws_key = Some(value.to_owned()),
                "upgrade" => upgrade = value.eq_ignore_ascii_case("websocket"),
                _ => {}
            }
        }
    }
    if length > LARGEST {
        bail!("Too long")
    }
    let mut body = vec![0; length];
    from.read_exact(&mut body)?;
    let mut words = first.split(' ');
    let asked = match (words.next(), words.next()) {
        (Some("GET"), Some("/")) => Asked::Page,
        (Some("GET"), Some("/faces.webp")) => Asked::Faces,
        (Some("GET"), Some("/mochis.webp")) => Asked::Mochis,
        (Some("GET"), Some("/loro-1.21.3.js")) => Asked::Loro,
        (Some("GET"), Some("/loro-1.21.3.wasm")) => Asked::LoroWasm,
        (Some("POST"), Some("/ask")) => Asked::Letter,
        (Some("GET"), Some(path)) if upgrade && ws_key.is_some() && path.starts_with("/screen?who=") => {
            Asked::Screen { ws_key: ws_key.unwrap_or_default(), who: path["/screen?who=".len()..].chars().take(64).collect() }
        }
        _ => Asked::Nothing,
    };
    Ok((asked, body, host))
}

/// A connection that has to be done by a certain time, however slowly it sends.
struct Hurried<'a> {
    stream: &'a TcpStream,
    end: Instant,
}

impl Read for Hurried<'_> {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        self.stream.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        self.stream.read(into)
    }
}

// What a phone can ask for

/// How a request goes on once the window's state has been read.
enum Next {
    Done(Value),
    Read(Api, Chat),
    Seen(Api, Chat),
    Post(Api, String, Value),
}

/// What the phones share.
struct Shared {
    app: AppHandle<State>,
    sync: Following,
    /// How far each chat went when it was last looked at, and how far the engine was told is read.
    far: Mutex<HashMap<String, Value>>,
    read: Mutex<HashMap<String, Value>>,
}

impl Shared {
    fn answer(&self, asked: Value) -> Result<Value> {
        match asked["do"].as_str() {
            Some("follow") => {
                let act = |asked| act(self, asked);
                self.sync.follow(&asked, |chat| look(chat, act), |chat| act(json!({"do": "seen", "chat": chat})).map(|_| ()))
            }
            Some("let-all-go") => {
                self.sync.let_all_go();
                Ok(Value::Null)
            }
            Some("let-go") => {
                self.sync.let_go(asked["who"].as_str().unwrap_or_default());
                Ok(Value::Null)
            }
            _ => act(self, asked),
        }
    }

    /// How far the chat has been read, if that is news to the engine.
    fn reads(&self, chat: &str) -> Option<Value> {
        let far = lock(&self.far).get(chat)?.clone();
        (lock(&self.read).insert(chat.to_owned(), far.clone()).as_ref() != Some(&far)).then_some(far)
    }
}

/// The chats, and the messages of the one that is open on the phone.
fn look(chat: Option<&str>, act: impl Fn(Value) -> Result<Value>) -> Result<Now> {
    let read = chat.map(|id| act(json!({"do": "read", "chat": id})));
    let mut all = act(json!({"do": "look"}))?;
    let chats: Vec<Value> = serde_json::from_value(all["chats"].take())?;
    let messages = match read {
        Some(Ok(messages)) => Some(serde_json::from_value(messages)?),
        Some(Err(e)) if chats.iter().any(|c| Some(c["id"].as_str().unwrap_or_default()) == chat) => return Err(e),
        // It has been deleted, which the list says.
        _ => None,
    };
    Ok(Now { ready: all["ready"] == true, chats, messages })
}

/// Does what a phone asks, partly on the main thread and the rest on this one.
fn act(shared: &Shared, asked: Value) -> Result<Value> {
    let app = &shared.app;
    let (tell, told) = mpsc::channel();
    app.update(move |s: &mut State, tx| {
        tell.send(s.phone_asks(&asked)).ok();
        tx.instant()
    });
    match told.recv_timeout(PATIENCE).context("Mochis didn't answer")?? {
        Next::Done(answer) => Ok(answer),
        Next::Post(api, path, body) => api.post::<Value>(&path, body).map(|_| Value::Null),
        Next::Seen(api, chat) => {
            if let Some(far) = shared.reads(chat.id()) {
                match &chat {
                    Chat::Bot(id) => api.post::<Value>(&format!("/v1/agents/{}/conversation/read", encode(id)), json!({"throughMessageId": far})),
                    Chat::Channel(id) => {
                        let mut body = json!({"type": "read", "throughSequence": far});
                        address(&mut body, id);
                        api.post::<Value>(COMMANDS, body)
                    }
                }.ok();
            }
            Ok(Value::Null)
        }
        Next::Read(api, Chat::Bot(id)) => {
            let page: Page = api.get(&format!("/v1/agents/{}/conversation-page?limit=40", encode(&id)))?;
            if let Some(last) = page.messages.last() {
                lock(&shared.far).insert(id, json!(last.id));
            }
            Ok(page.messages.iter().filter_map(|m| message(m, &m.id, "")).collect())
        }
        Next::Read(api, Chat::Channel(id)) => {
            let page: ChannelPage = api.post("/v1/channels/read", json!({"channelId": id}))?;
            lock(&shared.far).insert(id, json!(page.through_sequence));
            let said = page.messages.iter().filter(|m| !m.superseded);
            Ok(said.filter_map(|m| message(&m.message, &m.id, if m.author.kind == "user" { "" } else { &m.author.name })).collect())
        }
    }
}

/// A message as the phone's page has it, unless the chat doesn't show it either.
fn message(m: &Message, id: &str, author: &str) -> Option<Value> {
    if m.exchange.is_some() || m.author == "system" {
        return None;
    }
    if m.item_type == "context-reset" || m.item_type.starts_with("routine-") || m.author == "user" && m.text == crate::forms::INTRODUCTION {
        return None;
    }
    let asked = m.question_prompt.as_ref().map(|asked| {
        let lines = asked.questions.iter().map(|q| {
            let answers = asked.resolution.as_ref().and_then(|r| r.responses.get(&q.id)).map(|r| r.answers.clone()).unwrap_or_default();
            json!({"question": q.question, "answers": if q.is_secret && !answers.is_empty() { vec!["••••".into()] } else { answers }})
        });
        lines.collect::<Vec<_>>()
    });
    let files: Vec<&str> = m.attachments.iter().map(|a| a.name.as_str()).collect();
    if m.text.is_empty() && asked.is_none() && files.is_empty() {
        return None;
    }
    Some(json!({"id": id, "mine": m.author == "user", "by": author, "text": m.text, "at": m.created_at, "asked": asked, "files": files}))
}

impl State {
    fn phone_asks(&mut self, asked: &Value) -> Result<Next> {
        let text = |name: &str| asked[name].as_str().unwrap_or_default().to_owned();
        let done = |_| Ok(Next::Done(Value::Null));
        if !["look", "read", "seen", "screen-on", "screen-socket"].contains(&&*text("do")) {
            self.phones.bell.ring()
        }
        match asked["do"].as_str().unwrap_or_default() {
            "look" => Ok(Next::Done(self.for_phone())),
            "phones" => done({
                self.phones.phones = self.phones.server.as_ref().map(|s| s.saved().phones).unwrap_or_default();
                // The code has been used, so there is a new one.
                if self.phones.code.is_some() {
                    self.show_code()
                }
            }),
            "read" => Ok(Next::Read(self.engine_api()?, self.phone_chat(&text("chat"))?)),
            "seen" => {
                let chat = self.phone_chat(&text("chat"))?;
                self.unread.remove(chat.id());
                if self.prefs.marked.iter().any(|id| id == chat.id()) {
                    self.mark(chat.id())
                }
                if let Some(channel) = self.channels.iter_mut().find(|c| c.id == chat.id()) {
                    channel.unread_count = 0
                }
                Ok(Next::Seen(self.engine_api()?, chat))
            }
            "send" => {
                let (chat, words) = (self.phone_chat(&text("chat"))?, text("text").trim().to_owned());
                if words.is_empty() {
                    bail!("There is nothing to send.")
                }
                if !self.takes(&chat) {
                    bail!("{} isn't ready yet. Try again in a moment.", self.title(&chat))
                }
                self.ask_for_alerts();
                let mut body = json!({"text": words, "replyToMessageId": null, "attachmentDraftIds": []});
                let path = match &chat {
                    Chat::Bot(id) => format!("/v1/agents/{}/messages", encode(id)),
                    Chat::Channel(id) => {
                        let members = self.channel(id).map(|c| c.members.clone()).unwrap_or_default();
                        (body["type"], body["recipientAgentId"]) = (json!("send"), json!(self.recipient(&members, &words, None)));
                        address(&mut body, id);
                        COMMANDS.into()
                    }
                };
                if self.is_moving() {
                    bail!("The bots are moving to another Mac. Try again once that is done.")
                }
                Ok(Next::Post(self.engine_api()?, path, body))
            }
            "stop" => {
                let id = text("chat");
                done(self.stop_bot(&id))
            }
            "decide" => {
                let request = asked["request"].clone();
                if !self.approvals.iter().any(|a| a.request_id == request) {
                    bail!("This has been answered already.")
                }
                let Some(allow) = asked["allow"].as_bool() else { bail!("Allow or don't?") };
                done(self.decide(request, allow))
            }
            "answer" => {
                let (request, question) = (asked["request"].clone(), text("question"));
                if !self.prompts.iter().any(|p| p.request_id == request && p.questions.iter().any(|q| q.id == question)) {
                    bail!("This has been answered already.")
                }
                let answers = asked["answers"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_owned));
                done(self.answer(request, question, answers.collect()))
            }
            "screen-on" => Ok(Next::Done(json!(self.prefs.phone_screen))),
            "screen-socket" => Ok(Next::Done(json!(self.screen_helper()?.socket()))),
            _ => bail!("Mochis on this Mac doesn't know this request. Reload the page."),
        }
    }

    fn phone_chat(&self, id: &str) -> Result<Chat> {
        if self.bot(id).is_some() {
            return Ok(Chat::Bot(id.into()));
        }
        self.channel(id).map(|c| Chat::Channel(c.id.clone())).context("This chat has been deleted.")
    }

    fn engine_api(&self) -> Result<Api> {
        Ok(self.link.as_ref().context("The bots are still starting.")?.api.clone())
    }

    /// The chats in the sidebar's order, and what waits for the user.
    fn for_phone(&self) -> Value {
        let face = |id: &str| {
            let look = self.bot(id).map(|b| b.avatar_seed.as_str()).filter(|seed| !seed.is_empty()).unwrap_or(id);
            let look = crate::avatar::Look::new(look);
            json!([look.shape, look.color, look.is_mochi()])
        };
        let chats = self.roster().into_iter().map(|chat| {
            let id = chat.id();
            let members: Vec<&str> = match &chat {
                Chat::Bot(id) => vec![id],
                Chat::Channel(id) => self.channel(id).map(|c| c.members.iter().map(|m| m.agent_id.as_str()).collect()).unwrap_or_default(),
            };
            let (group, bot) = (matches!(chat, Chat::Channel(_)), self.bot(id));
            let busy = if group { self.channel(id).is_some_and(|c| c.active_tasks > 0) } else { self.turns.contains_key(id) };
            let last = self.channel(id).and_then(|c| c.last_message.as_ref()).map(|m| format!("{}: {}", m.author_name, m.text));
            let line = match bot {
                Some(_) if busy => self.doing.get(id).cloned().unwrap_or_else(|| "Thinking".into()),
                Some(bot) if bot.preview.is_empty() => bot.title.clone(),
                Some(bot) => bot.preview.clone(),
                None => last.unwrap_or_default(),
            };
            let (here, asks) = (|bot: &str| members.contains(&bot), !group || busy);
            let approvals = self.approvals.iter().filter(|a| asks && here(&a.bot_id)).map(|a| {
                json!({"kind": "approval", "request": a.request_id, "by": self.name(&a.bot_id), "what": a.command, "where": a.cwd, "why": a.reason, "folder": a.grant_root})
            });
            let prompts = self.prompts.iter().filter(|p| asks && here(&p.bot_id)).flat_map(|p| {
                let open = p.questions.iter().filter(|q| !self.answers.contains_key(&(p.request_id.to_string(), q.id.clone())));
                open.map(|q| {
                    let options: Vec<&str> = q.options.iter().map(|o| o.label.as_str()).collect();
                    json!({
                        "kind": "question", "request": p.request_id, "question": q.id, "by": self.name(&p.bot_id), "what": q.question,
                        "why": q.detail, "options": options, "several": q.multi_select, "secret": q.is_secret,
                    })
                })
            });
            let takeovers = self.takeovers.iter().filter(|t| asks && here(&t.bot_id)).map(|t| json!({"kind": "screen", "by": self.name(&t.bot_id)}));
            let unread = self.unread.contains_key(id) || self.prefs.marked.iter().any(|m| m == id) || self.channel(id).is_some_and(|c| c.unread_count > 0);
            json!({
                "id": id, "group": group, "name": self.title(&chat), "line": crate::ui::first_line(&line), "busy": busy, "unread": unread,
                "faces": members.iter().take(2).map(|id| face(id)).collect::<Vec<_>>(),
                "asks": approvals.chain(prompts).chain(takeovers).collect::<Vec<_>>(), "stamp": self.latest(&chat),
            })
        });
        json!({"ready": self.link.is_some(), "chats": chats.collect::<Vec<_>>()})
    }

    // What the user does on the Mac

    /// Goes on with what was chosen last time.
    pub fn start_phones(&mut self, file: PathBuf) {
        let Some(app) = self.app.clone() else { return };
        let shared = Shared { app, sync: Following::new(self.phones.bell.clone()), far: Mutex::default(), read: Mutex::default() };
        let server = Arc::new(Server::new(file, Box::new(move |asked| shared.answer(asked))));
        let saved = server.saved();
        (self.phones.on, self.phones.phones) = (false, saved.phones);
        self.phones.server = Some(server);
        if saved.on && self.is_gateway() {
            self.listen_for_phones()
        }
    }

    fn listen_for_phones(&mut self) {
        let Some(server) = &self.phones.server else { return };
        match server.listen(PORT) {
            Ok(_) => self.phones.on = true,
            Err(e) => self.notice = Some(format!("Your phone can't reach Mochis. {e:#}")),
        }
    }

    /// Phones talk to the Mac that runs the bots, so this one rests while another does.
    pub fn settle_phones(&mut self) {
        let Some(server) = self.phones.server.clone() else { return };
        let on = self.is_gateway() && server.saved().on;
        if on && !self.phones.on {
            self.listen_for_phones()
        } else if !on && self.phones.on {
            server.close(PORT);
            (self.phones.on, self.phones.code) = (false, None)
        }
    }

    pub fn flip_phones(&mut self) {
        let Some(server) = self.phones.server.clone() else { return };
        let on = !self.phones.on;
        if on {
            self.listen_for_phones();
            self.show_code()
        } else {
            server.close(PORT);
            (self.phones.on, self.phones.code) = (false, None)
        }
        if let Err(e) = server.save(|saved| saved.on = on) {
            self.notice = Some(format!("{e:#}"))
        }
    }

    pub fn remove_phone(&mut self, id: &str) {
        let Some(server) = self.phones.server.clone() else { return };
        match server.remove(id) {
            Ok(()) => self.phones.phones.retain(|p| p.id != id),
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
    }

    /// Makes a code to scan, if the phone page is on.
    pub fn show_code(&mut self) {
        let Some(server) = self.phones.server.as_ref().filter(|_| self.phones.on) else { return };
        self.phones.far &= tailscale().is_some();
        let host = if self.phones.far { tailscale().map(|v4| v4.to_string()) } else { home() };
        let Some(host) = host else {
            self.phones.code = None;
            return;
        };
        let url = format!("http://{host}:{PORT}/#{}", server.new_code());
        self.phones.code = picture(&url).map(|picture| (url, picture))
    }

    /// The codes for phones and for other Macs work only while they can be seen.
    pub fn hide_code(&mut self) {
        self.hide_invitation();
        self.phones.code = None;
        if let Some(server) = &self.phones.server {
            server.end_code()
        }
    }
}

/// This Mac's name at home. Unlike its address it stays the same.
pub fn home() -> Option<String> {
    let answer = std::process::Command::new("/usr/sbin/scutil").args(["--get", "LocalHostName"]).output().ok()?;
    let name = String::from_utf8(answer.stdout).ok()?.trim().to_lowercase();
    (!name.is_empty()).then(|| format!("{name}.local"))
}

/// This Mac's address on Tailscale, if that is on.
pub fn tailscale() -> Option<Ipv4Addr> {
    let mut first = std::ptr::null_mut();
    // SAFETY: getifaddrs fills in a list that stays until freeifaddrs, and each address is read only
    // as the kind it says it is.
    unsafe {
        if libc::getifaddrs(&mut first) != 0 {
            return None;
        }
        let (mut at, mut found) = (first, None);
        while !at.is_null() {
            let address = (*at).ifa_addr;
            if !address.is_null() && i32::from((*address).sa_family) == libc::AF_INET {
                let v4 = Ipv4Addr::from(u32::from_be((*address.cast::<libc::sockaddr_in>()).sin_addr.s_addr));
                found = found.or(Some(v4).filter(|v4| is_tailscale(*v4)))
            }
            at = (*at).ifa_next
        }
        libc::freeifaddrs(first);
        found
    }
}

/// The code to scan, black on white in any theme.
fn picture(words: &str) -> Option<Pixels> {
    const DOT: usize = 8;
    let code = qrcode::QrCode::with_error_correction_level(words, qrcode::EcLevel::M).ok()?;
    let (width, dots) = (code.width(), code.to_colors());
    let side = (width + 4) * DOT;
    let rgba = (0..side * side).flat_map(|at| {
        let (x, y) = (at % side / DOT, at / side / DOT);
        let inside = (2..width + 2).contains(&x) && (2..width + 2).contains(&y);
        let dark = inside && dots[(y - 2) * width + x - 2] == qrcode::Color::Dark;
        if dark { [0, 0, 0, 255] } else { [255; 4] }
    });
    Some(Pixels::from_rgba(side as u32, side as u32, rgba.collect::<Vec<u8>>()))
}

/// A code that leads nowhere, for pictures of the settings.
#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Desk {
    let phone = |name: &str| Phone { id: name.into(), name: name.into(), added: "2026-12-27T09:30:00Z".into(), key: String::new() };
    let url = format!("http://macbook.local:{PORT}/#{}", "0".repeat(64));
    Desk { on: true, phones: vec![phone("iPhone")], code: picture(&url).map(|picture| (url, picture)), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;
    use std::sync::OnceLock;

    /// Stands in for the computer-use helper, for the screen.
    fn fake_helper() -> (PathBuf, Arc<Mutex<Vec<Value>>>) {
        use std::os::unix::net::UnixListener;
        let socket = folder("try-screen").with_file_name("h.sock");
        std::fs::remove_file(&socket).ok();
        let listener = UnixListener::bind(&socket).unwrap();
        let told = Arc::new(Mutex::new(vec![]));
        let noted = told.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let noted = noted.clone();
                std::thread::spawn(move || {
                    let mut to = stream.try_clone().unwrap();
                    for line in BufReader::new(stream).lines().map_while(Result::ok) {
                        let asked: Value = serde_json::from_str(&line).unwrap();
                        let args = &asked["args"];
                        let data = match asked["cmd"].as_str().unwrap() {
                            "shot_display" => json!({"data": crate::computer::base64(SCREEN), "width": 64, "height": 40}),
                            "shot_window" => json!({"data": crate::computer::base64(SCREEN), "width": 64, "height": 40}),
                            "shot" => {
                                std::fs::write(args["out"].as_str().unwrap(), SCREEN).unwrap();
                                json!({"path": args["out"], "width": 64, "height": 40})
                            }
                            "remote_focus" => json!({"editable": true, "secure": false}),
                            "remote_cursor_shape" => json!({"ok": true, "id": "arrow", "png": crate::computer::base64(SCREEN), "width": 20, "height": 20, "hot_x": 2, "hot_y": 2, "scale": 1}),
                            "remote_scroll_info" => json!({"scroll": {"value": 0.3, "visible": 0.4}}),
                            "screen_windows" => json!({"windows": [{"id": 5, "app": "Notes", "title": "Shopping", "thumb": crate::computer::base64(SCREEN)}]}),
                            "remote_input" | "remote_cursor" | "lock_screen" => {
                                lock(&noted).push(json!({"cmd": asked["cmd"], "args": args}));
                                json!({"ok": true})
                            }
                            _ => json!({}),
                        };
                        writeln!(to, "{}", json!({"id": asked["id"], "ok": true, "data": data})).unwrap();
                    }
                });
            }
        });
        (socket, told)
    }

    /// A small blue picture, for a screen.
    const SCREEN: &[u8] = &[255, 216, 255, 224, 0, 16, 74, 70, 73, 70, 0, 1, 2, 0, 0, 1, 0, 1, 0, 0, 255, 254, 0, 16, 76, 97, 118, 99, 54, 51, 46, 50, 52, 46, 49, 48, 48, 0, 255, 219, 0, 67, 0, 8, 4, 4, 4, 4, 4, 5, 5, 5, 5, 5, 5, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 6, 7, 7, 7, 8, 8, 8, 7, 7, 7, 6, 6, 7, 7, 8, 8, 8, 8, 9, 9, 9, 8, 8, 8, 8, 9, 9, 10, 10, 10, 12, 12, 11, 11, 14, 14, 14, 17, 17, 20, 255, 196, 0, 77, 0, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 4, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 6, 7, 16, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 17, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 192, 0, 17, 8, 0, 40, 0, 64, 3, 1, 34, 0, 2, 17, 0, 3, 17, 0, 255, 218, 0, 12, 3, 1, 0, 2, 17, 3, 17, 0, 63, 0, 152, 6, 132, 148, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 255, 217];

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bots-phone-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder.join("phones.json")
    }

    /// Sends a request as a phone would, and gives back the status and the body.
    fn send(port: u16, first: &str, body: &str) -> (String, String) {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        write!(stream, "{first} HTTP/1.1\r\nHost: x\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut all = String::new();
        stream.read_to_string(&mut all).unwrap();
        let (head, body) = all.split_once("\r\n\r\n").unwrap();
        (head[9..12].to_owned(), body.to_owned())
    }

    fn letter(who: &str, key: &str, asked: &Value) -> String {
        json!({"who": who, "sealed": seal(key, &format!("ask {who}"), asked.to_string().as_bytes()).unwrap()}).to_string()
    }

    /// Sends a sealed request and opens the answer.
    fn ask(port: u16, who: &str, key: &str, asked: Value) -> Option<Value> {
        let letter = letter(who, key, &asked);
        let (status, body) = send(port, "POST /ask", &letter);
        if status != "200" {
            return None;
        }
        let sealed: Letter = serde_json::from_str(&letter).unwrap();
        serde_json::from_slice(&unseal(key, &format!("answer {}", &sealed.sealed[..48]), &body).unwrap()).ok()
    }

    #[test]
    fn a_seal_holds() {
        let (key, other) = (new_key(), new_key());
        let sealed = seal(&key, "ask a", b"hello").unwrap();
        assert_eq!(unseal(&key, "ask a", &sealed).unwrap(), b"hello");
        assert!(unseal(&other, "ask a", &sealed).is_none() && unseal(&key, "ask b", &sealed).is_none());
        let changed = format!("{}{}", &sealed[..sealed.len() - 1], if sealed.ends_with('0') { '1' } else { '0' });
        for bad in [changed.as_str(), &sealed[..60], "", "zz", "é"] {
            assert!(unseal(&key, "ask a", bad).is_none(), "{bad}")
        }
    }

    #[test]
    fn only_phones_that_scanned_the_code_get_in() {
        let file = folder("in");
        let server = Arc::new(Server::new(file.clone(), Box::new(|asked| Ok(asked["do"].clone()))));
        let port = server.listen(0).unwrap();
        assert!(send(port, "GET /", "").1.contains("<title>Mochis</title>"));
        assert_eq!((send(port, "GET /../secret", "").0, send(port, "POST /ask", "{}").0), ("404".into(), "403".into()));

        // Without a code on screen nobody gets in, and each code works once.
        let hello = json!({"name": "iPhone\n"});
        assert!(ask(port, "new", &new_key(), hello.clone()).is_none());
        let old = server.new_code();
        let code = server.new_code();
        assert!(ask(port, "new", &old, hello.clone()).is_none());
        let mine = ask(port, "new", &code, hello.clone()).unwrap()["ok"].clone();
        assert!(ask(port, "new", &code, hello).is_none());
        let (id, key) = (mine["id"].as_str().unwrap(), mine["key"].as_str().unwrap());
        assert_eq!(server.saved().phones[0].name, "iPhone");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);

        // The first answer names this run. After that each request needs a higher number.
        let run = ask(port, id, key, json!({"do": "look", "number": 1})).unwrap()["run"].clone();
        assert_eq!(run, server.run.as_str());
        let look = json!({"do": "look", "run": run, "number": 5});
        let copied = letter(id, key, &look);
        assert_eq!(send(port, "POST /ask", &copied).0, "200");
        // A copy does nothing, and only the phone itself can read why.
        let (status, again) = send(port, "POST /ask", &copied);
        assert!(status == "200" && !again.contains("seen"));
        assert_eq!(ask(port, id, key, json!({"do": "look", "run": run, "number": 4})), Some(json!({"seen": 5})));
        assert_eq!(ask(port, id, key, json!({"do": "look", "run": run, "number": 6})), Some(json!({"ok": "look"})));
        assert!(ask(port, id, &new_key(), json!({"do": "look", "run": run, "number": 7})).is_none());

        // One that is removed while its question waits isn't answered.
        let (waits, goes) = (new_key(), Arc::new(OnceLock::<Arc<Server>>::new()));
        let held = goes.clone();
        let late = Arc::new(Server::new(file.with_file_name("late.json"), Box::new(move |_| {
            held.get().unwrap().save(|saved| saved.phones.clear())?;
            Ok(json!("a secret"))
        })));
        goes.set(late.clone()).ok();
        late.save(|saved| saved.phones.push(Phone { id: "p".into(), name: "p".into(), added: String::new(), key: waits.clone() })).unwrap();
        let there = late.listen(0).unwrap();
        assert!(ask(there, "p", &waits, json!({"do": "look", "run": late.run, "number": 1})).is_none());
        late.close(there);

        // One that waits when phones are turned off hears nothing, and isn't told it was removed.
        let (waits, goes) = (new_key(), Arc::new(OnceLock::<(Arc<Server>, u16)>::new()));
        let held = goes.clone();
        let off = Arc::new(Server::new(file.with_file_name("off.json"), Box::new(move |asked| {
            if asked["do"] == "look" {
                let (server, port) = held.wait();
                server.close(*port);
            }
            Ok(json!("a secret"))
        })));
        off.save(|saved| saved.phones.push(Phone { id: "p".into(), name: "p".into(), added: String::new(), key: waits.clone() })).unwrap();
        let there = off.listen(0).unwrap();
        goes.set((off.clone(), there)).ok();
        let mut line = TcpStream::connect((Ipv4Addr::LOCALHOST, there)).unwrap();
        let words = letter("p", &waits, &json!({"do": "look", "run": off.run, "number": 1}));
        write!(line, "POST /ask HTTP/1.1\r\nContent-Length: {}\r\n\r\n{words}", words.len()).unwrap();
        let mut heard = vec![];
        line.read_to_end(&mut heard).ok();
        assert!(heard.is_empty(), "{}", String::from_utf8_lossy(&heard));

        // It is still known after a restart, until it is removed.
        let again = Server::new(file.clone(), Box::new(|_| Ok(Value::Null)));
        assert_eq!(again.saved(), server.saved());
        server.save(|saved| saved.phones.clear()).unwrap();
        assert!(ask(port, id, key, json!({"do": "look", "run": run, "number": 8})).is_none());
        server.close(port);
        std::thread::sleep(Duration::from_millis(200));
        assert!(TcpStream::connect((Ipv4Addr::LOCALHOST, port)).is_err());
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap()
    }

    #[test]
    fn only_near_addresses_count() {
        for (address, near) in [("192.168.1.4", true), ("10.0.0.9", true), ("127.0.0.1", true), ("100.100.3.2", true), ("100.128.0.1", false), ("8.8.8.8", false), ("172.32.0.1", false)] {
            assert_eq!(is_near(address.parse().unwrap()), near, "{address}")
        }
    }

    #[test]
    fn a_phone_sees_what_the_sidebar_shows() {
        for (scene, set) in preview::SCENES {
            let mut s = State::new();
            set(&mut s);
            let Ok(Next::Done(look)) = s.phone_asks(&json!({"do": "look"})) else { panic!("{scene}") };
            assert_eq!(look["chats"].as_array().unwrap().len(), s.roster().len(), "{scene}");
        }
    }

    #[test]
    fn a_phone_answers_only_what_is_asked() {
        let mut s = State::new();
        preview::chat(&mut s);
        let bot = s.bots[0].id.clone();
        s.approvals = vec![serde_json::from_value(json!({"requestId": 7, "agentId": bot, "kind": "command", "command": "ls"})).unwrap()];
        let Ok(Next::Done(look)) = s.phone_asks(&json!({"do": "look"})) else { panic!() };
        let chat = look["chats"].as_array().unwrap().iter().find(|c| c["id"] == *bot).unwrap();
        assert_eq!((&chat["asks"][0]["request"], &chat["asks"][0]["what"]), (&json!(7), &json!("ls")));
        assert!(s.phone_asks(&json!({"do": "decide", "request": 8, "allow": true})).is_err());
        assert!(s.phone_asks(&json!({"do": "decide", "request": 7})).is_err());
        assert!(s.sent.is_empty());
        assert!(s.phone_asks(&json!({"do": "decide", "request": 7, "allow": false})).is_ok());
        assert_eq!(s.sent[0].2, json!({"requestId": 7, "decision": "decline"}));
        // A new bot can't be sent anything until its limits hold, from here either.
        s.settling.insert(bot.clone());
        let refused = s.phone_asks(&json!({"do": "send", "chat": bot, "text": "hi"})).err().unwrap().to_string();
        assert!(refused.contains("isn't ready"), "{refused}");
        assert!(s.phone_asks(&json!({"do": "send", "chat": "nobody", "text": "hi"})).is_err());
        assert!(s.phone_asks(&json!({"do": "format-the-disk"})).is_err());
    }

    /// Serves the page with the sample chats for a minute, to try it in a browser.
    #[test]
    #[ignore]
    fn try_the_page() {
        type Asked = (Value, mpsc::Sender<Result<Value>>);
        let (give, take) = mpsc::channel::<Asked>();
        std::thread::spawn(move || {
            let mut s = State::new();
            preview::SCENES.iter().find(|(name, _)| *name == "question").unwrap().1(&mut s);
            let bot = s.bots[1].id.clone();
            s.approvals = vec![serde_json::from_value(json!({"requestId": 7, "agentId": bot, "kind": "command", "command": "rm -rf build && npm run build", "cwd": "~/site", "reason": "The last build has old pictures in it"})).unwrap()];
            let mut said: Vec<Value> = s.page.messages.iter().filter_map(|m| message(m, &m.id, "")).collect();
            // The screen is shared, with a helper that answers as the real one does, and notes what it was told.
            s.prefs.phone_screen = true;
            let (socket, touches) = fake_helper();
            s.computer.helper = Some(crate::computer::Helper::new(socket));
            for (asked, answer) in take {
                let word = asked["do"].as_str().unwrap_or_default().to_owned();
                let reply = match word.as_str() {
                    "read" => Ok(json!(said)),
                    "seen" => Ok(Value::Null),
                    "touches" => Ok(json!(*lock(&touches))),
                    "send" => {
                        said.push(json!({"id": "new", "mine": true, "by": "", "text": asked["text"], "at": chrono::Utc::now().to_rfc3339(), "asked": null, "files": []}));
                        said.push(json!({"id": "back", "mine": false, "by": "", "text": "Got it: **bold**, `code`, <img src=x onerror=boom()>\n```sh\nls -la\n```\n[a link](https://example.com)", "at": chrono::Utc::now().to_rfc3339(), "asked": null, "files": []}));
                        Ok(Value::Null)
                    }
                    _ => s.phone_asks(&asked).map(|next| if let Next::Done(done) = next { done } else { Value::Null }),
                };
                match word.as_str() {
                    "decide" => s.approvals.clear(),
                    "answer" if reply.is_ok() => s.prompts.clear(),
                    _ => {}
                }
                answer.send(reply).ok();
            }
        });
        let file = folder("try");
        let (give, bell) = (Mutex::new(give), Bell::default());
        let sync = Following::new(bell.clone());
        let server = Arc::new(Server::new(file, Box::new(move |asked| {
            let act = |asked| {
                let (tell, told) = mpsc::channel();
                lock(&give).send((asked, tell))?;
                told.recv()?
            };
            if asked["do"] == "follow" {
                return sync.follow(&asked, |chat| look(chat, act), |chat| act(json!({"do": "seen", "chat": chat})).map(|_| ()));
            }
            if asked["do"] == "let-go" {
                sync.let_go(asked["who"].as_str().unwrap());
                return Ok(Value::Null);
            }
            let done = act(asked);
            bell.ring();
            done
        })));
        let port = server.listen(0).unwrap();
        println!("PAGE http://127.0.0.1:{port}/#{}", server.new_code());
        std::thread::sleep(Duration::from_secs(40));
        server.saved().phones.iter().for_each(|p| server.remove(&p.id).unwrap());
        std::thread::sleep(Duration::from_secs(8));
    }
}
