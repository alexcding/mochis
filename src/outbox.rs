//! What a Mac that uses another one's bots still has to send.
//!
//! A message is saved before it is sent, and goes out under the same id until the gateway has answered. The
//! engine knows the ids of the last day, so one whose answer got lost isn't taken twice.
use crate::api::{Api, Refused};
use crate::keep::Kept;
use crate::state::{Chat, Draft, Reply, State};
use crate::types::Attachment;
use anyhow::{Context, Result, bail};
use chrono::{DateTime, Duration, Local};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;

const LIMIT: usize = 50;
/// The largest file that waits with its message.
const LARGEST: usize = 100 << 20;
/// What the ids of files start with that are still on this Mac.
const HERE: &str = "here:";
/// How often the gateway may turn one down before the user has to look at it.
const TRIES: u64 = 3;
/// A message that waited longer than this may not be meant any more.
const FRESH: Duration = Duration::hours(48);
/// The engine knows an id for 24 hours. This leaves room for clocks that differ.
const KNOWN: Duration = Duration::hours(23);

#[derive(Clone, Serialize, Deserialize)]
pub struct Unsent {
    pub id: String,
    pub chat: Chat,
    pub text: String,
    reply: Option<Reply>,
    path: String,
    body: Value,
    /// The id and name of each file.
    #[serde(default)]
    pub files: Vec<(String, String)>,
    pub at: DateTime<Local>,
    /// When it first went out. It may have arrived, even if no answer came.
    tried: Option<DateTime<Local>>,
    tries: u64,
    /// Why it isn't sent any more, until the user says so.
    pub fault: Option<String>,
}

#[derive(Default)]
pub struct Outbox {
    pub all: Vec<Unsent>,
    /// The one that is on its way, and which attempt that is.
    sending: Option<(String, usize)>,
    turn: usize,
    /// Whether that one takes long enough to be shown.
    slow: bool,
}

/// How the engine tells a repeated message from a new one.
fn mark(body: &mut Value, chat: &Chat, id: &str) {
    body[if matches!(chat, Chat::Bot(_)) { "clientMessageId" } else { "operationId" }] = json!(id)
}

/// Gives a file to the engine. While the gateway can't be reached, this Mac keeps it for the message.
pub fn hand_over(api: &Api, kept: Option<Arc<Kept>>, name: &str, bytes: Vec<u8>) -> Result<Attachment> {
    let mime = crate::state::mime(name);
    let Some(kept) = kept else { return api.upload(name, mime, bytes) };
    match api.upload(name, mime, bytes.clone()) {
        Err(e) if !e.is::<Refused>() => {
            if bytes.len() > LARGEST {
                bail!("{name} is too large to wait until {} is back.", kept.name)
            }
            let id = kept.keep_file(&bytes).with_context(|| format!("Couldn't keep {name}"))?;
            Ok(Attachment { id: format!("{HERE}{id}"), name: name.into(), ..Default::default() })
        }
        answer => answer,
    }
}

impl Unsent {
    /// Whether some of its files aren't on the gateway yet.
    fn has_files_here(&self) -> bool {
        self.body["attachmentDraftIds"].as_array().into_iter().flatten().any(|id| id.as_str().is_some_and(|id| id.starts_with(HERE)))
    }

    fn name_files(&mut self, ids: Vec<String>) {
        self.body["attachmentDraftIds"] = json!(ids)
    }

    /// Why it shouldn't go out by itself any more.
    fn too_late(&self, now: DateTime<Local>) -> Option<&'static str> {
        if self.tried.is_some_and(|at| now - at > KNOWN) {
            Some("It may have arrived already, so check the chat first")
        } else {
            (now - self.at > FRESH).then_some("It waited for more than two days")
        }
    }
}

impl Outbox {
    pub fn read(bytes: Option<Vec<u8>>) -> Self {
        let all = bytes.and_then(|bytes| serde_json::from_slice(&bytes).inspect_err(|e| eprintln!("Couldn't read the unsent messages. {e}")).ok());
        Self { all: all.unwrap_or_default(), ..Default::default() }
    }

    /// Whether it is on its way now.
    pub fn is_sending(&self, id: &str) -> bool {
        self.sending.as_ref().is_some_and(|(sending, _)| sending == id)
    }

    /// The messages of a chat that show as unsent. One on its way shows only once that takes a while.
    pub fn of<'a>(&'a self, chat: &'a Chat) -> impl Iterator<Item = &'a Unsent> {
        self.all.iter().filter(move |u| u.chat == *chat && (self.slow || !self.is_sending(&u.id)))
    }
}

impl State {
    /// Whether a message can be written to the open chat now, even if it only goes out later.
    pub fn can_send(&self) -> bool {
        if self.macs.away.is_some() { self.open.is_some() && !self.is_moving() } else { self.ready() }
    }

    fn save_unsent(&self) -> Result<()> {
        let kept = self.macs.kept.as_ref().context("There is no place to keep it")?;
        kept.keep_unsent(&serde_json::to_vec(&self.macs.outbox.all)?)
    }

    fn note_unsent(&mut self) {
        if let Err(e) = self.save_unsent() {
            self.notice = Some(format!("Couldn't save what is still to send. {e:#}"))
        }
    }

    /// Takes a message that is to be sent, and sends it as soon as the gateway is there.
    pub fn enqueue(&mut self, chat: Chat, draft: &Draft, path: String, mut body: Value) -> Result<()> {
        if self.macs.outbox.all.len() >= LIMIT {
            bail!("{LIMIT} messages are waiting already. Remove one, or wait until {} is back.", self.their_mac())
        }
        let id = uuid::Uuid::new_v4().to_string();
        mark(&mut body, &chat, &id);
        let (text, reply) = (draft.text.clone(), draft.reply.clone());
        let files = draft.files.iter().map(|f| (f.id.clone(), f.name.clone())).collect();
        self.macs.outbox.all.push(Unsent { id, chat, text, reply, path, body, files, at: Local::now(), tried: None, tries: 0, fault: None });
        if let Err(e) = self.save_unsent() {
            self.macs.outbox.all.pop();
            return Err(e.context("Couldn't save the message"));
        }
        self.send_waiting();
        Ok(())
    }

    /// Forgets what was on its way over a connection that is gone. It goes out again over the new one.
    pub fn restart_outbox(&mut self) {
        (self.macs.outbox.sending, self.macs.outbox.slow) = (None, false)
    }

    /// Sends the oldest message that waits. Its answer sends the next.
    pub fn send_waiting(&mut self) {
        if self.away_from_bots() || self.macs.outbox.sending.is_some() {
            return;
        }
        let now = Local::now();
        while let Some(next) = self.macs.outbox.all.iter_mut().find(|u| u.fault.is_none()) {
            let id = next.id.clone();
            if let Some(why) = next.too_late(now) {
                self.give_up(&id, why.into());
                continue;
            }
            next.tried.get_or_insert(now);
            let (path, body, slow) = (next.path.clone(), next.body.clone(), next.tries > 0);
            let files = next.has_files_here().then(|| next.files.clone());
            let outbox = &mut self.macs.outbox;
            outbox.turn += 1;
            let turn = outbox.turn;
            (outbox.sending, outbox.slow) = (Some((id.clone(), turn)), slow);
            self.note_unsent();
            self.later(2000, move |s| s.macs.outbox.slow |= s.macs.outbox.turn == turn);
            let Some(files) = files else {
                return self.try_change("POST", path, body, move |s, answer| s.was_sent(&id, turn, answer));
            };
            let kept = self.macs.kept.clone();
            return self.ask(
                move |api| {
                    let kept = kept.context("There is no place for its files")?;
                    let hand = |(id, name): (String, String)| {
                        let Some(here) = id.strip_prefix(HERE) else { return Ok(id) };
                        let bytes = kept.read_file(here).map_err(|_| Refused(format!("{name} is gone")))?;
                        Ok(api.upload::<Attachment>(&name, crate::state::mime(&name), bytes)?.id)
                    };
                    files.into_iter().map(hand).collect()
                },
                move |s, ids, _| s.files_sent(&id, turn, ids),
            );
        }
    }

    /// Goes on with a message whose files are on the gateway now. They are named before it goes out, so
    /// that it is the same message if it has to go out again.
    fn files_sent(&mut self, id: &str, turn: usize, ids: Result<Vec<String>>) {
        let outbox = &mut self.macs.outbox;
        if !outbox.sending.as_ref().is_some_and(|(sending, at)| sending == id && *at == turn) {
            return;
        }
        let (Some(next), ids) = (outbox.all.iter_mut().find(|u| u.id == id), ids) else { return };
        match ids {
            Ok(ids) => {
                next.name_files(ids);
                let (path, body, id) = (next.path.clone(), next.body.clone(), id.to_owned());
                self.note_unsent();
                self.try_change("POST", path, body, move |s, answer| s.was_sent(&id, turn, answer))
            }
            Err(e) => self.was_sent(id, turn, Err(e)),
        }
    }

    /// Deletes the files that no message on this Mac needs any more.
    pub fn sweep_files(&self, kept: &Kept) {
        let waiting = self.macs.outbox.all.iter().flat_map(|u| u.files.iter().map(|(id, _)| id));
        let written = self.attachments.iter().chain(self.drafts.values().flat_map(|d| &d.files)).map(|f| &f.id);
        let wanted: Vec<&str> = waiting.chain(written).filter_map(|id| id.strip_prefix(HERE)).collect();
        kept.sweep(|id| wanted.contains(&id))
    }


    fn was_sent(&mut self, id: &str, turn: usize, answer: Result<Value>) {
        let mine = self.macs.outbox.sending.as_ref().is_some_and(|(sending, at)| sending == id && *at == turn);
        let e = match answer {
            Ok(_) => {
                let sent = self.macs.outbox.all.extract_if(.., |u| u.id == id).last();
                self.note_unsent();
                if let (Some(sent), Some(kept)) = (sent, &self.macs.kept) {
                    kept.sweep(|file| !sent.files.iter().any(|(id, _)| id.strip_prefix(HERE) == Some(file)))
                }
                if mine {
                    self.restart_outbox();
                    self.send_waiting()
                }
                return self.load_channel();
            }
            // A newer attempt is on its way.
            Err(_) if !mine => return,
            Err(e) => e,
        };
        let Some(unsent) = self.macs.outbox.all.iter_mut().find(|u| u.id == id).filter(|_| e.is::<Refused>()) else {
            // It may have arrived. The same id asks again, here or once the gateway is back.
            self.restart_outbox();
            return self.later(5000, State::send_waiting);
        };
        unsent.tries += 1;
        let tries = unsent.tries;
        if tries >= TRIES {
            self.restart_outbox();
            self.give_up(id, e.to_string());
            return self.send_waiting();
        }
        // Those after it wait too, so they stay in order.
        self.macs.outbox.slow = true;
        self.note_unsent();
        self.later(1000 * tries, move |s| {
            if s.macs.outbox.turn == turn && s.macs.outbox.sending.is_some() {
                s.macs.outbox.sending = None;
                s.send_waiting()
            }
        })
    }

    /// Leaves a message for the user to look at.
    fn give_up(&mut self, id: &str, why: String) {
        let why = why.trim_end_matches('.').to_owned();
        let Some(at) = self.macs.outbox.all.iter().position(|u| u.id == id) else { return };
        let chat = self.macs.outbox.all[at].chat.clone();
        let there = match &chat {
            Chat::Bot(id) => self.bot(id).is_some(),
            Chat::Channel(id) => self.channel(id).is_some(),
        };
        if there {
            if self.open.as_ref() != Some(&chat) {
                self.notice = Some(format!("A message to {} wasn't sent. {why}.", self.title(&chat)))
            }
            self.macs.outbox.all[at].fault = Some(why)
        } else {
            // There is no chat left to show it in.
            let gone = self.macs.outbox.all.remove(at);
            self.notice = Some(format!("A message wasn't sent, because its chat is gone: {}", gone.text))
        }
        self.note_unsent()
    }

    /// Takes a message out, unless it is on its way.
    pub fn remove_unsent(&mut self, id: &str) -> Option<Unsent> {
        if self.macs.outbox.is_sending(id) {
            return None;
        }
        let at = self.macs.outbox.all.iter().position(|u| u.id == id)?;
        let gone = self.macs.outbox.all.remove(at);
        self.note_unsent();
        Some(gone)
    }

    /// Puts a message back in the message box.
    pub fn edit_unsent(&mut self, id: &str) {
        if let Some(Unsent { chat, text, reply, files, .. }) = self.remove_unsent(id) {
            let files = files.into_iter().map(|(id, name)| Attachment { id, name, ..Default::default() }).collect();
            self.put_back(chat, Draft { text, files, reply })
        }
    }

    /// Sends a message that was given up on, after those that wait now.
    pub fn send_again(&mut self, id: &str) {
        let Some(mut again) = self.remove_unsent(id) else { return };
        let now = Local::now();
        // The engine has forgotten the old id, so the user decides that it goes out as a new message.
        if again.tried.is_some_and(|at| now - at > KNOWN) {
            again.id = uuid::Uuid::new_v4().to_string();
            mark(&mut again.body, &again.chat, &again.id);
            again.tried = None
        }
        // If it was turned down, it may be because the gateway has let go of its files.
        if again.tried.is_none() || again.tries >= TRIES {
            again.name_files(again.files.iter().map(|(id, _)| id.clone()).collect())
        }
        (again.at, again.tries, again.fault) = (now, 0, None);
        self.macs.outbox.all.push(again);
        self.note_unsent();
        self.send_waiting()
    }

    fn later(&self, millis: u64, act: impl FnOnce(&mut State) + Send + 'static) {
        let Some(app) = self.app.clone() else { return };
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(millis));
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                act(s);
                tx.instant()
            })
        });
    }
}

/// Messages in each state, for pictures.
#[cfg(any(test, feature = "previews"))]
pub fn sample(chat: Chat) -> Outbox {
    let one = |id: &str, text: &str, fault: Option<&str>| Unsent {
        id: id.into(),
        chat: chat.clone(),
        text: text.into(),
        reply: None,
        path: String::new(),
        body: Value::Null,
        files: if id == "2" { vec![("1".into(), "timetable.pdf".into())] } else { vec![] },
        at: crate::ui::time::read("2026-12-29T10:50:00Z").unwrap(),
        tried: None,
        tries: 0,
        fault: fault.map(Into::into),
    };
    let all = vec![
        one("1", "Can you also check the hotel?", Some("It waited for more than two days")),
        one("2", "Then book the early train, please.", None),
        one("3", "And tell me what it costs.", None),
    ];
    Outbox { all, ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::Bot;

    /// A window on a Mac that uses the bots of another one.
    fn remote(name: &str) -> State {
        let root = std::env::temp_dir().join(format!("mochis-outbox-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let mut s = State::new();
        s.macs = crate::macs::sample_away();
        s.macs.kept = Some(Arc::new(Kept::new(&root, "studio", "Studio")));
        s.bots = ["a", "b"].map(|id| Bot { id: id.into(), name: id.to_uppercase(), ..Default::default() }).into();
        s.open = Some(Chat::Bot("a".into()));
        s
    }

    fn say(s: &mut State, text: &str) {
        s.composer = rune::TextEdit::new(text);
        s.send()
    }

    /// What went out, by its words and id.
    fn out(s: &State) -> Vec<(String, String)> {
        let word = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        s.sent.iter().map(|(_, _, body)| (word(&body["text"]), word(&body["clientMessageId"]))).collect()
    }

    fn answer(s: &mut State, answer: Result<Value>) {
        let (id, turn) = s.macs.outbox.sending.clone().expect("one on its way");
        s.was_sent(&id, turn, answer)
    }

    fn saved(s: &State) -> Vec<Unsent> {
        Outbox::read(s.macs.kept.as_ref().unwrap().unsent()).all
    }

    #[test]
    fn messages_wait_for_the_gateway_and_go_out_in_order() {
        let mut s = remote("order");
        s.macs.away = Some(Local::now());
        for text in ["one", "two", "three"] {
            say(&mut s, text)
        }
        assert!(s.sent.is_empty() && s.composer.text.is_empty() && s.notice.is_none());
        assert_eq!(saved(&s).iter().map(|u| u.text.as_str()).collect::<Vec<_>>(), ["one", "two", "three"]);
        // Mochis may be quit meanwhile.
        s.macs.outbox = Outbox::read(s.macs.kept.as_ref().unwrap().unsent());
        let ids: Vec<String> = s.macs.outbox.all.iter().map(|u| u.id.clone()).collect();

        s.macs.away = None;
        s.send_waiting();
        // One that is written now goes after those.
        say(&mut s, "four");
        assert_eq!(out(&s), [("one".into(), ids[0].clone())]);
        for _ in 0..4 {
            answer(&mut s, Ok(Value::Null))
        }
        let sent = out(&s);
        assert_eq!(sent.iter().map(|(text, _)| text.as_str()).collect::<Vec<_>>(), ["one", "two", "three", "four"]);
        assert!(sent[..3].iter().map(|(_, id)| id).eq(&ids));
        assert!(s.macs.outbox.all.is_empty() && saved(&s).is_empty());
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn a_lost_answer_repeats_the_same_id() {
        let mut s = remote("lost");
        say(&mut s, "one");
        assert!(saved(&s)[0].tried.is_some(), "saved before it went out");
        let old = s.macs.outbox.sending.clone().unwrap();
        s.restart_outbox();
        s.send_waiting();
        // The first attempt fails late, and changes nothing about the second.
        s.was_sent(&old.0, old.1, Err(anyhow::anyhow!("gone")));
        assert!(s.macs.outbox.is_sending(&old.0));
        answer(&mut s, Err(anyhow::anyhow!("gone")));
        assert!(s.macs.outbox.sending.is_none() && s.macs.outbox.all[0].fault.is_none());
        s.send_waiting();
        let sent = out(&s);
        assert!(sent.len() == 3 && sent.iter().all(|one| *one == sent[0]), "{sent:?}");
        // Its answer may still come from an older attempt.
        s.was_sent(&old.0, old.1, Ok(Value::Null));
        assert!(s.macs.outbox.all.is_empty());
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn a_message_that_is_turned_down_doesnt_hold_up_the_rest() {
        let mut s = remote("refused");
        say(&mut s, "bad");
        say(&mut s, "good");
        for _ in 0..TRIES {
            assert_eq!(out(&s).last().unwrap().0, "bad");
            answer(&mut s, Err(Refused("Too long.".into()).into()));
            if s.macs.outbox.all[0].fault.is_none() {
                s.macs.outbox.sending = None;
                s.send_waiting()
            }
        }
        assert_eq!(s.macs.outbox.all[0].fault.as_deref(), Some("Too long"));
        assert_eq!(out(&s).last().unwrap().0, "good");
        answer(&mut s, Ok(Value::Null));
        let id = s.macs.outbox.all[0].id.clone();
        s.edit_unsent(&id);
        assert!(s.composer.text == "bad" && saved(&s).is_empty());
        // One for a bot that is gone has no chat to show in.
        s.send();
        s.bots.clear();
        s.give_up(&s.macs.outbox.all[0].id.clone(), "No such bot".into());
        assert!(s.macs.outbox.all.is_empty() && s.notice.as_ref().unwrap().ends_with("bad"));
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn old_messages_wait_for_the_user() {
        let mut s = remote("old");
        s.macs.away = Some(Local::now());
        for text in ["stale", "doubtful", "fresh"] {
            say(&mut s, text)
        }
        let ago = |hours| Local::now() - Duration::hours(hours);
        s.macs.outbox.all[0].at = ago(49);
        (s.macs.outbox.all[1].at, s.macs.outbox.all[1].tried) = (ago(25), Some(ago(24)));
        let ids: Vec<String> = s.macs.outbox.all.iter().map(|u| u.id.clone()).collect();
        s.macs.away = None;
        s.send_waiting();
        assert_eq!(out(&s), [("fresh".into(), ids[2].clone())]);
        assert!(s.macs.outbox.all[..2].iter().all(|u| u.fault.is_some()));
        assert!(s.remove_unsent(&ids[2]).is_none(), "it is on its way");
        answer(&mut s, Ok(Value::Null));
        // One that never went out keeps its id, and one that may have arrived is new.
        s.send_again(&ids[0]);
        answer(&mut s, Ok(Value::Null));
        s.send_again(&ids[1]);
        let sent = out(&s);
        assert_eq!(sent[1], ("stale".into(), ids[0].clone()));
        assert!(sent[2].0 == "doubtful" && sent[2].1 != ids[1] && !sent[2].1.is_empty());
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn only_so_many_wait_and_none_is_lost() {
        let mut s = remote("many");
        s.macs.away = Some(Local::now());
        for n in 0..=LIMIT {
            say(&mut s, &format!("{n}"))
        }
        assert_eq!((s.macs.outbox.all.len(), s.composer.text.as_str()), (LIMIT, "50"));
        assert!(s.notice.is_some());
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn disconnecting_asks_before_it_deletes_messages() {
        let mut s = remote("sure");
        s.macs.away = Some(Local::now());
        say(&mut s, "one");
        s.disconnect();
        assert!(s.macs.sure && s.macs.fault.as_ref().unwrap().starts_with("1 message hasn't"));
        assert!(!s.is_gateway() && s.macs.outbox.all.len() == 1);
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn nothing_changes_while_the_bots_move() {
        let mut s = remote("moving");
        s.macs.moving = Some(crate::moving::sample());
        s.change("PATCH", "/v1/agents/a".into(), json!({"name": "New"}), |_, _| panic!("it went through"));
        assert!(s.sent.is_empty() && s.notice.take().unwrap().contains("moving") && !s.can_send());
        // A bot at work can be answered and stopped, or the move would never start.
        s.command("g", json!({"type": "read", "throughSequence": 1}));
        s.command("g", json!({"type": "stop"}));
        s.decide(json!("r"), true);
        s.change("POST", "/v1/prompts/respond".into(), json!({}), |_, _| {});
        assert!(s.sent.len() == 4 && s.notice.is_none());
        s.command("g", json!({"type": "save"}));
        assert!(s.sent.len() == 4 && s.notice.is_some());
        s.macs.kept.unwrap().delete()
    }

    #[test]
    fn files_wait_with_their_message() {
        let mut s = remote("files");
        s.macs.away = Some(Local::now());
        let kept = s.macs.kept.clone().unwrap();
        let file = hand_over(&Api::away(kept.clone()), Some(kept.clone()), "jam.txt", b"plum".to_vec()).unwrap();
        let here = file.id.strip_prefix(HERE).expect("it is on this Mac").to_owned();
        let stray = kept.keep_file(b"nobody's").unwrap();
        s.attachments = vec![file.clone()];
        say(&mut s, "");
        assert!(s.attachments.is_empty() && s.macs.outbox.all[0].files.len() == 1);
        // Mochis may be quit meanwhile. Only what a message needs is kept.
        s.macs.outbox = Outbox::read(kept.unsent());
        s.sweep_files(&kept);
        assert!(kept.read_file(&here).unwrap() == b"plum" && kept.read_file(&stray).is_err());

        let id = s.macs.outbox.all[0].id.clone();
        s.edit_unsent(&id);
        assert_eq!(s.attachments, [file]);
        say(&mut s, "look");
        s.macs.away = None;
        s.send_waiting();
        // The file goes first, and the message then names it as the gateway does.
        assert!(s.sent.is_empty());
        let (id, turn) = s.macs.outbox.sending.clone().unwrap();
        s.files_sent(&id, turn, Ok(vec!["draft".into()]));
        assert_eq!(s.sent[0].2["attachmentDraftIds"], json!(["draft"]));
        assert!(!saved(&s)[0].has_files_here(), "saved before it went out");
        s.restart_outbox();
        s.send_waiting();
        assert_eq!(s.sent[1], s.sent[0]);
        // Turned down for good, it takes its files along again.
        for _ in 0..TRIES {
            answer(&mut s, Err(Refused("No such file".into()).into()));
            if s.macs.outbox.all[0].fault.is_none() {
                s.macs.outbox.sending = None;
                s.send_waiting()
            }
        }
        s.send_again(&id);
        let turn = s.macs.outbox.sending.clone().unwrap().1;
        assert!(s.macs.outbox.all[0].has_files_here());
        s.files_sent(&id, turn, Ok(vec!["new".into()]));
        assert_eq!(s.sent.last().unwrap().2["attachmentDraftIds"], json!(["new"]));
        answer(&mut s, Ok(Value::Null));
        assert!(kept.read_file(&here).is_err(), "nobody needs it now");
        kept.delete()
    }
}
