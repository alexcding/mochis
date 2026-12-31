//! Talking instead of typing: dictation into the message box, through the Codex command-line tool.
use crate::call::{self, Said};
use crate::codex::{self, Heard, Listener};
use crate::state::State;
use rune::TextEdit;
use serde_json::json;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many bars show how loud it is.
pub const BARS: usize = 22;
/// How long Codex gets to start listening, and to say the last words of a dictation.
const START: Duration = Duration::from_secs(30);
const LAST_WORDS: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Now {
    #[default]
    Starting,
    Listening,
    Thinking,
}

/// Words on their way into the message box.
#[derive(Debug, Default)]
struct Dictation {
    /// The box as the user left it, with the finished sentences, and as it was last filled in.
    typed: String,
    before: String,
    shown: String,
    /// The sentence being spoken, and how much of it the user has already changed by hand.
    more: String,
    kept: usize,
    /// When the user was done, and whether the message goes out then.
    done: Option<Instant>,
    send: bool,
}

/// The one dictation there can be at a time.
pub struct Talk {
    id: u64,
    pub now: Now,
    pub levels: VecDeque<f32>,
    began: Instant,
    pub since: Option<Instant>,
    codex: Option<Listener>,
    words: Dictation,
}

impl Talk {
    pub fn new(id: u64, before: String) -> Self {
        Self {
            id,
            now: Now::Starting,
            levels: VecDeque::from([0.0; BARS]),
            began: Instant::now(),
            since: None,
            codex: None,
            words: Dictation { typed: before.clone(), shown: before.clone(), before, ..Default::default() },
        }
    }
}

impl State {
    /// Whether Codex is signed in, which its dictation needs.
    pub fn hears(&self) -> bool {
        self.providers.iter().any(|p| p.id == "codex" && p.state == "available")
    }

    /// Whether dictation can go through a Codex on this Mac.
    pub fn dictates_with_codex(&self) -> bool {
        self.hears() && (self.is_gateway() || self.macs.codex)
    }

    pub fn dictating(&self) -> bool {
        self.talk.is_some()
    }

    /// Takes down what the user says, with Codex, or with the Mac without it or if the user prefers that.
    pub fn dictate(&mut self) {
        self.composer.focused = true;
        if !self.dictates_with_codex() || self.prefs.mac_dictates {
            return crate::mac::dictate();
        }
        self.end_talk();
        self.talks += 1;
        let before = self.composer.text.clone();
        self.talk = Some(Talk::new(self.talks, before));
        if let Some(app) = self.app.clone() {
            call::open(app, self.talks)
        }
    }

    /// Stops listening. Words already heard stay.
    pub fn end_talk(&mut self) {
        if self.talk.take().is_some() {
            call::close()
        }
    }

    fn fail_talk(&mut self, why: String) {
        self.end_talk();
        self.notice = Some(why)
    }

    /// The user is done dictating. The last words take a moment to come.
    pub fn finish_dictation(&mut self, send: bool) {
        let Some(talk) = self.talk.as_mut() else { return };
        if talk.since.is_none() {
            return self.end_talk();
        }
        talk.words.send |= send;
        talk.words.done.get_or_insert_with(Instant::now);
        call::run("mute", &[json!(true)])
    }

    /// Stops dictating and takes its words back out.
    pub fn cancel_dictation(&mut self) {
        let Some(talk) = self.talk.as_ref() else { return };
        self.composer = TextEdit::new(talk.words.typed.clone());
        self.composer.focused = true;
        self.end_talk()
    }

    /// Something from the page that listens.
    pub fn call_said(&mut self, id: u64, said: Said) {
        let Some(talk) = self.talk.as_mut().filter(|t| t.id == id) else { return };
        match said.kind.as_str() {
            "ready" => call::run("start", &[json!(true), call::recording()]),
            "offer" => {
                let offer = said.value.as_str().unwrap_or_default().to_owned();
                self.offer(id, offer)
            }
            "connected" => (talk.now, talk.since) = (Now::Listening, Some(Instant::now())),
            "hearing" | "spoke" => talk.now = Now::Listening,
            "heard" => talk.now = Now::Thinking,
            "level" => {
                talk.levels.pop_front();
                talk.levels.push_back(said.value.as_f64().unwrap_or(0.0) as f32);
                self.tick()
            }
            "refused" => {
                let denied = said.value == "NotAllowedError";
                self.fail_talk(if denied {
                    "Mochis may not use the microphone. System Settings, Privacy & Security, Microphone changes that.".into()
                } else {
                    "No microphone was found.".into()
                })
            }
            "lost" => self.fail_talk("The connection to Codex was lost.".into()),
            _ => {}
        }
    }

    /// Hands the page's offer to Codex, which listens.
    fn offer(&mut self, id: u64, offer: String) {
        let Some(app) = self.app.clone().filter(|_| self.talk.is_some()) else { return };
        std::thread::spawn(move || {
            let hear = app.clone();
            let started = codex::listen(offer, move |heard| {
                hear.update(move |s, tx| {
                    s.codex_heard(id, heard);
                    tx.instant()
                });
            });
            app.update(move |s, _| match started {
                // Dropped here if the user has moved on, which stops it.
                Ok(codex) => if let Some(talk) = s.talk.as_mut().filter(|t| t.id == id) {
                    talk.codex = Some(codex)
                },
                Err(e) => s.codex_heard(id, Heard::Ended(Some(e.to_string()))),
            });
        });
    }

    /// What Codex hears of a dictation.
    fn codex_heard(&mut self, id: u64, heard: Heard) {
        let Some(talk) = self.talk.as_mut().filter(|t| t.id == id) else { return };
        let words = &mut talk.words;
        // What the user changed by hand while talking stays, and only later words are added.
        if self.composer.text != words.shown {
            words.before = self.composer.text.clone();
            words.typed = words.before.clone();
            words.kept = words.more.len()
        }
        let last = match heard {
            Heard::Answer(sdp) => return call::run("answer", &[json!(sdp)]),
            Heard::Ended(None) => return self.end_talk(),
            Heard::Ended(Some(why)) => return self.fail_talk(crate::ui::first_line(&why).chars().take(200).collect()),
            Heard::More(text) => {
                words.more += &text;
                false
            }
            Heard::Sentence(text) => {
                words.more = text;
                true
            }
        };
        let new = words.more.get(words.kept..).unwrap_or_default().trim();
        let joins = new.is_empty() || new.starts_with(['.', ',', '?', '!', ':', ';']) || words.before.is_empty();
        let gap = if joins || words.before.ends_with(char::is_whitespace) { "" } else { " " };
        words.shown = format!("{}{gap}{new}", words.before);
        if last {
            (words.before, words.kept) = (words.shown.clone(), 0);
            words.more.clear()
        }
        if let Some(done) = &mut words.done {
            *done = Instant::now()
        }
        self.composer = TextEdit::new(words.shown.clone());
        self.composer.focused = true
    }

    /// Runs while the page is open: gives up on Codex if it doesn't answer, and ends a finished dictation.
    fn tick(&mut self) {
        let Some(talk) = &self.talk else { return };
        let past = |since: Option<Instant>, limit| since.is_some_and(|at| at.elapsed() > limit);
        if talk.since.is_none() && talk.began.elapsed() > START {
            self.fail_talk("Codex didn't answer.".into())
        } else if past(talk.words.done, LAST_WORDS) {
            let send = talk.words.send;
            self.end_talk();
            if send {
                self.send()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Chat;
    use crate::types::{Bot, Provider};
    use serde_json::Value;

    fn sample() -> State {
        let mut s = State::new();
        s.bots = vec![Bot { id: "a".into(), name: "Ada".into(), ..Default::default() }];
        s.providers = vec![Provider { id: "codex".into(), state: "available".into(), ..Default::default() }];
        s.open = Some(Chat::Bot("a".into()));
        s
    }

    fn page(s: &mut State, kind: &str, value: Value) {
        let id = s.talks;
        s.call_said(id, Said { kind: kind.into(), value })
    }

    #[test]
    fn dictated_words_join_what_is_typed() {
        let mut s = sample();
        s.composer = TextEdit::new("Hi.");
        s.dictate();
        let id = s.talks;
        page(&mut s, "connected", json!(null));
        for word in [" Buy", " mlk"] {
            s.codex_heard(id, Heard::More(word.into()))
        }
        assert_eq!(s.composer.text, "Hi. Buy mlk");
        // A change by hand stays, also when the whole sentence comes.
        s.composer = TextEdit::new("Hi. Buy milk");
        s.codex_heard(id, Heard::More(" today".into()));
        s.codex_heard(id, Heard::Sentence(" Buy mlk today.".into()));
        assert_eq!(s.composer.text, "Hi. Buy milk today.");
        s.codex_heard(id, Heard::Sentence(" Thanks.".into()));
        assert_eq!(s.composer.text, "Hi. Buy milk today. Thanks.");
        s.send();
        assert!(s.sent.is_empty() && s.dictating(), "the last words may still come");
        s.talk.as_mut().unwrap().words.done = Instant::now().checked_sub(LAST_WORDS * 2);
        page(&mut s, "level", json!(0.1));
        assert_eq!((s.sent.last().unwrap().2["text"].as_str(), s.dictating()), (Some("Hi. Buy milk today. Thanks."), false));
    }

    #[test]
    fn a_cancelled_dictation_leaves_nothing() {
        let mut s = sample();
        s.composer = TextEdit::new("Hi.");
        s.dictate();
        let id = s.talks;
        s.codex_heard(id, Heard::Sentence(" Buy milk.".into()));
        s.codex_heard(id, Heard::More(" And".into()));
        s.cancel_dictation();
        assert_eq!((s.composer.text.as_str(), s.talk.is_none()), ("Hi.", true));
    }

    #[test]
    fn the_mac_dictates_without_codex() {
        let mut s = sample();
        s.providers.clear();
        s.dictate();
        assert!(s.talk.is_none());
        let mut s = sample();
        s.prefs.mac_dictates = true;
        s.dictate();
        assert!(s.talk.is_none(), "nothing goes to Codex");
    }

    #[test]
    fn a_refused_microphone_says_where_to_allow_it() {
        let mut s = sample();
        s.macs.codex = true;
        s.dictate();
        page(&mut s, "refused", json!("NotAllowedError"));
        assert!(s.talk.is_none() && s.notice.unwrap().contains("Microphone"));
    }
}
