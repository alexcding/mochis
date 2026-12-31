//! The bots' folders on a Mac that uses the bots of a gateway, kept the same as there, both ways.
//!
//! For each file the last version that both Macs had is remembered. What differs from it has changed, on this
//! side, the other, or both. If both changed it, both versions stay. A file is replaced only while it still is
//! the version that was meant, and one that is deleted goes to the Trash.
use crate::macs::Gateway;
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

/// Larger files stay where they are. They can still be opened one at a time.
pub const LARGEST: u64 = 100 << 20;
/// The most files of one bot that are looked at.
const MOST: usize = 3000;
const DEEPEST: usize = 12;
/// A file that changed less than this long ago may still be being written.
const SETTLED: i64 = 2_000_000_000;
/// How often both sides are compared.
const EVERY: Duration = Duration::from_secs(5);
/// Folders that tools fill, and can fill again.
pub const SKIPPED: [&str; 3] = ["node_modules", "target", "__pycache__"];

/// Only one comparison goes on at a time, also while a connection takes the place of another.
static TURN: Mutex<()> = Mutex::new(());

/// What tells a file from its other versions without reading it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    /// When it changed, in nanoseconds since 1970.
    at: i64,
    /// Whether it can be run.
    pub runs: bool,
}

impl Stamp {
    fn of(m: &fs::Metadata) -> Self {
        Self { size: m.len(), at: m.mtime() as i64 * 1_000_000_000 + m.mtime_nsec() as i64, runs: m.mode() & 0o100 != 0 }
    }
}

/// The files in a folder, by their path in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Tree {
    /// Whether all of it could be read. If not, a file that isn't listed may still be there.
    whole: bool,
    files: BTreeMap<String, Stamp>,
    /// Those that may still be being written.
    busy: BTreeSet<String>,
}

/// What a gateway has: the name of each bot, and its files.
pub type Trees = BTreeMap<String, (String, Tree)>;

fn is_skipped(name: &str) -> bool {
    name.starts_with('.') || SKIPPED.contains(&name)
}

pub fn tree(folder: &Path) -> Tree {
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64);
    let mut tree = Tree { whole: true, ..Default::default() };
    let mut folders = vec![(folder.to_path_buf(), String::new(), 0)];
    while let Some((folder, above, depth)) = folders.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            tree.whole = false;
            continue;
        };
        for entry in entries {
            let Ok(entry) = entry else {
                tree.whole = false;
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else { continue };
            if is_skipped(&name) {
                continue;
            }
            // Links are left out, so nothing outside the folder is ever read.
            let Ok(meta) = entry.metadata() else {
                tree.whole = false;
                continue;
            };
            let path = format!("{above}{name}");
            if meta.is_dir() {
                if depth < DEEPEST { folders.push((entry.path(), format!("{path}/"), depth + 1)) } else { tree.whole = false }
            } else if meta.is_file() {
                if tree.files.len() >= MOST {
                    tree.whole = false;
                    return tree;
                }
                let stamp = Stamp::of(&meta);
                if now - stamp.at < SETTLED {
                    tree.busy.insert(path.clone());
                }
                tree.files.insert(path, stamp);
            }
        }
    }
    tree
}

/// Where a file belongs, unless its name leads out of the folder.
fn place(folder: &Path, name: &str) -> Result<PathBuf> {
    let mut at = folder.canonicalize().context("The folder is gone")?;
    let mut parts = name.split('/').peekable();
    while let Some(part) = parts.next() {
        ensure!(!part.is_empty() && !is_skipped(part) && !part.contains('\0'), "“{name}” isn't a name for a shared file");
        at.push(part);
        let fits = |m: fs::Metadata| if parts.peek().is_some() { m.is_dir() } else { m.is_file() };
        ensure!(fs::symlink_metadata(&at).map_or_else(|e| e.kind() == ErrorKind::NotFound, fits), "Something else is in the place of “{name}”");
    }
    Ok(at)
}

fn hex(digest: Sha256) -> String {
    digest.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What tells the contents of a file from any other. None if there is no file.
fn sum(path: &Path) -> Result<Option<String>> {
    let mut file = match fs::File::open(path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        file => file?,
    };
    let (mut digest, mut part) = (Sha256::new(), vec![0; 64 << 10]);
    loop {
        match file.read(&mut part)? {
            0 => return Ok(Some(hex(digest))),
            count => digest.update(&part[..count]),
        }
    }
}

/// Moves something to the Trash. Tests don't fill the user's.
fn bin(path: &Path) -> Result<()> {
    if cfg!(test) || std::env::var_os("MOCHIS_DATA").is_some() {
        return Ok(if path.is_dir() { fs::remove_dir_all(path)? } else { fs::remove_file(path)? });
    }
    let done = std::process::Command::new("/usr/bin/trash").arg("-s").arg(path).output()?;
    ensure!(done.status.success(), "Couldn't move {} to the Trash", path.display());
    Ok(())
}

/// Deletes a file if it still is the version that was meant.
pub fn drop(folder: &Path, name: &str, was: &str) -> Result<bool> {
    let path = place(folder, name)?;
    match sum(&path)? {
        None => Ok(true),
        Some(now) if now == was => bin(&path).map(|()| true),
        Some(_) => Ok(false),
    }
}

/// A file on its way into a folder. Nobody sees it before it is whole.
pub struct Landing {
    path: PathBuf,
    new: PathBuf,
    file: fs::File,
    /// The version it takes the place of.
    was: Option<String>,
    digest: Sha256,
    size: u64,
    most: u64,
}

impl Landing {
    /// None if the file isn't the version it was meant to replace any more.
    pub fn new(folder: &Path, name: &str, was: Option<String>) -> Result<Option<Self>> {
        let path = place(folder, name)?;
        if sum(&path)? != was {
            return Ok(None);
        }
        let above = path.parent().context("The file has no folder")?;
        fs::create_dir_all(above)?;
        let new = above.join(format!(".mochis-{}", uuid::Uuid::new_v4()));
        let file = fs::OpenOptions::new().write(true).create_new(true).mode(0o644).open(&new)?;
        Ok(Some(Self { path, new, file, was, digest: Sha256::new(), size: 0, most: LARGEST }))
    }

    pub fn add(&mut self, part: &[u8]) -> Result<()> {
        self.size += part.len() as u64;
        ensure!(self.size <= self.most, "The file is too large");
        self.digest.update(part);
        Ok(self.file.write_all(part)?)
    }

    fn sum(&self) -> String {
        hex(self.digest.clone())
    }

    /// Puts the file in its place. None if that has changed meanwhile.
    pub fn finish(self, size: u64, runs: bool) -> Result<Option<Stamp>> {
        ensure!(self.size == size, "The file changed on the way");
        if sum(&self.path)? != self.was {
            return Ok(None);
        }
        self.file.set_permissions(fs::Permissions::from_mode(if runs { 0o755 } else { 0o644 }))?;
        fs::rename(&self.new, &self.path)?;
        Ok(Some(Stamp::of(&self.file.metadata()?)))
    }
}

impl Drop for Landing {
    fn drop(&mut self) {
        // It is there only if it didn't get to its place.
        fs::remove_file(&self.new).ok();
    }
}

// The Mac that isn't the gateway

/// The last version of a file that both Macs had.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Agreed {
    sum: String,
    here: Stamp,
    there: Stamp,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Shelf {
    /// The name of the bot's folder on this Mac.
    folder: String,
    files: BTreeMap<String, Agreed>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Book(BTreeMap<String, Shelf>);

#[derive(Debug, PartialEq)]
enum Step {
    /// Both have deleted it.
    Forget,
    /// Deleted here, so there too.
    DropThere,
    DropHere,
    Send,
    Fetch,
    /// It is on both, and nobody knows whether it is the same.
    Compare,
}

fn plan(here: &Tree, there: &Tree, agreed: &BTreeMap<String, Agreed>) -> Vec<(String, Step)> {
    let names: BTreeSet<&String> = here.files.keys().chain(there.files.keys()).chain(agreed.keys()).collect();
    let mut steps: Vec<(String, Step)> = vec![];
    for name in names {
        let (h, t, was) = (here.files.get(name), there.files.get(name), agreed.get(name));
        // One that both have agreed on isn't being written, however new it is.
        let busy_here = here.busy.contains(name) && h != was.map(|w| &w.here);
        let busy_there = there.busy.contains(name) && t != was.map(|w| &w.there);
        if busy_here || busy_there || h.into_iter().chain(t).any(|f| f.size > LARGEST) {
            continue;
        }
        // Something that isn't listed is only gone if the list is whole.
        // Something new is sent all the same: the other side takes it only if it has none by that name.
        let known = was.is_some_and(|w| h == Some(&w.here));
        if h.is_none() && !here.whole || t.is_none() && !there.whole && (h.is_none() || known) {
            continue;
        }
        let step = match (h, t, was) {
            (None, None, _) => Step::Forget,
            (Some(h), Some(t), Some(was)) => match (*h == was.here, *t == was.there) {
                (true, true) => continue,
                (true, false) => Step::Fetch,
                (false, true) => Step::Send,
                (false, false) => Step::Compare,
            },
            (Some(_), Some(_), None) => Step::Compare,
            (Some(h), None, Some(was)) if *h == was.here => Step::DropHere,
            (Some(_), None, _) => Step::Send,
            (None, Some(t), Some(was)) if *t == was.there => Step::DropThere,
            (None, Some(_), _) => Step::Fetch,
        };
        steps.push((name.clone(), step))
    }
    // First what goes, so a file whose name only changed in its capitals finds its place free.
    steps.sort_by_key(|(_, step)| !matches!(step, Step::DropHere | Step::DropThere));
    steps
}

/// A name for the version of this Mac, beside the gateway's.
fn aside(path: &Path, me: &str) -> PathBuf {
    let word = |part: Option<&std::ffi::OsStr>| part.unwrap_or_default().to_string_lossy().into_owned();
    let (stem, end) = (word(path.file_stem()), path.extension().map_or(String::new(), |e| format!(".{}", e.to_string_lossy())));
    let me = clean(me);
    (1..).map(|n| if n == 1 { format!("{stem} (from {me}){end}") } else { format!("{stem} (from {me} {n}){end}") }).map(|name| path.with_file_name(name)).find(|p| fs::symlink_metadata(p).is_err()).unwrap()
}

/// A name that a file or folder can have.
fn clean(name: &str) -> String {
    let name: String = name.chars().map(|c| if c.is_control() || "/:".contains(c) { '-' } else { c }).take(60).collect();
    let name = name.trim().trim_start_matches('.').trim();
    if name.is_empty() { "Bot".into() } else { name.into() }
}

fn read<T: DeserializeOwned + Default>(file: &Path) -> T {
    fs::read(file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

/// Where the folders are on this Mac, and what is remembered about them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Places {
    pub root: PathBuf,
    pub book: PathBuf,
}

impl Places {
    fn write(&self, book: &Book) -> Result<()> {
        fs::create_dir_all(self.book.parent().context("No place for the list of files")?)?;
        let new = self.book.with_extension("new");
        fs::remove_file(&new).ok();
        fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&new)?.write_all(&serde_json::to_vec(book)?)?;
        Ok(fs::rename(new, &self.book)?)
    }

    /// The folder of each bot.
    pub fn folders(&self) -> BTreeMap<String, PathBuf> {
        let book: Book = read(&self.book);
        book.0.into_iter().map(|(bot, shelf)| (bot, self.root.join(shelf.folder))).collect()
    }

    /// Puts the folders in the Trash, once nothing is written to them any more.
    pub fn clear(self) {
        std::thread::spawn(move || {
            let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
            for folder in self.folders().into_values().filter(|f| f.is_dir()) {
                if let Err(e) = bin(&folder) {
                    eprintln!("{e:#}")
                }
            }
            fs::remove_file(&self.book).ok();
            // Only if nothing else is in it.
            fs::remove_dir(&self.root).ok();
        });
    }
}

/// How the last comparison went.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    pub folders: BTreeMap<String, PathBuf>,
    pub fault: Option<String>,
    /// What can't be kept the same.
    pub short: Option<String>,
    /// A file that the gateway doesn't take, as it has another version that isn't in its list.
    pub refused: Option<String>,
    /// Whether any file came, went or changed.
    pub moved: bool,
}

/// One bot's folder, while it is compared.
struct Work<'a> {
    gateway: &'a Gateway,
    bot: &'a str,
    folder: PathBuf,
    me: &'a str,
}

impl Work<'_> {
    fn fetch(&self, name: &str, was: Option<String>, there: Stamp) -> Result<Option<Agreed>> {
        let Some(mut new) = Landing::new(&self.folder, name, was)? else { return Ok(None) };
        let size = self.gateway.pull(self.bot, Path::new(name), |part| new.add(part))?;
        let sum = new.sum();
        Ok(new.finish(size, there.runs)?.map(|here| Agreed { sum, here, there }))
    }

    fn send(&self, name: &str, here: Stamp, was: Option<&Agreed>, there: Option<Stamp>, whole: bool) -> Result<Option<Agreed>> {
        let path = place(&self.folder, name)?;
        if let (Some(was), Some(there)) = (was, there)
            && here.runs == there.runs
            && sum(&path)?.as_ref() == Some(&was.sum)
        {
            // It was only saved again.
            return Ok(Some(Agreed { here, there, sum: was.sum.clone() }));
        }
        let was = was.filter(|_| there.is_some() || !whole).map(|was| was.sum.as_str());
        let (mut file, mut digest) = (fs::File::open(path)?, Sha256::new());
        let there = self.gateway.put(self.bot, name, was, here, |part| {
            let count = file.read(part)?;
            digest.update(&part[..count]);
            Ok(count)
        })?;
        Ok(there.map(|there| Agreed { sum: hex(digest), here, there }))
    }

    fn compare(&self, name: &str, here: Stamp, there: Stamp) -> Result<Option<Agreed>> {
        let path = place(&self.folder, name)?;
        let mine = sum(&path)?;
        let Some(mut new) = Landing::new(&self.folder, name, mine.clone())? else { return Ok(None) };
        let size = self.gateway.pull(self.bot, Path::new(name), |part| new.add(part))?;
        let theirs = new.sum();
        if mine.as_ref() == Some(&theirs) {
            return Ok(Some(Agreed { sum: theirs, here, there }));
        }
        ensure!(new.size == size, "The file changed on the way");
        // The gateway's keeps the name. The other one goes there next, as a new file.
        fs::rename(&path, aside(&path, self.me))?;
        new.was = None;
        Ok(new.finish(size, there.runs)?.map(|here| Agreed { sum: theirs, here, there }))
    }
}

/// Compares every bot's folder once.
fn round(gateway: &Gateway, places: &Places, there: &Trees, me: &str, on: &dyn Fn() -> bool) -> Result<Report> {
    let old: Book = read(&places.book);
    let (mut book, mut report) = (old.clone(), Report::default());
    for (bot, (name, there)) in there {
        if !book.0.contains_key(bot) {
            let name = clean(name);
            let taken = |f: &String| fs::symlink_metadata(places.root.join(f)).is_ok() || book.0.values().any(|s| s.folder.eq_ignore_ascii_case(f));
            let folder = (1..).map(|n| if n == 1 { name.clone() } else { format!("{name} {n}") }).find(|f| !taken(f)).unwrap();
            book.0.insert(bot.clone(), Shelf { folder, ..Default::default() });
            // Its name is kept before anything is in it, or it would be taken for somebody else's.
            places.write(&book)?
        }
        let shelf = book.0.get_mut(bot).unwrap();
        let folder = places.root.join(&shelf.folder);
        if !folder.is_dir() {
            // Somebody who throws away the whole folder doesn't mean the bot's own files. It comes back.
            shelf.files.clear();
            fs::create_dir_all(&folder)?
        }
        let here = tree(&folder);
        if !here.whole || !there.whole {
            report.short.get_or_insert(format!("{name} has more files than can be synced, or folders that are too deep or can't be read. Some files are only on one Mac."));
        }
        let work = Work { gateway, bot, folder, me };
        for (name, step) in plan(&here, there, &shelf.files) {
            if !on() {
                break;
            }
            let (h, t, was) = (here.files.get(&name).copied(), there.files.get(&name).copied(), shelf.files.get(&name).cloned());
            let unlisted = step == Step::Send && t.is_none() && !there.whole;
            let gone = |yes: bool| if yes { Ok(None) } else { Err(None) };
            // The new version both have, none if it is gone from both, or an error. An error without words
            // is a file that changed just now, which the next comparison sees.
            let result: Result<Option<Agreed>, Option<anyhow::Error>> = match (step, h, t, was) {
                (Step::Forget, ..) => Ok(None),
                (Step::DropHere, _, _, Some(was)) => drop(&work.folder, &name, &was.sum).map_err(Some).and_then(gone),
                (Step::DropThere, _, _, Some(was)) => gateway.drop(bot, &name, &was.sum).map_err(Some).and_then(gone),
                (Step::Fetch, _, Some(t), was) => work.fetch(&name, was.filter(|_| h.is_some()).map(|w| w.sum), t).map_err(Some).and_then(|a| a.map(Some).ok_or(None)),
                (Step::Send, Some(h), t, was) => work.send(&name, h, was.as_ref(), t, there.whole).map_err(Some).and_then(|a| a.map(Some).ok_or(None)),
                (Step::Compare, Some(h), Some(t), _) => work.compare(&name, h, t).map_err(Some).and_then(|a| a.map(Some).ok_or(None)),
                _ => Err(None),
            };
            match result {
                Ok(Some(agreed)) => {
                    report.moved = true;
                    shelf.files.insert(name, agreed);
                }
                Ok(None) => {
                    report.moved = true;
                    shelf.files.remove(&name);
                }
                Err(None) if unlisted => {
                    let why = format!("“{name}” can't be synced. The gateway has too many files in that folder, and another version of this one. Give yours another name.");
                    report.short = Some(why.clone());
                    report.refused.get_or_insert(why);
                }
                Err(None) => {}
                Err(Some(e)) => {
                    // One file that can't be read doesn't hold up the others. A gateway that is gone does.
                    if gateway.greet().is_err() {
                        if book != old {
                            places.write(&book)?
                        }
                        return Err(e);
                    }
                    report.fault.get_or_insert(format!("Couldn't sync “{name}”. {e:#}"));
                }
            }
        }
    }
    // A bot that is gone leaves its folder to the user.
    book.0.retain(|bot, _| there.contains_key(bot));
    if book != old {
        places.write(&book)?
    }
    report.folders = places.folders();
    Ok(report)
}

/// Whether nothing is left to do, and nothing on this Mac would stay behind.
fn is_settled(places: &Places, there: &Trees) -> Result<bool> {
    let book: Book = read(&places.book);
    for (bot, (name, there)) in there {
        let Some(shelf) = book.0.get(bot) else { return Ok(false) };
        let mut here = tree(&places.root.join(&shelf.folder));
        if let Some((file, _)) = here.files.iter().find(|(file, f)| f.size > LARGEST && there.files.get(*file).is_none_or(|t| t.size != f.size)) {
            bail!("“{file}” in the folder of {name} is over 100 MB, so it can't be synced. Move it somewhere else first.")
        }
        ensure!(here.whole, "The folder of {name} on this Mac has too many files, or folders that are too deep or can't be read, so some may not be synced. Move those out of it first.");
        let mut there = there.clone();
        (here.busy, there.busy) = Default::default();
        if !plan(&here, &there, &shelf.files).is_empty() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// What is in the folders here that never syncs, such as hidden files. All of it was made on this Mac.
pub fn left_out(places: &Places) -> Vec<String> {
    let mut found = vec![];
    let mut folders: Vec<PathBuf> = places.folders().into_values().collect();
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            let (name, kind) = (entry.file_name().to_string_lossy().into_owned(), entry.file_type());
            let skipped = is_skipped(&name) || kind.as_ref().is_ok_and(|k| k.is_symlink());
            if skipped && name != ".DS_Store" && !name.starts_with(".mochis-") {
                found.push(entry.path().strip_prefix(&places.root).unwrap_or(&entry.path()).display().to_string())
            } else if !skipped && kind.is_ok_and(|k| k.is_dir()) {
                folders.push(entry.path())
            }
        }
    }
    found.sort();
    found
}

/// Compares the folders until they are the same.
pub fn settle(gateway: &Gateway, places: &Places, me: &str, on: &dyn Fn() -> bool) -> Result<()> {
    let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
    let mut quiet = 0;
    while quiet < 40 {
        ensure!(on(), "Stopped");
        let (_, trees) = gateway.trees("")?.context("It didn't list its files")?;
        let report = round(gateway, places, &trees, me, on)?;
        if let Some(fault) = report.fault {
            bail!("{fault}")
        }
        if let Some(why) = report.refused {
            bail!("{why}")
        }
        // What this round sent shows in the next list.
        if !report.moved && is_settled(places, &trees)? {
            return Ok(());
        }
        quiet = if report.moved { 0 } else { quiet + 1 };
        std::thread::sleep(Duration::from_millis(500))
    }
    bail!("The files on this Mac keep changing")
}

/// Makes sure that a folder which was copied some other way has every file of a bot on the gateway, as it
/// is now. `before` is how they were when that copy was made.
pub fn fill(gateway: &Gateway, bot: &str, before: Option<&Tree>, there: &Tree, folder: &Path, on: &dyn Fn() -> bool) -> Result<()> {
    let here = tree(folder);
    for (name, stamp) in &there.files {
        ensure!(on(), "Stopped");
        let same = before.and_then(|b| b.files.get(name)) == Some(stamp);
        if same && here.files.get(name).is_some_and(|f| f.size == stamp.size) {
            continue;
        }
        let was = sum(&place(folder, name)?)?;
        let mut new = Landing::new(folder, name, was)?.context("A file here changed")?;
        new.most = u64::MAX;
        let size = gateway.pull(bot, Path::new(name), |part| new.add(part)).with_context(|| format!("Couldn't copy “{name}”"))?;
        new.finish(size, stamp.runs)?.with_context(|| format!("Couldn't copy “{name}”"))?;
    }
    Ok(())
}

/// Sends the files of a folder on this Mac that a bot on the gateway doesn't have yet. `there` is what it has.
/// Says what couldn't be sent.
pub fn push(gateway: &Gateway, bot: &str, there: &Tree, folder: &Path, on: &dyn Fn() -> bool) -> Result<Vec<String>> {
    let (here, mut left) = (tree(folder), vec![]);
    for (name, stamp) in &here.files {
        ensure!(on(), "Stopped");
        if there.files.contains_key(name) {
            continue;
        }
        if stamp.size > LARGEST {
            left.push(format!("“{name}” is over 100 MB, and stays on this Mac."));
            continue;
        }
        let mut file = fs::File::open(place(folder, name)?)?;
        gateway.put(bot, name, None, *stamp, |part| Ok(file.read(part)?)).with_context(|| format!("Couldn't copy “{name}”"))?;
    }
    Ok(left)
}

/// Keeps the folders the same for as long as `on` says.
pub fn follow(gateway: Gateway, places: Places, me: String, on: impl Fn() -> bool + Send + 'static, tell: impl Fn(Report) + Send + 'static) {
    std::thread::spawn(move || {
        let (mut seen, mut trees, mut last) = (String::new(), Trees::new(), None);
        while on() {
            {
                let _turn = TURN.lock().unwrap_or_else(|broken| broken.into_inner());
                if !on() {
                    return;
                }
                let result = gateway.trees(&seen).and_then(|new| {
                    if let Some((digest, new)) = new {
                        (seen, trees) = (digest, new)
                    }
                    round(&gateway, &places, &trees, &me, &on)
                });
                match result {
                    Ok(report) => {
                        if last.as_ref() != Some(&report) {
                            tell(report.clone())
                        }
                        last = Some(report)
                    }
                    // The window says it if the gateway is away.
                    Err(e) => eprintln!("Couldn't sync the files. {e:#}"),
                }
            }
            for _ in 0..EVERY.as_millis() / 250 {
                if !on() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(250))
            }
        }
    });
}

/// Tells one state of a gateway's folders from another.
pub fn digest(trees: &Trees) -> String {
    hex(Sha256::new().chain_update(serde_json::to_vec(trees).unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::macs::tests::gateway;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// Writes a file that has been left alone for a while, each a little newer than the last.
    fn write(folder: &Path, name: &str, text: &str) {
        static AGE: AtomicU64 = AtomicU64::new(0);
        let path = folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, text).unwrap();
        let at = SystemTime::now() - Duration::from_secs(9000) + Duration::from_secs(AGE.fetch_add(1, Ordering::SeqCst));
        fs::File::options().write(true).open(path).unwrap().set_modified(at).unwrap()
    }

    fn text(folder: &Path, name: &str) -> String {
        fs::read_to_string(folder.join(name)).unwrap_or_else(|_| "-".into())
    }

    /// A gateway with one bot's folder, and a Mac that uses it.
    struct Two {
        root: PathBuf,
        there: PathBuf,
        here: PathBuf,
        gateway: Gateway,
        places: Places,
        server: std::sync::Arc<crate::macs::Server>,
    }

    impl Two {
        fn new(name: &str) -> Self {
            let (root, server, code) = gateway(name);
            let (there, second) = (root.join("ada"), root.join("second"));
            write(&there, "notes/plan.md", "Launch on Thursday");
            let places = Places { root: second.join("Mochis"), book: second.join("macs-files.json") };
            Self { there, here: places.root.join("Ada"), gateway: Gateway::join(&code, "Air", "air").unwrap(), places, server, root }
        }

        fn sync(&self) -> Report {
            let (_, trees) = self.gateway.trees("").unwrap().unwrap();
            let report = round(&self.gateway, &self.places, &trees, "Air", &|| true).unwrap();
            // What just came is left alone at first. Nobody writes to it here, so it can go on at once.
            for folder in [&self.here, &self.there] {
                assert!(fs::read_dir(folder).into_iter().flatten().flatten().all(|f| !f.file_name().to_string_lossy().starts_with(".mochis")))
            }
            report
        }

        fn both(&self, name: &str) -> (String, String) {
            (text(&self.here, name), text(&self.there, name))
        }
    }

    impl Drop for Two {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.root).ok();
        }
    }

    fn same(text: &str) -> (String, String) {
        (text.into(), text.into())
    }

    #[test]
    fn what_changes_on_one_mac_changes_on_the_other() {
        let two = Two::new("both-ways");
        assert!(two.sync().moved);
        assert_eq!(two.both("notes/plan.md"), same("Launch on Thursday"));
        write(&two.here, "notes/plan.md", "Launch on Friday");
        write(&two.here, "new/deep/list.txt", "eggs");
        write(&two.there, "answer.txt", "42");
        fs::set_permissions(two.here.join("new/deep/list.txt"), fs::Permissions::from_mode(0o755)).unwrap();
        two.sync();
        assert_eq!(two.both("notes/plan.md"), same("Launch on Friday"));
        assert_eq!(two.both("new/deep/list.txt"), same("eggs"));
        assert_eq!(two.both("answer.txt"), same("42"));
        assert!(fs::metadata(two.there.join("new/deep/list.txt")).unwrap().mode() & 0o100 != 0);

        let agreed = two.sync();
        assert!(!agreed.moved && agreed.fault.is_none(), "{agreed:?}");
        let (seen, _) = two.gateway.trees("").unwrap().unwrap();
        // The new files may count as busy for a moment, which is a state of its own.
        assert!(two.gateway.trees(&seen).unwrap().is_none_or(|(now, _)| now != seen));

        write(&two.there, "notes/plan.md", "Launch on Monday");
        two.sync();
        assert_eq!(two.both("notes/plan.md"), same("Launch on Monday"));
        // Large enough for many pieces, each way.
        let long = "plum ".repeat(200_000);
        write(&two.here, "long.txt", &long);
        two.sync();
        assert!(two.both("long.txt") == same(&long));
        assert_eq!(two.server.saved().macs.len(), 1)
    }

    #[test]
    fn if_both_changed_a_file_both_versions_stay() {
        let two = Two::new("clash");
        two.sync();
        write(&two.here, "notes/plan.md", "Mine");
        write(&two.there, "notes/plan.md", "Theirs");
        // The same on both, from somewhere else, is no clash.
        write(&two.here, "same.txt", "same");
        write(&two.there, "same.txt", "same");
        two.sync();
        two.sync();
        assert_eq!(two.both("notes/plan.md"), same("Theirs"));
        assert_eq!(two.both("notes/plan (from Air).md"), same("Mine"));
        assert_eq!(fs::read_dir(two.here.join("notes")).unwrap().count(), 2);
        assert_eq!(fs::read_dir(&two.here).unwrap().count(), 2, "no second same.txt");

        // Whoever changed it means more than whoever deleted it.
        fs::remove_file(two.there.join("same.txt")).unwrap();
        write(&two.here, "same.txt", "still needed");
        fs::remove_file(two.here.join("notes/plan.md")).unwrap();
        write(&two.there, "notes/plan.md", "Newer");
        two.sync();
        assert_eq!(two.both("same.txt"), same("still needed"));
        assert_eq!(two.both("notes/plan.md"), same("Newer"))
    }

    #[test]
    fn only_a_file_that_was_deleted_goes() {
        let two = Two::new("deleted");
        for name in ["a.txt", "b.txt", "c.txt"] {
            write(&two.there, name, name)
        }
        two.sync();
        fs::remove_file(two.here.join("a.txt")).unwrap();
        fs::remove_file(two.there.join("b.txt")).unwrap();
        fs::rename(two.here.join("c.txt"), two.here.join("C.txt")).unwrap();
        // It only just came, and under this name it could still be being written.
        write(&two.here, "C.txt", "c.txt");
        two.sync();
        assert_eq!((two.both("a.txt"), two.both("b.txt")), (same("-"), same("-")));
        let names = |of: &Path| tree(of).files.into_keys().collect::<Vec<_>>();
        assert_eq!((names(&two.here), names(&two.there)), (vec!["C.txt".into(), "notes/plan.md".to_owned()], vec!["C.txt".into(), "notes/plan.md".to_owned()]));

        // Without its folder, a Mac doesn't say that everything in it was deleted.
        fs::remove_dir_all(&two.here).unwrap();
        // The gateway's files only just came too.
        std::thread::sleep(Duration::from_millis(2100));
        two.sync();
        assert_eq!(two.both("C.txt"), same("c.txt"));
        // Nor does a gateway.
        fs::rename(&two.there, two.root.join("moved")).unwrap();
        two.sync();
        assert_eq!(text(&two.here, "C.txt"), "c.txt");
        fs::rename(two.root.join("moved"), &two.there).unwrap();
        // Or one that couldn't list everything.
        let (here, mut there) = (tree(&two.here), tree(&two.there));
        there.whole = false;
        there.files.clear();
        let book: Book = read(&two.places.book);
        assert_eq!(plan(&here, &there, &book.0["a"].files), [])
    }

    #[test]
    fn new_files_go_even_if_the_other_side_has_too_many_to_list() {
        let two = Two::new("many");
        two.sync();
        write(&two.here, "notes.md", "new");
        write(&two.here, "notes/plan.md", "edited");
        write(&two.here, ".env", "secret");
        let (_, mut trees) = two.gateway.trees("").unwrap().unwrap();
        trees.get_mut("a").unwrap().1.whole = false;
        let report = round(&two.gateway, &two.places, &trees, "Air", &|| true).unwrap();
        assert_eq!((two.both("notes.md"), two.both("notes/plan.md")), (same("new"), same("edited")));
        assert!(report.short.unwrap().starts_with("Ada has more files") && report.fault.is_none());
        // An edit of one that isn't in the list goes too.
        write(&two.here, "notes.md", "newer");
        trees.get_mut("a").unwrap().1.files.remove("notes.md");
        round(&two.gateway, &two.places, &trees, "Air", &|| true).unwrap();
        assert_eq!(two.both("notes.md"), same("newer"));
        // One that changed there too, unseen, stays as it is on both, and the user is told.
        write(&two.here, "notes.md", "mine");
        write(&two.there, "notes.md", "theirs");
        let report = round(&two.gateway, &two.places, &trees, "Air", &|| true).unwrap();
        assert_eq!(two.both("notes.md"), ("mine".into(), "theirs".into()));
        assert!(report.refused.unwrap().contains("notes.md"));
        write(&two.there, "notes.md", "newer");
        write(&two.here, "notes.md", "newer");
        two.sync();
        assert_eq!(left_out(&two.places), ["Ada/.env"]);
        settle(&two.gateway, &two.places, "Air", &|| true).unwrap();
        for n in 0..MOST {
            fs::write(two.here.join(format!("{n}")), "").unwrap()
        }
        let (_, trees) = two.gateway.trees("").unwrap().unwrap();
        assert!(is_settled(&two.places, &trees).unwrap_err().to_string().contains("too many files"))
    }

    #[test]
    fn a_file_is_only_replaced_while_it_is_the_one_that_was_meant() {
        let two = Two::new("meant");
        let folder = &two.there;
        let was = sum(&folder.join("notes/plan.md")).unwrap();
        let mut new = Landing::new(folder, "notes/plan.md", was.clone()).unwrap().unwrap();
        new.add(b"New").unwrap();
        write(folder, "notes/plan.md", "Written meanwhile");
        assert_eq!(new.finish(3, false).unwrap(), None);
        assert_eq!(text(folder, "notes/plan.md"), "Written meanwhile");
        assert!(Landing::new(folder, "notes/plan.md", None).unwrap().is_none());
        assert!(!super::drop(folder, "notes/plan.md", &was.unwrap()).unwrap());
        // One that stopped halfway leaves nothing.
        let mut half = Landing::new(folder, "half.txt", None).unwrap().unwrap();
        half.add(b"ha").unwrap();
        assert!(half.finish(4, false).is_err());
        assert_eq!((text(folder, "half.txt"), fs::read_dir(folder).unwrap().count()), ("-".into(), 1));

        // A file that is still being written waits.
        fs::write(folder.join("now.txt"), "ha").unwrap();
        two.sync();
        assert_eq!(text(&two.here, "now.txt"), "-");
        write(folder, "now.txt", "half and whole");
        two.sync();
        assert_eq!(text(&two.here, "now.txt"), "half and whole")
    }

    #[test]
    fn nothing_outside_the_folder_is_touched() {
        let two = Two::new("outside");
        two.sync();
        std::os::unix::fs::symlink(&two.root, two.there.join("out")).unwrap();
        std::os::unix::fs::symlink(two.root.join("private.txt"), two.there.join("link.txt")).unwrap();
        let stamp = Stamp { size: 1, at: 0, runs: false };
        let private = sum(&two.root.join("private.txt")).unwrap().unwrap();
        for name in ["../new.txt", "/tmp/mochis-new.txt", "out/new.txt", "out/private.txt", "link.txt", ".zshrc", "a/../../new.txt", "", "a//b", "notes"] {
            let put = two.gateway.put("a", name, None, stamp, |_| Ok(0));
            assert!(put.is_err(), "{name}");
            assert!(two.gateway.drop("a", name, &private).is_err(), "{name}")
        }
        assert!(two.gateway.put("nobody", "a.txt", None, stamp, |_| Ok(0)).is_err());
        assert!(!two.root.join("new.txt").exists() && text(&two.root, "private.txt") == "not for bots");
        two.sync();
        assert!(!two.here.join("out").exists() && !two.here.join("link.txt").exists())
    }

    #[test]
    fn a_folder_of_the_users_own_is_left_alone() {
        let two = Two::new("own");
        write(&two.here, "mine.txt", "mine");
        let folders = two.sync().folders;
        assert_eq!(folders["a"], two.places.root.join("Ada 2"));
        assert!(!two.there.join("mine.txt").exists());
        assert_eq!((clean("../a/b:c"), clean(" . "), clean("Ada")), ("-a-b-c".into(), "Bot".into(), "Ada".into()));
        two.places.clone().clear();
        for _ in 0..200 {
            if !two.places.book.exists() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20))
        }
        std::thread::sleep(Duration::from_millis(50));
        assert!(!folders["a"].exists() && text(&two.here, "mine.txt") == "mine")
    }
}
