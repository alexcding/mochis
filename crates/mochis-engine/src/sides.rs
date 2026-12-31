//! Side threads: a talk that starts from one of a bot's messages. It is a fork of the bot's chat, so the bot knows
//! everything said there, and the chat goes on without it.
use crate::host::Host;
use crate::model::{new_id, now};
use crate::store::Side;
use crate::{Error, Result};
use cascade_chat::contracts::orchestration::OrchestrationMessageRole as Role;
use serde_json::{Value, json};

impl Host {
    fn shown_side(&self, side: &Side) -> Value {
        let running = self.thread_busy(&side.id);
        json!({
            "id": side.id, "origin": "user", "title": side.title, "state": if running { "running" } else { "idle" },
            "outcome": side.outcome, "progress": "", "error": "",
            "branch": {"taskId": side.id, "sourceTaskId": "", "sourceMessageId": side.source_message, "throughMessageId": side.source_message},
        })
    }

    pub fn side_list(&self, bot: &str) -> Result<Value> {
        let tasks: Vec<Value> = self.store().sides(bot)?.iter().map(|s| self.shown_side(s)).collect();
        Ok(json!({"agentId": bot, "tasks": tasks}))
    }

    pub fn side_branches(&self, bot: &str) -> Result<Value> {
        let all: Vec<Value> = self.store().sides(bot)?.iter().map(|s| self.shown_side(s)["branch"].clone()).collect();
        Ok(json!({"branches": all}))
    }

    pub(crate) fn sides_changed(&self, bot: &str) {
        if let Ok(snapshot) = self.side_list(bot) {
            self.tell(json!({"type": "agent-tasks-changed", "snapshot": snapshot}))
        }
    }

    /// Starts a side thread from one of the bot's messages.
    pub async fn branch(&self, bot: &str, message: &str) -> Result<Value> {
        let b = self.bot(bot)?;
        let all = self.messages(bot).await?;
        let from = all.iter().find(|m| m.id == message).ok_or(Error::Gone("This message"))?;
        let title: String = from.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        let talk = |m: &&crate::model::Message| matches!(m.author, "user" | "assistant") && !m.text.trim().is_empty();
        let last = all.iter().rfind(talk).is_some_and(|m| m.id == message);
        // Only the thread it talks in now can be forked: after a clear or a change of tools, that one is new, and the
        // message is in one before it.
        let talking = self.talking(bot)?;
        let here = self.thread(&talking).await?.is_some_and(|t| t.messages.iter().any(|m| m.id.as_str() == message));
        let id = if last && here {
            // From the last message: the bot's own conversation goes on, with all it did.
            let id = new_id();
            self.dispatch(json!({
                "type": "thread.fork.create", "threadId": id, "sourceThreadId": talking, "projectId": "mochis",
                "title": title, "modelSelection": b.selection(), "runtimeMode": b.access.mode(), "branch": null,
                "worktreePath": b.workspace_path, "importedMessages": [], "createdAt": now()
            }))
            .await?;
            id
        } else {
            // From an earlier one: a new thread with the chat up to there, which the bot is told when it starts.
            let id = self.open_thread(&b, &title).await?;
            let upto = all.iter().position(|m| m.id == message).unwrap_or(all.len() - 1);
            let messages: Vec<Value> = all[..=upto]
                .iter()
                .filter(talk)
                .map(|m| json!({"messageId": new_id(), "role": m.author, "text": m.text, "createdAt": m.created_at, "updatedAt": m.created_at}))
                .collect();
            let command = serde_json::from_value(json!({"commandId": new_id(), "threadId": id, "messages": messages, "createdAt": now()}))
                .map_err(|e| Error::Internal(e.into()))?;
            self.chat().import_messages(command).await?;
            id
        };
        let side = self.store().add_side(&id, bot, message, &title)?;
        self.sides_changed(bot);
        Ok(self.shown_side(&side))
    }

    fn own_side(&self, bot: &str, id: &str) -> Result<Side> {
        Some(self.store().side(id)?).filter(|s| s.bot == bot).ok_or(Error::Gone("This thread"))
    }

    /// What was said in a side thread.
    pub async fn side_page(&self, bot: &str, id: &str) -> Result<Value> {
        self.own_side(bot, id)?;
        let thread = self.thread(id).await?.ok_or(Error::Gone("This thread"))?;
        let messages = crate::conversation::messages(&[thread], &Default::default());
        Ok(json!({"agentId": bot, "messages": messages}))
    }

    pub async fn say_on_side(&self, bot: &str, id: &str, text: &str) -> Result<()> {
        self.own_side(bot, id)?;
        if text.trim().is_empty() {
            return Err(Error::Invalid("Write something first.".into()));
        }
        self.start_turn(id, &self.bot(bot)?, text.trim(), &new_id()).await
    }

    pub async fn stop_side(&self, bot: &str, id: &str) -> Result<()> {
        self.own_side(bot, id)?;
        self.interrupt(id).await
    }

    pub async fn remove_side(&self, bot: &str, id: &str) -> Result<()> {
        self.own_side(bot, id)?;
        self.interrupt(id).await.ok();
        self.dispatch(json!({"type": "thread.delete", "threadId": id})).await.ok();
        self.store().remove_side(id)?;
        self.sides_changed(bot);
        Ok(())
    }

    /// Something was said in a side thread.
    pub(crate) async fn side_said(&self, bot: &str, id: &str) -> Result<()> {
        let snapshot = self.side_page(bot, id).await?;
        self.tell(json!({"type": "agent-task-conversation", "taskId": id, "snapshot": snapshot}));
        Ok(())
    }

    /// A turn in a side thread started or ended.
    pub(crate) async fn side_turn(&self, bot: &str, id: &str, ended: bool) -> Result<()> {
        if ended {
            let thread = self.thread(id).await?;
            // An answer in its last turn, which went well: what it was started with doesn't count.
            let answered = thread.is_some_and(|t| {
                let Some(turn) = t.latest_turn.as_ref().filter(|turn| turn.state != cascade_chat::contracts::orchestration::OrchestrationLatestTurnState::Error) else { return false };
                t.messages.iter().any(|m| m.role == Role::Assistant && !m.text.is_empty() && m.turn_id.as_ref() == Some(&turn.turn_id))
            });
            self.store().set_side_outcome(id, if answered { "completed" } else { "failed" })?;
        }
        self.sides_changed(bot);
        if ended {
            self.side_said(bot, id).await?
        }
        Ok(())
    }

    /// Messages that hold these words, in one bot's chat and side threads, or in all.
    pub async fn search(&self, words: &str, bot: Option<&str>, limit: usize) -> Result<Value> {
        let words = words.trim();
        if words.chars().count() < 2 {
            return Ok(json!({"results": []}));
        }
        let bots: Vec<String> = match bot {
            Some(b) => vec![self.bot(b)?.id],
            None => self.bots()?.into_iter().map(|b| b.id).collect(),
        };
        // Each thread, with its bot and whether it is a side thread.
        let mut threads = vec![];
        for b in &bots {
            threads.extend(self.store().threads(b)?.into_iter().map(|t| (t, b.clone(), false)));
            threads.extend(self.store().sides(b)?.into_iter().map(|s| (s.id, b.clone(), true)));
        }
        let like = format!("%{}%", words.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"));
        let ids: Vec<String> = threads.iter().map(|(t, _, _)| t.clone()).collect();
        let found = self.chat().search_messages(String::new(), vec![like], ids, limit.max(1)).await?;
        let low = words.to_lowercase();
        let mut results = vec![];
        for (thread, _, _) in found {
            let Some((_, bot, side)) = threads.iter().find(|(t, _, _)| *t == thread) else { continue };
            let Some(t) = self.thread(&thread).await? else { continue };
            for m in crate::conversation::messages(&[t], &Default::default()).into_iter().rev().filter(|m| m.text.to_lowercase().contains(&low)) {
                results.push(json!({"agentId": bot, "message": m, "taskId": if *side { thread.as_str() } else { "" }}));
                if results.len() >= limit {
                    return Ok(json!({"results": results}));
                }
            }
        }
        Ok(json!({"results": results}))
    }
}
