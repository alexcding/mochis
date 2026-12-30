//! The Mac's notifications: a bot is done, or needs the user.
use crate::prefs;
use crate::state::{Chat, State};
use crate::types::{Approval, Page};
use crate::api::encode;
use rune_notify::{Click, Notification, Permission, PermissionOptions};

/// Why the user hears about a chat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Why {
    Done,
    Asks,
}

/// The name of a chat's notification. A newer one takes its place.
fn name(chat: &Chat) -> String {
    match chat {
        Chat::Bot(id) => format!("bot:{id}"),
        Chat::Channel(id) => format!("group:{id}"),
    }
}

/// The chat a clicked notification is about.
pub fn chat(click: &Click) -> Option<Chat> {
    let (kind, id) = click.get("chat")?.split_once(':')?;
    match kind {
        "bot" => Some(Chat::Bot(id.into())),
        "group" => Some(Chat::Channel(id.into())),
        _ => None,
    }
}

/// Words for a notification: one line, without Markdown's marks.
fn plain(text: &str) -> String {
    let words = text.split_whitespace().map(|w| w.trim_matches(['*', '`', '#', '_'])).filter(|w| !w.is_empty());
    let line = words.collect::<Vec<_>>().join(" ");
    let short: String = line.chars().take(180).collect();
    if short.len() < line.len() { format!("{short}…") } else { short }
}

impl State {
    /// Tells the user about a chat, unless they are looking at it or have muted it. Sounds, and turning
    /// all of them off, are the Mac's to set.
    pub fn alert(&mut self, chat: Chat, why: Why, words: &str) {
        // A call reads the reply aloud.
        let told = why == Why::Done && self.talk.as_ref().and_then(|t| t.bot.as_deref()) == Some(chat.id());
        let watching = self.open.as_ref() == Some(&chat) && self.group.is_none() && self.in_front();
        if told || watching || self.prefs.muted.iter().any(|id| id == chat.id()) {
            return;
        }
        let (title, words) = (self.title(&chat), plain(words));
        #[cfg(test)]
        self.alerts.push((title.clone(), words.clone()));
        let name = name(&chat);
        rune_notify::post(&Notification::new(&name, title).body(words).info("chat", &name).group(&name).sound(true));
    }

    fn in_front(&self) -> bool {
        #[cfg(test)]
        return self.watching;
        #[cfg(not(test))]
        rune_notify::app_focused()
    }

    /// Takes away a chat's notification, once the user is there.
    pub fn seen(&self, chat: &Chat) {
        rune_notify::remove(&[&name(chat)])
    }

    /// Says that a bot's turn is over, with the words it ended on.
    pub fn alert_reply(&self, bot: String, turn: String) {
        let path = format!("/v1/agents/{}/conversation-page?limit=6", encode(&bot));
        self.ask(
            move |api| api.get::<Page>(&path),
            move |s, page, _| {
                // Without an answer there is nothing to tell. The chat shows what went wrong.
                let Ok(page) = page else { return };
                s.alert_last(bot, &turn, &page)
            },
        );
    }

    /// Only the turn's own last words count, and not talk between bots.
    pub fn alert_last(&mut self, bot: String, turn: &str, page: &Page) {
        let said = |m: &&crate::types::Message| m.turn_id == turn && m.author == "assistant" && m.exchange.is_none() && m.question_prompt.is_none() && !m.text.is_empty();
        if let Some(last) = page.messages.iter().rev().find(said) {
            self.alert(Chat::Bot(bot), Why::Done, &last.text)
        }
    }

    pub fn alert_approval(&mut self, a: &Approval) {
        let what = if a.command.is_empty() { &a.reason } else { &a.command };
        self.alert(Chat::Bot(a.bot_id.clone()), Why::Asks, &if what.is_empty() { "It asks for your permission.".into() } else { format!("May I? {what}") })
    }

    pub fn mute(&mut self, id: &str) {
        prefs::toggle(&mut self.prefs.muted, id);
        self.save_prefs()
    }

    /// Finds out whether the Mac lets this app show notifications.
    pub fn check_alerts(&self) {
        let Some(app) = self.app.clone() else { return };
        rune_notify::permission(move |now| app.update(move |s, _| s.permission = Some(now)))
    }

    /// Has the Mac ask the user once whether bots may notify them. It comes with the first message,
    /// wherever that is sent from, when there is something to wait for.
    pub fn ask_for_alerts(&mut self) {
        if self.permission == Some(Permission::NotDetermined) {
            self.allow_alerts()
        }
    }

    /// Has the Mac ask the user, or opens its settings if they said no before.
    pub fn allow_alerts(&mut self) {
        if self.permission == Some(Permission::Denied) {
            if let Err(e) = rune_notify::open_settings() {
                self.notice = Some(format!("Couldn't open System Settings. {e:?}"))
            }
            return;
        }
        let Some(app) = self.app.clone() else { return };
        rune_notify::request_permission_with_options(PermissionOptions::new().sound(true), move |now| app.update(move |s, _| s.permission = Some(now)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;
    use crate::types::*;
    use serde_json::json;

    fn sample() -> State {
        let mut s = State::new();
        preview::chat(&mut s);
        s
    }

    #[test]
    fn a_chat_on_screen_stays_quiet() {
        let mut s = sample();
        s.watching = true;
        s.alert(Chat::Bot("a".into()), Why::Done, "Done");
        assert!(s.alerts.is_empty());
        s.alert(Chat::Bot("g".into()), Why::Done, "**Done**\n\n`x`  now");
        assert_eq!(s.alerts, [("Grace".to_owned(), "Done x now".to_owned())]);
        s.watching = false;
        s.alert(Chat::Bot("a".into()), Why::Done, "Done");
        assert_eq!(s.alerts.len(), 2, "the app is behind another one");
    }

    #[test]
    fn a_muted_chat_is_kept_quiet() {
        let mut s = sample();
        s.mute("g");
        s.alert(Chat::Bot("g".into()), Why::Asks, "May I?");
        assert!(s.alerts.is_empty());
        s.alert(Chat::Bot("a".into()), Why::Asks, "May I?");
        assert_eq!(s.alerts.len(), 1);
    }

    #[test]
    fn a_reply_is_told_by_its_own_last_words() {
        let mut s = sample();
        let page: Page = serde_json::from_value(json!({"agentId": "a", "messages": [
            {"id": "1", "turnId": "t", "author": "assistant", "text": "Looking"},
            {"id": "2", "turnId": "t", "author": "assistant", "text": "Found it"},
            {"id": "3", "turnId": "t", "author": "assistant", "text": "psst", "exchange": {"direction": "outgoing"}},
            {"id": "4", "turnId": "u", "author": "user", "text": "Thanks"}]}))
        .unwrap();
        s.alert_last("a".into(), "t", &page);
        s.alert_last("a".into(), "gone", &page);
        assert_eq!(s.alerts, [("Ada".to_owned(), "Found it".to_owned())]);
    }

    #[test]
    fn a_long_message_is_cut_between_characters() {
        let long = plain(&"é".repeat(400));
        assert_eq!((long.chars().count(), long.ends_with('…')), (181, true));
    }
}
