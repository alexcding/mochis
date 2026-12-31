//! Several Macs, one set of bots. One Mac, the gateway, runs the engine and does all the work: the
//! tools, the browser, the files. The others show the same window over a link to it, and run nothing.
//!
//! Each connection of the link is sealed with a key that only the two Macs have. The first key comes
//! from a code that the gateway shows and that works once. It gets the other Mac a key of its own.
use crate::api::{Api, encode};
use crate::keep::Kept;
use crate::moving::Moved;
use crate::phone::{hex, home, is_near, tailscale, unhex};
use crate::shared::{self, Landing, Report, Stamp, Trees};
use crate::state::{File, Link, State, files};
use crate::types::Bot;
use anyhow::{Context, Result, anyhow, bail, ensure};
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, rand_core::RngCore};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Local};
use rune::{TextEdit, Tx};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// Where the gateway listens. The other Macs remember it, so it stays the same.
const PORT: u16 = 47825;
/// The most connections at once. A window keeps a handful open.
const CROWD: usize = 128;
/// The time to reach the gateway, and for a new connection to say what it wants.
/// How often a Mac asks the gateway for its sidebar.
const LAYOUT_EVERY: Duration = Duration::from_secs(3);
const PATIENCE: Duration = Duration::from_secs(6);
/// How often a quiet connection shows that it is still there, and how long it may stay silent.
const BEAT: Duration = Duration::from_secs(5);
const SILENCE: Duration = Duration::from_secs(16);
/// The most bytes in one sealed piece.
const PIECE: usize = 32 << 10;
/// The largest answer that isn't a file.
const LARGEST: usize = 16 << 20;
/// The letters of a code. None of them look alike.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Who calls with the code and not with a key of its own.
const NOBODY: [u8; 16] = [0; 16];
/// How many removed Macs can still be told.
const REMEMBERED: usize = 100;

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    OsRng.fill_bytes(&mut bytes);
    bytes
}

// What is kept

/// A Mac that may use this one's bots.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mac {
    pub id: String,
    pub name: String,
    pub added: String,
    key: String,
    /// Which Mac it is, however often it connects.
    #[serde(default)]
    machine: String,
}

/// The Mac whose bots this one uses, and the ways to reach it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Gateway {
    pub name: String,
    places: Vec<String>,
    pub id: String,
    key: String,
}

/// What is kept between runs. It holds keys, so only the user may read the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub on: bool,
    pub macs: Vec<Mac>,
    pub gateway: Option<Gateway>,
    /// The bots and groups that this Mac had when another one took over. They work again if it goes back to
    /// its own, and are out of date once it takes over itself.
    old: Vec<String>,
    /// Bots and groups to delete as soon as this Mac's engine runs.
    pub strays: Vec<String>,
    /// Macs that were removed. They are told so, with their own key, so nobody else can say it.
    removed: Vec<Mac>,
    /// What this Mac is known by, whatever its name is.
    machine: String,
    /// The routines of the bots that moved away still have to be paused.
    pause: bool,
}

impl Saved {
    fn read(file: &Path) -> Self {
        std::fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    pub fn waits_to_pause(&self) -> bool {
        self.pause
    }

    fn write(&self, file: &Path) -> Result<()> {
        if let Some(folder) = file.parent() {
            std::fs::create_dir_all(folder)?
        }
        let new = file.with_extension("new");
        // A file left behind keeps its old rights, so it can't be written over.
        std::fs::remove_file(&new).ok();
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        out.write_all(&serde_json::to_vec_pretty(self)?)?;
        Ok(std::fs::rename(new, file)?)
    }
}

// The code

/// A code of 128 random bits, in groups of four or five letters.
fn new_code() -> String {
    let letters: Vec<u8> = random::<26>().iter().map(|b| LETTERS[usize::from(b % 32)]).collect();
    letters.chunks(5).map(|part| String::from_utf8_lossy(part).into_owned()).collect::<Vec<_>>().join("-")
}

/// The key that a code stands for, however it was typed.
fn key_of(code: &str) -> [u8; 32] {
    let plain = code.chars().filter(char::is_ascii_alphanumeric).map(|c| match c.to_ascii_uppercase() {
        'O' => '0',
        'I' | 'L' => '1',
        c => c,
    });
    Sha256::digest(format!("mochis code {}", plain.collect::<String>())).into()
}

/// What the other Mac is given: a code, and where to use it.
fn invitation(code: &str, places: &[String]) -> String {
    format!("{code}@{}", places.join(","))
}

fn read_invitation(text: &str) -> Option<(String, Vec<String>)> {
    let (code, places) = text.trim().split_once('@')?;
    let fits = |c: char| c.is_ascii_alphanumeric() || ".-:".contains(c);
    let places: Vec<String> = places.split(',').map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect();
    let good = code.chars().filter(char::is_ascii_alphanumeric).count() == 26 && !places.is_empty() && places.len() <= 4;
    (good && places.iter().all(|p| p.chars().all(fits))).then(|| (code.to_owned(), places))
}

// The sealed connection

/// What a piece is: a part of what is sent, the end of it, or a sign of life.
const DATA: u8 = 0;
const END: u8 = 1;
const ALIVE: u8 = 2;

/// Seals or opens one direction. A piece that is missing, repeated or out of order doesn't open.
struct Way {
    cipher: XChaCha20Poly1305,
    count: u64,
}

impl Way {
    fn new(name: &str, key: &[u8; 32], hello: &[u8]) -> Self {
        let key = Sha256::new().chain_update(name).chain_update(key).chain_update(hello).finalize();
        Self { cipher: XChaCha20Poly1305::new(Key::from_slice(&key)), count: 0 }
    }

    fn nonce(&mut self) -> XNonce {
        let mut nonce = [0; 24];
        nonce[..8].copy_from_slice(&self.count.to_le_bytes());
        self.count += 1;
        nonce.into()
    }
}

struct Out(Mutex<(Way, TcpStream)>);

impl Out {
    fn piece(&self, kind: u8, bytes: &[u8]) -> Result<()> {
        let mut held = lock(&self.0);
        let (way, stream) = &mut *held;
        let nonce = way.nonce();
        let sealed = way.cipher.encrypt(&nonce, [&[kind], bytes].concat().as_slice()).map_err(|_| anyhow!("Couldn't seal"))?;
        // The length and the piece go out as one, so a small one isn't held back.
        Ok(stream.write_all(&[&(sealed.len() as u32).to_be_bytes(), sealed.as_slice()].concat())?)
    }

    fn all(&self, bytes: &[u8]) -> Result<()> {
        bytes.chunks(PIECE).try_for_each(|part| self.piece(DATA, part))
    }

    fn say(&self, words: &Value) -> Result<()> {
        self.all(words.to_string().as_bytes())?;
        self.piece(END, &[])
    }

    /// Lets the other side read what was sent, and then see that this is over.
    fn close(&self) {
        lock(&self.0).1.shutdown(Shutdown::Write).ok();
    }
}

struct In(Way, TcpStream);

impl In {
    /// The next piece that isn't a sign of life. None is the end.
    fn piece(&mut self) -> Result<Option<Vec<u8>>> {
        loop {
            let mut length = [0; 4];
            self.1.read_exact(&mut length)?;
            let length = u32::from_be_bytes(length) as usize;
            ensure!((17..=PIECE + 17).contains(&length), "Not a piece");
            let mut sealed = vec![0; length];
            self.1.read_exact(&mut sealed)?;
            let nonce = self.0.nonce();
            let mut open = self.0.cipher.decrypt(&nonce, sealed.as_slice()).map_err(|_| anyhow!("Not from the other Mac"))?;
            match open.remove(0) {
                DATA => return Ok(Some(open)),
                END => return Ok(None),
                _ => {}
            }
        }
    }

    fn words(&mut self) -> Result<Value> {
        let mut all = vec![];
        while let Some(part) = self.piece()? {
            all.extend(part);
            ensure!(all.len() <= LARGEST, "Too long");
        }
        Ok(serde_json::from_slice(&all)?)
    }
}

/// Both directions of a connection whose hellos have been exchanged. Each side's part of the hello is
/// new every time, so a copied connection is of no use.
fn sealed(stream: TcpStream, key: &[u8; 32], hello: &[u8], gateway: bool) -> Result<(In, Out)> {
    let (to, from) = (Way::new("mochis to gateway", key, hello), Way::new("mochis from gateway", key, hello));
    let (read, write) = if gateway { (to, from) } else { (from, to) };
    Ok((In(read, stream.try_clone()?), Out(Mutex::new((write, stream)))))
}

/// One message of a screen session: what it says, and the picture it carries, if any.
fn tell(to: &Out, header: &Value, carried: &[u8]) -> Result<()> {
    let header = header.to_string();
    to.all(&[&(header.len() as u32).to_be_bytes(), header.as_bytes(), carried].concat())?;
    to.piece(END, &[])
}

fn hear(from: &mut In, largest: usize) -> Result<(Value, Vec<u8>)> {
    let mut all = vec![];
    while let Some(part) = from.piece()? {
        all.extend(part);
        ensure!(all.len() <= largest, "Too long");
    }
    // A plain answer, such as an older gateway's that doesn't know the request, or one saying this Mac was
    // removed. A message's length never starts with "{".
    if all.first() == Some(&b'{') {
        heard(serde_json::from_slice(&all)?)?;
        bail!("The gateway didn't show its screen.")
    }
    let length = u32::from_be_bytes(all.get(..4).context("Too short")?.try_into()?) as usize;
    let header = serde_json::from_slice(all.get(4..4 + length).context("Too short")?)?;
    Ok((header, all.split_off(4 + length)))
}

/// What came in, from a thread of its own, so that waiting for it takes only a moment.
fn hearing(mut from: In, largest: usize) -> Receiver<Result<(Value, Vec<u8>)>> {
    let (give, take) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        loop {
            let next = hear(&mut from, largest);
            let failed = next.is_err();
            if give.send(next).is_err() || failed {
                break;
            }
        }
    });
    take
}

/// The gateway's end of another Mac's look at its screen.
struct Looking(Receiver<Result<(Value, Vec<u8>)>>, Out);

impl crate::screen::Link for Looking {
    fn hear(&mut self) -> Result<Option<Value>> {
        match self.0.recv_timeout(Duration::from_millis(15)) {
            Ok(said) => Ok(Some(said?.0)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => bail!("Gone"),
        }
    }

    fn tell(&mut self, header: Value, carried: &[u8]) -> Result<()> {
        tell(&self.1, &header, carried)
    }
}

/// The gateway's screen, live, on this Mac: what it sends, and a way to send it touches and keys.
pub struct Screen {
    pub heard: Receiver<Result<(Value, Vec<u8>)>>,
    to: Out,
}

impl Screen {
    pub fn say(&self, words: Value) -> Result<()> {
        tell(&self.to, &words, &[])
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        tell(&self.to, &json!({"type": "leave"}), &[]).ok();
        self.to.close();
    }
}

/// Carries bytes both ways between a plain connection on this Mac and a sealed one, until one ends.
fn carry(mut plain: TcpStream, mut from: In, to: Out) -> Result<()> {
    plain.set_nodelay(true)?;
    plain.set_read_timeout(Some(BEAT))?;
    plain.set_write_timeout(Some(SILENCE))?;
    let mut inside = plain.try_clone()?;
    std::thread::spawn(move || {
        let mut part = vec![0; PIECE];
        loop {
            let sent = match inside.read(&mut part) {
                Ok(0) => break,
                Ok(count) => to.piece(DATA, &part[..count]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => to.piece(ALIVE, &[]),
                Err(_) => break,
            };
            if sent.is_err() {
                break;
            }
        }
        to.piece(END, &[]).ok();
        to.close();
    });
    let result = (|| {
        while let Some(part) = from.piece()? {
            plain.write_all(&part)?
        }
        Ok(())
    })();
    // This also ends the other direction.
    plain.shutdown(Shutdown::Both).ok();
    result
}

/// The connections that are open, and whose they are, so that they can be cut.
#[derive(Default)]
struct Calls(Mutex<(u64, Vec<(u64, String, TcpStream)>)>);

impl Calls {
    fn add(&self, who: &str, call: &TcpStream) -> Result<u64> {
        let call = call.try_clone()?;
        let mut held = lock(&self.0);
        held.0 += 1;
        let number = held.0;
        held.1.push((number, who.to_owned(), call));
        Ok(number)
    }

    fn end(&self, number: u64) {
        lock(&self.0).1.retain(|(n, ..)| *n != number)
    }

    fn cut(&self, whose: impl Fn(&str) -> bool) {
        for (_, _, call) in lock(&self.0).1.iter().filter(|(_, who, _)| whose(who)) {
            call.shutdown(Shutdown::Both).ok();
        }
    }
}

// The gateway

pub struct Server {
    file: PathBuf,
    saved: Mutex<Saved>,
    code: Mutex<Option<String>>,
    /// The engine, while it runs.
    engine: Mutex<Option<Api>>,
    name: String,
    open: AtomicBool,
    crowd: AtomicUsize,
    calls: Calls,
    /// Called when the list of Macs has changed.
    changed: Box<dyn Fn() + Send + Sync>,
    window: Mutex<Option<rune::AppHandle<State>>>,
    place: Option<(u16, String)>,
    /// The Mac that copies everything now. The others wait.
    holding: Mutex<Option<String>>,
    /// The sidebar as this Mac's window has it, for the other Macs.
    layout: Mutex<crate::prefs::Layout>,
}

/// The window takes nothing new while this is held.
struct Held<'a>(&'a Server);

impl Drop for Held<'_> {
    fn drop(&mut self) {
        *lock(&self.0.holding) = None;
        self.0.window(|s| s.macs.leaving = None).ok();
    }
}

/// What the window of a gateway knows while its bots are moved away.
pub struct Leaving {
    /// The Mac that takes over.
    pub name: String,
    /// Whether something has changed since.
    pub changed: bool,
}

impl Server {
    fn port(&self) -> u16 {
        self.place.as_ref().map_or(PORT, |(port, _)| *port)
    }

    /// How other Macs get here.
    fn places(&self) -> Vec<String> {
        match &self.place {
            Some((_, place)) => vec![place.clone()],
            None => home().into_iter().chain(tailscale().map(|v4| v4.to_string())).collect(),
        }
    }

    /// Does something in the window, and waits for it.
    fn window<T: Send + 'static>(&self, act: impl FnOnce(&mut State) -> T + Send + 'static) -> Result<T> {
        let app = lock(&self.window).clone().context("It has no window")?;
        let (send, get) = std::sync::mpsc::channel();
        app.update(move |s: &mut State, tx: &mut Tx| {
            send.send(act(s)).ok();
            tx.instant()
        });
        get.recv_timeout(Duration::from_secs(10)).context("Its window is busy")
    }

    /// The same, but once this has given up, it doesn't happen later either.
    fn window_or_never<T: Send + 'static>(&self, act: impl FnOnce(&mut State) -> T + Send + 'static) -> Result<T> {
        let app = lock(&self.window).clone().context("It has no window")?;
        let (act, wait) = or_never(act);
        app.update(move |s: &mut State, tx: &mut Tx| {
            act(s);
            tx.instant()
        });
        wait(Duration::from_secs(10)).context("Its window is busy")
    }

    /// Holds still while another Mac copies everything, and then goes over to it.
    fn hand_over(&self, id: &str, name: String, mut from: In, to: &Out) -> Result<()> {
        let held = self.window_or_never(move |s| s.start_leaving(name)).and_then(|answer| answer.map_err(|why| anyhow!(why)));
        let rules = match held {
            Ok(rules) => rules,
            Err(e) => return to.say(&said(Err(e))),
        };
        let held = Held(self);
        // Nobody else changes anything now.
        *lock(&self.holding) = Some(id.to_owned());
        self.calls.cut(|who| who != id);
        to.say(&said(Ok(json!({"rules": rules, "home": std::env::var("HOME").unwrap_or_default()}))))?;
        // The other Mac says when it has everything. If it goes away before that, nothing has happened.
        let asked = from.words()?;
        let done = self.window(|s| s.may_leave()).and_then(|answer| answer.map_err(|why| anyhow!(why))).and_then(|()| {
            let gateway = Gateway::join(asked["code"].as_str().unwrap_or_default(), &self.name, &self.machine()?)?;
            // Joining took a moment.
            self.window(|s| s.may_leave())?.map_err(|why| anyhow!(why))?;
            // All of it before the answer, so this Mac is no gateway any more even if Mochis quits right after.
            // The Macs that came here belong to the new gateway, which lets them in anew.
            self.save(|saved| {
                saved.old = asked["had"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_owned)).collect();
                (saved.on, saved.gateway, saved.pause) = (false, Some(gateway.clone()), true);
                saved.macs.clear()
            })?;
            Ok((gateway, serde_json::from_value(asked["moved"].clone()).unwrap_or_default()))
        });
        match done {
            Ok((gateway, moved)) => {
                to.say(&said(Ok(Value::Null))).ok();
                to.close();
                // The answer has to get out before every connection is cut.
                std::thread::sleep(Duration::from_millis(300));
                // These bots are out of date now. If this Mac ever runs them again, nothing starts by itself.
                // If it fails, that happens as soon as they run again.
                if let Err(e) = self.engine().and_then(|api| self.pause_old(&api)) {
                    eprintln!("Couldn't pause the routines yet. {e:#}")
                }
                self.window(move |s| s.leave(gateway, &moved))?;
                std::mem::drop(held);
                Ok(())
            }
            Err(e) => to.say(&said(Err(e))),
        }
    }

    /// Pauses the routines of bots that moved to another Mac, if that is still to do.
    pub fn pause_old(&self, api: &Api) -> Result<()> {
        if self.saved().pause {
            pause_routines(api)?;
            self.save(|saved| saved.pause = false)?
        }
        Ok(())
    }

    /// Lets the old gateway in, which `ask` tells the way. From then on this Mac is the gateway, with the bots
    /// that `came`. Says whether that could be saved: there is no way back, so it is no failure.
    pub fn offer(self: &Arc<Self>, came: &[String], ask: impl FnOnce(&str, &dyn Fn() -> bool) -> Result<()>) -> Result<bool> {
        let (port, places) = (self.port(), self.places());
        ensure!(!places.is_empty(), "This Mac isn't on a network");
        self.listen(port)?;
        let code = new_code();
        *lock(&self.code) = Some(code.clone());
        let known = self.saved().macs;
        let result = ask(&invitation(&code, &places), &|| self.saved().macs.iter().any(|m| known.iter().all(|k| k.id != m.id)));
        *lock(&self.code) = None;
        if result.is_err() {
            self.close(port);
            self.save(|saved| saved.macs = known.clone()).ok();
        }
        // At once, as both would look for each other if Mochis quit now.
        result.map(|()| self.arrive(came, &known))
    }

    /// Remembers bots that came here but don't work here yet.
    pub fn note_strays(&self, ids: &[String]) -> Result<()> {
        self.save(|saved| saved.strays.extend(ids.iter().cloned()))
    }

    /// Some of the strays were deleted, except for those that are `left`.
    pub fn swept(&self, ids: &[String], left: &[String]) -> Result<()> {
        self.save(|saved| saved.strays.retain(|id| !ids.contains(id) || left.contains(id)))
    }

    /// This Mac is the gateway from now on. What came works, and what it had before it last left is older.
    /// So are the Macs it knew then: `known` ones have to be added again.
    fn arrive(self: &Arc<Self>, came: &[String], known: &[Mac]) -> bool {
        let change = |saved: &mut Saved| {
            (saved.on, saved.gateway, saved.pause) = (true, None, false);
            saved.macs.retain(|m| known.iter().all(|k| k.id != m.id));
            saved.strays.retain(|id| !came.contains(id));
            let old = std::mem::take(&mut saved.old);
            saved.strays.extend(old)
        };
        let done = self.save(change).is_ok();
        if !done {
            change(&mut lock(&self.saved));
            let server = Arc::downgrade(self);
            std::thread::spawn(move || {
                while server.upgrade().is_some_and(|server| server.save(|_| ()).is_err()) {
                    std::thread::sleep(Duration::from_secs(3))
                }
            });
        }
        done
    }

    fn machine(&self) -> Result<String> {
        if self.saved().machine.is_empty() {
            self.save(|saved| saved.machine = hex(&random::<16>()))?
        }
        Ok(self.saved().machine)
    }
}

/// Something to do elsewhere, and how to wait for it. It is done in time, or never.
fn or_never<S, T: Send>(act: impl FnOnce(&mut S) -> T + Send) -> (impl FnOnce(&mut S) + Send, impl FnOnce(Duration) -> Option<T>) {
    let (send, get) = std::sync::mpsc::channel();
    let late = Arc::new(Mutex::new(false));
    let gave_up = late.clone();
    let act = move |s: &mut S| {
        let late = lock(&late);
        if !*late {
            send.send(act(s)).ok();
        }
    };
    let wait = move |patience| {
        get.recv_timeout(patience).ok().or_else(|| {
            // It may have begun just now.
            let mut late = lock(&gave_up);
            *late = true;
            get.try_recv().ok()
        })
    };
    (act, wait)
}

fn pause_routines(api: &Api) -> Result<()> {
    let bots = api.get::<Vec<Bot>>("/v1/agents")?.into_iter().map(|b| ("agent", b.id));
    let groups = api.get::<Vec<crate::types::Channel>>("/v1/channels")?.into_iter().map(|c| ("channel", c.id));
    let mut failed = None;
    // One that can't be paused doesn't keep the others going.
    for (kind, id) in bots.chain(groups) {
        if let Err(e) = pause_all_of(api, kind, &id) {
            failed = Some(e)
        }
    }
    failed.map_or(Ok(()), Err)
}

pub fn pause_all_of(api: &Api, kind: &str, id: &str) -> Result<()> {
    let ids = |all: &[Value]| all.iter().filter(|r| r["active"] == true).filter_map(|r| r["id"].as_str().map(str::to_owned)).collect::<Vec<_>>();
    let of = format!("/v1/agents/{}/routines", encode(id));
    let all: Vec<Value> = if kind == "agent" { api.get(&of)? } else { api.post("/v1/channels/routines", json!({"channelId": id}))? };
    for routine in ids(&all) {
        if kind == "agent" {
            api.send("PATCH", &format!("{of}/{}", encode(&routine)), Some(json!({"active": false})))?
        } else {
            api.send("POST", "/v1/channels/routines/update", Some(json!({"channelId": id, "routineId": routine, "active": false})))?
        }
    }
    // Those that run a single time are in a list of their own.
    let owner = json!({"kind": kind, "id": id});
    let once: Value = api.post("/v1/routines-once/list", json!({"owner": owner}))?;
    for routine in ids(once["routines"].as_array().map_or(&[], Vec::as_slice)) {
        api.send("POST", "/v1/routines-once/update", Some(json!({"owner": owner, "id": routine, "active": false})))?
    }
    Ok(())
}

/// Another address than the usual one. Two on one Mac, as in a test, can't share a port.
fn own_place() -> Option<(u16, String)> {
    let place = std::env::var("MOCHIS_MACS_PLACE").ok()?;
    Some((place.rsplit_once(':')?.1.parse().ok()?, place))
}

impl Server {
    pub fn new(file: PathBuf, name: String, changed: Box<dyn Fn() + Send + Sync>) -> Self {
        Self {
            saved: Mutex::new(Saved::read(&file)),
            file,
            code: Mutex::default(),
            engine: Mutex::default(),
            name,
            open: AtomicBool::new(false),
            crowd: AtomicUsize::new(0),
            calls: Calls::default(),
            changed,
            window: Mutex::default(),
            place: own_place(),
            holding: Mutex::default(),
            layout: Mutex::default(),
        }
    }

    /// Keeps what the other Macs are told about the sidebar up to date.
    pub fn set_layout(&self, layout: crate::prefs::Layout) {
        *lock(&self.layout) = layout
    }

    pub fn saved(&self) -> Saved {
        lock(&self.saved).clone()
    }

    fn save(&self, change: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut saved = lock(&self.saved);
        let mut new = saved.clone();
        change(&mut new);
        new.write(&self.file).context("Couldn't save the list of Macs")?;
        *saved = new;
        Ok(())
    }

    fn listen(self: &Arc<Self>, port: u16) -> Result<u16> {
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port)).context("Another app uses its place on this Mac")?;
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

    fn close(&self, port: u16) {
        self.open.store(false, Ordering::SeqCst);
        *lock(&self.code) = None;
        self.calls.cut(|_| true);
        // The listener is waiting for a caller, so call it.
        TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(1)).ok();
    }

    fn remove(&self, id: &str) -> Result<()> {
        self.save(|saved| {
            let gone: Vec<Mac> = saved.macs.extract_if(.., |m| m.id == id).collect();
            saved.removed.extend(gone);
            let spare = saved.removed.len().saturating_sub(REMEMBERED);
            saved.removed.drain(..spare);
        })?;
        self.calls.cut(|whose| whose == id);
        Ok(())
    }

    fn key(&self, who: &[u8; 16]) -> Option<(String, [u8; 32])> {
        if *who == NOBODY {
            return lock(&self.code).as_ref().map(|code| (String::new(), key_of(code)));
        }
        let id = hex(who);
        let saved = lock(&self.saved);
        let key = unhex(&saved.macs.iter().chain(&saved.removed).find(|m| m.id == id)?.key)?;
        Some((id, key.try_into().ok()?))
    }

    fn serve(&self, mut stream: TcpStream) -> Result<()> {
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.set_write_timeout(Some(SILENCE))?;
        let (mut hello, mine) = ([0; 80], random::<32>());
        stream.read_exact(&mut hello[..48])?;
        hello[48..].copy_from_slice(&mine);
        // It hears this much even without a key, so it can tell being removed from a Mac that is off.
        stream.write_all(&mine)?;
        let (id, key) = self.key(&hello[..16].try_into()?).context("Nobody we know")?;
        let call = stream.try_clone()?;
        let (mut from, to) = sealed(stream, &key, &hello, true)?;
        let asked = from.words()?;
        if id.is_empty() {
            let answer = self.join(&key, &asked);
            to.say(&said(answer))?;
            to.close();
            return Ok(());
        }
        if lock(&self.saved).removed.iter().any(|m| m.id == id) {
            to.say(&json!({"removed": true}))?;
            to.close();
            return Ok(());
        }
        if lock(&self.holding).as_ref().is_some_and(|mover| *mover != id) {
            to.say(&said(Err(anyhow!("Its bots are moving to another Mac"))))?;
            to.close();
            return Ok(());
        }
        let number = self.calls.add(&id, &call)?;
        call.set_read_timeout(Some(SILENCE))?;
        // It may have been removed, or everybody turned away, a moment ago.
        let still = self.open.load(Ordering::SeqCst) && lock(&self.saved).macs.iter().any(|m| m.id == id);
        let result = if still { self.answer(&id, &asked, from, to) } else { Err(anyhow!("Removed")) };
        self.calls.end(number);
        result
    }

    /// Gives a new Mac its key. Two can't use one code.
    fn join(&self, key: &[u8; 32], asked: &Value) -> Result<Value> {
        ensure!(asked["do"] == "join", "Not a request for a new Mac");
        lock(&self.code).take_if(|code| key_of(code) == *key).context("This code has been used. Get a new one.")?;
        let name: String = asked["name"].as_str().unwrap_or("Mac").chars().filter(|c| !c.is_control()).take(60).collect();
        let mac = Mac { id: hex(&random::<16>()), name, added: chrono::Utc::now().to_rfc3339(), key: hex(&random::<32>()), machine: asked["machine"].as_str().unwrap_or_default().to_owned() };
        self.save(|saved| {
            // One that connects again takes its own old place.
            saved.macs.retain(|m| m.machine.is_empty() || m.machine != mac.machine);
            saved.macs.push(mac.clone())
        })?;
        (self.changed)();
        Ok(json!({"id": mac.id, "key": mac.key, "name": self.name}))
    }

    fn engine(&self) -> Result<Api> {
        lock(&self.engine).clone().context("Its bots are still starting")
    }

    fn answer(&self, id: &str, asked: &Value, from: In, to: Out) -> Result<()> {
        let text = |name: &str| asked[name].as_str().unwrap_or_default().to_owned();
        match asked["do"].as_str() {
            Some("engine") => return carry(TcpStream::connect(self.engine()?.place()?)?, from, to),
            // The screen, while the user lets their other Macs see it.
            Some("screen") => {
                let app = lock(&self.window).clone().context("It has no window")?;
                // How long the other Mac stays connected after the screen closes there, as set here.
                let (send, get) = std::sync::mpsc::channel();
                app.update(move |s: &mut State, tx: &mut Tx| {
                    send.send(s.prefs.mac_screen_linger.max(3)).ok();
                    tx.instant()
                });
                let linger = get.recv_timeout(Duration::from_secs(10)).unwrap_or(3);
                let allowed = move || -> Result<PathBuf> {
                    let (send, get) = std::sync::mpsc::channel();
                    app.update(move |s: &mut State, tx: &mut Tx| {
                        send.send(s.mac_screen_socket()).ok();
                        tx.instant()
                    });
                    get.recv_timeout(Duration::from_secs(10)).context("Its window is busy")?
                };
                let mut link = Looking(hearing(from, 256 << 10), to);
                crate::screen::session(&mut link, &asked["hello"], linger, allowed);
                link.1.close();
                return Ok(());
            }
            Some("hello") => to.say(&said(self.engine().map(|api| json!({"name": self.name, "secret": api.secret()}))))?,
            Some("files") => to.say(&said(self.engine().and_then(|api| Ok(serde_json::to_value(files(&folder(&api, &text("bot"))?))?))))?,
            Some("file") => match self.engine().and_then(|api| find(&api, &text("bot"), &text("path"))) {
                Ok(mut file) => {
                    to.say(&json!({"ok": file.metadata()?.len()}))?;
                    let mut part = vec![0; PIECE];
                    loop {
                        match file.read(&mut part)? {
                            0 => break to.piece(END, &[])?,
                            count => to.piece(DATA, &part[..count])?,
                        }
                    }
                }
                Err(e) => to.say(&said(Err(e)))?,
            },
            Some("trees") => to.say(&said(self.engine().and_then(|api| {
                let trees = trees(&api)?;
                let digest = shared::digest(&trees);
                Ok(if asked["seen"] == digest { Value::Null } else { json!([digest, trees]) })
            })))?,
            Some("put") => {
                let was = asked["was"].as_str().map(str::to_owned);
                match self.engine().and_then(|api| Landing::new(&folder(&api, &text("bot"))?, &text("path"), was)) {
                    Ok(Some(mut new)) => {
                        to.say(&said(Ok(json!(true))))?;
                        let (mut from, mut result) = (from, Ok(()));
                        // The rest is heard out after a fault too, so that the other Mac gets the answer.
                        while let Some(part) = from.piece()? {
                            if result.is_ok() {
                                result = new.add(&part)
                            }
                        }
                        let done = result.and_then(|()| new.finish(asked["size"].as_u64().unwrap_or_default(), asked["runs"] == true));
                        to.say(&said(done.map(|stamp| json!(stamp))))?
                    }
                    ready => to.say(&said(ready.map(|_| json!(false))))?,
                }
            }
            Some("hold") => self.hand_over(id, text("name"), from, &to)?,
            Some("skill") => {
                let done = self.engine().and_then(|api| {
                    let (paths, workspace) = (crate::engine::Paths::new(), folder(&api, &text("bot"))?);
                    let files: Option<Vec<(String, Vec<u8>)>> = serde_json::from_value(asked["files"].clone()).ok().flatten();
                    match files {
                        Some(files) => crate::market::place_files(&paths.workspaces(), &workspace, &text("slug"), Some(&files)),
                        None if asked["on"] != true => crate::market::place_files(&paths.workspaces(), &workspace, &text("slug"), None),
                        None => {
                            let cache = crate::market::cache_of(&paths);
                            let catalog = crate::market::load(&cache)?;
                            crate::market::place(&cache, &catalog, &paths.workspaces(), &workspace, &text("slug"), true)
                        }
                    }
                });
                to.say(&said(done.map(|()| Value::Null)))?
            }
            // Which bots have skills of the user's own that Mochis added.
            Some("own-skills") => {
                let found = self.engine().and_then(|api| {
                    let bots: Vec<crate::types::Bot> = api.get("/v1/agents")?;
                    Ok(json!(bots.iter().map(|b| (b.id.clone(), crate::market::own_skills_in(std::path::Path::new(&b.workspace_path)))).collect::<Vec<_>>()))
                });
                to.say(&said(found))?
            }
            Some("own-skill") => {
                let files: Option<Vec<(String, String)>> = serde_json::from_value(asked["files"].clone()).ok();
                let done = self.engine().and_then(|api| {
                    let (paths, workspace) = (crate::engine::Paths::new(), folder(&api, &text("bot"))?);
                    crate::market::place_own(&paths.workspaces(), &workspace, &text("slug"), files.as_deref())
                });
                to.say(&said(done.map(|()| Value::Null)))?
            }
            Some("has") => to.say(&said(Ok(json!(crate::engine::find(&text("program"), &crate::engine::search_path()).is_some()))))?,
            // The sidebar, the same on every Mac: as it is here, unless the other Mac has seen it already.
            Some("layout") => {
                let layout = lock(&self.layout).clone();
                let digest = layout.digest();
                to.say(&said(Ok(if digest == text("seen") { Value::Null } else { json!([digest, layout]) })))?
            }
            Some("set-layout") => {
                let layout: Result<crate::prefs::Layout> = serde_json::from_value(asked["layout"].clone()).context("That isn't a sidebar");
                // A change made from a sidebar that is old by now keeps what changed here since.
                let base: Option<crate::prefs::Layout> = serde_json::from_value(asked["base"].clone()).ok();
                let digest = layout.map(|layout| {
                    let now = lock(&self.layout).clone();
                    let layout = match base {
                        Some(base) if base.digest() != now.digest() => crate::prefs::Layout::merge(&base, &layout, &now),
                        _ => layout,
                    };
                    let digest = layout.digest();
                    self.set_layout(layout.clone());
                    // The window takes it when it can. Until then the other Macs hear it from here.
                    if let Some(app) = lock(&self.window).clone() {
                        app.update(move |s: &mut State, tx: &mut Tx| {
                            layout.put(&mut s.prefs);
                            s.save_prefs();
                            tx.instant()
                        })
                    }
                    json!(digest)
                });
                to.say(&said(digest))?
            }
            Some("drop") => to.say(&said(self.engine().and_then(|api| Ok(json!(shared::drop(&folder(&api, &text("bot"))?, &text("path"), &text("was"))?)))))?,
            _ => to.say(&said(Err(anyhow!("The other Mac has an older Mochis. Update it."))))?,
        }
        to.close();
        Ok(())
    }
}

fn said(answer: Result<Value>) -> Value {
    match answer {
        Ok(answer) => json!({"ok": answer}),
        Err(e) => json!({"error": format!("{e:#}")}),
    }
}

/// The bot's own folder.
fn folder(api: &Api, bot: &str) -> Result<PathBuf> {
    let bots: Vec<Bot> = api.get("/v1/agents")?;
    let bot = bots.into_iter().find(|b| b.id == bot && !b.workspace_path.is_empty()).context("This bot has no folder")?;
    Ok(PathBuf::from(bot.workspace_path))
}

/// The files of every bot.
fn trees(api: &Api) -> Result<Trees> {
    let bots: Vec<Bot> = api.get("/v1/agents")?;
    Ok(bots.into_iter().filter(|b| !b.workspace_path.is_empty()).map(|b| (b.id, (b.name, shared::tree(Path::new(&b.workspace_path))))).collect())
}

/// Opens a file in the bot's folder, and none outside it.
fn find(api: &Api, bot: &str, path: &str) -> Result<std::fs::File> {
    let (folder, path) = (folder(api, bot)?.canonicalize()?, Path::new(path));
    let path = folder.join(path).canonicalize().context("The file is gone")?;
    ensure!(path.starts_with(&folder) && path.is_file(), "This file isn't in the bot's folder");
    Ok(std::fs::File::open(path)?)
}

// The other Macs

impl Gateway {
    /// Uses up an invitation, and comes back with a key for this Mac.
    pub fn join(invitation: &str, me: &str, machine: &str) -> Result<Self> {
        let (code, places) = read_invitation(invitation).context("This isn't a whole code. Copy it on the other Mac and paste it here.")?;
        let (mut from, to) = call(&places, &NOBODY, &key_of(&code))?;
        to.say(&json!({"do": "join", "name": me, "machine": machine}))?;
        let answer = heard(from.words().context("The other Mac didn't take this code. Get a new one there.")?)?;
        let text = |name: &str| answer[name].as_str().map(str::to_owned).context("The other Mac gave no key");
        Ok(Self { name: text("name")?, places, id: text("id")?, key: text("key")? })
    }

    fn ask(&self, asked: Value) -> Result<(In, Out)> {
        let bytes = |text: &str| unhex(text).context("This Mac's key is damaged. Connect again.");
        let (id, key) = (bytes(&self.id)?, bytes(&self.key)?);
        let damaged = |_| anyhow!("This Mac's key is damaged. Connect again.");
        let (from, to) = call(&self.places, &id.try_into().map_err(damaged)?, &key.try_into().map_err(damaged)?)?;
        to.say(&asked).map_err(hung_up)?;
        Ok((from, to))
    }

    fn words<T: DeserializeOwned>(&self, asked: Value) -> Result<T> {
        let (mut from, _to) = self.ask(asked)?;
        let words = from.words().map_err(hung_up)?;
        Ok(serde_json::from_value(heard(words)?)?)
    }

    /// Its screen, live, at about this width.
    pub fn screen(&self, width: u32) -> Result<Screen> {
        // HEVC video, which a gateway as new as this one sends. One older than 0.1.3 can't show its screen at all.
        let (from, to) = self.ask(json!({"do": "screen", "hello": {"type": "hello", "width": width, "video": "hevc"}}))?;
        Ok(Screen { heard: hearing(from, LARGEST), to })
    }

    /// The bot's files there, newest first.
    pub fn files(&self, bot: &str) -> Result<Vec<File>> {
        self.words(json!({"do": "files", "bot": bot}))
    }

    /// Fetches a file, and says where its copy is.
    pub fn fetch(&self, bot: &str, path: &Path) -> Result<PathBuf> {
        // Each file has a folder of its own, so that it can keep its name.
        let place = hex(&Sha256::digest(format!("{} {}", self.id, path.display()))[..8]);
        let folder = std::env::temp_dir().join("mochis-files").join(place);
        std::fs::create_dir_all(&folder)?;
        let (here, new) = (folder.join(path.file_name().context("The file has no name")?), folder.join(".new"));
        std::fs::remove_file(&new).ok();
        let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
        let mut count = 0;
        let size = self.pull(bot, path, |part| {
            count += part.len() as u64;
            Ok(out.write_all(part)?)
        })?;
        ensure!(count == size, "The file changed on the way. Try again.");
        std::fs::rename(new, &here)?;
        Ok(here)
    }

    /// Reads a file there, part by part. Says how large it was at the start.
    pub fn pull(&self, bot: &str, path: &Path, mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<u64> {
        let (mut from, _to) = self.ask(json!({"do": "file", "bot": bot, "path": path}))?;
        let size = heard(from.words()?)?.as_u64().unwrap_or_default();
        while let Some(part) = from.piece()? {
            each(&part)?
        }
        Ok(size)
    }

    /// Every bot's files there, and what to call this state of them. None if it is the one that was seen.
    pub fn trees(&self, seen: &str) -> Result<Option<(String, Trees)>> {
        self.words(json!({"do": "trees", "seen": seen}))
    }

    /// Writes a file there. None if it isn't the version `was` any more.
    pub fn put(&self, bot: &str, path: &str, was: Option<&str>, stamp: Stamp, mut next: impl FnMut(&mut [u8]) -> Result<usize>) -> Result<Option<Stamp>> {
        let (mut from, to) = self.ask(json!({"do": "put", "bot": bot, "path": path, "was": was, "size": stamp.size, "runs": stamp.runs}))?;
        if heard(from.words()?)? != true {
            return Ok(None);
        }
        let mut part = vec![0; PIECE];
        loop {
            match next(&mut part)? {
                0 => break to.piece(END, &[])?,
                count => to.piece(DATA, &part[..count])?,
            }
        }
        Ok(serde_json::from_value(heard(from.words()?)?)?)
    }

    /// Deletes a file there, if it still is the version `was`.
    pub fn drop(&self, bot: &str, path: &str, was: &str) -> Result<bool> {
        self.words(json!({"do": "drop", "bot": bot, "path": path, "was": was}))
    }

    /// Asks it to hold still, so that everything can be copied from it. It does until this is dropped.
    pub fn hold(&self, me: &str) -> Result<Hold> {
        let (mut from, to) = self.ask(json!({"do": "hold", "name": me}))?;
        let answer = heard(from.words()?)?;
        let rules = serde_json::from_value(answer["rules"].clone()).context("It didn't say its rules")?;
        let home = answer["home"].as_str().unwrap_or_default().to_owned();
        let had = {
            let (_door, api) = self.connect()?;
            let bots = api.get::<Vec<Bot>>("/v1/agents")?.into_iter().map(|b| b.id);
            bots.chain(api.get::<Vec<crate::types::Channel>>("/v1/channels")?.into_iter().map(|c| c.id)).collect()
        };
        let to = Arc::new(to);
        let beat = Arc::downgrade(&to);
        std::thread::spawn(move || {
            while beat.upgrade().is_some_and(|to| to.piece(ALIVE, &[]).is_ok()) {
                std::thread::sleep(BEAT)
            }
        });
        Ok(Hold { from, to, had, rules, home })
    }

    /// The sidebar there, and what to call it. None if it is the one that was seen.
    pub fn layout(&self, seen: &str) -> Result<Option<(String, crate::prefs::Layout)>> {
        self.words(json!({"do": "layout", "seen": seen}))
    }

    /// Arranges the sidebar there as it is here. `base` is the one there that this was changed from, so that
    /// what changed there since stays. Says what it is called there now.
    pub fn set_layout(&self, base: &crate::prefs::Layout, layout: &crate::prefs::Layout) -> Result<String> {
        self.words(json!({"do": "set-layout", "base": base, "layout": layout}))
    }

    /// Gives a bot there a skill from the Marketplace, or takes it away.
    /// The skills of the user's own that Mochis added there, by bot.
    pub fn own_skills(&self) -> Result<Vec<(String, Vec<String>)>> {
        self.words(json!({"do": "own-skills"}))
    }

    /// With its files from here when there are some, so the gateway needn't fetch the catalog first.
    pub fn market_skill(&self, bot: &str, slug: &str, on: bool, files: Option<Vec<(String, Vec<u8>)>>) -> Result<()> {
        self.words::<Value>(json!({"do": "skill", "bot": bot, "slug": slug, "on": on, "files": files})).map(|_| ())
    }

    /// Puts a skill of the user's own in a bot's folder there, or takes it out.
    pub fn own_skill(&self, bot: &str, slug: &str, files: Option<&[(String, String)]>) -> Result<()> {
        self.words::<Value>(json!({"do": "own-skill", "bot": bot, "slug": slug, "files": files})).map(|_| ())
    }

    /// Whether a program is there for the bots to start.
    pub fn has(&self, program: &str) -> Result<bool> {
        self.words(json!({"do": "has", "program": program}))
    }

    /// Whether it answers.
    pub fn greet(&self) -> Result<()> {
        self.words::<Value>(json!({"do": "hello"})).map(|_| ())
    }

    /// Connects to the engine there, through a door on this Mac that is open while it is held.
    pub fn connect(&self) -> Result<(Door, Api)> {
        #[derive(Deserialize)]
        struct Hello {
            secret: String,
        }
        let hello: Hello = self.words(json!({"do": "hello"}))?;
        let door = Door::open(self.clone())?;
        let api = Api::connect(&format!("http://127.0.0.1:{}", door.port), &hello.secret)?;
        Ok((door, api))
    }
}

/// A gateway that holds still.
pub struct Hold {
    from: In,
    to: Arc<Out>,
    /// The bots and groups it has.
    had: Vec<String>,
    /// The user's standing answers there, and the home folder that their paths are in.
    pub rules: Vec<crate::rules::Rule>,
    pub home: String,
}

impl Hold {
    /// Has the gateway go over to this Mac. `joined` says whether it has come.
    pub fn switch(mut self, invitation: &str, moved: &Moved, joined: &dyn Fn() -> bool) -> Result<()> {
        self.to.say(&json!({"code": invitation, "had": self.had, "moved": moved}))?;
        match self.from.words() {
            Ok(answer) => heard(answer).map(|_| ()),
            // The answer got lost, but it has come.
            Err(_) if joined() => Ok(()),
            Err(e) => Err(e),
        }
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        self.from.1.shutdown(Shutdown::Both).ok();
    }
}

fn heard(answer: Value) -> Result<Value> {
    if answer["removed"] == true {
        return Err(Unknown.into());
    }
    match answer["error"].as_str() {
        Some(why) => bail!("{why}"),
        None => Ok(answer["ok"].clone()),
    }
}

/// Reaches the first of the places that answers.
fn call(places: &[String], who: &[u8; 16], key: &[u8; 32]) -> Result<(In, Out)> {
    let mut stream = reach(places)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(SILENCE))?;
    stream.set_write_timeout(Some(SILENCE))?;
    let mut hello = [0; 80];
    hello[..16].copy_from_slice(who);
    hello[16..48].copy_from_slice(&random::<32>());
    stream.write_all(&hello[..48])?;
    stream.read_exact(&mut hello[48..]).context("It didn't answer")?;
    sealed(stream, key, &hello, false)
}

fn reach(places: &[String]) -> Result<TcpStream> {
    let mut why = anyhow!("There is no address for it");
    for place in places {
        let (host, port) = place.rsplit_once(':').and_then(|(host, port)| Some((host, port.parse().ok()?))).unwrap_or((place, PORT));
        let found = (host, port).to_socket_addrs().map(|all| all.filter(SocketAddr::is_ipv4).collect::<Vec<_>>()).unwrap_or_default();
        for at in found {
            match TcpStream::connect_timeout(&at, PATIENCE) {
                Ok(stream) => return Ok(stream),
                Err(e) => why = anyhow!(e),
            }
        }
    }
    Err(why).context("It can't be reached. It has to be awake, with Mochis open, on the same network or on Tailscale")
}

/// A place on this Mac that leads to the engine on the gateway. The engine asks whoever comes through
/// for its password, as it does there.
pub struct Door {
    port: u16,
    open: Arc<AtomicBool>,
    calls: Arc<Calls>,
}

impl Door {
    fn open(gateway: Gateway) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let (port, open) = (listener.local_addr()?.port(), Arc::new(AtomicBool::new(true)));
        let calls = Arc::new(Calls::default());
        let (still, through) = (open.clone(), calls.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if !still.load(Ordering::SeqCst) {
                    return;
                }
                let (Ok(stream), gateway, calls) = (stream, gateway.clone(), through.clone()) else { continue };
                std::thread::spawn(move || -> Result<()> {
                    let number = calls.add("", &stream)?;
                    // Dropping the connection tells the caller that nobody is there.
                    let result = gateway.ask(json!({"do": "engine"})).and_then(|(from, to)| carry(stream, from, to));
                    calls.end(number);
                    result
                });
            }
        });
        Ok(Self { port, open, calls })
    }

    /// Ends every connection through it, and lets nobody else in.
    pub fn shut(&self) {
        if self.open.swap(false, Ordering::SeqCst) {
            self.calls.cut(|_| true);
            TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1)).ok();
        }
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.shut()
    }
}

// What the user does

/// What the settings show.
#[derive(Default)]
pub struct Desk {
    pub server: Option<Arc<Server>>,
    pub on: bool,
    pub macs: Vec<Mac>,
    /// What to paste on the other Mac, while the settings show it.
    pub code: Option<String>,
    /// The Mac whose bots this one uses. Without one, this Mac runs its own.
    pub gateway: Option<Gateway>,
    pub door: Option<Arc<Door>>,
    /// The copy of its chats on this Mac, and since when they are shown from it.
    pub kept: Option<Arc<Kept>>,
    pub away: Option<DateTime<Local>>,
    /// What still has to be sent there.
    pub outbox: crate::outbox::Outbox,
    pub copies: PathBuf,
    /// Where this window keeps everything.
    pub paths: Option<crate::engine::Paths>,
    /// The bots' folders on this Mac, and how keeping them the same went.
    pub places: shared::Places,
    pub shared: Report,
    /// Whether this Mac has a Codex to take dictation with, while its bots are elsewhere.
    pub codex: bool,
    /// What was pasted here, whether it is being tried, and what went wrong.
    pub invitation: TextEdit,
    pub busy: bool,
    pub fault: Option<String>,
    /// This Mac takes over from the gateway, or another one from this Mac.
    pub moving: Option<crate::moving::Move>,
    pub leaving: Option<Leaving>,
    /// The user was told that disconnecting deletes messages.
    pub sure: bool,
    /// Goes up with every change of gateway, so that a connection to the last one ends.
    pub turn: Arc<AtomicUsize>,
    /// The gateway's sidebar as this Mac last had it, whether it has been heard since connecting, and how
    /// many changes from here are on their way there.
    pub layout_seen: String,
    pub layout_heard: bool,
    pub layout_sending: Arc<AtomicUsize>,
    /// The gateway's sidebar this Mac's changes are made from, and whether one of them hasn't arrived yet.
    pub layout_base: crate::prefs::Layout,
    pub layout_unsent: Arc<AtomicBool>,
    /// Said once while the gateway is away.
    pub layout_failed: bool,
    /// The turn whose sidebar is followed, so that one follower is enough.
    pub layout_follows: Option<usize>,
    /// What this Mac has of its own that the gateway doesn't, while it is offered or moved there.
    pub migrating: Option<crate::migrate::Migrating>,
    /// This Mac's last engine, which may still be stopping. Another one waits for it.
    pub stopping: crate::engine::Engine,
    /// Set to try the gateway again now, rather than at the next try.
    pub poke: Arc<AtomicBool>,
}

/// The gateway said, with this Mac's own key, that this Mac was removed there.
#[derive(Debug)]
pub struct Unknown;

impl std::fmt::Display for Unknown {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("It doesn't know this Mac any more. Connect again.")
    }
}

impl std::error::Error for Unknown {}

/// Whoever answers may hang up after the hello. That may not even be the gateway, so it proves nothing.
fn hung_up(e: anyhow::Error) -> anyhow::Error {
    match e.downcast_ref::<std::io::Error>().map(std::io::Error::kind) {
        Some(ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe) => anyhow!("It hung up. If this goes on, connect this Mac again"),
        _ => e,
    }
}

/// What this Mac calls itself.
pub fn name() -> String {
    let answer = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
    let name = answer.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
    if name.is_empty() { "Mac".into() } else { name }
}

impl State {
    /// Whether the bots run on this Mac, and not on another one.
    pub fn is_gateway(&self) -> bool {
        self.macs.gateway.is_none()
    }

    /// What to call the Mac that the bots run on.
    pub fn their_mac(&self) -> String {
        self.macs.gateway.as_ref().map_or_else(|| "this Mac".into(), |m| m.name.clone())
    }

    /// Shows the chats from the copy on this Mac, if there is one, until the gateway is back.
    pub fn show_copy(&mut self) {
        let (Some(kept), Some(app)) = (self.macs.kept.clone(), self.app.clone()) else { return };
        if self.macs.away.is_some() {
            return;
        }
        let Some(at) = kept.at() else { return };
        self.settle_away(at);
        self.connected(Link::new(Api::away(kept), app))
    }

    /// Lets go of what only goes on while the gateway is there.
    fn settle_away(&mut self, at: DateTime<Local>) {
        self.end_talk();
        self.macs.away = Some(at);
        self.turns.clear();
        self.doing.clear();
        self.prompts.clear();
        self.approvals.clear();
        self.takeovers.clear();
        self.browser = Default::default();
        self.view = None;
        if self.panel == crate::state::Panel::Screen {
            self.panel = crate::state::Panel::Home
        }
    }

    /// The gateway has removed this Mac, so its chats go too.
    pub fn forget_gateway(&mut self) {
        if let Some(kept) = &self.macs.kept {
            kept.delete()
        }
        self.clear_files();
        let phase = std::mem::replace(&mut self.phase, crate::engine::Phase::Starting);
        (self.link, self.macs.away, self.open) = (None, None, None);
        self.look = None;
        self.macs.outbox = Default::default();
        self.bots.clear();
        self.channels.clear();
        self.unread.clear();
        (self.page, self.channel) = Default::default();
        self.phase = phase;
        self.sync_menu_bar()
    }

    /// The bots' folders don't stay on a Mac that doesn't use the gateway any more.
    fn clear_files(&mut self) {
        self.macs.shared = Default::default();
        self.macs.places.clone().clear()
    }

    /// Where a file of the open bot is on this Mac, if it has come here.
    pub fn shared(&self, path: &Path) -> Option<PathBuf> {
        let bot = self.open_bot().filter(|b| !b.workspace_path.is_empty())?;
        let here = self.macs.shared.folders.get(&bot.id)?.join(path.strip_prefix(&bot.workspace_path).ok()?);
        here.is_file().then_some(here)
    }

    /// Goes on with what was chosen last time.
    pub fn start_macs(&mut self, file: PathBuf) {
        let Some(app) = self.app.clone() else { return };
        let window = app.clone();
        let changed = move || {
            app.update(|s: &mut State, tx| {
                if let Some(server) = &s.macs.server {
                    s.macs.macs = server.saved().macs
                }
                // The code has been used.
                s.show_invitation();
                tx.instant()
            })
        };
        let server = Arc::new(Server::new(file, name(), Box::new(changed)));
        *lock(&server.window) = Some(window);
        server.set_layout(crate::prefs::Layout::of(&self.prefs));
        let saved = server.saved();
        (self.macs.on, self.macs.macs, self.macs.gateway) = (false, saved.macs, saved.gateway);
        self.macs.server = Some(server);
        if saved.on && self.is_gateway() {
            self.listen_for_macs()
        }
    }

    fn listen_for_macs(&mut self) {
        let Some(server) = &self.macs.server else { return };
        match server.listen(server.port()) {
            Ok(_) => self.macs.on = true,
            Err(e) => self.notice = Some(format!("Your other Macs can't reach Mochis. {e:#}")),
        }
    }

    /// Tells the other Macs' connections where the engine is now.
    pub fn lend(&mut self, api: &Api) {
        if let Some(server) = self.macs.server.as_ref().filter(|_| self.macs.gateway.is_none()) {
            *lock(&server.engine) = Some(api.clone())
        }
    }

    pub fn flip_macs(&mut self) {
        let Some(server) = self.macs.server.clone() else { return };
        let on = !self.macs.on;
        if on {
            self.listen_for_macs();
            self.show_invitation()
        } else {
            server.close(server.port());
            (self.macs.on, self.macs.code) = (false, None)
        }
        if let Err(e) = server.save(|saved| saved.on = on) {
            self.notice = Some(format!("{e:#}"))
        }
    }

    pub fn remove_mac(&mut self, id: &str) {
        let Some(server) = self.macs.server.clone() else { return };
        match server.remove(id) {
            Ok(()) => self.macs.macs.retain(|m| m.id != id),
            Err(e) => self.notice = Some(format!("{e:#}")),
        }
    }

    /// Makes a new code, if the settings show it and other Macs may connect.
    pub fn show_invitation(&mut self) {
        let shown = self.settings == Some(crate::state::Pane::Macs) && self.macs.on;
        let Some(server) = self.macs.server.as_ref().filter(|_| shown) else { return };
        let places = server.places();
        let code = new_code();
        self.macs.code = (!places.is_empty()).then(|| invitation(&code, &places));
        *lock(&server.code) = Some(code)
    }

    /// The code works only while it can be seen.
    pub fn hide_invitation(&mut self) {
        self.macs.code = None;
        if let Some(server) = &self.macs.server {
            *lock(&server.code) = None
        }
    }

    /// Tries the code that was pasted. If it works, the bots of that Mac take the place of these.
    pub fn join_gateway(&mut self) {
        let text = self.macs.invitation.text.trim().to_owned();
        let Some(app) = self.app.clone().filter(|_| !self.macs.busy && !text.is_empty()) else { return };
        let Some(server) = self.macs.server.clone() else { return };
        (self.macs.busy, self.macs.fault) = (true, None);
        std::thread::spawn(move || {
            let answer = server.machine().and_then(|machine| Gateway::join(&text, &name(), &machine));
            app.update(move |s: &mut State, tx: &mut Tx| {
                s.macs.busy = false;
                match answer {
                    Ok(gateway) => {
                        s.set_gateway(Some(gateway));
                        // What this Mac has of its own may belong there too.
                        s.look_for_own()
                    }
                    Err(e) => s.macs.fault = Some(format!("{e:#}")),
                }
                tx.instant()
            })
        });
    }

    /// Keeps the sidebar as the gateway has it, every few seconds, until this Mac uses another one.
    pub fn follow_layout(&mut self) {
        let (Some(gateway), Some(app)) = (self.macs.gateway.clone(), self.app.clone()) else { return };
        let (turn, now, sending) = (self.macs.turn.clone(), self.macs.turn.load(Ordering::SeqCst), self.macs.layout_sending.clone());
        let unsent = self.macs.layout_unsent.clone();
        if self.macs.layout_follows.replace(now) == Some(now) {
            return;
        }
        let mut seen = if self.macs.layout_heard { self.macs.layout_seen.clone() } else { String::new() };
        std::thread::spawn(move || {
            let mut failed = false;
            while turn.load(Ordering::SeqCst) == now {
                // A change from here that couldn't be sent goes first, and is tried again until it arrives.
                if unsent.load(Ordering::SeqCst) && sending.load(Ordering::SeqCst) == 0 {
                    app.update(move |s: &mut State, tx: &mut Tx| {
                        if s.macs.turn.load(Ordering::SeqCst) == now {
                            s.send_layout()
                        }
                        tx.instant()
                    });
                    std::thread::sleep(LAYOUT_EVERY);
                    continue;
                }
                // A change from here that hasn't arrived yet isn't undone by what was there before it.
                let heard = if sending.load(Ordering::SeqCst) == 0 { Some(gateway.layout(&seen)) } else { None };
                // Once is enough while the gateway is away.
                match &heard {
                    Some(Err(e)) if !std::mem::replace(&mut failed, true) => eprintln!("Couldn't get the sidebar there. {e:#}"),
                    Some(Ok(_)) => failed = false,
                    _ => {}
                }
                if let Some(Ok(Some((digest, layout)))) = heard {
                    seen.clone_from(&digest);
                    app.update(move |s: &mut State, tx: &mut Tx| {
                        if s.macs.turn.load(Ordering::SeqCst) == now && s.macs.layout_sending.load(Ordering::SeqCst) == 0 && !s.macs.layout_unsent.load(Ordering::SeqCst) {
                            s.take_layout(digest, layout)
                        }
                        tx.instant()
                    });
                }
                std::thread::sleep(LAYOUT_EVERY)
            }
        });
    }

    fn take_layout(&mut self, digest: String, layout: crate::prefs::Layout) {
        self.macs.layout_heard = true;
        self.macs.layout_base = layout.clone();
        if digest == crate::prefs::Layout::of(&self.prefs).digest() {
            self.macs.layout_seen = digest;
            return;
        }
        layout.put(&mut self.prefs);
        self.macs.layout_seen = digest;
        self.save_prefs()
    }

    /// Sends a change of the sidebar here to the gateway, once this Mac has its sidebar.
    /// One change is on its way at a time, so that each is made from the one before. One that can't be sent
    /// waits, and the follower tries it again.
    pub fn send_layout(&mut self) {
        let (Some(gateway), Some(app)) = (self.macs.gateway.clone().filter(|_| self.macs.layout_heard), self.app.clone()) else { return };
        let layout = crate::prefs::Layout::of(&self.prefs);
        let digest = layout.digest();
        let (sending, unsent) = (self.macs.layout_sending.clone(), self.macs.layout_unsent.clone());
        if digest == self.macs.layout_seen && !unsent.load(Ordering::SeqCst) {
            return;
        }
        if sending.load(Ordering::SeqCst) > 0 {
            unsent.store(true, Ordering::SeqCst);
            return;
        }
        unsent.store(false, Ordering::SeqCst);
        self.macs.layout_seen = digest;
        let (base, now) = (self.macs.layout_base.clone(), self.macs.turn.load(Ordering::SeqCst));
        sending.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let sent = gateway.set_layout(&base, &layout);
            app.update(move |s: &mut State, tx: &mut Tx| {
                s.macs.layout_sending.fetch_sub(1, Ordering::SeqCst);
                if s.macs.turn.load(Ordering::SeqCst) != now {
                    return tx.instant();
                }
                match sent {
                    // What it is there now, mixed with a change there or not, comes with the next look. Another
                    // change that came while this one was on its way goes now.
                    Ok(_) => {
                        (s.macs.layout_base, s.macs.layout_failed) = (layout, false);
                        if s.macs.layout_unsent.load(Ordering::SeqCst) {
                            s.send_layout()
                        }
                    }
                    // The follower tries again in a few seconds.
                    Err(e) => {
                        s.macs.layout_unsent.store(true, Ordering::SeqCst);
                        if !std::mem::replace(&mut s.macs.layout_failed, true) {
                            eprintln!("Couldn't arrange the sidebar there. It is tried again. {e:#}")
                        }
                    }
                }
                tx.instant()
            })
        });
    }

    /// Takes nothing new from now on, because another Mac copies everything.
    fn start_leaving(&mut self, name: String) -> Result<Vec<crate::rules::Rule>, String> {
        if self.macs.leaving.is_some() || self.backup.busy.is_some() {
            return Err("It is busy with a backup or another move. Try again in a moment.".into());
        }
        if let Some(bot) = self.turns.keys().next().and_then(|id| self.bot(id)) {
            return Err(format!("{} is at work. Wait until it is done, or stop it.", bot.name));
        }
        self.macs.leaving = Some(Leaving { name, changed: false });
        Ok(self.prefs.rules.clone())
    }

    fn may_leave(&mut self) -> Result<(), String> {
        match &self.macs.leaving {
            Some(leaving) if !leaving.changed && self.turns.is_empty() => Ok(()),
            Some(_) => Err("Something changed there meanwhile. Try again.".into()),
            None => Err("It isn't waiting any more. Try again.".into()),
        }
    }

    fn leave(&mut self, gateway: Gateway, moved: &Moved) {
        // This Mac's sidebar goes with the bots, and the one with their old ids waits for them here.
        let before = crate::prefs::Layout::of(&self.prefs);
        self.rename_chats(moved);
        let after = crate::prefs::Layout::of(&self.prefs);
        let name = gateway.name.clone();
        self.macs.leaving = None;
        self.macs.macs.clear();
        self.set_gateway(Some(gateway));
        self.prefs.own_layout = Some(before);
        after.put(&mut self.prefs);
        (self.macs.layout_heard, self.macs.layout_seen) = (true, String::new());
        self.save_prefs();
        self.notice = Some(self.macs.fault.take().unwrap_or_else(|| format!("{name} is the gateway now. This Mac uses its bots.")))
    }

    /// Runs the bots from now on. What came from the last gateway is here already, and it knows the way.
    pub fn become_gateway(&mut self) {
        let Some(old) = self.macs.gateway.clone() else { return };
        // The sidebar it had from the old gateway is its own now, with the bots that came.
        self.prefs.own_layout = None;
        self.start_over();
        self.macs.on = true;
        self.macs.macs = self.macs.server.as_ref().map(|s| s.saved().macs).unwrap_or_default();
        Kept::new(&self.macs.copies, &old.id, &old.name).delete();
        self.clear_files()
    }

    /// Goes back to this Mac's own bots. Messages that still wait would be lost, so that is asked first.
    pub fn disconnect(&mut self) {
        // This Mac's engine is busy with its own bots for a moment.
        if self.is_busy_with_own() {
            return;
        }
        let waiting = self.macs.outbox.all.len();
        if waiting > 0 && !std::mem::replace(&mut self.macs.sure, true) {
            let messages = if waiting == 1 { "1 message hasn't".into() } else { format!("{waiting} messages haven't") };
            self.macs.fault = Some(format!("{messages} been sent. Disconnecting deletes what waits."));
            return;
        }
        self.macs.sure = false;
        self.set_gateway(None)
    }

    /// Uses the bots of another Mac, or this one's own again.
    pub fn set_gateway(&mut self, gateway: Option<Gateway>) {
        let Some(server) = self.macs.server.clone() else { return };
        if self.macs.on {
            server.close(server.port())
        }
        let old = self.macs.gateway.clone();
        self.macs.migrating = None;
        // A Mac that uses another one doesn't pass its bots on.
        // Back on its own, its bots are nobody's old ones any more.
        let alone = gateway.is_none();
        let gateway_now = gateway.clone();
        if let Err(e) = server.save(|saved| {
            (saved.on, saved.gateway) = (saved.on && alone, gateway);
            if alone {
                saved.old.clear()
            }
        }) {
            self.macs.fault = Some(format!("{e:#}"));
            return;
        }
        // The chats of a Mac that isn't used any more don't stay here, and nor does its sidebar. This Mac's own
        // waits while it uses another's, and comes back when it is on its own again.
        self.macs.layout_heard = false;
        self.macs.layout_unsent.store(false, Ordering::SeqCst);
        self.macs.layout_base = crate::prefs::Layout::default();
        match (&gateway_now, self.prefs.own_layout.take()) {
            (Some(_), None) if old.is_none() => {
                self.prefs.own_layout = Some(crate::prefs::Layout::of(&self.prefs));
                crate::prefs::Layout::default().put(&mut self.prefs)
            }
            (Some(_), kept) => self.prefs.own_layout = kept,
            (None, Some(own)) => own.put(&mut self.prefs),
            (None, None) => {}
        }
        self.macs.layout_seen = crate::prefs::Layout::of(&self.prefs).digest();
        self.save_prefs();
        self.macs.stopping = self.engine.clone();
        self.start_over();
        if let Some(old) = old.filter(|old| self.macs.gateway.as_ref().is_none_or(|new| new.id != old.id)) {
            Kept::new(&self.macs.copies, &old.id, &old.name).delete();
            self.clear_files()
        }
    }
}

/// Two Macs that lead nowhere, for pictures of the settings.
#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Desk {
    let mac = |name: &str| Mac { id: name.into(), name: name.into(), added: "2026-12-29T09:30:00Z".into(), key: String::new(), machine: String::new() };
    let code = invitation("00000-00000-00000-00000-00000-0", &["mac-studio.local".into()]);
    Desk { on: true, macs: vec![mac("MacBook Air")], code: Some(code), ..Default::default() }
}

/// As `sample`, on the Mac that uses the other one's bots.
#[cfg(any(test, feature = "previews"))]
pub fn sample_away() -> Desk {
    let shared = Report { folders: [("ada".into(), "/Mochis/Ada".into())].into(), ..Default::default() };
    Desk { gateway: Some(Gateway { name: "Mac Studio".into(), ..Default::default() }), shared, ..Default::default() }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::preview;
    use std::io::{BufRead, BufReader};

    /// Stands in for the engine: one bot whose folder is `folder`, and a path that gives back what it gets.
    fn engine(folder: &Path) -> Api {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let bots = json!([{"id": "a", "name": "Ada", "workspacePath": folder}]).to_string();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let bots = bots.clone();
                std::thread::spawn(move || talk(stream, &bots));
            }
        });
        Api::connect(&url, "the secret").unwrap()
    }

    fn talk(stream: TcpStream, bots: &str) -> Option<()> {
        let mut from = BufReader::new(stream.try_clone().ok()?);
        let mut to = stream;
        loop {
            let (mut first, mut length) = (String::new(), 0);
            from.read_line(&mut first).ok().filter(|count| *count > 0)?;
            loop {
                let mut line = String::new();
                from.read_line(&mut line).ok()?;
                if line.trim().is_empty() {
                    break;
                }
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().ok()?
                }
            }
            let mut body = vec![0; length];
            from.read_exact(&mut body).ok()?;
            let answer = match first.split(' ').nth(1)? {
                "/v1/compatibility" => br#"{"appVersion": "1", "capabilities": []}"#.to_vec(),
                "/v1/auth/login" if String::from_utf8_lossy(&body).contains("the secret") => br#"{"sessionToken": "t"}"#.to_vec(),
                "/v1/agents" => bots.as_bytes().to_vec(),
                "/echo" => body,
                _ => b"{}".to_vec(),
            };
            write!(to, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", answer.len()).ok()?;
            to.write_all(&answer).ok()?
        }
    }

    /// A gateway that listens, in a folder of its own, and a code for it.
    pub fn gateway(name: &str) -> (PathBuf, Arc<Server>, String) {
        let root = std::env::temp_dir().join(format!("mochis-macs-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        std::fs::create_dir_all(root.join("ada/notes")).unwrap();
        std::fs::write(root.join("ada/notes/plan.md"), "Launch on Thursday").unwrap();
        std::fs::write(root.join("private.txt"), "not for bots").unwrap();
        let server = Arc::new(Server::new(root.join("macs.json"), "Studio".into(), Box::new(|| {})));
        *lock(&server.engine) = Some(engine(&root.join("ada")));
        let port = server.listen(0).unwrap();
        let code = new_code();
        *lock(&server.code) = Some(code.clone());
        (root, server, invitation(&code, &[format!("127.0.0.1:{port}")]))
    }

    #[test]
    fn a_code_is_read_as_it_is_copied() {
        let code = new_code();
        assert_eq!(code.len(), 31);
        let places = vec!["mac-studio.local".to_owned(), "100.64.0.1".to_owned()];
        assert_eq!(read_invitation(&format!("  {}\n", invitation(&code, &places))), Some((code.clone(), places)));
        assert_eq!(key_of(&code), key_of(&code.to_lowercase().replace('-', " ").replace('0', "o").replace('1', "l")));
        assert_ne!(key_of(&code), key_of(&new_code()));
        for wrong in ["", "hello", &code, &format!("{code}@"), &format!("{code}@a b"), "ABC@mac.local", &format!("{code}@a/b")] {
            assert_eq!(read_invitation(wrong), None, "{wrong}")
        }
    }

    #[test]
    fn another_mac_uses_the_bots_until_it_is_removed() {
        let (root, server, code) = gateway("use");
        let mac = Gateway::join(&code, "Air", "Air").unwrap();
        assert_eq!((mac.name.as_str(), server.saved().macs[0].name.as_str()), ("Studio", "Air"));
        // The code is used up, and a made-up one was never good.
        assert!(Gateway::join(&code, "Thief", "Thief").is_err());
        assert!(Gateway::join(&invitation(&new_code(), &mac.places), "Thief", "Thief").is_err());
        assert_eq!(server.saved().macs.len(), 1);

        let (door, api) = mac.connect().unwrap();
        assert_eq!(api.get::<Vec<Bot>>("/v1/agents").unwrap()[0].name, "Ada");
        // Large enough for many pieces, each way.
        let long: Vec<u8> = (0..5_000_000u32).map(|n| (n * 7 % 251) as u8).collect();
        assert!(api.bytes("/echo", json!(String::from_utf8_lossy(&long))).unwrap() == json!(String::from_utf8_lossy(&long)).to_string().into_bytes());

        let found = mac.files("a").unwrap();
        assert_eq!((found.len(), found[0].name.as_str()), (1, "plan.md"));
        let copy = mac.fetch("a", &found[0].path).unwrap();
        assert_eq!((copy.file_name().unwrap().to_str(), std::fs::read_to_string(&copy).unwrap().as_str()), (Some("plan.md"), "Launch on Thursday"));
        for outside in [root.join("private.txt"), root.join("ada/../private.txt"), root.join("macs.json"), root.join("ada")] {
            assert!(mac.fetch("a", &outside).is_err(), "{outside:?}")
        }
        assert!(mac.files("nobody").is_err());

        server.remove(&mac.id).unwrap();
        assert!(api.get::<Value>("/v1/me").is_err(), "a connection from before still works");
        // It hangs up at any point after the hello.
        for _ in 0..200 {
            let why = mac.connect().err().unwrap();
            assert!(why.is::<Unknown>(), "{why:#}")
        }
        drop(door);
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn only_the_gateway_itself_can_say_that_a_mac_was_removed() {
        let (root, server, code) = gateway("imposter");
        let mut mac = Gateway::join(&code, "Air", "air").unwrap();
        // Something else that has its address now, and hangs up as soon as it has said hello.
        let other = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let real = std::mem::replace(&mut mac.places, vec![format!("127.0.0.1:{}", other.local_addr().unwrap().port())]);
        std::thread::spawn(move || {
            for mut stream in other.incoming().flatten() {
                stream.read_exact(&mut [0; 48]).ok();
                stream.write_all(&random::<32>()).ok();
            }
        });
        for _ in 0..20 {
            assert!(!mac.connect().err().unwrap().is::<Unknown>())
        }
        mac.places = real;
        // A gateway that lost its list doesn't know the key, which isn't the same as removing it.
        let macs = std::mem::take(&mut lock(&server.saved).macs);
        assert!(!mac.connect().err().unwrap().is::<Unknown>());
        lock(&server.saved).macs = macs;
        assert!(mac.connect().is_ok());
        server.remove(&mac.id).unwrap();
        assert!(mac.connect().err().unwrap().is::<Unknown>());
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn a_mac_that_connects_again_takes_its_old_place() {
        let (root, server, code) = gateway("again");
        Gateway::join(&code, "Air", "air").unwrap();
        for (name, machine) in [("Mini", "mini"), ("Air 2", "air")] {
            let code = new_code();
            *lock(&server.code) = Some(code.clone());
            let port = server.listen(0).unwrap();
            Gateway::join(&invitation(&code, &[format!("127.0.0.1:{port}")]), name, machine).unwrap();
        }
        assert_eq!(server.saved().macs.iter().map(|m| m.name.clone()).collect::<Vec<_>>(), ["Mini", "Air 2"]);
        // While one copies everything, the others wait, and aren't taken for removed.
        *lock(&server.holding) = Some("somebody".into());
        let mac = &server.saved().macs[0];
        let mini = Gateway { name: String::new(), places: vec![format!("127.0.0.1:{}", server.listen(0).unwrap())], id: mac.id.clone(), key: mac.key.clone() };
        let why = mini.connect().err().unwrap();
        assert!(!why.is::<Unknown>() && why.to_string().contains("moving"), "{why:#}");
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn strays_are_kept_until_they_are_deleted() {
        let (root, server, code) = gateway("strays");
        let of = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        server.note_strays(&of(&["first"])).unwrap();
        server.note_strays(&of(&["a", "b"])).unwrap();
        server.swept(&of(&["a", "b"]), &of(&["b"])).unwrap();
        assert_eq!(server.saved().strays, of(&["first", "b"]));
        server.note_strays(&of(&["new"])).unwrap();
        Gateway::join(&code, "Air", "air").unwrap();
        let known = server.saved().macs;
        server.save(|saved| (saved.old, saved.pause, saved.gateway) = (of(&["old"]), true, sample_away().gateway)).unwrap();
        // The disk is full. This Mac is the gateway all the same, and that is saved once it can be.
        let file = root.join("macs.json");
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir_all(file.join("full")).unwrap();
        assert!(!server.arrive(&of(&["new"]), &known));
        let now = server.saved();
        assert!(now.on && now.gateway.is_none() && !now.pause && now.macs.is_empty());
        std::fs::remove_dir_all(&file).unwrap();
        for _ in 0..100 {
            if file.is_file() {
                break;
            }
            std::thread::sleep(Duration::from_millis(100))
        }
        let saved = Saved::read(&root.join("macs.json"));
        assert!(saved.on && saved.gateway.is_none() && saved.old.is_empty());
        assert_eq!(saved.strays, of(&["first", "b", "old"]));
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn what_was_given_up_never_happens() {
        let (act, wait) = or_never(|n: &mut i32| {
            *n += 1;
            *n
        });
        let mut n = 0;
        assert_eq!(wait(Duration::from_millis(1)), None);
        act(&mut n);
        assert_eq!(n, 0);
        let (act, wait) = or_never(|n: &mut i32| *n + 1);
        act(&mut n);
        assert_eq!(wait(Duration::ZERO), Some(1))
    }

    /// A Mac that was let in when this one was the gateway before doesn't get in again by itself.
    #[test]
    fn a_new_gateway_only_knows_the_old_one() {
        let (root, server, code) = gateway("anew");
        let lost = Gateway::join(&code, "Lost", "lost").unwrap();
        server.close(server.port());
        let mut old = None;
        let place = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut other = Server::new(root.join("other.json"), "Air".into(), Box::new(|| {}));
        other.place = Some((place, format!("127.0.0.1:{place}")));
        *lock(&other.saved) = server.saved();
        *lock(&other.engine) = Some(engine(&root.join("ada")));
        let other = Arc::new(other);
        assert!(other.offer(&[], |invitation, joined| {
            old = Some(Gateway::join(invitation, "Studio", "studio")?);
            assert!(joined());
            Ok(())
        })
        .unwrap());
        assert_eq!(other.saved().macs.iter().map(|m| m.name.clone()).collect::<Vec<_>>(), ["Studio"]);
        assert!(old.unwrap().connect().is_ok());
        let lost = Gateway { places: vec![format!("127.0.0.1:{place}")], ..lost };
        assert!(lost.connect().is_err());
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn a_gateway_that_stops_sharing_cuts_everybody_off() {
        let (root, server, code) = gateway("stop");
        let mac = Gateway::join(&code, "Air", "Air").unwrap();
        let (_door, api) = mac.connect().unwrap();
        let mut events = api.socket("/quiet").err();
        assert!(events.take().is_some(), "the stand-in has no sockets");
        let port = mac.places[0].rsplit_once(':').unwrap().1.parse().unwrap();
        server.close(port);
        assert!(api.get::<Value>("/v1/me").is_err());
        assert!(mac.connect().is_err());
        // The other Mac keeps its key, so it is back as soon as this is on again.
        assert_eq!(server.listen(port).unwrap(), port);
        assert!(mac.connect().is_ok());
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn a_quiet_connection_stays() {
        let (root, _server, code) = gateway("quiet");
        let (door, _api) = Gateway::join(&code, "Air", "Air").unwrap().connect().unwrap();
        let mut plain = TcpStream::connect((Ipv4Addr::LOCALHOST, door.port)).unwrap();
        std::thread::sleep(SILENCE + Duration::from_secs(3));
        plain.write_all(b"POST /echo HTTP/1.1\r\nContent-Length: 5\r\n\r\nhello").unwrap();
        let mut answer = [0; 43];
        plain.set_read_timeout(Some(PATIENCE)).unwrap();
        plain.read_exact(&mut answer).unwrap();
        assert!(answer.ends_with(b"hello"), "{}", String::from_utf8_lossy(&answer));
        std::fs::remove_dir_all(root).unwrap()
    }

    #[test]
    fn pieces_open_once_in_order_and_only_with_the_key() {
        let pair = || {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            let one = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
            (one, listener.accept().unwrap().0)
        };
        let piece = |way: &mut Way, words: &[u8]| {
            let nonce = way.nonce();
            let sealed = way.cipher.encrypt(&nonce, [&[DATA], words].concat().as_slice()).unwrap();
            [&(sealed.len() as u32).to_be_bytes(), sealed.as_slice()].concat()
        };
        let (key, hello) = ([7; 32], [1; 80]);
        let mut way = Way::new("mochis to gateway", &key, &hello);
        let (first, second) = (piece(&mut way, b"one"), piece(&mut way, b"two"));
        let mut bent = second.clone();
        *bent.last_mut().unwrap() ^= 1;
        let read = |key: &[u8; 32], hello: &[u8], pieces: &[&Vec<u8>]| {
            let (mut one, two) = pair();
            pieces.iter().for_each(|p| one.write_all(p).unwrap());
            drop(one);
            let (mut from, _to) = sealed(two, key, hello, true).unwrap();
            pieces.iter().map_while(|_| from.piece().ok().flatten()).collect::<Vec<_>>()
        };
        assert_eq!(read(&key, &hello, &[&first, &second]), [b"one", b"two"]);
        assert_eq!(read(&key, &hello, &[&first, &first]).len(), 1);
        assert_eq!(read(&key, &hello, &[&first, &bent]).len(), 1);
        assert_eq!(read(&key, &hello, &[&second]).len(), 0);
        assert_eq!(read(&[8; 32], &hello, &[&first]).len(), 0);
        // A copy of an old connection meets a new hello.
        assert_eq!(read(&key, &[2; 80], &[&first]).len(), 0);
    }

    #[test]
    fn going_over_to_a_gateway_leaves_this_macs_bots_behind() {
        let root = std::env::temp_dir().join(format!("mochis-macs-over-{}", std::process::id()));
        let file = root.join("macs.json");
        let mut s = State::new();
        preview::SCENES.iter().find(|(name, _)| *name == "chat").unwrap().1(&mut s);
        s.prefs.theme = crate::prefs::Theme::Dark;
        s.macs.server = Some(Arc::new(Server::new(file.clone(), "Air".into(), Box::new(|| {}))));
        let turn = s.macs.turn.load(Ordering::SeqCst);
        s.set_gateway(Some(Gateway { name: "Studio".into(), ..Default::default() }));
        assert!(s.bots.is_empty() && s.open.is_none() && s.link.is_none() && !s.is_gateway());
        assert_eq!((s.their_mac().as_str(), s.prefs.theme), ("Studio", crate::prefs::Theme::Dark));
        assert!(s.macs.turn.load(Ordering::SeqCst) > turn);
        assert_eq!(Saved::read(&file).gateway.unwrap().name, "Studio");
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        s.set_gateway(None);
        assert!(s.is_gateway() && Saved::read(&file).gateway.is_none());
        std::fs::remove_dir_all(root).unwrap()
    }
}
