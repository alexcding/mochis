//! The pictures that come with messages, shown in the chat as they are. The engine makes a preview of
//! each, which also reaches a Mac that uses a gateway, through its door.
use crate::api::{Api, encode};
use crate::state::State;
use anyhow::{Context, Result};
use rune::{ImageCache, Pixels};
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long to wait before asking again for one that didn't come.
const AGAIN: Duration = Duration::from_secs(30);
/// How many are kept. Each is up to 768 pixels a side, and one let go is fetched again when it is seen.
const KEPT: usize = 100;

enum Picture {
    Coming,
    /// Its pixels, and how large it is.
    Here(Pixels, [u32; 2]),
    Missing(Instant),
}

/// Kept by attachment, since an attachment never changes. The view asks for them as it draws, so the
/// pictures come wherever a message is shown: a chat, a group, a thread or what was found.
#[derive(Default)]
pub struct Pictures(Mutex<Store>);

#[derive(Default)]
struct Store {
    all: HashMap<String, Picture>,
    /// Those that are here, oldest first.
    order: VecDeque<String>,
}

impl Store {
    fn arrived(&mut self, id: String, picture: Picture) {
        if matches!(picture, Picture::Here(..)) {
            self.order.retain(|kept| *kept != id);
            self.order.push_back(id.clone());
            while self.order.len() > KEPT {
                let old = self.order.pop_front().unwrap_or_default();
                self.all.remove(&old);
            }
        }
        self.all.insert(id, picture);
    }
}

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

impl Pictures {
    /// An attachment's picture and its size, once it has come. The first time, it is asked for.
    pub fn get(&self, s: &State, id: &str) -> Option<(Pixels, [u32; 2])> {
        let mut store = lock(&self.0);
        match store.all.get(id) {
            Some(Picture::Here(pixels, size)) => return Some((pixels.clone(), *size)),
            Some(Picture::Coming) => return None,
            Some(Picture::Missing(at)) if at.elapsed() < AGAIN => return None,
            _ => {}
        }
        let link = s.link.as_ref()?;
        store.all.insert(id.to_owned(), Picture::Coming);
        let (api, app, id) = (link.api.clone(), link.app.clone(), id.to_owned());
        std::thread::spawn(move || {
            let image = preview(&api, &id);
            if let Err(e) = &image {
                eprintln!("A picture didn't come. {e:#}")
            }
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                lock(&s.pictures.0).arrived(id, image.map_or_else(|_| Picture::Missing(Instant::now()), |(pixels, size)| Picture::Here(pixels, size)));
                tx.instant()
            })
        });
        None
    }

    /// Puts in a picture that is already here, as the made-up states do.
    pub fn put(&self, id: &str, pixels: Pixels) {
        let (width, height) = pixels.size();
        lock(&self.0).arrived(id.to_owned(), Picture::Here(pixels, [width, height]));
    }
}

fn preview(api: &Api, id: &str) -> Result<(Pixels, [u32; 2])> {
    read(api.file(&format!("/v1/attachments/{}/preview", encode(id)))?)
}

/// Decodes a picture, off the main thread.
fn read(bytes: Vec<u8>) -> Result<(Pixels, [u32; 2])> {
    let image = ImageCache::new(Arc::new(|| {})).load(bytes);
    let size = image.wait().map_err(|e| anyhow::anyhow!("{e}")).context("The picture couldn't be read")?;
    Ok((image.pixels().clone(), size))
}

/// The largest a picture is drawn in the chat.
pub const LARGEST: f32 = 280.0;

/// The size to draw a picture at in the chat: as it is, or smaller to fit, never larger.
pub fn fit(width: f32, height: f32) -> (f32, f32) {
    fit_in(width, height, LARGEST, LARGEST)
}

/// The same, within any room.
pub fn fit_in(width: f32, height: f32, room_w: f32, room_h: f32) -> (f32, f32) {
    if width <= 0.0 || height <= 0.0 {
        return (room_w, room_w * 0.75);
    }
    let scale = (room_w / width).min(room_h / height).min(1.0);
    ((width * scale).max(24.0), (height * scale).max(24.0))
}

/// Above this, a picture is shown large from its preview only. The whole file could take a lot of memory.
const WHOLE: u64 = 20 << 20;

/// The picture shown large over the chat, and the whole of it once it has come.
pub struct Viewing {
    pub id: String,
    pub name: String,
    pub whole: Option<(Pixels, [u32; 2])>,
}

impl State {
    /// Shows a picture large, over the chat. It starts from the preview, and the whole file follows.
    pub fn view_picture(&mut self, id: String, name: String, size: u64) {
        self.viewing = Some(Viewing { id: id.clone(), name: name.clone(), whole: None });
        let Some(link) = self.link.clone().filter(|_| size <= WHOLE) else { return };
        std::thread::spawn(move || {
            let whole = fetch(&link.api, &id, &name).and_then(|path| read(std::fs::read(path)?));
            if let Err(e) = &whole {
                eprintln!("The whole picture didn't come. {e:#}")
            }
            link.app.update(move |s: &mut State, tx: &mut rune::Tx| {
                if let (Some(viewing), Ok(whole)) = (s.viewing.as_mut().filter(|v| v.id == id), whole) {
                    viewing.whole = Some(whole)
                }
                tx.instant()
            })
        });
    }

    /// Opens an attachment in its own app. It is fetched whole first, into a folder of its own.
    pub fn open_attachment(&mut self, id: String, name: String) {
        let Some(link) = self.link.clone() else { return };
        std::thread::spawn(move || {
            let answer = fetch(&link.api, &id, &name);
            link.app.update(move |s: &mut State, tx: &mut rune::Tx| {
                // Asked for by the user, so it is said even when the link is down.
                if let Err(e) = answer.and_then(|path| tx.open_path(&path).map_err(|e| anyhow::anyhow!("{e}"))) {
                    s.notice = Some(format!("Couldn't open {name}. {e:#}"))
                }
                tx.instant()
            })
        });
    }
}

fn fetch(api: &Api, id: &str, name: &str) -> Result<PathBuf> {
    let folder = std::env::temp_dir().join("Mochis Attachments").join(id.replace(['/', '.'], "_"));
    // Only its last part, so that a name can't lead elsewhere.
    let name = std::path::Path::new(name).file_name().map_or_else(|| "attachment".into(), |n| n.to_string_lossy().into_owned());
    let path = folder.join(name);
    if !path.is_file() {
        let bytes = api.file(&format!("/v1/attachments/{}", encode(id)))?;
        std::fs::create_dir_all(&folder)?;
        std::fs::write(&path, bytes)?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    /// An engine that signs in, and serves one picture as its preview and as itself.
    fn engine(picture: Vec<u8>) -> Api {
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
                        let body = match first.split(' ').nth(1).unwrap() {
                            "/v1/compatibility" => br#"{"appVersion": "1", "capabilities": []}"#.to_vec(),
                            "/v1/auth/login" => br#"{"sessionToken": "t"}"#.to_vec(),
                            "/v1/attachments/a%2Fb/preview" | "/v1/attachments/a%2Fb" => picture.clone(),
                            _ => b"{}".to_vec(),
                        };
                        write!(to, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
                        to.write_all(&body).unwrap()
                    }
                });
            }
        });
        Api::connect(&url, "secret").unwrap()
    }

    #[test]
    fn only_the_newest_are_kept() {
        let pictures = Pictures::default();
        for n in 0..=KEPT {
            pictures.put(&n.to_string(), Pixels::from_rgba(1, 1, vec![0; 4]))
        }
        let store = lock(&pictures.0);
        assert_eq!((store.all.len(), store.order.len()), (KEPT, KEPT));
        assert!(!store.all.contains_key("0") && store.all.contains_key(&KEPT.to_string()));
    }

    #[test]
    fn a_picture_comes_from_the_engine() {
        let png = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/avatars/menubar.png")).unwrap();
        let api = engine(png.clone());
        let (pixels, size) = preview(&api, "a/b").unwrap();
        assert_eq!((size, pixels.size()), ([44, 44], (44, 44)));
        // What isn't a picture is turned down, rather than drawn as nothing.
        assert!(read(b"not a picture".to_vec()).is_err());
        // Opening it fetches the whole file, under its own name only.
        let path = fetch(&api, "a/b", "../../menubar.png").unwrap();
        assert_eq!((path.file_name().unwrap().to_str().unwrap(), std::fs::read(&path).unwrap()), ("menubar.png", png));
        assert!(path.starts_with(std::env::temp_dir().join("Mochis Attachments")));
        std::fs::remove_dir_all(path.parent().unwrap()).ok();
    }

    #[test]
    fn pictures_fit_and_never_grow() {
        assert_eq!(fit(100.0, 50.0), (100.0, 50.0));
        assert_eq!(fit(1120.0, 560.0), (280.0, 140.0));
        assert_eq!(fit(500.0, 1000.0), (140.0, 280.0));
        assert_eq!(fit(0.0, 0.0), (280.0, 210.0));
        // A sliver still has room to be seen.
        assert_eq!(fit(2800.0, 10.0), (280.0, 24.0));
        assert_eq!(fit_in(4000.0, 3000.0, 800.0, 500.0), (666.6667, 500.0));
    }
}
