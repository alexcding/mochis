//! The gateway's screen on a Mac that uses it. Nothing streams until the bot's computer card is pressed, which
//! connects and fills the window; after it closes it stays connected, small on the card, for a few minutes (the
//! gateway's setting, three at least), and then the connection closes. There the user watches, and once they take control this Mac's
//! clicks, scrolls and keys go to the gateway, until they stop or press Option twice. It is the phone's screen
//! session, over the Macs' sealed connection.
use crate::browser::Frame;
use crate::macs::Gateway;
use crate::state::State;
use rune::{AppHandle, ImageCache, Key, KeyEvent};
use serde_json::{Value, json};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

/// How long the gateway's screen stays connected, small, after it closes, in case it opens again: at least this,
/// or longer if the gateway's setting says so.
pub const GRACE: Duration = Duration::from_secs(180);

/// The width asked for on the card, and the most asked for in the window.
const SMALL: u32 = 320;
const LARGEST: u32 = 2400;
/// The gateway ends a session it hasn't heard from in 20 seconds.
const PING_EVERY: Duration = Duration::from_secs(5);
/// How long after a session ends the next is tried.
const AGAIN_AFTER: Duration = Duration::from_secs(3);
/// How long what went wrong with a click or key stays.
const NOTICE_FOR: Duration = Duration::from_secs(6);
/// How long a video frame may go without being drawn before it is acknowledged anyway.
const UNDRAWN_FOR: Duration = Duration::from_secs(1);

/// Open while this is held. Dropping it ends the session.
pub struct Look {
    /// The last picture, from a gateway that sends pictures.
    pub frame: Option<Frame>,
    /// Where the gateway's video is drawn, and its size once a frame has come.
    pub surface: rune::NativeSurface,
    pub video: Option<(f32, f32)>,
    /// Whether it fills the window.
    pub full: bool,
    /// Why there is no picture, as the gateway said.
    pub fault: Option<String>,
    /// What went wrong with a click or key, and when, shown for a while over the picture.
    pub notice: Option<(String, Instant)>,
    /// How long the gateway lets it stay connected after it closes.
    pub linger: Option<Duration>,
    /// Where a button pressed on the gateway is, until it is let go.
    held: std::cell::Cell<Option<(f64, f64)>>,
    /// Whether this Mac's clicks and keys go to the gateway, rather than only watching.
    pub control: bool,
    /// Option pressed twice, while it fills the window.
    twice: Option<rune::ShortcutId>,
    /// The last picture, until it has been drawn. The next comes only then, so nothing is sent while the window
    /// is closed or hidden.
    unseen: std::cell::Cell<Option<u64>>,
    app: AppHandle<State>,
    give: Sender<Value>,
}

impl Look {
    pub fn open(gateway: Gateway, app: AppHandle<State>, full: bool) -> Self {
        let (give, take) = channel();
        let handle = app.clone();
        let surface = rune::NativeSurface::new();
        // A video frame is acknowledged once drawn, as a picture is, so nothing is sent while the window is closed
        // or hidden.
        let (acks, last) = (give.clone(), std::sync::atomic::AtomicU64::new(0));
        surface.set_observer(std::sync::Arc::new(move |drawn: rune::native_surface::FrameTiming| {
            // Each frame once; a new stream starts its count again at 1.
            if last.swap(drawn.frame_id, std::sync::atomic::Ordering::SeqCst) != drawn.frame_id {
                acks.send(json!({"type": "frame_ack", "seq": drawn.frame_id})).ok();
            }
        }));
        let drawn = surface.clone();
        std::thread::spawn(move || run(&gateway, &handle, &take, if full { LARGEST } else { SMALL }, &drawn));
        Self { frame: None, surface, video: None, full, fault: None, notice: None, linger: None, held: Default::default(), control: false, twice: None, unseen: Default::default(), app, give }
    }

    /// Says that the picture was drawn, so the next may come.
    pub fn seen(&self) {
        if let Some(seq) = self.unseen.take() {
            self.give.send(json!({"type": "frame_ack", "seq": seq})).ok();
        }
    }

    /// Sends a click or key, while the user has control. A button pressed then is let go all the same.
    pub fn send(&self, said: Value) {
        let input = ["pointer", "scroll", "key", "text"].contains(&said["type"].as_str().unwrap_or_default());
        let letting_go = said["action"] == "up" && self.held.get().is_some();
        if !self.control && input && !letting_go {
            return;
        }
        if said["type"] == "pointer" {
            match said["action"].as_str() {
                Some("down") => self.held.set(Some((said["x"].as_f64().unwrap_or(0.0), said["y"].as_f64().unwrap_or(0.0)))),
                Some("up") => self.held.set(None),
                _ => {}
            }
        }
        self.give.send(said).ok();
    }

    /// Lets go of a button still held on the gateway, as control ends in the middle of a drag.
    fn let_go(&self) {
        if let Some((x, y)) = self.held.take() {
            self.give.send(json!({"type": "pointer", "action": "up", "x": x, "y": y})).ok();
        }
    }

    /// The size of what shows, video or picture, once something does.
    pub fn picture(&self) -> Option<(f32, f32)> {
        self.video.or(self.frame.as_ref().map(|f| (f.width, f.height)))
    }

    /// What went wrong a moment ago, if anything.
    pub fn recent_notice(&self) -> Option<&str> {
        self.notice.as_ref().filter(|(_, at)| at.elapsed() < NOTICE_FOR).map(|(words, _)| words.as_str())
    }

    /// Asks for pictures that fit what shows them: small on the card, sharp in the window.
    pub fn fit(&self, width: f32) {
        self.send(json!({"type": "viewport", "width": (width.max(1.0) as u32).clamp(SMALL, LARGEST)}))
    }

    fn listen_for_option(&mut self, on: bool) {
        match (on, self.twice) {
            (true, None) => self.twice = self.app.register_double_press(rune::ShortcutModifier::Alt, |s: &mut State, tx: &mut rune::Tx| s.option_twice(tx)).ok(),
            (false, Some(id)) => {
                self.app.unregister_shortcut(id).ok();
                self.twice = None
            }
            _ => {}
        }
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        self.listen_for_option(false);
        // The session's thread keeps the surface, and so the observer and its sender: let it go, so that with this
        // look's own sender gone the thread sees the look closed and ends the stream.
        self.surface.set_observer(std::sync::Arc::new(|_| {}));
    }
}

fn say(app: &AppHandle<State>, change: impl FnOnce(&mut Look) + Send + 'static) {
    app.update(move |s, tx| {
        if let Some(look) = s.look.as_mut() {
            change(look)
        }
        tx.instant()
    });
}

/// How a session ended.
enum Ended {
    /// The look was closed.
    Closed,
    /// The gateway ended it, or the connection did: another is tried in a moment, while the look is open.
    Again,
}

fn run(gateway: &Gateway, app: &AppHandle<State>, take: &Receiver<Value>, mut width: u32, surface: &rune::NativeSurface) {
    while let Ended::Again = session(gateway, app, take, &mut width, surface) {
        // Control ends with the session: nothing typed meanwhile goes to the next one, which starts by watching.
        surface.clear();
        say(app, |l| {
            l.frame = None;
            l.video = None;
            l.held.set(None);
            l.control = false;
            l.unseen.set(None);
            l.fault.get_or_insert_with(|| "The connection to the gateway ended. Connecting again…".into());
        });
        // The gateway may turn it on, or its helper may finish starting, meanwhile.
        let until = Instant::now() + AGAIN_AFTER;
        while Instant::now() < until {
            match take.recv_timeout(Duration::from_millis(100)) {
                Ok(said) if said["type"] == "viewport" => width = said["width"].as_u64().map_or(width, |w| w as u32),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }
}

fn session(gateway: &Gateway, app: &AppHandle<State>, take: &Receiver<Value>, width: &mut u32, surface: &rune::NativeSurface) -> Ended {
    let mut decoder = crate::video::Decoder::new();
    let mut size = None;
    // The newest video frame shown and not yet acknowledged as drawn, and since when.
    let mut drawing: Option<(u64, Instant)> = None;
    let screen = match gateway.screen(*width) {
        Ok(screen) => screen,
        Err(e) => {
            say(app, move |l| l.fault = Some(format!("{e:#}")));
            return Ended::Again;
        }
    };
    // What was asked for while connecting is old by now, apart from the size, which the gateway is told.
    let asked = *width;
    while let Ok(said) = take.try_recv() {
        if said["type"] == "viewport" {
            *width = said["width"].as_u64().map_or(*width, |w| w as u32)
        }
    }
    if *width != asked && screen.say(json!({"type": "viewport", "width": *width})).is_err() {
        return Ended::Again;
    }
    let mut pinged = Instant::now();
    loop {
        loop {
            match take.try_recv() {
                Ok(said) => {
                    if said["type"] == "viewport" {
                        *width = said["width"].as_u64().map_or(*width, |w| w as u32)
                    }
                    if said["type"] == "frame_ack" && drawing.is_some_and(|(seq, _)| said["seq"].as_u64() >= Some(seq)) {
                        drawing = None
                    }
                    if screen.say(said).is_err() {
                        return Ended::Again;
                    }
                }
                Err(TryRecvError::Empty) => break,
                // The look was closed: dropping the screen says so to the gateway.
                Err(TryRecvError::Disconnected) => return Ended::Closed,
            }
        }
        // Drawn or not, a frame is acknowledged after a while: hidden, the video slows to a frame a second
        // rather than stopping, and it never waits for good on a draw that didn't say so.
        if let Some((seq, _)) = drawing.filter(|(_, at)| at.elapsed() > UNDRAWN_FOR) {
            drawing = None;
            if screen.say(json!({"type": "frame_ack", "seq": seq})).is_err() {
                return Ended::Again;
            }
        }
        if pinged.elapsed() > PING_EVERY {
            pinged = Instant::now();
            if screen.say(json!({"type": "input_ping", "id": 0})).is_err() {
                return Ended::Again;
            }
        }
        let (said, picture) = match screen.heard.recv_timeout(Duration::from_millis(15)) {
            Ok(Ok(heard)) => heard,
            Err(RecvTimeoutError::Timeout) => continue,
            Ok(Err(e)) => {
                let words = format!("{e:#}");
                say(app, move |l| l.fault = Some(words));
                return Ended::Again;
            }
            Err(RecvTimeoutError::Disconnected) => {
                say(app, |l| {
                    l.fault.get_or_insert_with(|| "The connection to the gateway ended.".into());
                });
                return Ended::Again;
            }
        };
        match said["type"].as_str().unwrap_or_default() {
            "status" => {
                if let Some(secs) = said["linger"].as_u64() {
                    say(app, move |l| l.linger = Some(Duration::from_secs(secs)))
                }
            }
            // The gateway goes on with pictures.
            "video" if said["on"] == false => {
                surface.clear();
                size = None;
                say(app, |l| l.video = None)
            }
            "video" => {
                let seq = said["seq"].as_u64().unwrap_or_default();
                match decoder.decode(said["sets"].as_u64().unwrap_or(0) as usize, &picture) {
                    Ok(frame) => {
                        if surface.push(frame, seq).is_err() {
                            screen.say(json!({"type": "frame_ack", "seq": seq})).ok();
                            continue;
                        }
                        drawing = Some((seq, Instant::now()));
                        let now = (said["width"].as_f64().unwrap_or(0.0) as f32, said["height"].as_f64().unwrap_or(0.0) as f32);
                        if size != Some(now) {
                            size = Some(now);
                            say(app, move |l| {
                                l.fault = None;
                                l.video = Some(now)
                            })
                        }
                    }
                    // Lost track: the next frame that can be shown is a keyframe, and this one isn't waited for.
                    Err(e) => {
                        eprintln!("A frame of the gateway's screen didn't decode. {e:#}");
                        screen.say(json!({"type": "frame_ack", "seq": seq})).ok();
                        screen.say(json!({"type": "video_key"})).ok();
                    }
                }
            }
            "frame" => {
                let seq = said["seq"].as_u64().unwrap_or_default();
                let image = ImageCache::new(std::sync::Arc::new(|| {})).load(picture);
                if image.wait().is_err() {
                    screen.say(json!({"type": "frame_ack", "seq": seq})).ok();
                    continue;
                }
                let (width, height) = (said["width"].as_f64().unwrap_or(0.0) as f32, said["height"].as_f64().unwrap_or(0.0) as f32);
                if width > 0.0 && height > 0.0 {
                    say(app, move |l| {
                        l.fault = None;
                        l.frame = Some(Frame { image, width, height });
                        l.unseen.set(Some(seq))
                    })
                }
            }
            "error" => {
                let words = said["message"].as_str().unwrap_or("Something went wrong").to_owned();
                let last = said["final"] == true;
                // A picture that didn't come is the reason there is none; a click or key that failed is said for a
                // while over the picture, as pictures go on coming.
                say(app, move |l| match last || l.picture().is_none() {
                    true => l.fault = Some(words),
                    false => l.notice = Some((words, Instant::now())),
                });
                if last {
                    return Ended::Again;
                }
            }
            _ => {}
        }
    }
}

/// What a key press is on the gateway: a key, with what is held as `cmd+c`, or text. None for a key this Mac
/// keeps.
pub fn key(event: &KeyEvent) -> Option<Value> {
    let m = &event.mods;
    let held: String = [(m.cmd, "cmd+"), (m.ctrl, "ctrl+"), (m.alt, "alt+"), (m.shift, "shift+")].iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
    let named = match &event.key {
        // What Option types, such as @ on a German Mac, is text too.
        Key::Text(text) if !m.cmd && !m.ctrl => return Some(json!({"type": "text", "text": text})),
        Key::Text(text) => return text.chars().next().map(|c| json!({"type": "key", "key": combo(&held, m.shift, c)})),
        Key::Command(c) => {
            let held = if m.cmd { held } else { format!("cmd+{held}") };
            return Some(json!({"type": "key", "key": combo(&held, m.shift, *c)}));
        }
        Key::Function(n) if (1..=15).contains(n) => return Some(json!({"type": "key", "key": format!("{held}f{n}")})),
        Key::Escape => "escape",
        Key::Enter => "return",
        Key::Backspace => "delete",
        Key::Delete => "forwarddelete",
        Key::Left => "left",
        Key::Right => "right",
        Key::Up => "up",
        Key::Down => "down",
        Key::Home => "home",
        Key::End => "end",
        Key::PageUp => "pageup",
        Key::PageDown => "pagedown",
        Key::Tab => "tab",
        _ => return None,
    };
    Some(json!({"type": "key", "key": format!("{held}{named}")}))
}

/// A key with what is held, as the helper reads it: it splits at "+", so a space and a plus have names.
fn combo(held: &str, shift: bool, c: char) -> String {
    match c {
        ' ' => format!("{held}space"),
        '+' if shift => format!("{held}="),
        '+' => format!("{held}shift+="),
        c => format!("{held}{}", c.to_lowercase()),
    }
}

impl State {
    /// Whether the gateway's screen fills the window now, and not a dialog or page that opened over it, which it
    /// waits behind.
    pub fn look_shown(&self) -> bool {
        let over = !matches!(self.sheet, crate::forms::Sheet::None) || self.settings.is_some() || self.market.open.is_some() || self.jump.is_some();
        self.look.as_ref().is_some_and(|l| l.full) && !over
    }

    /// The gateway's screen streams only while it fills the window, which a click on the computer card asks for,
    /// and for a short while after it closes, small. Details that are only open cost no bandwidth.
    pub fn keep_look(&mut self) {
        let lingers = self.look_until.is_some_and(|until| Instant::now() < until);
        // Nothing is streamed while the window is closed, minimised or covered; filling the window, the screen
        // fills it again when it shows.
        if !self.visible {
            self.refill |= self.look.as_ref().is_some_and(|l| l.full);
        }
        // Not while the gateway is away, when there is nothing to connect to.
        let wanted = self.visible && self.macs.away.is_none() && (self.look.as_ref().is_some_and(|l| l.full) || self.refill || lingers);
        match (&self.macs.gateway, &self.link) {
            (Some(gateway), Some(link)) if wanted => {
                if self.look.is_none() {
                    let full = std::mem::take(&mut self.refill);
                    let mut look = Look::open(gateway.clone(), link.app.clone(), full);
                    look.listen_for_option(full);
                    self.look = Some(look)
                }
            }
            _ => {
                self.refill &= !self.visible;
                (self.look, self.look_until) = (None, None)
            }
        }
    }

    /// Fills the window with the gateway's screen, connecting to it, or closes it.
    pub fn show_look(&mut self, full: bool, tx: &mut rune::Tx) {
        match (&mut self.look, &self.macs.gateway, &self.link) {
            (Some(look), ..) => look.full = full,
            (None, Some(gateway), Some(link)) if full => self.look = Some(Look::open(gateway.clone(), link.app.clone(), true)),
            _ => {}
        }
        let Some(look) = self.look.as_mut() else { return };
        look.fit(if full { LARGEST } else { SMALL } as f32);
        look.control = false;
        look.listen_for_option(full);
        if full {
            tx.focus_when_shown("look", false)
        } else {
            look.full = true;
            self.close_look()
        }
    }

    /// Closes the gateway's screen, and stops streaming it, as anything else the user opens has to show.
    pub fn close_look(&mut self) {
        // Whatever the user opened instead shows, even if the window was hidden with the screen filling it.
        self.refill = false;
        if let Some(look) = self.look.as_mut().filter(|l| l.full) {
            look.let_go();
            look.full = false;
            look.control = false;
            look.listen_for_option(false);
            look.fit(SMALL as f32);
            // It stays connected for a while, and then the connection closes.
            let grace = look.linger.unwrap_or(GRACE).max(GRACE);
            self.look_until = Some(Instant::now() + grace);
            if let Some(app) = self.app.clone() {
                std::thread::spawn(move || {
                    std::thread::sleep(grace + Duration::from_millis(100));
                    app.update(|s: &mut State, tx: &mut rune::Tx| {
                        s.keep_look();
                        tx.instant()
                    })
                });
            }
            self.keep_look()
        }
    }

    /// Whether a menu command is the gateway's: while the user has control its shortcut goes there. While only
    /// watching, the screen closes first, so that what the command does shows.
    /// A command picked with the mouse is this Mac's: control ends, and it runs here.
    pub fn screen_takes(&mut self, keys: &str, typed: bool) -> bool {
        if !self.look_shown() {
            return false;
        }
        match self.look.as_ref() {
            Some(look) if look.control && typed => {
                look.send(json!({"type": "key", "key": keys}));
                true
            }
            Some(_) => {
                self.close_look();
                false
            }
            None => false,
        }
    }

    /// Takes control of the gateway's screen, or gives it back and only watches.
    pub fn take_control(&mut self, on: bool, tx: &mut rune::Tx) {
        if let Some(look) = self.look.as_mut().filter(|l| l.full) {
            if !on {
                look.let_go()
            }
            look.control = on;
            if on {
                tx.focus("look-screen", false)
            }
        }
    }

    /// Option twice gives control back, and while only watching, goes back to the chat.
    pub fn option_twice(&mut self, tx: &mut rune::Tx) {
        // The shortcut is the whole Mac's: in another app, it isn't for this.
        if !self.focused || !self.look_shown() {
            return;
        }
        match self.look.as_ref() {
            Some(look) if look.control => self.take_control(false, tx),
            Some(_) => self.show_look(false, tx),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn a_closed_look_lets_its_session_go() {
        // As in open: the observer holds a sender, and the session's thread a clone of the surface.
        let (give, take) = channel::<Value>();
        let surface = rune::NativeSurface::new();
        let acks = give.clone();
        surface.set_observer(std::sync::Arc::new(move |_| {
            acks.send(Value::Null).ok();
        }));
        let kept = surface.clone();
        drop(give);
        assert_eq!(take.try_recv(), Err(TryRecvError::Empty), "the observer still holds a sender");
        // What Drop for Look does.
        surface.set_observer(std::sync::Arc::new(|_| {}));
        assert_eq!(take.try_recv(), Err(TryRecvError::Disconnected), "so the session's thread ends");
        drop(kept);
    }

    #[test]
    fn keys_go_as_the_helper_names_them() {
        let press = |key: Key, cmd: bool| key_of(KeyEvent { key, mods: Mods { cmd, ..Mods::default() } });
        fn key_of(event: KeyEvent) -> Value {
            super::key(&event).unwrap_or(Value::Null)
        }
        assert_eq!(press(Key::Text("a".into()), false), json!({"type": "text", "text": "a"}));
        assert_eq!(press(Key::Text("C".into()), true), json!({"type": "key", "key": "cmd+c"}));
        assert_eq!(press(Key::Backspace, false), json!({"type": "key", "key": "delete"}));
        assert_eq!(press(Key::Left, true), json!({"type": "key", "key": "cmd+left"}));
        assert_eq!(press(Key::Command('c'), true), json!({"type": "key", "key": "cmd+c"}));
        assert_eq!(press(Key::Escape, false), json!({"type": "key", "key": "escape"}));
        assert_eq!(press(Key::Text(" ".into()), true), json!({"type": "key", "key": "cmd+space"}));
        assert_eq!(press(Key::Function(5), false), json!({"type": "key", "key": "f5"}));
        let plus = KeyEvent { key: Key::Command('+'), mods: Mods { cmd: true, shift: true, ..Mods::default() } };
        assert_eq!(super::key(&plus), Some(json!({"type": "key", "key": "cmd+shift+="})));
        let option = KeyEvent { key: Key::Text("@".into()), mods: Mods { alt: true, ..Mods::default() } };
        assert_eq!(super::key(&option), Some(json!({"type": "text", "text": "@"})));
    }
}
