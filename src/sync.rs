//! Keeps a chat the same on the Mac and on the phones that show it. Loro (loro.dev) does the syncing.
//!
//! This Mac alone writes. A phone keeps a copy of each chat it has shown, says which version it has,
//! and is sent only what changed since. What it does itself, like sending a message, is a request.
use crate::phone::{hex, unhex};
use anyhow::Result;
use loro::{Container, ExportMode, LoroDoc, LoroMap, LoroValue, ValueOrContainer, VersionVector};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How many changes a document takes before a new one is begun. It keeps them all, so that a phone
/// that was away for a while can be sent only those it lacks.
const CHANGES: usize = 400;
/// How long a phone's question is held while there is nothing new, and how long changes gather.
const HOLD: Duration = Duration::from_secs(25);
const GATHER: Duration = Duration::from_millis(250);
/// How many chats are kept ready for phones.
const CHATS: usize = 24;

fn lock<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Rings when something that a phone might show has changed.
#[derive(Clone, Default)]
pub struct Bell(Arc<(Mutex<u64>, Condvar)>);

impl Bell {
    pub fn ring(&self) {
        *lock(&self.0.0) += 1;
        self.0.1.notify_all()
    }

    fn count(&self) -> u64 {
        *lock(&self.0.0)
    }

    /// Waits until it has rung more often than `heard`, or until `end`.
    fn wait(&self, heard: u64, end: Instant) {
        let left = end.saturating_duration_since(Instant::now());
        drop(self.0.1.wait_timeout_while(lock(&self.0.0), left, |count| *count == heard));
    }
}

/// A list of things with an `id` each, such as a chat's messages, as a document.
struct Shared {
    /// Tells this document from the one before it. A phone that has another starts anew.
    name: String,
    doc: LoroDoc,
    items: Vec<Value>,
    changes: usize,
    used: Instant,
}

impl Shared {
    fn new() -> Self {
        Self { name: uuid::Uuid::new_v4().to_string(), doc: LoroDoc::new(), items: vec![], changes: 0, used: Instant::now() }
    }

    /// Makes the document hold these items, writing only what differs.
    fn set(&mut self, now: Vec<Value>) -> Result<()> {
        if self.items == now {
            return Ok(());
        }
        if self.changes >= CHANGES {
            *self = Self::new()
        }
        let list = self.doc.get_list("items");
        let mut had = std::mem::take(&mut self.items);
        for at in (0..had.len()).rev().filter(|at| !now.iter().any(|item| item["id"] == had[*at]["id"])).collect::<Vec<_>>() {
            list.delete(at, 1)?;
            had.remove(at);
        }
        let none = Map::new();
        for (at, item) in now.iter().enumerate() {
            let fields = item.as_object().unwrap_or(&none);
            // One that moved up is taken out where it was, and is new here.
            if let Some(later) = had.iter().skip(at + 1).position(|old| old["id"] == item["id"]).filter(|_| had[at]["id"] != item["id"]) {
                list.delete(at + 1 + later, 1)?;
                had.remove(at + 1 + later);
            }
            if let Some(old) = had.get(at).filter(|old| old["id"] == item["id"]) {
                if let Some(ValueOrContainer::Container(Container::Map(map))) = list.get(at) {
                    write(&map, old.as_object().unwrap_or(&none), fields)?
                }
                had[at] = item.clone()
            } else {
                write(&list.insert_container(at, LoroMap::new())?, &none, fields)?;
                had.insert(at, item.clone())
            }
        }
        // Only when two had the same id.
        if had.len() > now.len() {
            list.delete(now.len(), had.len() - now.len())?
        }
        self.doc.commit();
        self.changes += 1;
        self.items = now;
        Ok(())
    }

    /// What a phone lacks, or null if it lacks nothing.
    fn answer(&self, has: &Value) -> Result<Value> {
        let version = (has["name"] == *self.name).then(|| VersionVector::decode(&unhex(has["version"].as_str()?)?).ok()).flatten();
        let now = self.doc.oplog_vv();
        if version.as_ref() == Some(&now) {
            return Ok(Value::Null);
        }
        let whole = self.doc.export(ExportMode::shallow_snapshot(&self.doc.oplog_frontiers()))?;
        // A version from the future, of a document that this one isn't, can't be brought up to date.
        let changes = version.filter(|version| now.includes_vv(version)).map(|version| self.doc.export(ExportMode::updates(&version))).transpose()?;
        let (all, bytes) = match changes {
            Some(changes) if changes.len() <= whole.len() => (false, changes),
            _ => (true, whole),
        };
        Ok(json!({"name": self.name, "whole": all, "data": hex(&bytes)}))
    }
}

/// Makes `map`, which holds `old`, hold `new`.
fn write(map: &LoroMap, old: &Map<String, Value>, new: &Map<String, Value>) -> Result<()> {
    for key in old.keys().filter(|key| !new.contains_key(*key)) {
        map.delete(key)?
    }
    for (key, value) in new.iter().filter(|(key, value)| old.get(*key) != Some(value)) {
        map.insert(key, LoroValue::from(value.clone()))?
    }
    Ok(())
}

/// What there is to show now: the chats, and the messages of the one that was asked for, unless it
/// is gone.
pub struct Now {
    pub ready: bool,
    pub chats: Vec<Value>,
    pub messages: Option<Vec<Value>>,
}

/// The documents that phones follow.
#[derive(Default)]
pub struct Following {
    bell: Bell,
    /// By chat, with the list of chats under an empty name.
    docs: Mutex<HashMap<String, Shared>>,
    /// Each phone's newest question. The ones before it are let go.
    asked: Mutex<HashMap<String, u64>>,
}

impl Following {
    pub fn new(bell: Bell) -> Self {
        Self { bell, ..Default::default() }
    }

    /// Ends the question a phone has waiting.
    pub fn let_go(&self, who: &str) {
        lock(&self.asked).remove(who);
        self.bell.ring()
    }

    /// Ends every question that waits.
    pub fn let_all_go(&self) {
        lock(&self.asked).clear();
        self.bell.ring()
    }

    /// Answers once there is something the phone doesn't have, or after a while without. `seen` hears
    /// of a chat that the phone has all of as it asks. Only a page that can be seen asks, so what
    /// comes while the phone is locked isn't taken for read.
    pub fn follow(&self, asked: &Value, look: impl Fn(Option<&str>) -> Result<Now>, seen: impl Fn(&str) -> Result<()>) -> Result<Value> {
        let (who, number) = (asked["who"].as_str().unwrap_or_default(), asked["number"].as_u64().unwrap_or_default());
        lock(&self.asked).insert(who.to_owned(), number);
        self.bell.ring();
        let chat = asked["chat"].as_str().filter(|id| !id.is_empty());
        let end = Instant::now() + HOLD;
        let mut first = true;
        loop {
            let heard = self.bell.count();
            if lock(&self.asked).get(who) != Some(&number) {
                return Ok(Value::Null);
            }
            let (ready, list, messages) = {
                // Held while it reads, so an older look never goes over a newer one.
                let mut docs = lock(&self.docs);
                let now = look(chat)?;
                let mut share = |name: &str, items: Vec<Value>, has: &Value| {
                    let shared = docs.entry(name.to_owned()).or_insert_with(Shared::new);
                    shared.used = Instant::now();
                    shared.set(items)?;
                    shared.answer(has)
                };
                let list = share("", now.chats, &asked["has"]["list"])?;
                let messages = match (chat, now.messages) {
                    (Some(chat), Some(items)) => {
                        let lacks = share(chat, items, &asked["has"]["chat"])?;
                        if std::mem::take(&mut first) && lacks.is_null() {
                            seen(chat)?;
                            // The list says so too.
                            continue;
                        }
                        lacks
                    }
                    _ => Value::Null,
                };
                while docs.len() > CHATS + 1 {
                    let oldest = docs.iter().filter(|(name, _)| !name.is_empty()).min_by_key(|(_, shared)| shared.used).map(|(name, _)| name.clone());
                    oldest.map(|name| docs.remove(&name));
                }
                (now.ready, list, messages)
            };
            if !list.is_null() || !messages.is_null() || asked["ready"] != ready || Instant::now() >= end {
                return Ok(json!({"ready": ready, "list": list, "chat": messages}));
            }
            self.bell.wait(heard, end);
            std::thread::sleep(GATHER)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A phone's copy, which does what the page does.
    #[derive(Default)]
    struct Copy {
        name: String,
        doc: LoroDoc,
    }

    impl Copy {
        fn has(&self) -> Value {
            if self.name.is_empty() { Value::Null } else { json!({"name": self.name, "version": hex(&self.doc.oplog_vv().encode())}) }
        }

        /// How many bytes came, or None if they are of no use to this copy.
        fn take(&mut self, answer: &Value) -> Option<usize> {
            let bytes = unhex(answer["data"].as_str()?)?;
            if answer["whole"] == true {
                (self.name, self.doc) = (answer["name"].as_str()?.into(), LoroDoc::new())
            }
            self.doc.import(&bytes).ok()?.pending.is_none().then_some(bytes.len())
        }

        fn items(&self) -> Value {
            serde_json::to_value(self.doc.get_list("items").get_deep_value()).unwrap()
        }
    }

    fn said(range: std::ops::Range<usize>) -> Vec<Value> {
        range.map(|n| json!({"id": format!("m{n}"), "mine": n % 2 == 0, "text": format!("Message {n}, which goes on for a while."), "asked": null, "files": []})).collect()
    }

    #[test]
    fn a_phone_is_sent_only_what_changed() {
        let (mut mac, mut phone) = (Shared::new(), Copy::default());
        mac.set(said(0..40)).unwrap();
        let first = phone.take(&mac.answer(&phone.has()).unwrap()).unwrap();
        assert_eq!(phone.items(), json!(said(0..40)));
        assert!(mac.answer(&phone.has()).unwrap().is_null(), "nothing new");
        mac.set(said(1..41)).unwrap();
        let next = mac.answer(&phone.has()).unwrap();
        assert_eq!(next["whole"], false);
        let next = phone.take(&next).unwrap();
        assert_eq!(phone.items(), json!(said(1..41)));
        println!("whole {first}, one message {next} bytes");
        assert!(next * 4 < first, "{next} of {first}");
    }

    #[test]
    fn items_change_move_and_go() {
        let (mut mac, mut phone) = (Shared::new(), Copy::default());
        let item = |id: &str, line: &str| json!({"id": id, "line": line, "asks": [{"request": 7, "options": ["a", "b"]}]});
        let steps = [
            vec![item("a", "1"), item("b", "1"), item("c", "1")],
            vec![item("c", "2"), item("a", "1"), item("b", "1")],
            vec![item("b", "3"), json!({"id": "c"}), item("d", "1")],
            vec![item("d", "1"), item("c", "1"), item("b", "3"), item("a", "9")],
            vec![],
            vec![item("a", "1"), item("a", "2")],
            vec![item("a", "2")],
        ];
        for now in steps {
            mac.set(now.clone()).unwrap();
            phone.take(&mac.answer(&phone.has()).unwrap()).unwrap();
            assert_eq!(phone.items(), json!(now));
        }
    }

    #[test]
    fn a_phone_from_long_ago_starts_anew() {
        let (mut mac, mut phone) = (Shared::new(), Copy::default());
        mac.set(said(0..5)).unwrap();
        phone.take(&mac.answer(&phone.has()).unwrap()).unwrap();
        let old = phone.has();
        for n in 1..CHANGES + 20 {
            mac.set(said(n..n + 5)).unwrap()
        }
        assert_ne!(old["name"], *mac.name);
        assert_eq!(mac.answer(&old).unwrap()["whole"], true);
        phone.take(&mac.answer(&old).unwrap()).unwrap();
        assert_eq!(phone.items(), json!(said(CHANGES + 19..CHANGES + 24)));
        // Damaged versions, and those of another document, get everything too.
        for has in [json!(null), json!({"name": mac.name, "version": "zz"}), json!({"name": mac.name, "version": "00ff"}), json!({"name": "x", "version": phone.has()["version"]})] {
            assert_eq!(mac.answer(&has).unwrap()["whole"], true, "{has}")
        }
    }

    #[test]
    fn a_question_waits_for_news() {
        let bell = Bell::default();
        let (sync, items) = (Arc::new(Following::new(bell.clone())), Arc::new(Mutex::new(said(0..2))));
        let look = |items: &Arc<Mutex<Vec<Value>>>| {
            let items = items.clone();
            move |chat: Option<&str>| Ok(Now { ready: true, chats: vec![json!({"id": "a"})], messages: chat.map(|_| lock(&items).clone()) })
        };
        let (mut list, mut chat) = (Copy::default(), Copy::default());
        let ask = |number: u64, list: &Copy, chat: &Copy| json!({"who": "p", "number": number, "ready": true, "chat": "a", "has": {"list": list.has(), "chat": chat.has()}});
        let first = sync.follow(&ask(1, &list, &chat), look(&items), |_| Ok(())).unwrap();
        list.take(&first["list"]).unwrap();
        chat.take(&first["chat"]).unwrap();

        let (asked, held, seen) = (ask(2, &list, &chat), sync.clone(), look(&items));
        let waiting = std::thread::spawn(move || (Instant::now(), held.follow(&asked, seen, |_| Ok(())).unwrap(), Instant::now()));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!waiting.is_finished());
        lock(&items).push(json!({"id": "new"}));
        bell.ring();
        let (_, answer, _) = waiting.join().unwrap();
        assert!(answer["list"].is_null());
        chat.take(&answer["chat"]).unwrap();
        assert_eq!(chat.items().as_array().unwrap().len(), 3);

        // So does taking the phone away.
        let (asked, held, seen) = (ask(3, &list, &chat), sync.clone(), look(&items));
        let gone = std::thread::spawn(move || held.follow(&asked, seen, |_| Ok(())).unwrap());
        std::thread::sleep(Duration::from_millis(100));
        sync.let_go("p");
        assert!(gone.join().unwrap().is_null());

        // The phone's next question lets the one before it go.
        let (asked, held, seen) = (ask(3, &list, &chat), sync.clone(), look(&items));
        let left = std::thread::spawn(move || held.follow(&asked, seen, |_| Ok(())).unwrap());
        std::thread::sleep(Duration::from_millis(100));
        let (asked, seen) = (ask(4, &list, &Copy::default()), look(&items));
        assert_eq!(sync.follow(&asked, seen, |_| Ok(())).unwrap()["chat"]["whole"], true);
        assert!(left.join().unwrap().is_null());
    }

    #[test]
    fn only_what_a_phone_has_is_read() {
        let bell = Bell::default();
        let (sync, items, read) = (Arc::new(Following::new(bell.clone())), Arc::new(Mutex::new(said(0..2))), Arc::new(Mutex::new(vec![])));
        let ask = |number: u64, list: &Copy, chat: &Copy| {
            let (sync, items, read) = (sync.clone(), items.clone(), read.clone());
            let asked = json!({"who": "p", "number": number, "ready": true, "chat": "a", "has": {"list": list.has(), "chat": chat.has()}});
            std::thread::spawn(move || {
                let look = |chat: Option<&str>| Ok(Now { ready: true, chats: vec![json!({"id": "a"})], messages: chat.map(|_| lock(&items).clone()) });
                let seen = |_: &str| Ok(lock(&read).push(lock(&items).len()));
                sync.follow(&asked, look, seen).unwrap()
            })
        };
        let (mut list, mut chat) = (Copy::default(), Copy::default());
        let first = ask(1, &list, &chat).join().unwrap();
        list.take(&first["list"]).unwrap();
        chat.take(&first["chat"]).unwrap();
        assert!(lock(&read).is_empty(), "it is only on its way");
        let waiting = ask(2, &list, &chat);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(*lock(&read), [2]);
        // The phone is locked, and something comes.
        lock(&items).push(json!({"id": "new"}));
        bell.ring();
        chat.take(&waiting.join().unwrap()["chat"]).unwrap();
        assert_eq!(*lock(&read), [2]);
        // It is unlocked, and asks again.
        let waiting = ask(3, &list, &chat);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(*lock(&read), [2, 3]);
        sync.let_all_go();
        assert!(waiting.join().unwrap().is_null())
    }
}
