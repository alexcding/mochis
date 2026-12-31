//! A copy of everything the bots know, kept in the user's iCloud Drive, so another Mac can take over
//! if this one is lost. One Mac at a time makes them. Nothing reads them but a restore.
//!
//! The engine writes the copy itself, without logins or keys. It is sealed here before it is saved,
//! with a key made from the recovery code, which the user keeps.
use crate::api::Api;
use crate::forms::time_zone;
use crate::phone::hex;
use crate::prefs::{Prefs, Section};
use crate::state::State;
use crate::types::{Bot, Channel};
use anyhow::{Context, Result, anyhow, bail, ensure};
use chacha20poly1305::aead::{Aead, KeyInit, OsRng, Payload, rand_core::RngCore};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use rune::{TextEdit, Tx};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufReader, BufWriter, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// What the first bytes of a copy say, which is also what every part of it is sealed with.
const MARK: &[u8; 8] = b"BOTSCPY1";
/// The largest part that is read. The engine sends 8 MiB at a time.
const LARGEST: u32 = 32 << 20;
/// How long after a copy the next one may be made, and how long after one that failed.
const EVERY: i64 = 60;
const AGAIN: i64 = 10;
/// How many of the newest copies are kept, and for how many more days the last one of each.
const NEWEST: usize = 3;
const DAYS: usize = 7;
/// The time for the engine to write a copy, or to take one in.
const LONG: Duration = Duration::from_secs(30 * 60);
/// The letters of a recovery code. None of them look alike.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const STAMP: &str = "%Y-%m-%dT%H%M%SZ";

/// What is kept between runs. It holds the code, so only the user may read the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub on: bool,
    /// This Mac's folder among the copies.
    pub mac: String,
    pub code: String,
    /// Whether this Mac has yet to say that it makes the copies now.
    claim: bool,
    /// When the last copy was made.
    pub last: Option<DateTime<Utc>>,
}

/// The Mac that makes the copies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Server {
    pub mac: String,
    pub name: String,
}

/// A copy that can be restored.
#[derive(Clone, Debug, PartialEq)]
pub struct Copy {
    pub file: PathBuf,
    pub mac: String,
    /// The name of the Mac that made it.
    pub name: String,
    pub at: DateTime<Utc>,
    pub size: u64,
}

/// What the settings show, and what the next copy waits for.
#[derive(Default)]
pub struct Desk {
    file: PathBuf,
    /// The folder in iCloud Drive.
    place: PathBuf,
    pub saved: Saved,
    /// Whether anything has changed since the last copy.
    pub changed: bool,
    tried: Option<DateTime<Utc>>,
    /// What is going on.
    pub busy: Option<&'static str>,
    pub fault: Option<String>,
    pub done: Option<String>,
    pub server: Option<Server>,
    pub copies: Vec<Copy>,
    /// The copy that is about to be restored, and the code typed for it.
    pub picked: Option<PathBuf>,
    pub code: TextEdit,
}

/// The first part of a copy: what is in it, and where the chats were in the sidebar.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Label {
    size: u64,
    sha256: String,
    /// The groups' ids and names. A restored one has another id.
    groups: Vec<(String, String)>,
    pinned: Vec<String>,
    hidden: Vec<String>,
    muted: Vec<String>,
    sections: Vec<Section>,
}

/// Why no copy was made, when that isn't a fault: another Mac makes them now.
#[derive(Debug)]
struct Taken(Server);

impl std::fmt::Display for Taken {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{} makes the backups now, so this Mac has stopped.", self.0.name)
    }
}
impl std::error::Error for Taken {}

/// A new recovery code: 120 random bits, in groups of four letters.
fn new_code() -> String {
    let mut random = [0; 24];
    OsRng.fill_bytes(&mut random);
    let letters: Vec<char> = random.iter().map(|b| LETTERS[usize::from(b % 32)] as char).collect();
    letters.chunks(4).map(|part| part.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// A code as it was made, whatever way it was typed.
fn tidy(code: &str) -> String {
    let letters: Vec<char> = code.to_uppercase().chars().filter(char::is_ascii_alphanumeric).map(|c| match c { 'O' => '0', 'I' | 'L' => '1', c => c }).collect();
    letters.chunks(4).map(|part| part.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

// A copy's file

fn cipher(code: &str) -> XChaCha20Poly1305 {
    // The code is random and long enough that guessing it is hopeless, so it needs no slow hash.
    XChaCha20Poly1305::new(Key::from_slice(&Sha256::digest(format!("Bots backup {code}"))))
}

/// The number of a part, which also says whether it is the last, so none can be moved or cut off.
fn nonce(start: &[u8; 16], at: u64, last: bool) -> XNonce {
    let mut nonce = [0; 24];
    nonce[..16].copy_from_slice(start);
    nonce[16..].copy_from_slice(&(at << 1 | u64::from(last)).to_be_bytes());
    nonce.into()
}

struct Sealer<W> {
    out: W,
    cipher: XChaCha20Poly1305,
    start: [u8; 16],
    at: u64,
}

impl<W: Write> Sealer<W> {
    fn new(mut out: W, code: &str) -> Result<Self> {
        let mut start = [0; 16];
        OsRng.fill_bytes(&mut start);
        out.write_all(MARK)?;
        out.write_all(&start)?;
        Ok(Self { out, cipher: cipher(code), start, at: 0 })
    }

    fn part(&mut self, bytes: &[u8], last: bool) -> Result<()> {
        let sealed = self.cipher.encrypt(&nonce(&self.start, self.at, last), Payload { msg: bytes, aad: MARK }).map_err(|_| anyhow!("Couldn't seal the backup"))?;
        self.at += 1;
        self.out.write_all(&[u8::from(last)])?;
        self.out.write_all(&u32::try_from(sealed.len())?.to_be_bytes())?;
        Ok(self.out.write_all(&sealed)?)
    }
}

struct Opener<R> {
    from: R,
    cipher: XChaCha20Poly1305,
    start: [u8; 16],
    at: u64,
    over: bool,
}

impl<R: Read> Opener<R> {
    fn new(mut from: R, code: &str) -> Result<Self> {
        let (mut mark, mut start) = ([0; 8], [0; 16]);
        from.read_exact(&mut mark).and_then(|()| from.read_exact(&mut start)).context("This backup isn't complete")?;
        ensure!(&mark == MARK, "This isn't a backup that this version of Mochis can read.");
        Ok(Self { from, cipher: cipher(code), start, at: 0, over: false })
    }

    /// The next part, or nothing after the last one.
    fn part(&mut self) -> Result<Option<Vec<u8>>> {
        if self.over {
            return Ok(None);
        }
        let mut head = [0; 5];
        self.from.read_exact(&mut head).context("This backup isn't complete")?;
        let size = u32::from_be_bytes([head[1], head[2], head[3], head[4]]);
        ensure!(size <= LARGEST, "This backup is damaged.");
        let mut sealed = vec![0; size as usize];
        self.from.read_exact(&mut sealed).context("This backup isn't complete")?;
        self.over = head[0] == 1;
        let opened = self.cipher.decrypt(&nonce(&self.start, self.at, self.over), Payload { msg: &sealed, aad: MARK });
        self.at += 1;
        match opened {
            Ok(bytes) => Ok(Some(bytes)),
            Err(_) if self.at == 1 => bail!("That code doesn't open this backup."),
            Err(_) => bail!("This backup is damaged."),
        }
    }
}

// The folder in iCloud Drive

/// Where copies go. An app that runs on other data than the user's stays out of their iCloud Drive.
fn place() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let own = std::env::var_os("MOCHIS_CLOUD").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("MOCHIS_DATA")?).join("cloud")));
    own.unwrap_or_else(|| home.join("Library/Mobile Documents/com~apple~CloudDocs")).join("Bots Backup")
}

fn is_there(place: &Path) -> Result<()> {
    ensure!(place.parent().is_some_and(Path::is_dir), "iCloud Drive is off on this Mac. Turn it on in System Settings.");
    Ok(())
}

fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// Writes a file so that it is either all there or not at all.
fn write(file: &Path, value: &impl Serialize) -> Result<()> {
    let new = file.with_extension("new");
    fs::remove_file(&new).ok();
    let mut out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?;
    out.write_all(&serde_json::to_vec_pretty(value)?)?;
    Ok(fs::rename(new, file)?)
}

fn server(place: &Path) -> Option<Server> {
    read(&place.join("server.json"))
}

/// Makes sure that only this Mac makes copies: it stops if another does, unless it is taking over.
fn hold(place: &Path, me: &Server, claim: bool) -> Result<()> {
    match server(place) {
        Some(other) if other.mac != me.mac && !claim => Err(Taken(other).into()),
        Some(same) if same == *me => Ok(()),
        _ => write(&place.join("server.json"), me),
    }
}

fn made(file: &Path) -> Option<DateTime<Utc>> {
    let name = file.file_name()?.to_str()?.strip_suffix(".bots")?;
    Some(NaiveDateTime::parse_from_str(name, STAMP).ok()?.and_utc())
}

/// One Mac's copies, newest first.
fn copies(folder: &Path) -> Vec<Copy> {
    let mac = folder.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let name = read::<Server>(&folder.join("mac.json")).map_or_else(|| "Another Mac".into(), |s| s.name);
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    let mut all: Vec<Copy> = files
        .filter_map(|f| Some(Copy { at: made(&f.path())?, file: f.path(), mac: mac.clone(), name: name.clone(), size: f.metadata().ok()?.len() }))
        .collect();
    all.sort_by_key(|copy| std::cmp::Reverse(copy.at));
    all
}

fn every_copy(place: &Path) -> Vec<Copy> {
    let folders = fs::read_dir(place).into_iter().flatten().flatten().filter(|f| f.path().is_dir());
    let mut all: Vec<Copy> = folders.flat_map(|f| copies(&f.path())).collect();
    all.sort_by_key(|copy| std::cmp::Reverse(copy.at));
    all
}

/// The copies to remove: all but the newest few, and the last one of each recent day.
fn spare(all: &[Copy]) -> Vec<&Copy> {
    let mut days = HashSet::new();
    let day = |copy: &&Copy| copy.at.with_timezone(&Local).date_naive();
    all.iter().enumerate().filter(|(at, copy)| {
        let first = days.len() < DAYS && days.insert(day(copy));
        *at >= NEWEST && !first
    }).map(|(_, copy)| copy).collect()
}

// Making one

/// Everything a copy needs, taken from the window.
struct Order {
    saved: Saved,
    place: PathBuf,
    /// A file on this disk, where the copy is put together.
    draft: PathBuf,
    name: String,
    bots: Vec<String>,
    label: Label,
}

impl Order {
    fn me(&self) -> Server {
        Server { mac: self.saved.mac.clone(), name: self.name.clone() }
    }

    /// Makes sure this Mac is the one that makes copies.
    fn hold(&self) -> Result<()> {
        is_there(&self.place)?;
        fs::create_dir_all(self.place.join(&self.saved.mac))?;
        hold(&self.place, &self.me(), self.saved.claim)
    }
}

/// Everything the engine knows about some bots, ready to be read in parts.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Export {
    export_id: String,
    pub size: u64,
    pub sha256: String,
    pub chunks: Vec<String>,
}

/// `whole` also takes the groups' chats and the settings of the whole engine, which only an engine of its own
/// should take in.
pub fn export(api: &Api, bots: &[String], whole: bool) -> Result<Export> {
    let body = json!({
        "agentIds": bots, "includeFiles": true, "includeSettings": true, "includeHistory": true,
        "includeChannelMessages": whole, "includeServerPreferences": whole,
    });
    api.slow_post("/v1/instance-transfer-large/export/begin", body, LONG)
}

impl Export {
    pub fn chunk(&self, api: &Api, at: usize) -> Result<Vec<u8>> {
        let bytes = api.bytes("/v1/instance-transfer-chunks/export/chunk", json!({"exportId": self.export_id, "index": at}))?;
        ensure!(hex(&Sha256::digest(&bytes)) == self.chunks[at], "A part was damaged on the way.");
        Ok(bytes)
    }

    /// Lets the engine forget it.
    pub fn done(&self, api: &Api) {
        api.send("POST", "/v1/instance-transfer-chunks/export/done", Some(json!({"exportId": self.export_id}))).ok();
    }
}

fn make(api: &Api, mut order: Order) -> Result<DateTime<Utc>> {
    let (folder, me) = (order.place.join(&order.saved.mac), order.me());
    let export = export(api, &order.bots, true)?;
    (order.label.size, order.label.sha256) = (export.size, export.sha256.clone());
    let sealed = || -> Result<()> {
        fs::remove_file(&order.draft).ok();
        let out = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&order.draft)?;
        let mut out = Sealer::new(BufWriter::new(out), &order.saved.code)?;
        out.part(&serde_json::to_vec(&order.label)?, export.chunks.is_empty())?;
        for at in 0..export.chunks.len() {
            out.part(&export.chunk(api, at)?, at + 1 == export.chunks.len())?
        }
        out.out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        Ok(())
    }();
    export.done(api);
    let now = Utc::now();
    let file = folder.join(format!("{}.bots", now.format(STAMP)));
    // iCloud never sees half a copy: it is moved there when it is whole.
    if let Err(e) = sealed.and_then(|()| Ok(fs::rename(&order.draft, &file).or_else(|_| fs::copy(&order.draft, &file).map(|_| ()))?)) {
        fs::remove_file(&order.draft).ok();
        fs::remove_file(&file).ok();
        return Err(e);
    }
    fs::remove_file(&order.draft).ok();
    if read::<Server>(&folder.join("mac.json")).as_ref() != Some(&me) {
        write(&folder.join("mac.json"), &me)?
    }
    for copy in spare(&copies(&folder)) {
        fs::remove_file(&copy.file).ok();
    }
    Ok(now)
}

// Restoring one

/// What came back: each bot's old and new id, and what the user should know.
#[derive(Default)]
pub struct Back {
    pub bots: Vec<(String, String)>,
    pub groups: Vec<Channel>,
    pub notes: Vec<String>,
}

struct Restored {
    label: Label,
    back: Back,
}

fn restore(api: &Api, file: &Path, code: &str) -> Result<Restored> {
    let mut copy = Opener::new(BufReader::new(File::open(file).context("Couldn't open the backup")?), code)?;
    let label: Label = serde_json::from_slice(&copy.part()?.unwrap_or_default())?;
    let back = take_in(api, label.size, &label.sha256, true, || copy.part())?;
    Ok(Restored { label, back })
}

/// Gives the engine what another one wrote, part by part, and has it make those bots.
/// `whole` also takes the settings of the whole engine, in place of the ones it has.
pub fn take_in(api: &Api, size: u64, sha256: &str, whole: bool, mut next: impl FnMut() -> Result<Option<Vec<u8>>>) -> Result<Back> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Upload {
        upload_id: String,
        chunk_bytes: usize,
        received: Vec<usize>,
    }
    let upload: Upload = api.post("/v1/instance-transfer-large/upload/begin", json!({"size": size, "sha256": sha256}))?;
    let (mut held, mut at) = (vec![], 0);
    let mut send = |part: &[u8]| -> Result<()> {
        if !upload.received.contains(&at) {
            let path = format!("/v1/instance-transfer-chunks/upload/chunk?uploadId={}&index={at}&sha256={}", upload.upload_id, hex(&Sha256::digest(part)));
            api.send_bytes(&path, part.to_vec())?
        }
        at += 1;
        Ok(())
    };
    let sent = || -> Result<()> {
        ensure!(upload.chunk_bytes > 0, "The engine can't take a backup.");
        while let Some(bytes) = next()? {
            held.extend(bytes);
            while held.len() >= upload.chunk_bytes {
                send(&held[..upload.chunk_bytes])?;
                held.drain(..upload.chunk_bytes);
            }
        }
        if held.is_empty() { Ok(()) } else { send(&held) }
    }();
    if let Err(e) = sent {
        api.send("POST", "/v1/instance-transfer-chunks/upload/abort", Some(json!({"uploadId": upload.upload_id}))).ok();
        return Err(e);
    }
    #[derive(Deserialize)]
    struct Preview {
        token: String,
        agents: Vec<Keyed>,
        #[serde(default)]
        warnings: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Keyed {
        key: String,
        #[serde(default)]
        name: String,
    }
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct New {
        agent_id: String,
    }
    #[derive(Deserialize)]
    struct Applied {
        agents: Vec<New>,
        #[serde(default)]
        skipped: Vec<Keyed>,
        #[serde(default)]
        warnings: Vec<String>,
    }
    let known: HashSet<String> = api.get::<Vec<Channel>>("/v1/channels")?.into_iter().map(|c| c.id).collect();
    let preview: Preview = api.slow_post("/v1/instance-transfer-chunks/upload/finish", json!({"uploadId": upload.upload_id}), LONG)?;
    let keys: Vec<&str> = preview.agents.iter().map(|a| a.key.as_str()).collect();
    let body = json!({"token": preview.token, "keys": keys, "includeSettings": true, "includeServerPreferences": whole, "timezone": time_zone()});
    let applied: Applied = api.slow_post("/v1/instance-transfer-full-copy/apply", body, LONG)?;
    let came = keys.iter().filter(|key| !applied.skipped.iter().any(|s| s.key == **key));
    let bots = came.zip(&applied.agents).map(|(old, new)| ((*old).to_owned(), new.agent_id.clone())).collect();
    let missed = applied.skipped.iter().map(|s| format!("{} couldn't be restored.", s.name));
    let notes = missed.chain(preview.warnings).chain(applied.warnings).collect();
    let groups = api.get::<Vec<Channel>>("/v1/channels")?.into_iter().filter(|c| !known.contains(&c.id)).collect();
    Ok(Back { bots, groups, notes })
}

/// The old and new id of every bot and group that came. Groups are known by their names.
pub fn ids(groups: &[(String, String)], back: &Back) -> Vec<(String, String)> {
    let mut free: Vec<&Channel> = back.groups.iter().collect();
    let mut ids = back.bots.clone();
    for (old, name) in groups {
        if let Some(at) = free.iter().position(|c| c.name == *name) {
            ids.push((old.clone(), free.remove(at).id.clone()))
        }
    }
    ids
}

/// Puts restored chats where they were in the sidebar, under their new ids.
fn put_back(prefs: &mut Prefs, back: &Restored) {
    let ids = ids(&back.label.groups, &back.back);
    let new = |list: &[String]| -> Vec<String> { list.iter().filter_map(|old| ids.iter().find(|(id, _)| id == old).map(|(_, new)| new.clone())).collect() };
    prefs.pinned.extend(new(&back.label.pinned));
    prefs.hidden.extend(new(&back.label.hidden));
    prefs.muted.extend(new(&back.label.muted));
    for section in &back.label.sections {
        let chats = new(&section.chats);
        match prefs.sections.iter_mut().find(|s| s.name == section.name) {
            Some(same) => same.chats.extend(chats),
            None => prefs.sections.push(Section { chats, ..section.clone() }),
        }
    }
}

// What the user does

impl State {
    /// Goes on with what was chosen last time.
    pub fn start_backup(&mut self, file: PathBuf) {
        self.backup.saved = read(&file).unwrap_or_default();
        (self.backup.file, self.backup.place, self.backup.changed) = (file, place(), true);
        let Some(app) = self.app.clone() else { return };
        std::thread::spawn(move || {
            loop {
                std::thread::sleep(Duration::from_secs(60));
                app.update(|s, tx| {
                    if s.is_backup_due(Utc::now()) {
                        s.back_up()
                    }
                    tx.instant()
                })
            }
        });
    }

    fn is_backup_due(&self, now: DateTime<Utc>) -> bool {
        // A clock that was set back must not stop the backups.
        let past = |at: Option<DateTime<Utc>>, minutes| at.is_none_or(|at| at > now || (now - at).num_minutes() >= minutes);
        let b = &self.backup;
        self.is_gateway() && !self.is_moving() && b.saved.on && b.changed && b.busy.is_none() && self.link.is_some() && !self.bots.is_empty() && past(b.saved.last, EVERY) && past(b.tried, AGAIN)
    }

    fn save_backup(&mut self) {
        if self.backup.file.as_os_str().is_empty() {
            return;
        }
        if let Err(e) = write(&self.backup.file, &self.backup.saved) {
            self.backup.fault = Some(format!("Couldn't save this setting. {e:#}"))
        }
    }

    pub fn open_backups(&mut self) {
        self.pick_backup(None);
        self.find_backups()
    }

    /// Looks for copies, off the main thread: iCloud may have to fetch a file first.
    pub fn find_backups(&mut self) {
        let Some(app) = self.app.clone() else { return };
        let place = self.backup.place.clone();
        std::thread::spawn(move || {
            let (server, copies) = (server(&place), every_copy(&place));
            app.update(move |s, tx| {
                (s.backup.server, s.backup.copies) = (server, copies);
                tx.instant()
            })
        });
    }

    /// Turns the backups on or off. Turning them on makes this Mac the only one that makes them.
    pub fn flip_backup(&mut self) {
        // Only the Mac that runs the bots writes to its iCloud Drive.
        if !self.is_gateway() {
            return;
        }
        (self.backup.fault, self.backup.done) = (None, None);
        if self.backup.saved.on {
            self.backup.saved.on = false;
            return self.save_backup();
        }
        if let Err(e) = is_there(&self.backup.place) {
            self.backup.fault = Some(format!("{e:#}"));
            return;
        }
        let saved = &mut self.backup.saved;
        if saved.mac.is_empty() {
            saved.mac = uuid::Uuid::new_v4().to_string()
        }
        if saved.code.is_empty() {
            saved.code = new_code()
        }
        (saved.on, saved.claim) = (true, true);
        self.save_backup();
        self.back_up()
    }

    pub fn back_up(&mut self) {
        if !self.is_gateway() || self.is_moving() || self.backup.busy.is_some() || !self.backup.saved.on || self.bots.is_empty() || self.link.is_none() {
            return;
        }
        let b = &mut self.backup;
        (b.busy, b.changed, b.tried, b.done) = (Some("Backing up"), false, Some(Utc::now()), None);
        let label = Label {
            groups: self.channels.iter().map(|c| (c.id.clone(), c.name.clone())).collect(),
            pinned: self.prefs.pinned.clone(),
            hidden: self.prefs.hidden.clone(),
            muted: self.prefs.muted.clone(),
            sections: self.prefs.sections.clone(),
            ..Default::default()
        };
        let order = Order {
            saved: self.backup.saved.clone(),
            place: self.backup.place.clone(),
            draft: self.backup.file.with_extension("draft"),
            name: String::new(),
            bots: self.bots.iter().map(|b: &Bot| b.id.clone()).collect(),
            label,
        };
        let held = move |_: &Api| {
            let order = Order { name: mac_name(), ..order };
            order.hold().map(|()| order)
        };
        self.ask(held, State::held)
    }

    /// This Mac makes the copies now. It has taken over once, so if another one takes over from here
    /// on, this one stops, even when this copy fails.
    fn held(&mut self, answer: Result<Order>, tx: &mut Tx) {
        let order = match answer {
            Ok(order) => order,
            Err(e) => return self.backed_up(Err(e), tx),
        };
        if std::mem::take(&mut self.backup.saved.claim) {
            self.save_backup()
        }
        if self.link.is_none() {
            (self.backup.busy, self.backup.changed) = (None, true);
            return;
        }
        self.ask(move |api| make(api, order), State::backed_up)
    }

    fn backed_up(&mut self, answer: Result<DateTime<Utc>>, _: &mut Tx) {
        self.backup.busy = None;
        match answer {
            Ok(at) => {
                (self.backup.saved.last, self.backup.fault) = (Some(at), None);
                self.save_backup()
            }
            Err(e) => {
                self.backup.changed = true;
                let words = format!("{e:#}");
                // Said once in the window too, so backups can't stop without the user knowing.
                if self.backup.fault.is_none() {
                    self.notice = Some(format!("The backup didn't work. {words}"))
                }
                if let Ok(Taken(other)) = e.downcast() {
                    (self.backup.saved.on, self.backup.server) = (false, Some(other));
                    self.notice = Some(words.clone());
                    self.save_backup()
                }
                self.backup.fault = Some(words)
            }
        }
        self.find_backups()
    }

    /// Whether the code for a copy has to be typed: this Mac only knows its own.
    pub fn asks_code(&self, copy: &Copy) -> bool {
        copy.mac != self.backup.saved.mac || self.backup.saved.code.is_empty()
    }

    pub fn pick_backup(&mut self, file: Option<PathBuf>) {
        let b = &mut self.backup;
        (b.picked, b.code, b.fault, b.done) = (file, TextEdit::new(""), None, None);
        b.code.focused = true
    }

    pub fn restore_backup(&mut self) {
        let Some(copy) = self.backup.copies.iter().find(|c| Some(&c.file) == self.backup.picked.as_ref()).cloned() else { return };
        if !self.is_gateway() || self.is_moving() || self.backup.busy.is_some() || self.link.is_none() {
            return;
        }
        let typed = self.asks_code(&copy);
        let code = if typed { tidy(&self.backup.code.text) } else { self.backup.saved.code.clone() };
        if code.is_empty() {
            return;
        }
        (self.backup.busy, self.backup.fault) = (Some("Restoring"), None);
        let used = code.clone();
        self.ask(
            move |api| restore(api, &copy.file, &code),
            move |s, answer, _| {
                s.backup.busy = None;
                match answer {
                    Ok(back) => {
                        // This Mac takes the code over, so the user has only one to keep.
                        if typed && s.backup.saved.last.is_none() && !s.backup.saved.on {
                            s.backup.saved.code = used;
                            s.save_backup()
                        }
                        s.restored(back)
                    }
                    Err(e) => s.backup.fault = Some(format!("{e:#}")),
                }
            },
        )
    }

    fn restored(&mut self, back: Restored) {
        put_back(&mut self.prefs, &back);
        self.save_prefs();
        self.pick_backup(None);
        let bots = back.back.bots.len();
        let first = format!("Restored {bots} {}.", if bots == 1 { "bot" } else { "bots" });
        self.backup.done = Some([first].into_iter().chain(back.back.notes).collect::<Vec<_>>().join(" "));
        self.backup.changed = true;
        self.refresh()
    }
}

/// This Mac's name, as the user knows it.
fn mac_name() -> String {
    let answer = std::process::Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).output();
    answer.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|name| !name.is_empty()).unwrap_or_else(|| "This Mac".into())
}

/// Backups that lead nowhere, for pictures of the settings.
#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Desk {
    let at = |stamp: &str| DateTime::parse_from_rfc3339(stamp).unwrap_or_default().to_utc();
    let copy = |mac: &str, name: &str, stamp: &str, size| Copy { file: format!("/{mac}/{stamp}").into(), mac: mac.into(), name: name.into(), at: at(stamp), size };
    let saved = Saved { on: true, mac: "a".into(), code: "7K2M-9QXD-4TRB-0HWE-V3NA-61CJ".into(), claim: false, last: Some(at("2026-12-29T14:05:00Z")) };
    let copies = vec![copy("a", "Mac Studio", "2026-12-29T14:05:00Z", 18 << 20), copy("a", "Mac Studio", "2026-12-28T21:40:00Z", 17 << 20), copy("b", "MacBook Air", "2026-12-20T08:12:00Z", 640 << 10)];
    Desk { server: Some(Server { mac: "a".into(), name: "Mac Studio".into() }), saved, copies, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("bots-backup-{name}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn sealed(code: &str, parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Sealer::new(vec![], code).unwrap();
        for (at, part) in parts.iter().enumerate() {
            out.part(part, at + 1 == parts.len()).unwrap()
        }
        out.out
    }

    fn opened(bytes: &[u8], code: &str) -> Result<Vec<Vec<u8>>> {
        let mut from = Opener::new(bytes, code)?;
        std::iter::from_fn(|| from.part().transpose()).collect()
    }

    #[test]
    fn a_copy_opens_only_whole_and_with_its_code() {
        let code = new_code();
        let bytes = sealed(&code, &[b"label", b"one", b"two"]);
        assert_eq!(opened(&bytes, &code).unwrap(), [&b"label"[..], b"one", b"two"]);
        assert!(!bytes.windows(5).any(|w| w == b"label"));
        assert!(opened(&bytes, &new_code()).unwrap_err().to_string().contains("code"));
        // Each part takes 5 bytes before it and 16 after.
        let (first, second) = (24 + 5 + 5 + 16, 24 + 5 + 5 + 16 + 5 + 3 + 16);
        assert!(opened(&bytes[..second], &code).is_err(), "cut after a part");
        let swapped = [&bytes[..first], &bytes[second..], &bytes[first..second]].concat();
        assert!(opened(&swapped, &code).is_err(), "out of order");
        let mut early = bytes[..second].to_vec();
        early[first] = 1;
        assert!(opened(&early, &code).is_err(), "made to look like the end");
        let mut changed = bytes.clone();
        *changed.last_mut().unwrap() ^= 1;
        assert!(opened(&changed, &code).is_err());
        assert!(opened(b"something else entirely, and long", &code).is_err());
    }

    #[test]
    fn a_code_can_be_typed_any_way() {
        let code = new_code();
        assert_eq!((code.len(), tidy(&code)), (29, code.clone()));
        assert_eq!(tidy(&format!(" {} ", code.to_lowercase().replace('-', " "))), code);
        assert_eq!(tidy("oil0-ABCD"), "0110-ABCD");
        assert_ne!(code, new_code());
    }

    #[test]
    fn old_copies_thin_out() {
        let at = |day: i64, hour: i64| DateTime::from_timestamp(1_800_000_000, 0).unwrap() - chrono::Duration::hours(day * 24 + hour);
        let copy = |at| Copy { file: PathBuf::new(), mac: String::new(), name: String::new(), at, size: 0 };
        let all: Vec<Copy> = (0..20).flat_map(|day| (0..3).map(move |hour| (day, hour))).map(|(day, hour)| copy(at(day, hour))).collect();
        let gone = spare(&all);
        let kept: Vec<&Copy> = all.iter().filter(|c| !gone.contains(c)).collect();
        assert_eq!(kept.len(), NEWEST + DAYS - 1);
        assert_eq!(kept[..NEWEST], all[..NEWEST].iter().collect::<Vec<_>>());
        assert!(spare(&all[..2]).is_empty());
    }

    #[test]
    fn copies_are_found_by_name() {
        let place = folder("found");
        for (mac, file) in [("a", "2026-12-29T140500Z.bots"), ("a", "notes.txt"), ("a", "half.bots"), ("b", "2026-12-30T090000Z.bots")] {
            fs::create_dir_all(place.join(mac)).unwrap();
            fs::write(place.join(mac).join(file), "x").unwrap()
        }
        write(&place.join("a/mac.json"), &Server { mac: "a".into(), name: "Studio".into() }).unwrap();
        let found: Vec<_> = every_copy(&place).into_iter().map(|c| (c.mac, c.name)).collect();
        assert_eq!(found, [("b".into(), "Another Mac".into()), ("a".to_owned(), "Studio".to_owned())]);
        fs::remove_dir_all(place).unwrap()
    }

    #[test]
    fn one_mac_makes_them_and_another_takes_over() {
        let cloud = folder("one");
        let mac = |name: &str| {
            let mut s = State::new();
            (s.backup.place, s.backup.file) = (cloud.join("Bots Backup"), cloud.join(format!("{name}.json")));
            s
        };
        let (mut old, mut new) = (mac("old"), mac("new"));
        old.flip_backup();
        assert!(old.backup.saved.on && old.backup.fault.is_none(), "{:?}", old.backup.fault);
        let me = |s: &State| Server { mac: s.backup.saved.mac.clone(), name: "Mac".into() };
        let place = old.backup.place.clone();
        fs::create_dir_all(&place).unwrap();
        hold(&place, &me(&old), old.backup.saved.claim).unwrap();
        hold(&place, &me(&old), false).unwrap();
        assert_eq!(read::<Saved>(&old.backup.file).unwrap(), old.backup.saved);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(&old.backup.file).unwrap().permissions().mode() & 0o777, 0o600);
        new.flip_backup();
        hold(&place, &me(&new), new.backup.saved.claim).unwrap();
        assert_eq!(server(&place), Some(me(&new)));
        // Taking over is over with at once, so a copy that fails doesn't leave it to happen again.
        let order = |s: &State| Order { saved: s.backup.saved.clone(), place: place.clone(), draft: PathBuf::new(), name: "Mac".into(), bots: vec![], label: Label::default() };
        let mine = order(&new);
        assert!(new.backup.saved.claim && mine.hold().is_ok());
        new.backup.busy = Some("Backing up");
        new.held(Ok(mine), &mut Tx::default());
        assert!(!new.backup.saved.claim && new.backup.busy.is_none() && new.backup.changed);
        assert!(!read::<Saved>(&new.backup.file).unwrap().claim && order(&new).hold().is_ok());
        let code = old.backup.saved.code.clone();
        let taken = hold(&place, &me(&old), false).unwrap_err();
        old.backup.busy = Some("Backing up");
        old.backed_up(Err(taken), &mut Tx::default());
        assert!(!old.backup.saved.on && old.backup.busy.is_none() && old.notice.is_some());
        old.flip_backup();
        assert_eq!(old.backup.saved.code, code, "turning it on again keeps the code");
        fs::remove_dir_all(cloud).unwrap()
    }

    #[test]
    fn only_the_gateway_writes_to_icloud_drive() {
        let cloud = folder("gateway");
        let mut s = State::new();
        (s.backup.place, s.backup.file) = (cloud.join("Bots Backup"), cloud.join("own.json"));
        s.macs = crate::macs::sample_away();
        s.flip_backup();
        assert!(!s.backup.saved.on);
        // Not even one that made backups before it went over to a gateway.
        s.backup.saved.on = true;
        s.back_up();
        assert!(!s.is_backup_due(Utc::now()) && s.backup.busy.is_none());
        assert_eq!(fs::read_dir(&cloud).unwrap().count(), 0);
        fs::remove_dir_all(cloud).unwrap()
    }

    #[test]
    fn nothing_is_written_without_icloud_drive() {
        let mut s = State::new();
        s.backup.place = std::env::temp_dir().join("mochis-no-such-folder/Bots Backup");
        s.flip_backup();
        assert!(!s.backup.saved.on && s.backup.fault.is_some());
        assert!(!s.backup.place.exists());
    }

    #[test]
    fn restored_chats_go_back_to_their_places() {
        let group = |id: &str, name: &str| serde_json::from_value::<Channel>(json!({"id": id, "name": name})).unwrap();
        let words = |list: &[&str]| list.iter().map(|w| (*w).to_owned()).collect::<Vec<_>>();
        let label = Label {
            groups: vec![("g1".into(), "Team".into())],
            pinned: words(&["g1", "a", "gone"]),
            sections: vec![Section { name: "Work".into(), chats: words(&["b"]), closed: true }],
            ..Default::default()
        };
        let bots = vec![("a".into(), "a2".into()), ("b".into(), "b2".into())];
        let mut prefs = Prefs { pinned: words(&["here"]), ..Default::default() };
        put_back(&mut prefs, &Restored { label, back: Back { bots, groups: vec![group("g2", "Team")], notes: vec![] } });
        assert_eq!(prefs.pinned, ["here", "g2", "a2"]);
        assert_eq!(prefs.sections, [Section { name: "Work".into(), chats: words(&["b2"]), closed: true }]);
    }
}
