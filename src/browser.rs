//! A live, clickable view of one of the bots' browser tabs.
use crate::api::Api;
use anyhow::{Result, bail};
use rune::{AppHandle, Image, ImageCache, Key, KeyEvent, Mods};
use serde_json::{Value, json};
use std::io::ErrorKind;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::Duration;
use tungstenite::{Error, Message, stream::MaybeTlsStream};

use crate::state::State;

/// Open while this is held. Dropping it ends the connection.
pub struct View {
    pub tab: String,
    pub frame: Option<Frame>,
    input: Sender<Vec<Value>>,
}

pub struct Frame {
    pub image: Image,
    pub width: f32,
    pub height: f32,
}

impl View {
    pub fn open(api: Api, app: AppHandle<State>, tab: String) -> Self {
        let (input, inputs) = channel();
        let id = tab.clone();
        std::thread::spawn(move || {
            if let Err(e) = run(&api, &app, &id, &inputs) {
                eprintln!("The browser view ended. {e:#}")
            }
        });
        Self { tab, frame: None, input }
    }

    /// Sends pointer or key input to the page.
    pub fn send(&self, input: Vec<Value>) {
        self.input.send(input).ok();
    }
}

fn run(api: &Api, app: &AppHandle<State>, tab: &str, inputs: &Receiver<Vec<Value>>) -> Result<()> {
    let session: Value = api.post("/v1/browser/view/sessions", json!({"tabId": tab}))?;
    let Some(path) = session["streamPath"].as_str() else { bail!("No stream for this tab") };
    let mut socket = api.socket(path)?;
    // One thread both reads frames and sends input, so a read waits only briefly.
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        stream.set_read_timeout(Some(Duration::from_millis(12)))?;
    }
    loop {
        loop {
            match inputs.try_recv() {
                Ok(batch) => {
                    for input in batch {
                        socket.send(Message::text(input.to_string()))?
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return Ok(socket.close(None)?),
            }
        }
        match socket.read() {
            Ok(Message::Binary(bytes)) => {
                let Some((width, height, picture)) = split_frame(&bytes) else { continue };
                // A cache of its own, so an old frame's pixels go when the next one replaces it.
                let image = ImageCache::new(std::sync::Arc::new(|| {})).load(picture.to_vec());
                if image.wait().is_err() {
                    continue;
                }
                let tab = tab.to_owned();
                app.update(move |s, tx| {
                    if let Some(view) = s.view.as_mut().filter(|v| v.tab == tab) {
                        view.frame = Some(Frame { image, width, height })
                    }
                    tx.instant()
                });
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

/// A frame is `OBV1`, a 32-bit sequence number, a 16-bit width and height, then a picture.
fn split_frame(bytes: &[u8]) -> Option<(f32, f32, &[u8])> {
    let rest = bytes.strip_prefix(b"OBV1")?;
    let (head, picture) = rest.split_at_checked(8)?;
    let side = |at: usize| u16::from_be_bytes([head[at], head[at + 1]]) as f32;
    let (width, height) = (side(4), side(6));
    (width > 0.0 && height > 0.0 && !picture.is_empty()).then_some((width, height, picture))
}

fn modifiers(m: &Mods) -> u8 {
    u8::from(m.alt) | u8::from(m.ctrl) << 1 | u8::from(m.cmd) << 2 | u8::from(m.shift) << 3
}

/// A pointer event at a place given as fractions of the page.
pub fn pointer(action: &str, x: f32, y: f32) -> Value {
    json!({
        "type": "pointer", "action": action, "x": x.clamp(0.0, 1.0), "y": y.clamp(0.0, 1.0),
        "button": "left", "clickCount": 1, "deltaX": 0, "deltaY": 0, "modifiers": 0,
    })
}

pub fn wheel(x: f32, y: f32, dx: f32, dy: f32) -> Value {
    let mut event = pointer("wheel", x, y);
    (event["deltaX"], event["deltaY"]) = (json!(dx), json!(dy));
    event
}

/// The page's key events for one key press, or None for a key the app keeps.
pub fn keys(event: &KeyEvent) -> Option<Vec<Value>> {
    let modifiers = modifiers(&event.mods);
    let key = |action: &str, key: &str, code: &str, text: &str| {
        json!({"type": "key", "action": action, "key": key, "code": code, "text": text, "modifiers": modifiers})
    };
    // On a Mac, a letter typed with Cmd comes as a command.
    let command = match &event.key {
        Key::Command(c) => Some(Key::Text(c.to_string())),
        _ => None,
    };
    let named = match command.as_ref().unwrap_or(&event.key) {
        Key::Text(text) => {
            // Cmd-Q, Cmd-W and the rest belong to the app, apart from the editing ones.
            if event.mods.cmd && !["a", "c", "v", "x", "z"].contains(&text.as_str()) {
                return None;
            }
            let code = match text.chars().next()? {
                c if c.is_ascii_alphabetic() => format!("Key{}", c.to_ascii_uppercase()),
                c if c.is_ascii_digit() => format!("Digit{c}"),
                ' ' => "Space".into(),
                _ => String::new(),
            };
            let mut all = vec![key("down", text, &code, "")];
            if !event.mods.cmd && !event.mods.ctrl {
                all.push(key("char", text, &code, text));
            }
            all.push(key("up", text, &code, ""));
            return Some(all);
        }
        Key::Enter => "Enter",
        Key::Backspace => "Backspace",
        Key::Delete => "Delete",
        Key::Left => "ArrowLeft",
        Key::Right => "ArrowRight",
        Key::Up => "ArrowUp",
        Key::Down => "ArrowDown",
        Key::Home => "Home",
        Key::End => "End",
        Key::PageUp => "PageUp",
        Key::PageDown => "PageDown",
        Key::Tab => "Tab",
        Key::Escape => "Escape",
        _ => return None,
    };
    Some(vec![key("down", named, named, ""), key("up", named, named, "")])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_frame() {
        let mut bytes = b"OBV1\0\0\0\x07\x05\0\x03\x20".to_vec();
        assert_eq!(split_frame(&bytes), None, "no picture");
        bytes.extend(b"jpg");
        assert_eq!(split_frame(&bytes), Some((1280.0, 800.0, &b"jpg"[..])));
        assert_eq!(split_frame(b"OBV"), None);
    }

    #[test]
    fn types_letters_and_keeps_the_apps_shortcuts() {
        let press = |key: &str, cmd| {
            let mut event = KeyEvent { key: Key::Text(key.into()), mods: Mods::default() };
            event.mods.cmd = cmd;
            keys(&event)
        };
        let typed = press("a", false).unwrap();
        assert_eq!(typed.iter().map(|k| k["action"].as_str().unwrap()).collect::<Vec<_>>(), ["down", "char", "up"]);
        assert_eq!((typed[1]["text"].as_str(), typed[1]["code"].as_str()), (Some("a"), Some("KeyA")));
        assert_eq!(press("q", true), None);
        assert_eq!(press("v", true).unwrap().len(), 2);
    }
}
