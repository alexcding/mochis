//! Pictures: those that come with messages, from the preview the engine makes of each (which also reaches a
//! Mac that uses a gateway, through its door), and the bots' own picture files that are on this Mac. They are
//! drawn small in the chat and the library, and one at a time large, over the whole window.
use crate::api::{Api, Refused, encode};
use crate::state::State;
use anyhow::{Context, Result, bail};
use rune::{AppHandle, ImageCache, Pixels};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long to wait before asking again for one that didn't come.
const AGAIN: Duration = Duration::from_secs(30);
/// How many are kept. Each is up to 768 pixels a side, and one let go is fetched again when it is seen.
const KEPT: usize = 100;
/// One seen this recently is on screen, or was a moment ago, and is kept even past KEPT: letting it go would
/// only fetch it again, and let go another that is, over and over.
const SEEN: Duration = Duration::from_secs(5);
/// How many are read at once. Reading a large one takes a lot of memory for a moment.
const AT_ONCE: usize = 4;
/// The longest side of a picture kept for the library. A photo there can be far larger.
const SMALL: u32 = 256;
/// The longest side of an attachment's picture made here, as the engine makes its previews.
const PREVIEW: u32 = 768;
/// Above this, a file isn't read to be shown: it could take a lot of memory.
const WHOLE: u64 = 20 << 20;

/// A picture as it is drawn, and how large the picture itself is, which its pixels may be smaller than.
pub type Shown = (Pixels, [u32; 2]);

enum Picture {
    Coming,
    Here(Pixels, [u32; 2]),
    /// When it didn't come, to ask again later; or never, for a file that can't be shown as it is now.
    Missing(Option<Instant>),
}

/// Kept by attachment, which never changes, or by file and the time it changed. The view asks for them as it
/// draws, so they come wherever they are shown: a chat, a group, a thread, what was found, or the library.
#[derive(Default)]
pub struct Pictures(Mutex<Store>);

#[derive(Default)]
struct Store {
    all: HashMap<String, Picture>,
    /// When each that is here was last seen.
    seen: HashMap<String, Instant>,
}

impl Store {
    fn arrived(&mut self, key: String, picture: Picture, now: Instant) {
        if matches!(picture, Picture::Here(..)) {
            self.seen.insert(key.clone(), now);
        }
        self.all.insert(key, picture);
        if self.seen.len() <= KEPT {
            return;
        }
        // Those not seen for longest go first, and none that is on screen.
        let mut old: Vec<(Instant, String)> = self.seen.iter().filter(|(_, at)| now.duration_since(**at) >= SEEN).map(|(key, at)| (*at, key.clone())).collect();
        old.sort();
        for (_, key) in old.into_iter().take(self.seen.len() - KEPT) {
            self.seen.remove(&key);
            self.all.remove(&key);
        }
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

impl Pictures {
    /// An attachment's picture, once it has come. The first time, it is asked for. `size` is how large its file is.
    pub fn attachment(&self, s: &State, id: &str, size: u64) -> Option<Shown> {
        let link = s.link.as_ref();
        let (api, id_) = (link.map(|l| l.api.clone()), id.to_owned());
        self.want(id, link.map(|l| l.app.clone()), move || preview(&api.context("No engine")?, &id_, size))
    }

    /// Whether an attachment's picture can't be drawn, so that it is shown by its name instead.
    pub fn attachment_failed(&self, id: &str) -> bool {
        matches!(lock(&self.0).all.get(id), Some(Picture::Missing(None)))
    }

    /// A small picture of a file on this Mac, once it has been read. `changed` is when the file here changed,
    /// so a new version is read again.
    pub fn file(&self, s: &State, path: &Path, changed: i64) -> Option<Shown> {
        let path_ = path.to_owned();
        self.want(&format!("file:{changed}:{}", path.display()), s.app.clone(), move || read_small(&path_))
    }

    /// Lets every attachment that didn't come be asked for again, as when the link is back.
    pub fn ask_again(&self) {
        lock(&self.0).all.retain(|key, picture| key.starts_with("file:") || !matches!(picture, Picture::Missing(_)))
    }

    fn want(&self, key: &str, app: Option<AppHandle<State>>, load: impl FnOnce() -> Result<Shown> + Send + 'static) -> Option<Shown> {
        let mut store = lock(&self.0);
        match store.all.get(key) {
            Some(Picture::Here(pixels, size)) => {
                let shown = Some((pixels.clone(), *size));
                store.seen.insert(key.to_owned(), Instant::now());
                return shown;
            }
            Some(Picture::Coming) => return None,
            Some(Picture::Missing(None)) => return None,
            Some(Picture::Missing(Some(at))) if at.elapsed() < AGAIN => return None,
            _ => {}
        }
        let app = app?;
        store.all.insert(key.to_owned(), Picture::Coming);
        let key = key.to_owned();
        std::thread::spawn(move || {
            let picture = few_at_once(load);
            if let Err(e) = &picture {
                eprintln!("A picture didn't come. {e:#}")
            }
            // A file that can't be shown stays so until it changes, and so does an attachment that can't. One that
            // didn't come is asked for again in a while, so the window is drawn then, though nothing else changes.
            let again = picture.as_ref().is_err_and(|e| !e.is::<CantShow>()) && !key.starts_with("file:");
            let later = app.clone();
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                let now = Instant::now();
                let missing = Picture::Missing(again.then_some(now));
                lock(&s.pictures.0).arrived(key, picture.map_or(missing, |(pixels, size)| Picture::Here(pixels, size)), now);
                tx.instant()
            });
            if again {
                std::thread::sleep(AGAIN);
                later.update(|_: &mut State, tx: &mut rune::Tx| tx.instant())
            }
        });
        None
    }

    /// Whether a file's small picture couldn't be made, as it is too large or rune can't read it.
    pub fn file_failed(&self, path: &Path, changed: i64) -> bool {
        matches!(lock(&self.0).all.get(&format!("file:{changed}:{}", path.display())), Some(Picture::Missing(_)))
    }

    /// Puts in a picture that is already here, as the made-up states do.
    pub fn put(&self, key: &str, pixels: Pixels) {
        let (width, height) = pixels.size();
        lock(&self.0).arrived(key.to_owned(), Picture::Here(pixels, [width, height]), Instant::now());
    }
}

/// Runs `read` once fewer than AT_ONCE others are running.
fn few_at_once<T>(read: impl FnOnce() -> T) -> T {
    static READING: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
    struct Done;
    impl Drop for Done {
        fn drop(&mut self) {
            *lock(&READING.0) -= 1;
            READING.1.notify_one()
        }
    }
    let mut reading = lock(&READING.0);
    while *reading >= AT_ONCE {
        reading = READING.1.wait(reading).unwrap_or_else(|e| e.into_inner())
    }
    *reading += 1;
    drop(reading);
    let _done = Done;
    read()
}

/// Said of a picture that came, or that the engine said it doesn't have, and can't be drawn.
#[derive(Debug)]
struct CantShow;

impl std::fmt::Display for CantShow {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("It can't be shown")
    }
}

/// An attachment's picture: the preview the engine makes, or, of a kind it makes none of, as WebP and GIF, the
/// whole file made small here. `size` is how large the file is.
fn preview(api: &Api, id: &str, size: u64) -> Result<Shown> {
    let refused = |e: &anyhow::Error| e.is::<Refused>();
    match api.file(&format!("/v1/attachments/{}/preview", encode(id))) {
        Ok(bytes) => read(bytes).map_err(|e| e.context(CantShow)),
        Err(e) if refused(&e) && size > WHOLE => Err(e.context(CantShow)),
        Err(e) if refused(&e) => match api.file(&format!("/v1/attachments/{}", encode(id))) {
            Ok(bytes) => shrink(bytes, PREVIEW).map_err(|e| e.context(CantShow)),
            Err(e) if refused(&e) => Err(e.context(CantShow)),
            Err(e) => Err(e),
        },
        Err(e) => Err(e),
    }
}

/// Decodes a picture, off the main thread.
fn read(bytes: Vec<u8>) -> Result<Shown> {
    let image = ImageCache::new(Arc::new(|| {})).load(bytes);
    let size = image.wait().map_err(|e| anyhow::anyhow!("{e}")).context("The picture couldn't be read")?;
    Ok((image.pixels().clone(), size))
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    if std::fs::metadata(path)?.len() > WHOLE {
        bail!("{} is too large to show", path.display())
    }
    Ok(std::fs::read(path)?)
}

/// A file's picture, made small: halved until it is no more than twice as large as it is kept. The size is the
/// file's own, so that it can be shown large at once at the size it will have.
fn read_small(path: &Path) -> Result<Shown> {
    shrink(read_file(path)?, SMALL)
}

/// A picture made small: halved until it is no more than twice as large as `kept` a side. The size is its own.
fn shrink(bytes: Vec<u8>, kept: u32) -> Result<Shown> {
    let image = ImageCache::new(Arc::new(|| {})).load(bytes);
    let size = image.wait().map_err(|e| anyhow::anyhow!("{e}")).context("The picture couldn't be read")?;
    let (mut w, mut h, mut rgba) = image.to_rgba().context("The picture has no pixels")?;
    while w.max(h) > kept * 2 && w > 1 && h > 1 {
        (rgba, w, h) = half(&rgba, w, h)
    }
    Ok((Pixels::from_rgba(w, h, rgba), size))
}

/// Each 2×2 square made one pixel, their average.
fn half(rgba: &[u8], w: u32, h: u32) -> (Vec<u8>, u32, u32) {
    let (nw, nh) = (w / 2, h / 2);
    let at = |x: u32, y: u32, c: u32| rgba[((y * w + x) * 4 + c) as usize] as u32;
    let mut out = Vec::with_capacity((nw * nh * 4) as usize);
    for y in 0..nh {
        for x in 0..nw {
            for c in 0..4 {
                out.push(((at(2 * x, 2 * y, c) + at(2 * x + 1, 2 * y, c) + at(2 * x, 2 * y + 1, c) + at(2 * x + 1, 2 * y + 1, c) + 2) / 4) as u8)
            }
        }
    }
    (out, nw, nh)
}

/// How tall the pictures are in the chat. Each is as wide as its shape makes it, within these.
pub const TALL: f32 = 96.0;
const NARROWEST: f32 = 56.0;
const WIDEST: f32 = 320.0;

/// How wide a picture is in the chat. One that is wider or narrower than that is cropped.
pub fn tile_width(width: f32, height: f32) -> f32 {
    if width <= 0.0 || height <= 0.0 {
        return TALL * 4.0 / 3.0;
    }
    (TALL * width / height).clamp(NARROWEST, WIDEST)
}

/// The size to draw a picture at: as large as fits in the room, as a picture shown large fills the window.
pub fn fit_in(width: f32, height: f32, room_w: f32, room_h: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (room_w.min(room_h * 4.0 / 3.0), room_h.min(room_w * 0.75));
    }
    let scale = (room_w / width).min(room_h / height);
    ((width * scale).max(24.0), (height * scale).max(24.0))
}

/// Where a picture that is shown large comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Attachment { id: String, size: u64 },
    /// A file on this Mac, and when it changed.
    File(PathBuf, i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub source: Source,
    /// How large the picture is, when that is known before it comes, as the engine says of an attachment.
    pub size: [u32; 2],
}

impl Item {
    /// Its picture as it is drawn small, once it is here.
    pub fn small(&self, s: &State) -> Option<Shown> {
        match &self.source {
            Source::Attachment { id, size } => s.pictures.attachment(s, id, *size),
            Source::File(path, changed) => s.pictures.file(s, path, *changed),
        }
    }

    /// How large it is: as it was said to be, or as its small picture shows, or unknown.
    pub fn size(&self, small: Option<&Shown>) -> [u32; 2] {
        if self.size[0] > 0 && self.size[1] > 0 { self.size } else { small.map_or([0, 0], |(_, size)| *size) }
    }
}

/// The pictures shown large, over the whole window: those of one message, or one file. The whole of the one
/// shown comes after its small picture, as it may be larger.
pub struct Viewing {
    pub items: Vec<Item>,
    pub at: usize,
    pub whole: Option<Shown>,
    /// The chat under it, when it was at its end: it goes back there, to follow what came meanwhile.
    pub follow: Option<String>,
}

impl Viewing {
    pub fn item(&self) -> &Item {
        &self.items[self.at.min(self.items.len() - 1)]
    }
}

impl State {
    pub fn view_pictures(&mut self, items: Vec<Item>, at: usize) {
        if items.is_empty() {
            return;
        }
        self.menu = None;
        let follow = (!self.away).then(|| format!("list-{}", self.open.as_ref().map_or("", crate::state::Chat::id)));
        self.viewing = Some(Viewing { at: at.min(items.len() - 1), items, whole: None, follow });
        self.load_whole()
    }

    /// Closes the pictures. The chat doesn't follow its end while they cover it, so it goes there now if it was.
    pub fn close_pictures(&mut self, tx: &mut rune::Tx) {
        if let Some(Viewing { follow: Some(list), .. }) = self.viewing.take() {
            tx.scroll_to_instant(list, 0.0, f32::MAX)
        }
    }

    /// The next picture, or the one before, going round.
    pub fn step_picture(&mut self, by: isize) {
        let Some(viewing) = &mut self.viewing else { return };
        let count = viewing.items.len() as isize;
        viewing.at = (viewing.at as isize + by).rem_euclid(count) as usize;
        viewing.whole = None;
        self.load_whole()
    }

    pub fn pick_picture(&mut self, at: usize) {
        let Some(viewing) = &self.viewing else { return };
        self.step_picture(at as isize - viewing.at as isize)
    }

    fn load_whole(&mut self) {
        let (Some(viewing), Some(app)) = (&self.viewing, self.app.clone()) else { return };
        let item = viewing.item().clone();
        let api = self.link.as_ref().map(|l| l.api.clone());
        let whole = move || -> Result<Shown> {
            match &item.source {
                Source::Attachment { size, .. } if *size > WHOLE => bail!("It is too large to show whole"),
                Source::Attachment { id, .. } => read(read_file(&fetch(&api.context("No engine")?, id, &item.name)?)?),
                Source::File(path, _) => read(read_file(path)?),
            }
        };
        let shown = viewing.item().clone();
        // Only the last one asked for is read: one passed by while others were read isn't.
        static LAST: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let mine = LAST.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        std::thread::spawn(move || {
            let Some(whole) = few_at_once(|| (LAST.load(std::sync::atomic::Ordering::SeqCst) == mine).then(whole)) else { return };
            if let Err(e) = &whole {
                eprintln!("The whole picture isn't shown. {e:#}")
            }
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                let Some(viewing) = s.viewing.as_mut().filter(|v| *v.item() == shown) else { return tx.instant() };
                match (whole, &shown.source) {
                    (Ok(whole), _) => viewing.whole = Some(whole),
                    // A file too large to show here, or that rune can't read, opens in its own app, as before, or
                    // is shown in the Finder when it shouldn't open, as an SVG could run scripts in a browser. It is
                    // on this Mac, where it is, though the bot's is on the gateway.
                    (Err(_), Source::File(path, _)) if viewing.items.len() == 1 => {
                        s.close_pictures(tx);
                        let done = if crate::ui::opens_itself(&shown.name) { tx.open_path(path) } else { tx.reveal_path(path) };
                        if let Err(e) = done {
                            s.notice = Some(format!("Couldn't open {}. {e}", shown.name))
                        }
                    }
                    (Err(_), _) => {}
                }
                tx.instant()
            })
        });
    }

    /// Puts a copy of the picture shown in Downloads, and shows it there.
    pub fn download_picture(&mut self) {
        let Some(viewing) = &self.viewing else { return };
        let item = viewing.item().clone();
        let api = self.link.as_ref().map(|l| l.api.clone());
        self.download(item.name.clone(), move || match &item.source {
            Source::Attachment { id, .. } => fetch(&api.context("No engine")?, id, &item.name),
            Source::File(path, _) => Ok(path.clone()),
        })
    }

    /// Saves a copy of one of the open bot's files in Downloads: the file itself when it is on this Mac, or one
    /// fetched from the Mac the bot is on.
    pub fn download_file(&mut self, path: &Path) {
        let here = if self.is_gateway() { Some(path.to_path_buf()) } else { self.shared(path) };
        let (gateway, bot, path) = (self.macs.gateway.clone(), self.open_bot().map(|b| b.id.clone()), path.to_path_buf());
        self.download(path.to_string_lossy().into_owned(), move || match (here, gateway, bot) {
            (Some(here), ..) => Ok(here),
            (None, Some(gateway), Some(bot)) => gateway.fetch(&bot, &path),
            _ => anyhow::bail!("It isn't on this Mac"),
        })
    }

    /// Copies what `get` finds into Downloads, under a name nothing there has, and shows it in the Finder.
    fn download(&mut self, name: String, get: impl FnOnce() -> Result<PathBuf> + Send + 'static) {
        let Some(app) = self.app.clone() else { return };
        let name = plain_name(&name);
        std::thread::spawn(move || {
            let saved = (|| -> Result<PathBuf> {
                let from = get()?;
                let downloads = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Downloads");
                let to = free_name(&downloads, &name);
                std::fs::copy(&from, &to)?;
                Ok(to)
            })();
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                if let Err(e) = saved.and_then(|to| tx.reveal_path(&to).map_err(|e| anyhow::anyhow!("{e}"))) {
                    s.notice = Some(format!("Couldn't download {name}. {e:#}"))
                }
                tx.instant()
            })
        });
    }
}

/// Only a name's last part, so that it can't lead elsewhere.
fn plain_name(name: &str) -> String {
    Path::new(name).file_name().map_or_else(|| "picture".into(), |n| n.to_string_lossy().into_owned())
}

/// A name in `folder` that nothing has yet: the name itself, or with a number added, as Safari does.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem.to_owned(), format!(".{extension}")),
        _ => (name.to_owned(), String::new()),
    };
    (1..).map(|n| folder.join(if n == 1 { name.to_owned() } else { format!("{stem} {n}{extension}") })).find(|p| !p.exists()).unwrap_or_default()
}

/// The whole attachment, fetched once into a folder of its own.
fn fetch(api: &Api, id: &str, name: &str) -> Result<PathBuf> {
    let folder = std::env::temp_dir().join("Mochis Attachments").join(id.replace(['/', '.'], "_"));
    let path = folder.join(plain_name(name));
    if !path.is_file() {
        let bytes = api.file(&format!("/v1/attachments/{}", encode(id)))?;
        std::fs::create_dir_all(&folder)?;
        // Written whole beside it first, so that one being written, or cut short, is never taken for it.
        let part = folder.join(format!(".{}.part", uuid::Uuid::new_v4()));
        std::fs::write(&part, bytes)?;
        if let Err(e) = std::fs::rename(&part, &path) {
            std::fs::remove_file(&part).ok();
            return Err(e.into());
        }
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn a_file_that_cant_be_shown_isnt_asked_for_again() {
        let pictures = Pictures::default();
        let now = Instant::now();
        let long_ago = now.checked_sub(AGAIN * 2).unwrap_or(now);
        {
            let mut store = lock(&pictures.0);
            store.all.insert("file:1:/a.png".into(), Picture::Missing(None));
            store.all.insert("b".into(), Picture::Missing(Some(long_ago)));
        }
        // Long after, it is still what it was: a file, not a picture on its way.
        assert!(pictures.want("file:1:/a.png", None, || bail!("read")).is_none());
        assert!(pictures.file_failed(Path::new("/a.png"), 1));
        // An attachment that didn't come is asked for again once the link is back.
        lock(&pictures.0).all.insert("c".into(), Picture::Missing(Some(now)));
        pictures.ask_again();
        let store = lock(&pictures.0);
        assert!(store.all.contains_key("file:1:/a.png") && !store.all.contains_key("b") && !store.all.contains_key("c"));
    }

    #[test]
    fn pictures_fill_the_room() {
        assert_eq!(fit_in(100.0, 50.0, 800.0, 500.0), (800.0, 400.0));
        assert_eq!(fit_in(4000.0, 3000.0, 800.0, 500.0), (666.6667, 500.0));
        assert_eq!(fit_in(0.0, 0.0, 800.0, 500.0), (666.6667, 500.0));
        // A sliver still has room to be seen.
        assert_eq!(fit_in(8000.0, 10.0, 800.0, 500.0), (800.0, 24.0));
    }

    #[test]
    fn tiles_are_as_tall_and_as_wide_as_their_shape() {
        assert_eq!(tile_width(400.0, 300.0), 128.0);
        assert_eq!(tile_width(3000.0, 300.0), WIDEST);
        assert_eq!(tile_width(100.0, 1000.0), NARROWEST);
        assert_eq!(tile_width(0.0, 0.0), 128.0);
    }

    #[test]
    fn a_downloaded_picture_never_replaces_another() {
        let folder = std::env::temp_dir().join(format!("mochis-names-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_name(&folder, "a.png"), folder.join("a.png"));
        std::fs::write(folder.join("a.png"), "").unwrap();
        std::fs::write(folder.join("a 2.png"), "").unwrap();
        assert_eq!(free_name(&folder, "a.png"), folder.join("a 3.png"));
        assert_eq!(free_name(&folder, ".hidden"), folder.join(".hidden"));
        assert_eq!(plain_name("../../etc/a.png"), "a.png");
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn a_large_file_is_kept_small() {
        let (w, h) = (1100, 700);
        let (flat, ..) = half(&[10, 20, 30, 255, 30, 40, 50, 255, 10, 20, 30, 255, 30, 40, 50, 255], 2, 2);
        assert_eq!(flat, [20, 30, 40, 255]);
        let folder = std::env::temp_dir().join(format!("mochis-small-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        // A picture the size of a photo, as a BMP, which needs no encoder to write.
        let mut bmp = Vec::new();
        let row = (w * 3 + 3) / 4 * 4;
        let size = 54 + row * h;
        bmp.extend(b"BM");
        bmp.extend((size as u32).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend((w as i32).to_le_bytes());
        bmp.extend((h as i32).to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(24u16.to_le_bytes());
        bmp.extend([0; 24]);
        bmp.resize(size, 128);
        std::fs::write(folder.join("big.bmp"), bmp).unwrap();
        let (pixels, [sw, sh]) = read_small(&folder.join("big.bmp")).unwrap();
        // Drawn from fewer pixels, at the size of the file.
        assert_eq!(([sw, sh], pixels.size()), ([1100, 700], (275, 175)));
        std::fs::remove_dir_all(&folder).ok();
    }

    #[test]
    fn only_the_newest_are_kept() {
        let mut store = Store::default();
        let (pixel, start) = (|| Picture::Here(Pixels::from_rgba(1, 1, vec![0; 4]), [1, 1]), Instant::now());
        // More than are kept, all on screen: none goes, or they would come again and again.
        for n in 0..KEPT + 20 {
            store.arrived(n.to_string(), pixel(), start)
        }
        assert_eq!((store.all.len(), store.seen.len()), (KEPT + 20, KEPT + 20));
        // Once those are out of sight, the ones seen longest ago go.
        let later = start + SEEN;
        for n in 0..10 {
            store.seen.insert(n.to_string(), later);
        }
        store.arrived("new".into(), pixel(), later);
        assert_eq!(store.all.len(), KEPT);
        assert!(["0", "9", "new"].iter().all(|k| store.all.contains_key(*k)) && !store.all.contains_key("10"));
    }

    #[test]
    fn only_a_few_are_read_at_once() {
        let (now, most) = (Arc::new(Mutex::new(0)), Arc::new(Mutex::new(0)));
        let readers: Vec<_> = (0..12)
            .map(|_| {
                let (now, most) = (now.clone(), most.clone());
                std::thread::spawn(move || {
                    few_at_once(|| {
                        let n = {
                            let mut now = lock(&now);
                            *now += 1;
                            *now
                        };
                        let mut most = lock(&most);
                        *most = (*most).max(n);
                        drop(most);
                        std::thread::sleep(Duration::from_millis(20));
                        *lock(&now) -= 1
                    })
                })
            })
            .collect();
        readers.into_iter().for_each(|r| r.join().unwrap());
        assert!((1..=AT_ONCE).contains(&*lock(&most)));
    }

    /// An engine that signs in, and serves one picture as itself, and as its preview when it makes them, as it does
    /// of PNG and JPEG. Nothing else is there.
    fn engine(picture: Vec<u8>, previews: bool) -> Api {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let (picture, mut to) = (picture.clone(), stream.unwrap());
                std::thread::spawn(move || {
                    let mut from = BufReader::new(to.try_clone().unwrap());
                    loop {
                        let mut first = String::new();
                        if from.read_line(&mut first).unwrap_or(0) == 0 {
                            return;
                        }
                        let mut length = 0;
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
                        std::io::Read::read_exact(&mut from, &mut vec![0; length]).unwrap();
                        let (status, body) = match first.split(' ').nth(1).unwrap() {
                            "/v1/compatibility" => ("200 OK", br#"{"appVersion": "1", "capabilities": []}"#.to_vec()),
                            "/v1/auth/login" => ("200 OK", br#"{"sessionToken": "t"}"#.to_vec()),
                            "/v1/attachments/a%2Fb/preview" if previews => ("200 OK", picture.clone()),
                            "/v1/attachments/a%2Fb/preview" => ("415 Unsupported Media Type", br#"{"error": "The attachment has no preview."}"#.to_vec()),
                            "/v1/attachments/a%2Fb" => ("200 OK", picture.clone()),
                            _ => ("404 Not Found", br#"{"error": "Attachment not found."}"#.to_vec()),
                        };
                        write!(to, "HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
                        to.write_all(&body).unwrap()
                    }
                });
            }
        });
        Api::connect(&url, "secret").unwrap()
    }

    #[test]
    fn a_picture_comes_from_the_engine() {
        let png = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/avatars/menubar.png")).unwrap();
        let api = engine(png.clone(), true);
        let (pixels, size) = preview(&api, "a/b", png.len() as u64).unwrap();
        assert_eq!((size, pixels.size()), ([44, 44], (44, 44)));
        // What isn't a picture is turned down, rather than drawn as nothing.
        assert!(read(b"not a picture".to_vec()).is_err());
        // The whole file is fetched once, under its own name only.
        let path = fetch(&api, "a/b", "../../menubar.png").unwrap();
        assert_eq!((path.file_name().unwrap().to_str().unwrap(), std::fs::read(&path).unwrap()), ("menubar.png", png));
        assert!(path.starts_with(std::env::temp_dir().join("Mochis Attachments")));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn a_picture_the_engine_makes_no_preview_of_is_made_small_here() {
        // A large photo, as WebP and GIF are, that the engine only has whole.
        let (w, h) = (2000, 1000);
        let mut bmp = vec![];
        bmp.extend(b"BM");
        bmp.extend(((54 + w * h * 4) as u32).to_le_bytes());
        bmp.extend([0; 4]);
        bmp.extend(54u32.to_le_bytes());
        bmp.extend(40u32.to_le_bytes());
        bmp.extend((w as i32).to_le_bytes());
        bmp.extend((h as i32).to_le_bytes());
        bmp.extend(1u16.to_le_bytes());
        bmp.extend(32u16.to_le_bytes());
        bmp.extend([0; 24]);
        bmp.extend(std::iter::repeat_n([40u8, 80, 120, 255], w * h).flatten());
        let api = engine(bmp.clone(), false);
        let (pixels, size) = preview(&api, "a/b", bmp.len() as u64).unwrap();
        assert_eq!(size, [2000, 1000]);
        assert!(pixels.size().0 <= PREVIEW * 2 && pixels.size().0 > PREVIEW / 2, "{:?}", pixels.size());
        // One too large to be read whole here, or that isn't there, can't be shown, and isn't asked for again.
        let too_large = preview(&api, "a/b", WHOLE + 1).unwrap_err();
        assert!(too_large.is::<CantShow>(), "{too_large:#}");
        let gone = preview(&api, "gone", 10).unwrap_err();
        assert!(gone.is::<CantShow>(), "{gone:#}");
    }
}
