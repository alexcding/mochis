//! Talking instead of typing, through the Codex command-line tool: a voice chat with a bot, which
//! the engine runs, and dictation into the message box.
use crate::call::{self, Said};
use crate::codex::{self, Heard, Listener};
use crate::state::{Chat, State};
use crate::types::VoiceLine;
use anyhow::Result;
use rune::TextEdit;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// How many bars show how loud it is.
pub const BARS: usize = 22;
/// How long Codex gets to take a call, and to say the last words of a dictation.
const START: Duration = Duration::from_secs(30);
const LAST_WORDS: Duration = Duration::from_millis(1500);
const GOODBYE: Duration = Duration::from_secs(5);

/// The voices Codex has for a call.
pub const VOICES: [&str; 25] = [
    "arbor", "aube", "breeze", "bubbie", "cove", "ember", "haetsal", "hanul", "himari", "juniper", "leher", "maple", "miko", "neer", "porto", "rindo",
    "rio", "rivage", "selva", "sol", "sonna", "spruce", "tinta", "vale", "viola",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Now {
    #[default]
    Starting,
    Listening,
    Thinking,
    Speaking,
}

/// What one side is saying, or said last.
#[derive(Debug, Default)]
struct Line {
    text: String,
    over: bool,
}

impl Line {
    fn add(&mut self, text: &str, over: bool) {
        if over || self.over {
            self.text = text.into()
        } else {
            self.text += text
        }
        self.over = over
    }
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

/// The one voice chat or dictation there can be at a time.
pub struct Talk {
    id: u64,
    /// The bot on the other end, or none for a dictation.
    pub bot: Option<String>,
    pub now: Now,
    pub muted: bool,
    pub levels: VecDeque<f32>,
    began: Instant,
    pub since: Option<Instant>,
    /// The engine's name for the call.
    session: Option<String>,
    codex: Option<Listener>,
    heard: Line,
    said: Line,
    /// When the user said goodbye.
    leaving: Option<Instant>,
    words: Dictation,
}

impl Talk {
    pub fn new(id: u64, bot: Option<String>, before: String) -> Self {
        Self {
            id,
            bot,
            now: Now::Starting,
            muted: false,
            levels: VecDeque::from([0.0; BARS]),
            began: Instant::now(),
            since: None,
            session: None,
            codex: None,
            heard: Line::default(),
            said: Line::default(),
            leaving: None,
            words: Dictation { typed: before.clone(), shown: before.clone(), before, ..Default::default() },
        }
    }

    /// Whose words are on, and which.
    pub fn caption(&self) -> Option<(bool, &str)> {
        let (bot, line) = if self.now == Now::Speaking { (true, &self.said) } else { (false, &self.heard) };
        let text = line.text.trim();
        text.chars().any(char::is_alphanumeric).then_some((bot, text))
    }

    /// How long the call has been on, as a clock.
    pub fn clock(&self) -> String {
        let s = self.since.map_or(0, |since| since.elapsed().as_secs());
        format!("{}:{:02}", s / 60, s % 60)
    }
}

/// Whether someone who says this wants the call to end.
fn goodbye(text: &str) -> bool {
    let words: Vec<String> = text.split_whitespace().map(|w| w.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "")).filter(|w| !w.is_empty()).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let ends = |end: &[&str]| words.windows(end.len()).any(|part| part == end);
    let question = text.contains('?') || matches!(words.first(), Some(&("how" | "what" | "why" | "when" | "say" | "tell" | "write" | "dont")));
    words.len() <= 6 && !question && [&["bye"][..], &["goodbye"], &["hang", "up"], &["end", "the", "call"], &["end", "call"]].iter().any(|end| ends(end))
}

impl State {
    /// Whether Codex is signed in, which voice chat and its dictation need.
    pub fn hears(&self) -> bool {
        self.providers.iter().any(|p| p.id == "codex" && p.state == "available")
    }

    /// Whether dictation can go through a Codex on this Mac.
    pub fn dictates_with_codex(&self) -> bool {
        self.hears() && (self.is_gateway() || self.macs.codex)
    }

    pub fn dictating(&self) -> bool {
        self.talk.as_ref().is_some_and(|t| t.bot.is_none())
    }

    /// Calls the open bot.
    pub fn call(&mut self) {
        let Some(bot) = self.open_bot().map(|b| b.id.clone()) else { return };
        if !self.hears() {
            self.notice = Some("Voice chat needs Codex, signed in with your account. Settings shows how.".into());
            return;
        }
        self.start_talk(Some(bot))
    }

    /// Takes down what the user says, with Codex, or with the Mac without it or if the user prefers that.
    pub fn dictate(&mut self) {
        self.composer.focused = true;
        if !self.dictates_with_codex() || self.prefs.mac_dictates {
            return crate::mac::dictate();
        }
        self.start_talk(None)
    }

    fn start_talk(&mut self, bot: Option<String>) {
        self.end_talk();
        self.talks += 1;
        let before = self.composer.text.clone();
        self.talk = Some(Talk::new(self.talks, bot, before));
        if let Some(app) = self.app.clone() {
            call::open(app, self.talks)
        }
    }

    /// Hangs up, or stops listening. Words already heard stay.
    pub fn end_talk(&mut self) {
        let Some(talk) = self.talk.take() else { return };
        call::close();
        if let (Some(bot), Some(session)) = (talk.bot, talk.session) {
            self.hang_up(bot, session)
        }
    }

    /// Ends a call at the engine. Words that never reached the bot go to its message box.
    fn hang_up(&mut self, bot: String, session: String) {
        self.hung_up.insert(session.clone());
        let body = json!({"sessionId": session});
        #[cfg(test)]
        self.sent.push(("POST".into(), "/v1/live-voice/stop".into(), body.clone()));
        self.ask(
            move |api| api.post::<Value>("/v1/live-voice/stop", body),
            move |s, answer, _| {
                let words = answer.ok().and_then(|a| a["unsentWords"].as_str().map(|w| w.trim().to_owned())).unwrap_or_default();
                if !words.is_empty() {
                    s.unsend(Chat::Bot(bot), words)
                }
            },
        )
    }

    fn fail_talk(&mut self, why: String) {
        self.end_talk();
        self.notice = Some(why)
    }

    pub fn mute_call(&mut self) {
        if let Some(talk) = &mut self.talk {
            talk.muted = !talk.muted;
            call::run("mute", &[json!(talk.muted)])
        }
    }

    /// The user is done dictating. The last words take a moment to come.
    pub fn finish_dictation(&mut self, send: bool) {
        let Some(talk) = self.talk.as_mut().filter(|t| t.bot.is_none()) else { return };
        if talk.since.is_none() {
            return self.end_talk();
        }
        talk.words.send |= send;
        talk.words.done.get_or_insert_with(Instant::now);
        call::run("mute", &[json!(true)])
    }

    /// Stops dictating and takes its words back out.
    pub fn cancel_dictation(&mut self) {
        let Some(talk) = self.talk.as_ref().filter(|t| t.bot.is_none()) else { return };
        self.composer = TextEdit::new(talk.words.typed.clone());
        self.composer.focused = true;
        self.end_talk()
    }

    /// Something from the call's page.
    pub fn call_said(&mut self, id: u64, said: Said) {
        let Some(talk) = self.talk.as_mut().filter(|t| t.id == id) else { return };
        let calls = talk.bot.is_some();
        match said.kind.as_str() {
            "ready" => call::run("start", &[json!(!calls), call::recording()]),
            "offer" => {
                let offer = said.value.as_str().unwrap_or_default().to_owned();
                self.offer(id, offer)
            }
            "connected" => (talk.now, talk.since) = (Now::Listening, Some(Instant::now())),
            "hearing" => talk.now = Now::Listening,
            "heard" => talk.now = Now::Thinking,
            // Codex marks a silence as a turn of its own, with only a dash.
            "speaking" if said.value.as_str().is_some_and(|words| words.trim() != "-") => talk.now = Now::Speaking,
            "spoke" => {
                talk.now = Now::Listening;
                if talk.leaving.is_some() {
                    self.end_talk()
                }
            }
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

    /// Hands the call's offer to whoever takes it.
    fn offer(&mut self, id: u64, offer: String) {
        let Some(talk) = &self.talk else { return };
        let Some(bot) = talk.bot.clone() else {
            let Some(app) = self.app.clone() else { return };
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
            return;
        };
        let mut body = json!({"agentId": bot, "sdp": offer});
        if VOICES.contains(&self.prefs.voice.as_str()) {
            body["voice"] = json!(self.prefs.voice)
        }
        #[cfg(test)]
        self.sent.push(("POST".into(), "/v1/live-voice/start".into(), body.clone()));
        self.ask(move |api| api.post::<Value>("/v1/live-voice/start", body), move |s, answer, _| s.call_taken(id, bot, answer))
    }

    /// The engine has taken the call, or refused it.
    fn call_taken(&mut self, id: u64, bot: String, answer: Result<Value>) {
        let talk = self.talk.as_mut().filter(|t| t.id == id);
        match (answer, talk) {
            (Ok(answer), talk) => {
                let session = answer["sessionId"].as_str().unwrap_or_default().to_owned();
                match talk {
                    Some(talk) => {
                        talk.session = Some(session);
                        call::run("answer", &[answer["sdp"].clone()])
                    }
                    // The user hung up first.
                    None => self.hang_up(bot, session),
                }
            }
            (Err(e), Some(_)) => self.fail_talk(format!("{e:#}")),
            (Err(_), None) => {}
        }
    }

    /// The engine's own account of a call: its words, and its end.
    pub fn voice_line(&mut self, line: VoiceLine) {
        // The call before may only now be over, and it says nothing about this one.
        if self.hung_up.contains(&line.session_id) {
            return;
        }
        let Some(talk) = self.talk.as_mut().filter(|t| t.bot.is_some() && t.session.as_ref().is_none_or(|id| *id == line.session_id)) else { return };
        if line.kind == "ended" {
            talk.session = None;
            self.end_talk();
            if !line.error.is_empty() {
                self.notice = Some(line.error)
            }
            return;
        }
        if line.role == "assistant" {
            return talk.said.add(&line.text, line.last);
        }
        talk.heard.add(&line.text, line.last);
        if line.last && goodbye(&line.text) {
            talk.leaving = Some(Instant::now())
        }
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

    /// Runs while the page is open: gives up on a call nobody takes, and closes a finished one.
    fn tick(&mut self) {
        let Some(talk) = &self.talk else { return };
        let past = |since: Option<Instant>, limit| since.is_some_and(|at| at.elapsed() > limit);
        if talk.since.is_none() && talk.began.elapsed() > START {
            self.fail_talk("Codex didn't answer.".into())
        } else if past(talk.leaving, GOODBYE) {
            self.end_talk()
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
    use crate::types::{Bot, Provider};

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

    fn line(s: &mut State, role: &str, text: &str, last: bool) {
        s.voice_line(VoiceLine { kind: "transcript".into(), session_id: "v".into(), role: role.into(), text: text.into(), last, ..Default::default() })
    }

    fn called() -> State {
        let mut s = sample();
        s.prefs.voice = "cove".into();
        s.call();
        page(&mut s, "offer", json!("v=0"));
        let id = s.talks;
        s.call_taken(id, "a".into(), Ok(json!({"sessionId": "v", "sdp": "v=1"})));
        page(&mut s, "connected", json!(null));
        s
    }

    #[test]
    fn a_call_goes_through_the_engine() {
        let mut s = called();
        assert_eq!(s.sent[0].1, "/v1/live-voice/start");
        assert_eq!(s.sent[0].2, json!({"agentId": "a", "sdp": "v=0", "voice": "cove"}));
        line(&mut s, "user", " What", false);
        line(&mut s, "user", " now", false);
        assert_eq!(s.talk.as_ref().unwrap().caption(), Some((false, "What now")));
        line(&mut s, "user", " What now?", true);
        page(&mut s, "heard", json!(" What now?"));
        assert_eq!(s.talk.as_ref().unwrap().now, Now::Thinking);
        page(&mut s, "speaking", json!("-"));
        assert_eq!(s.talk.as_ref().unwrap().now, Now::Thinking, "a silence isn't speech");
        page(&mut s, "speaking", json!(" The"));
        line(&mut s, "assistant", " The plan.", true);
        assert_eq!(s.talk.as_ref().unwrap().caption(), Some((true, "The plan.")));
        s.end_talk();
        assert_eq!((&*s.sent.last().unwrap().1, &s.sent.last().unwrap().2), ("/v1/live-voice/stop", &json!({"sessionId": "v"})));
        assert!(s.talk.is_none() && s.notice.is_none());
    }

    #[test]
    fn a_call_taken_after_hanging_up_is_ended() {
        let mut s = sample();
        s.call();
        page(&mut s, "offer", json!("v=0"));
        let id = s.talks;
        s.end_talk();
        assert_eq!(s.sent.len(), 1, "there is nothing to end yet");
        s.call_taken(id, "a".into(), Ok(json!({"sessionId": "late", "sdp": ""})));
        assert_eq!(s.sent.last().unwrap().2, json!({"sessionId": "late"}));
    }

    #[test]
    fn goodbye_ends_the_call_once_it_is_answered() {
        let mut s = called();
        line(&mut s, "user", "Thanks, bye!", true);
        assert!(s.talk.is_some());
        page(&mut s, "spoke", json!("Goodbye!"));
        assert!(s.talk.is_none());
        for (words, ends) in [("Goodbye.", true), ("OK, hang up", true), ("Tell Grace goodbye", false), ("How do I say bye?", false), ("Buy milk", false)] {
            assert_eq!(goodbye(words), ends, "{words}")
        }
    }

    #[test]
    fn the_engines_end_of_a_call_is_told() {
        let mut s = called();
        s.voice_line(VoiceLine { kind: "ended".into(), session_id: "other".into(), ..Default::default() });
        assert!(s.talk.is_some(), "that was another call");
        s.voice_line(VoiceLine { kind: "ended".into(), session_id: "v".into(), error: "No more minutes.".into(), ..Default::default() });
        assert_eq!((s.talk.is_none(), s.notice.as_deref(), s.sent.len()), (true, Some("No more minutes."), 1));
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
        s.call();
        assert!(s.talk.is_none() && s.notice.is_some());
        let mut s = sample();
        s.prefs.mac_dictates = true;
        s.dictate();
        assert!(s.talk.is_none(), "nothing goes to Codex");
        s.call();
        assert!(s.talk.is_some(), "a call still does");
    }

    #[test]
    fn a_refused_microphone_says_where_to_allow_it() {
        let mut s = sample();
        s.call();
        page(&mut s, "refused", json!("NotAllowedError"));
        assert!(s.talk.is_none() && s.notice.unwrap().contains("Microphone"));
    }

    #[test]
    fn the_end_of_one_call_doesnt_end_the_next() {
        let mut s = State::new();
        s.providers = vec![Provider { id: "codex".into(), state: "available".into(), ..Default::default() }];
        s.start_talk(Some("a".into()));
        let id = s.talks;
        s.call_taken(id, "a".into(), Ok(json!({"sessionId": "first", "sdp": ""})));
        s.end_talk();
        s.start_talk(Some("a".into()));
        s.voice_line(VoiceLine { kind: "ended".into(), session_id: "first".into(), ..Default::default() });
        assert!(s.talk.is_some());
        s.end_talk()
    }
}
