//! Finding a message: in every bot's chat from the jump box, and in the open chat.
use crate::api::encode;
use crate::forms::INTRODUCTION;
use crate::state::{Chat, State};
use crate::types::{Hit, Hits, Page};
use rune::{TextEdit, Tx};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// The search in the open chat.
#[derive(Default)]
pub struct Find {
    pub query: TextEdit,
    /// The messages with the words in them, newest first.
    pub hits: Vec<String>,
    pub at: usize,
    /// Whether an answer is still on its way.
    pub busy: bool,
}

/// How many searches there have been, so an old one can give up.
pub type Turn = Arc<AtomicU64>;

/// The fewest letters worth searching for.
const LEAST: usize = 2;
/// How far back a message is looked for, in pages.
const PAGES: usize = 80;

/// A page's cursor as the engine takes it.
pub fn cursor(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

/// The part of a message around the words, on one line.
pub fn around(text: &str, words: &str) -> String {
    let line: Vec<char> = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().collect();
    let small = |c: &char| c.to_lowercase().next().unwrap_or(*c);
    let (low, words): (Vec<char>, Vec<char>) = (line.iter().map(small).collect(), words.trim().chars().map(|c| small(&c)).collect());
    let at = if words.is_empty() { None } else { low.windows(words.len()).position(|part| part == words) };
    let start = at.unwrap_or(0).saturating_sub(24);
    let end = (start + 140).min(line.len());
    let part: String = line[start..end].iter().collect();
    format!("{}{part}{}", if start > 0 { "…" } else { "" }, if end < line.len() { "…" } else { "" })
}

impl State {
    /// Asks the engine once the user has stopped typing for a moment.
    fn search(&self, words: String, bot: Option<String>, limit: usize, done: impl FnOnce(&mut State, Vec<Hit>, &mut Tx) + Send + 'static) {
        // The engine does the looking.
        if self.macs.away.is_some() {
            return;
        }
        let (turn, mine) = (self.searches.clone(), self.searches.fetch_add(1, Ordering::SeqCst) + 1);
        let latest = turn.clone();
        self.ask(
            move |api| {
                std::thread::sleep(Duration::from_millis(140));
                if turn.load(Ordering::SeqCst) != mine {
                    return Ok(Hits::default());
                }
                api.post::<Hits>("/v1/messages/search-threads", json!({"query": words, "agentId": bot, "cursor": null, "limit": limit}))
            },
            move |s, answer, tx| {
                if latest.load(Ordering::SeqCst) != mine {
                    return;
                }
                match answer {
                    Ok(found) => done(s, found.results.into_iter().filter(|h| h.message.text != INTRODUCTION && h.message.author != "system").collect(), tx),
                    Err(e) => s.fail(e),
                }
            },
        )
    }

    /// Looks in every chat for what is in the jump box.
    pub fn search_all(&mut self) {
        let Some(jump) = &mut self.jump else { return };
        let words = jump.query.text.trim().to_owned();
        if words.chars().count() < LEAST {
            jump.hits.clear();
            self.searches.fetch_add(1, Ordering::SeqCst);
            return;
        }
        self.search(words, None, 8, |s, hits, _| {
            if let Some(jump) = &mut s.jump {
                jump.hits = hits
            }
        })
    }

    /// Opens the chat, or the thread, that a found message is in, and shows it.
    pub fn go_to(&mut self, hit: Hit, tx: &mut Tx) {
        let chat = Chat::Bot(hit.bot_id);
        let here = self.open.as_ref() == Some(&chat);
        self.show(chat);
        if !hit.task_id.is_empty() {
            self.open_thread(&hit.task_id)
        } else if here && !self.page.bot_id.is_empty() {
            self.reveal(hit.message.id, tx)
        } else {
            self.seek = Some(hit.message.id)
        }
    }

    pub fn start_find(&mut self, tx: &mut Tx) {
        if self.open.is_none() || self.group.is_some() {
            return;
        }
        let find = self.find.get_or_insert_default();
        (find.query.anchor, find.query.focus) = (0, find.query.text.len());
        tx.focus_when_shown("find-text", false)
    }

    pub fn stop_find(&mut self) {
        (self.find, self.hit) = (None, None);
        self.composer.focused = true
    }

    /// Looks in the open chat. The engine knows all of a bot's messages. A group is searched as far
    /// as it is loaded.
    pub fn search_here(&mut self, tx: &mut Tx) {
        let Some(find) = &mut self.find else { return };
        let words = find.query.text.trim().to_owned();
        (find.at, find.busy, self.hit) = (0, false, None);
        if words.chars().count() < LEAST {
            find.hits.clear();
            self.searches.fetch_add(1, Ordering::SeqCst);
            return;
        }
        match self.open.clone() {
            Some(Chat::Bot(id)) => {
                find.busy = true;
                self.search(words, Some(id), 100, |s, hits, tx| {
                    s.found(hits.into_iter().filter(|h| h.task_id.is_empty()).map(|h| h.message.id).collect(), tx)
                })
            }
            _ => {
                let low = words.to_lowercase();
                let hits = self.channel.messages.iter().rev().filter(|m| !m.superseded && m.message.text.to_lowercase().contains(&low));
                self.found(hits.map(|m| m.message.id.clone()).collect(), tx)
            }
        }
    }

    pub fn found(&mut self, hits: Vec<String>, tx: &mut Tx) {
        let Some(find) = &mut self.find else { return };
        (find.at, find.busy) = (0, false);
        find.hits = hits;
        if let Some(first) = find.hits.first().cloned() {
            self.reveal(first, tx)
        }
    }

    /// Goes to the next older message with the words, or the next newer one.
    pub fn step_find(&mut self, older: bool, tx: &mut Tx) {
        let Some(find) = &mut self.find else { return };
        let count = find.hits.len();
        if count == 0 {
            return;
        }
        find.at = (find.at + if older { 1 } else { count - 1 }) % count;
        let id = find.hits[find.at].clone();
        self.reveal(id, tx)
    }

    /// Scrolls to a message and marks it, after loading the chat back to it if need be.
    pub fn reveal(&mut self, id: String, tx: &mut Tx) {
        let Some(chat) = self.open.clone() else { return };
        let here = self.page.messages.iter().any(|m| m.id == id) || self.channel.messages.iter().any(|m| m.message.id == id);
        if here {
            return self.mark_hit(id, tx);
        }
        let Chat::Bot(bot) = chat else { return };
        if !self.page.page_info.has_older {
            return;
        }
        let mut before = cursor(&self.page.page_info.older_cursor);
        let (wanted, asked) = (id.clone(), bot.clone());
        self.ask(
            move |api| {
                let mut all: Option<Page> = None;
                for _ in 0..PAGES {
                    let page = api.get::<Page>(&format!("/v1/agents/{}/conversation-page?limit=50&before={}", encode(&bot), encode(&before)))?;
                    before = cursor(&page.page_info.older_cursor);
                    let last = page.messages.iter().any(|m| m.id == wanted) || !page.page_info.has_older;
                    let mut page = page;
                    if let Some(newer) = all.take() {
                        page.messages.extend(newer.messages)
                    }
                    all = Some(page);
                    if last {
                        break;
                    }
                }
                Ok(all.unwrap_or_default())
            },
            move |s, older, tx| match older {
                Ok(older) if s.open == Some(Chat::Bot(asked)) => {
                    s.add_older(older);
                    if s.page.messages.iter().any(|m| m.id == id) {
                        s.mark_hit(id, tx)
                    }
                }
                Ok(_) => {}
                Err(e) => s.fail(e),
            },
        )
    }

    /// Puts earlier messages before the ones that are here, leaving out any that both have.
    pub fn add_older(&mut self, older: Page) {
        if self.page.bot_id != older.bot_id {
            return;
        }
        let known: std::collections::HashSet<&str> = self.page.messages.iter().map(|m| m.id.as_str()).collect();
        let new: Vec<_> = older.messages.into_iter().filter(|m| !known.contains(m.id.as_str())).collect();
        self.page.messages.splice(0..0, new);
        self.page.page_info = older.page_info
    }

    fn mark_hit(&mut self, id: String, tx: &mut Tx) {
        // Talk between bots is folded away, under its first message.
        if let Some(at) = self.page.messages.iter().position(|m| m.id == id).filter(|at| self.page.messages[*at].exchange.is_some()) {
            let first = self.page.messages[..at].iter().rposition(|m| m.exchange.is_none()).map_or(0, |before| before + 1);
            self.expanded.insert(self.page.messages[first].id.clone());
        }
        let list = format!("list-{}", self.open.as_ref().map_or("", Chat::id));
        tx.release_stick_bottom(list.clone());
        tx.scroll_center_in(list, format!("m-{id}"));
        self.hit = Some(id.clone());
        // Without the search open, the mark goes by itself.
        if self.find.is_none()
            && let Some(app) = self.app.clone()
        {
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(2500));
                app.update(move |s, _| {
                    if s.find.is_none() && s.hit.as_ref() == Some(&id) {
                        s.hit = None
                    }
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;
    use crate::types::Message;

    #[test]
    fn shows_the_part_around_the_words() {
        let long = format!("{} The Launch\nis on Monday. {}", "before ".repeat(20), "after ".repeat(40));
        let part = around(&long, " launch IS ");
        assert!(part.starts_with('…') && part.ends_with('…') && part.contains("The Launch is on Monday."), "{part}");
        assert_eq!(around("Ça va, İstanbul?", "istanbul"), "Ça va, İstanbul?");
        assert_eq!((around("short", "missing"), around("", "x")), ("short".into(), String::new()));
    }

    #[test]
    fn earlier_messages_are_added_once() {
        let mut s = State::new();
        preview::chat(&mut s);
        let (count, first) = (s.page.messages.len(), s.page.messages[0].clone());
        let older = Message { id: "old".into(), ..Default::default() };
        s.add_older(Page { bot_id: "a".into(), messages: vec![older, first], ..Default::default() });
        assert_eq!((s.page.messages.len(), s.page.messages[0].id.as_str()), (count + 1, "old"));
        s.add_older(Page { bot_id: "g".into(), messages: vec![Message::default()], ..Default::default() });
        assert_eq!(s.page.messages.len(), count + 1, "another bot's stay out");
    }

    #[test]
    fn steps_through_what_was_found() {
        let mut s = State::new();
        preview::chat(&mut s);
        let mut tx = Tx::default();
        s.start_find(&mut tx);
        s.found(vec!["5".into(), "2".into()], &mut tx);
        assert_eq!(s.hit.as_deref(), Some("5"));
        s.step_find(true, &mut tx);
        assert_eq!(s.hit.as_deref(), Some("2"));
        s.step_find(true, &mut tx);
        assert_eq!(s.hit.as_deref(), Some("5"), "goes around");
        s.step_find(false, &mut tx);
        assert_eq!(s.hit.as_deref(), Some("2"));
        s.stop_find();
        assert!(s.hit.is_none() && s.find.is_none());
    }
}
