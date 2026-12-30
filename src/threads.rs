//! Threads: a side talk that starts from one of a bot's messages. It knows the chat up to there, and
//! the chat goes on without it.
use crate::alerts::Why;
use crate::state::{Chat, Panel, State};
use crate::types::*;
use rune::TextEdit;
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Thread {
    pub id: String,
    /// The message it started from.
    pub source: String,
    /// The last message it shares with the chat.
    pub through: String,
    /// What was said since.
    pub messages: Vec<Message>,
    pub running: bool,
    pub doing: String,
    pub error: String,
}

/// The most threads read for one chat.
const MOST: usize = 50;

impl Thread {
    fn new(link: &Branch, task: &AgentTask) -> Self {
        let mut thread = Self { id: task.id.clone(), source: link.source_message_id.clone(), through: link.through_message_id.clone(), ..Default::default() };
        thread.follow(task);
        thread
    }

    fn follow(&mut self, task: &AgentTask) {
        self.running = ["running", "queued"].contains(&task.state.as_str());
        (self.doing, self.error) = (task.progress.clone(), task.error.clone())
    }

    /// Takes the messages after the ones the chat has too.
    fn read(&mut self, mut all: Vec<Message>) {
        let own = all.iter().position(|m| m.id == self.through).map_or(0, |at| at + 1);
        all.drain(..own);
        all.retain(|m| m.author != "system" && !m.text.is_empty());
        self.messages = all
    }

    /// How many answers it has, leaving out what a bot says while it works.
    pub fn replies(&self) -> usize {
        self.messages.iter().filter(|m| m.item_type != "commentary").count()
    }
}

impl State {
    /// Reads the open bot's threads.
    pub fn load_threads(&self) {
        let Some(Chat::Bot(bot)) = self.open.clone().filter(|_| self.macs.away.is_none()) else { return };
        let id = bot.clone();
        self.ask(
            move |api| {
                let links: Branches = api.post("/v1/agent-threads/branches", json!({"agentId": id}))?;
                if links.branches.is_empty() {
                    return Ok(vec![]);
                }
                let tasks: Tasks = api.post("/v1/agent-tasks/list", json!({"agentId": id}))?;
                let mut all = vec![];
                for link in links.branches.iter().filter(|l| l.source_task_id.is_empty()).take(MOST) {
                    let Some(task) = tasks.tasks.iter().find(|t| t.id == link.task_id && t.state != "closed") else { continue };
                    let mut thread = Thread::new(link, task);
                    thread.read(api.post::<Page>("/v1/agent-tasks/read", json!({"agentId": id, "taskId": task.id}))?.messages);
                    all.push(thread)
                }
                Ok(all)
            },
            move |s, threads, _| match threads {
                Ok(threads) if s.open == Some(Chat::Bot(bot)) => s.threads = threads,
                Ok(_) => {}
                Err(e) => s.fail(e),
            },
        )
    }

    pub fn thread(&self, id: &str) -> Option<&Thread> {
        self.threads.iter().find(|t| t.id == id)
    }

    pub fn open_thread(&mut self, id: &str) {
        self.show_panel(Panel::Thread(id.to_owned()));
        self.thread_text = TextEdit::new("");
        (self.thread_text.focused, self.composer.focused) = (true, false)
    }

    /// Opens the thread of a message, or starts one.
    pub fn start_thread(&mut self, message: &str) {
        let Some(Chat::Bot(bot)) = self.open.clone() else { return };
        if let Some(thread) = self.threads.iter().find(|t| t.source == message) {
            let id = thread.id.clone();
            return self.open_thread(&id);
        }
        if std::mem::replace(&mut self.branching, true) {
            return;
        }
        let body = json!({"agentId": bot, "taskId": null, "messageId": message, "requestId": uuid::Uuid::new_v4().to_string()});
        self.try_change("POST", "/v1/agent-threads/branch".into(), body, move |s, answer| {
            s.branching = false;
            let task = answer.and_then(|v| Ok(serde_json::from_value::<AgentTask>(v)?));
            match task {
                Ok(task) if s.open == Some(Chat::Bot(bot)) => s.add_thread(task),
                Ok(_) => {}
                Err(e) => s.fail(e),
            }
        })
    }

    fn add_thread(&mut self, task: AgentTask) {
        let Some(link) = &task.branch else { return };
        if self.thread(&task.id).is_none() {
            self.threads.push(Thread::new(link, &task))
        }
        self.open_thread(&task.id)
    }

    /// The bot and the thread in the side panel.
    fn thread_open(&self) -> Option<(String, String)> {
        match (&self.open, &self.panel) {
            (Some(Chat::Bot(bot)), Panel::Thread(id)) => Some((bot.clone(), id.clone())),
            _ => None,
        }
    }

    pub fn send_thread(&mut self) {
        let text = self.thread_text.text.trim().to_owned();
        let Some((bot, id)) = self.thread_open().filter(|_| !text.is_empty() && self.ready()) else { return };
        self.ask_for_alerts();
        self.thread_text = TextEdit::new("");
        self.thread_text.focused = true;
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == id) {
            thread.running = true
        }
        self.try_change("POST", "/v1/agent-tasks/send".into(), json!({"agentId": bot, "taskId": id, "text": text}), move |s, answer| {
            let Err(e) = answer else { return };
            if s.thread_open().is_some_and(|(_, open)| open == id) && s.thread_text.text.trim().is_empty() {
                s.thread_text = TextEdit::new(text)
            }
            s.load_threads();
            s.fail(e)
        })
    }

    pub fn stop_thread(&mut self) {
        if let Some((bot, id)) = self.thread_open() {
            self.change("POST", "/v1/agent-tasks/stop".into(), json!({"agentId": bot, "taskId": id}), |_, _| {})
        }
    }

    pub fn delete_thread(&mut self, id: &str) {
        let Some(Chat::Bot(bot)) = self.open.clone() else { return };
        self.change("POST", "/v1/agent-threads/delete".into(), json!({"agentId": bot, "taskId": id}), |s, _: Value| s.load_threads());
        self.threads.retain(|t| t.id != id);
        if self.panel == Panel::Thread(id.to_owned()) {
            self.show_panel(Panel::Home)
        }
    }

    // Events

    pub fn tasks_changed(&mut self, now: Tasks) {
        let working = |t: &AgentTask| ["running", "queued"].contains(&t.state.as_str());
        for task in &now.tasks {
            let was = self.busy_threads.contains(&task.id);
            if working(task) {
                self.busy_threads.insert(task.id.clone());
                continue;
            }
            self.busy_threads.remove(&task.id);
            if was && task.outcome == "completed" && task.origin == "user" {
                let last = self.thread(&task.id).and_then(|t| t.messages.iter().rev().find(|m| m.author == "assistant"));
                let words = last.map_or_else(|| format!("It answered in “{}”.", task.title), |m| m.text.clone());
                self.alert(Chat::Bot(now.bot_id.clone()), Why::Done, &words)
            }
        }
        if self.open != Some(Chat::Bot(now.bot_id)) {
            return;
        }
        let gone = |id: &str| now.tasks.iter().all(|t| t.id != id || t.state == "closed");
        self.threads.retain(|t| !gone(&t.id));
        if let Some(id) = self.thread_open().map(|(_, id)| id).filter(|id| gone(id)) {
            debug_assert!(self.thread(&id).is_none());
            self.show_panel(Panel::Home)
        }
        for thread in &mut self.threads {
            if let Some(task) = now.tasks.iter().find(|t| t.id == thread.id) {
                thread.follow(task)
            }
        }
    }

    pub fn thread_said(&mut self, talk: TaskTalk) {
        if let Some(thread) = self.threads.iter_mut().find(|t| t.id == talk.task_id) {
            thread.read(talk.snapshot.messages)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview;

    fn event(s: &mut State, v: Value) {
        s.apply(parse_event(&v.to_string()).expect("a known event"))
    }

    fn task(state: &str) -> Value {
        json!({"id": "t1", "agentId": "a", "origin": "user", "title": "Price", "state": state, "outcome": if state == "idle" { json!("completed") } else { Value::Null },
            "branch": {"sourceTaskId": null, "sourceMessageId": "2", "throughMessageId": "2x"}})
    }

    fn sample() -> State {
        let mut s = State::new();
        preview::chat(&mut s);
        s.add_thread(serde_json::from_value(task("idle")).unwrap());
        s
    }

    #[test]
    fn a_thread_starts_once_for_a_message() {
        let mut s = State::new();
        preview::chat(&mut s);
        s.start_thread("2");
        s.start_thread("2");
        assert_eq!(s.sent.len(), 1, "a second press while it starts does nothing");
        let (_, path, body) = &s.sent[0];
        assert_eq!((path.as_str(), &body["agentId"], &body["taskId"], &body["messageId"]), ("/v1/agent-threads/branch", &json!("a"), &Value::Null, &json!("2")));
        let mut s = sample();
        s.show_panel(Panel::Home);
        s.start_thread("2");
        assert!(s.sent.is_empty() && s.panel == Panel::Thread("t1".into()), "it opens the one there is");
    }

    #[test]
    fn a_thread_shows_only_its_own_messages() {
        let mut s = sample();
        event(&mut s, json!({"type": "agent-task-conversation", "taskId": "t1", "snapshot": {"agentId": "a", "messages": [
            {"id": "1", "author": "user", "text": "From the chat"}, {"id": "2x", "author": "assistant", "text": "Shared"},
            {"id": "3", "author": "user", "text": "Still right?"}, {"id": "4", "author": "assistant", "text": "Checking", "itemType": "commentary"},
            {"id": "5", "author": "assistant", "text": "Yes", "itemType": "agentMessage"}]}}));
        let thread = s.thread("t1").unwrap();
        assert_eq!(thread.messages.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["3", "4", "5"]);
        assert_eq!(thread.replies(), 2);
    }

    #[test]
    fn a_thread_that_ends_tells_the_user_once() {
        let mut s = sample();
        let now = |state: &str| json!({"type": "agent-tasks-changed", "snapshot": {"agentId": "a", "tasks": [task(state)], "limit": 4}});
        event(&mut s, now("running"));
        assert!(s.thread("t1").unwrap().running && s.alerts.is_empty());
        event(&mut s, now("idle"));
        event(&mut s, now("idle"));
        assert_eq!((s.alerts.len(), s.thread("t1").unwrap().running), (1, false));
        event(&mut s, json!({"type": "agent-tasks-changed", "snapshot": {"agentId": "a", "tasks": []}}));
        assert!(s.threads.is_empty() && s.panel == Panel::Home, "a deleted thread closes");
    }

    #[test]
    fn words_go_to_the_thread_and_not_the_chat() {
        let mut s = sample();
        s.composer = TextEdit::new("draft");
        s.thread_text = TextEdit::new(" Still right? ");
        s.send_thread();
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), body), ("/v1/agent-tasks/send", &json!({"agentId": "a", "taskId": "t1", "text": "Still right?"})));
        assert_eq!((s.composer.text.as_str(), s.thread_text.text.as_str()), ("draft", ""));
        s.send_thread();
        assert_eq!(s.sent.len(), 1, "nothing to send");
    }
}
