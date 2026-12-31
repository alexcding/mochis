//! Groups: the user and several bots in one chat. A message goes to the bot it names, or else to the group's lead.
//! Each bot has a thread of its own for the group, and is told what the others said since it last spoke. What it
//! answers is posted to the group, and a line of it that starts with another bot's name hands that bot a task.
use crate::conversation::{self, Kind};
use crate::host::Host;
use crate::model::Message;
use crate::store::{Draft, Group, Said, Task};
use crate::{Error, Result};
use cascade_chat::contracts::orchestration::{OrchestrationMessageRole as Role, OrchestrationThread};
use serde_json::{Value, json};

/// How many times a task can be handed on, so that bots can't keep each other busy.
const HOPS: i64 = 4;

impl Host {
    /// The group's files: those sent in it, in a folder of its own, which every bot in it can read.
    pub fn group_folder(&self, group: &str) -> std::path::PathBuf {
        self.data().join("group-files").join(group.replace(['/', '\\', '.'], "_"))
    }

    fn groups_changed(&self, group: &str) {
        self.tell(json!({"type": "channels-changed", "channelId": group}))
    }

    /// Makes a group, or changes one. A bot taken out of it stops what it does there.
    pub async fn save_group(&self, id: &str, draft: &Draft) -> Result<Group> {
        let before = self.store().group(id).map(|g| g.members).unwrap_or_default();
        let mut gone = vec![];
        for bot in before.iter().filter(|b| !draft.members.iter().any(|m| m.agent_id == **b)) {
            gone.push((bot.clone(), self.store().member_thread(id, bot)?, self.store().running_tasks(bot, Some(id))?));
        }
        let group = self.store().save_group(id, draft)?;
        for (bot, thread, tasks) in gone {
            for task in tasks {
                self.store().end_task(&task.id, "stopped", "The bot left the group.")?;
            }
            if let Some(thread) = thread {
                self.forget_thread_turn(&thread);
                self.dispatch(json!({"type": "thread.delete", "threadId": thread})).await.inspect_err(|e| tracing::warn!("{bot}'s part in a group stayed: {e}")).ok();
            }
        }
        self.groups_changed(id);
        Ok(group)
    }

    pub async fn remove_group(&self, id: &str) -> Result<()> {
        for task in self.store().tasks(id)?.into_iter().filter(|t| t.state == "running") {
            self.stop_task(&task).await.ok();
        }
        self.store().remove_group(id)?;
        self.groups_changed(id);
        Ok(())
    }

    /// The groups as the sidebar lists them.
    pub fn group_list(&self) -> Result<Vec<Value>> {
        let names = self.names()?;
        let mut all = vec![];
        for g in self.store().groups()? {
            let said = self.store().said(&g.id, 0)?;
            let unread = said.iter().filter(|s| s.sequence > g.read_through && !s.bot.is_empty()).count();
            let busy = self.store().tasks(&g.id)?.iter().filter(|t| t.state == "running").count();
            let last = said.last().map(|s| json!({"authorName": names.of(&s.bot), "text": s.text, "at": s.created_at}));
            all.push(json!({
                "id": g.id, "name": g.name, "title": g.title, "instructions": g.instructions,
                "members": g.members.iter().map(|m| json!({"agentId": m})).collect::<Vec<_>>(), "leadAgentId": g.lead,
                "createdAt": g.created_at, "archived": false, "unreadCount": unread, "activeTasks": busy, "lastMessage": last,
            }));
        }
        Ok(all)
    }

    /// A group's page: everything said, and the tasks.
    pub fn group_page(&self, id: &str) -> Result<Value> {
        let names = self.names()?;
        let channel = self.group_list()?.into_iter().find(|g| g["id"] == id).ok_or(Error::Gone("This group"))?;
        let said = self.store().said(id, 0)?;
        let messages: Vec<Value> = said.iter().map(|s| shown(s, &names.of(&s.bot))).collect();
        let through = said.last().map_or(0, |s| s.sequence);
        Ok(json!({"channel": channel, "messages": messages, "tasks": self.store().tasks(id)?, "olderCursor": null, "throughSequence": through}))
    }

    pub fn read_group(&self, id: &str, through: i64) -> Result<()> {
        self.store().read_group(id, through)?;
        self.groups_changed(id);
        Ok(())
    }

    /// The user says something to a group, for one bot or for its lead.
    pub async fn say_in_group(&self, id: &str, text: &str, to: Option<&str>) -> Result<()> {
        if text.trim().is_empty() {
            return Err(Error::Invalid("Write something first.".into()));
        }
        let group = self.store().group(id)?;
        if group.members.is_empty() {
            return Err(Error::Invalid("This group has no bots left.".into()));
        }
        let bot = to.filter(|b| group.members.iter().any(|m| m == b)).unwrap_or(&group.lead).to_owned();
        self.store().say(id, "", text.trim(), "")?;
        self.groups_changed(id);
        self.give(&group, &bot, text.trim(), 0).await
    }

    /// Gives a bot a task in a group, with what it hasn't heard yet.
    async fn give(&self, group: &Group, bot: &str, instruction: &str, hops: i64) -> Result<()> {
        let task = self.store().add_task(&group.id, bot, instruction, hops)?;
        let thread = match self.store().member_thread(&group.id, bot)? {
            Some(thread) => thread,
            None => {
                let thread = self.open_thread(&self.bot(bot)?, &group.name).await?;
                self.store().set_member_thread(&group.id, bot, &thread)?;
                thread
            }
        };
        let names = self.names()?;
        let heard: Vec<String> = self.store().untold(&group.id, bot)?.iter().map(|s| format!("{}: {}", names.of(&s.bot), s.text)).collect();
        let text = if heard.is_empty() { instruction.to_owned() } else { heard.join("\n") };
        let start = self.start_turn(&thread, &self.bot(bot)?, &text, &crate::model::new_id()).await;
        if let Err(e) = start {
            self.store().end_task(&task.id, "failed", &e.to_string())?;
            self.groups_changed(&group.id);
            return Err(e);
        }
        self.groups_changed(&group.id);
        Ok(())
    }

    async fn stop_task(&self, task: &Task) -> Result<()> {
        self.store().end_task(&task.id, "stopped", "")?;
        if let Some(thread) = self.store().member_thread(&task.group, &task.bot)? {
            self.interrupt(&thread).await?;
        }
        Ok(())
    }

    /// Stops one task, or all that run.
    pub async fn stop_in_group(&self, id: &str, task: Option<&str>) -> Result<()> {
        for t in self.store().tasks(id)?.into_iter().filter(|t| t.state == "running" && task.is_none_or(|one| one == t.id)) {
            self.stop_task(&t).await?;
        }
        self.groups_changed(id);
        Ok(())
    }

    /// A bot's turn in a group ended: what it said is posted, and whoever it named gets a task.
    pub(crate) async fn group_turn_ended(&self, group: &str, bot: &str, thread: &OrchestrationThread) -> Result<()> {
        let Some(task) = self.store().tasks(group)?.into_iter().find(|t| t.bot == bot && t.state == "running") else { return Ok(()) };
        let turn = thread.latest_turn.as_ref().map(|t| t.turn_id.clone());
        let said: Vec<&str> = thread
            .messages
            .iter()
            .filter(|m| m.role == Role::Assistant && !m.text.trim().is_empty() && m.turn_id.is_some() && m.turn_id == turn)
            .map(|m| m.text.trim())
            .collect();
        let failed = thread.latest_turn.as_ref().is_some_and(|t| t.state == cascade_chat::contracts::orchestration::OrchestrationLatestTurnState::Error);
        let ended = if failed { self.store().end_task(&task.id, "failed", "The bot's tool stopped.")? } else { self.store().end_task(&task.id, "completed", "")? };
        if !ended {
            return Ok(());
        }
        let group_now = self.store().group(group)?;
        let mut posted = vec![];
        for text in &said {
            posted.push(self.store().say(group, bot, text, &task.id)?);
        }
        self.groups_changed(group);
        if task.hops >= HOPS {
            return Ok(());
        }
        let names = self.names()?;
        for (other, line) in named(&posted, &group_now, &names) {
            if other != bot {
                Box::pin(self.give(&group_now, &other, &line, task.hops + 1)).await?;
            }
        }
        Ok(())
    }

    /// A bot's thread in a group couldn't start a turn: its task ends, as no turn will end it.
    pub(crate) fn group_turn_failed(&self, group: &str, bot: &str, why: &str) -> Result<()> {
        for task in self.store().running_tasks(bot, Some(group))? {
            self.store().end_task(&task.id, "failed", why)?;
        }
        self.groups_changed(group);
        Ok(())
    }

    pub(crate) async fn group_waiting(&self, bot: &str, thread: &OrchestrationThread, a: &cascade_chat::contracts::orchestration::OrchestrationThreadActivity) {
        let Some(w) = conversation::waiting(bot, thread, a) else { return };
        match w.kind {
            Kind::Approval => self.tell(json!({"type": "approval", "approval": w.shown})),
            Kind::Question => {
                let mut event = w.shown;
                event["type"] = json!("prompt");
                self.tell(event)
            }
        }
    }

    fn names(&self) -> Result<Names> {
        Ok(Names(self.bots()?.into_iter().map(|b| (b.id, b.name)).collect()))
    }
}

struct Names(Vec<(String, String)>);

impl Names {
    fn of(&self, bot: &str) -> String {
        if bot.is_empty() {
            return "User".into();
        }
        self.0.iter().find(|(id, _)| id == bot).map_or_else(|| "A bot that left".into(), |(_, name)| name.clone())
    }
}

/// The other members named at the start of a line, each with that line. The longest name that fits wins, so that
/// "@Alice" isn't taken for "@Al".
fn named(posted: &[Said], group: &Group, names: &Names) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = vec![];
    for line in posted.iter().flat_map(|s| s.text.lines()) {
        let Some(rest) = line.trim_start().strip_prefix('@') else { continue };
        let fits = group.members.iter().filter_map(|m| {
            let name = names.of(m);
            let after = rest.get(..name.len()).filter(|start| start.eq_ignore_ascii_case(&name)).map(|_| &rest[name.len()..])?;
            (!after.starts_with(char::is_alphanumeric)).then_some((m.clone(), name.len()))
        });
        if let Some((bot, _)) = fits.max_by_key(|(_, len)| *len)
            && !found.iter().any(|(b, _)| *b == bot)
        {
            found.push((bot, line.trim().to_owned()))
        }
    }
    found
}

fn shown(s: &Said, name: &str) -> Value {
    let user = s.bot.is_empty();
    let (text, attachments) = if user { crate::attachments::split(&s.text) } else { (s.text.clone(), vec![]) };
    let message = Message {
        id: s.id.clone(),
        turn_id: s.task.clone(),
        author: if user { "user" } else { "assistant" },
        text,
        attachments,
        reactions: vec![],
        created_at: s.created_at.clone(),
        status: "completed",
        item_type: if user { "userMessage" } else { "agentMessage" },
        question_prompt: None,
    };
    let author = if user { json!({"kind": "user", "id": "", "name": "You"}) } else { json!({"kind": "agent", "id": s.bot, "name": name}) };
    json!({"id": s.id, "sequence": s.sequence, "author": author, "taskId": s.task, "superseded": false, "message": message})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(text: &str) -> Said {
        Said { sequence: 1, id: "m".into(), bot: "a".into(), text: text.into(), task: String::new(), created_at: String::new() }
    }

    #[test]
    fn a_line_that_starts_with_a_name_hands_it_on() {
        let group = Group { members: vec!["a".into(), "b".into(), "c".into()], ..Default::default() };
        let names = Names(vec![("a".into(), "Al".into()), ("b".into(), "Alice".into()), ("c".into(), "Bo".into())]);
        let found = named(&[said("Sure.\n@alice please check the list.\nThanks @Bo"), said("@Bob isn't here\n@Al, and you?")], &group, &names);
        assert_eq!(found, [("b".to_owned(), "@alice please check the list.".to_owned()), ("a".to_owned(), "@Al, and you?".to_owned())]);
    }
}
