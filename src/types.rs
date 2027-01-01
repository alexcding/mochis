//! What the engine sends. Fields this app doesn't use are left out, and a missing or null one takes
//! its default, so a newer engine still reads.
use serde::{Deserialize, Deserializer};
use serde_json::Value;
use std::collections::HashMap;

fn lenient<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

macro_rules! wire {
    ($($(#[$meta:meta])* $name:ident { $($(#[$field_meta:meta])* $field:ident: $ty:ty),* $(,)? })*) => {$(
        $(#[$meta])*
        #[derive(Clone, Debug, Default, PartialEq, Deserialize)]
        #[serde(rename_all = "camelCase", default)]
        pub struct $name { $($(#[$field_meta])* #[serde(deserialize_with = "lenient")] pub $field: $ty),* }
    )*};
}

impl Provider {
    /// What the tool is called. The engine names Codex after ChatGPT, which this app never runs.
    pub fn name(&self) -> &str {
        if self.id == "codex" { "Codex" } else { &self.display_name }
    }
}

wire! {
    Bot {
        id: String, provider: String, name: String, title: String, description: String, model: String,
        reasoning_effort: String, avatar_seed: String, workspace_path: String, preview: String, updated_at: String,
    }
    Model {
        provider: String, id: String, name: String, description: String,
        default_reasoning_effort: String, supported_reasoning_efforts: Vec<String>,
    }
    Provider { id: String, state: String, version: String, message: String, display_name: String }
    /// A tool the user added, and how it starts.
    Tool { id: String, name: String, command: String, args: Vec<String> }
    Status { providers: Vec<Provider> }
    Window { used_percent: f64, window_duration_mins: u64, resets_at: u64 }
    Limit { id: String, primary: Option<Window>, secondary: Option<Window> }
    Usage { limits: Vec<Limit> }
    /// What kind of file it is, and the engine's kind of preview for it: "image", "pdf", "text" or none.
    Attachment { id: String, name: String, mime_type: String, preview_kind: String, size: u64, width: u32, height: u32 }
    Exchange {
        direction: String,
        #[serde(alias = "senderAgentId")] sender_bot_id: String,
        #[serde(alias = "recipientAgentIds")] recipient_bot_ids: Vec<String>,
    }
    Reaction { emoji: String }
    Message {
        id: String, turn_id: String, author: String, text: String, created_at: String, status: String,
        item_type: String, attachments: Vec<Attachment>, exchange: Option<Exchange>, reactions: Vec<Reaction>, reply_to_message_id: String,
        question_prompt: Option<Asked>,
    }
    /// Questions as the chat keeps them, with what became of them.
    Asked { questions: Vec<Question>, resolution: Option<Resolution> }
    Resolution { status: String, responses: HashMap<String, Response> }
    Response { answers: Vec<String> }
    PageInfo { has_older: bool, older_cursor: Value }
    ReadState { unread_count: usize }
    Page {
        #[serde(alias = "agentId")] bot_id: String,
        active_turn_id: String, revision: u64, messages: Vec<Message>, page_info: PageInfo,
    }
    Delivery { id: String, text: String, status: String, error: String }
    Queue { #[serde(alias = "agentId")] bot_id: String, deliveries: Vec<Delivery> }
    Access { access: String, auto_approve: bool, auto_approve_locked: bool }
    Memory { id: String, text: String, origin: String }
    Trigger { schedule: Value, next_run_at: String }
    Routine { id: String, name: String, instruction: String, active: bool, timezone: String, trigger: Trigger, paused_by_run: Value }
    Member { #[serde(alias = "botId")] agent_id: String }
    LastMessage { author_name: String, text: String, at: String }
    Channel {
        id: String, name: String, title: String, instructions: String, members: Vec<Member>, lead_agent_id: String,
        created_at: String, archived: bool, unread_count: usize, active_tasks: usize, last_message: Option<LastMessage>,
    }
    Author { kind: String, id: String, name: String }
    ChannelMessage { id: String, sequence: u64, author: Author, task_id: String, superseded: bool, message: Message }
    Task { id: String, owner_agent_id: String, instruction: String, state: String, error: String }
    ChannelPage { channel: Channel, messages: Vec<ChannelMessage>, tasks: Vec<Task>, older_cursor: Value, through_sequence: u64 }
    Tab { id: String, title: String, url: String, loading: bool, #[serde(alias = "ownerAgentId")] owner_bot_id: String }
    Display { tabs: Vec<Tab>, active_tab_id: String }
    Choice { label: String, description: String }
    Question { id: String, header: String, question: String, detail: String, is_secret: bool, multi_select: bool, options: Vec<Choice> }
    Prompt { request_id: Value, #[serde(alias = "agentId")] bot_id: String, questions: Vec<Question> }
    Approval {
        request_id: Value, #[serde(alias = "agentId")] bot_id: String,
        kind: String, command: String, cwd: String, reason: String, grant_root: String,
    }
    Takeover { request_id: Value, #[serde(alias = "agentId")] bot_id: String, tab_id: String }
    Turn { #[serde(alias = "agentId")] bot_id: String, turn_id: String }
    /// Everything that is running or waiting for the user right now.
    Snapshot {
        active_turns: Vec<Turn>, pending_prompts: Vec<Prompt>, pending_approvals: Vec<Approval>,
        pending_browser_takeovers: Vec<Takeover>,
    }
    Delta {
        #[serde(alias = "agentId")] bot_id: String,
        turn_id: String, message_id: String, delta: String, created_at: String, item_type: String,
    }
    Progress { #[serde(alias = "agentId")] bot_id: String, turn_id: String, detail: String, running: bool }
    /// A message that a search found, and the thread it is in if it isn't in the chat itself.
    Hit { #[serde(alias = "agentId")] bot_id: String, message: Message, task_id: String }
    Hits { results: Vec<Hit> }
    /// Where a thread left the chat.
    Branch { task_id: String, source_task_id: String, source_message_id: String, through_message_id: String }
    Branches { branches: Vec<Branch> }
    /// The engine's name for a thread.
    AgentTask {
        id: String, origin: String, title: String, state: String, outcome: String, progress: String, error: String, branch: Option<Branch>,
    }
    Tasks { #[serde(alias = "agentId")] bot_id: String, tasks: Vec<AgentTask> }
    TaskTalk { task_id: String, snapshot: Page }
    /// A voice chat's words, or its end.
    VoiceLine { kind: String, session_id: String, role: String, text: String, #[serde(rename = "final")] last: bool, error: String }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Bots(Vec<Bot>),
    Status(Status),
    Usage(Usage),
    Snapshot(Snapshot),
    Page(Page),
    ConversationChanged(String),
    Delta(Delta),
    QueueChanged(String),
    TurnStarted(Turn),
    TurnEnded(Turn),
    Progress(Progress),
    Prompt(Prompt),
    Approval(Approval),
    Takeover(Takeover),
    Answered(Value),
    Browser(Display),
    ChannelsChanged(String),
    MemoriesChanged(String),
    RoutinesChanged(String),
    TasksChanged(Tasks),
    TaskTalk(TaskTalk),
    Voice(VoiceLine),
    Error(String),
}

/// Reads one event, or None for a kind this app has no use for.
pub fn parse_event(text: &str) -> Option<Event> {
    let mut v: Value = serde_json::from_str(text).ok()?;
    let kind = v["type"].as_str()?.to_owned();
    let bot = |v: &Value| v.get("botId").or_else(|| v.get("agentId")).and_then(Value::as_str).unwrap_or_default().to_owned();
    fn read<T: for<'a> Deserialize<'a>>(v: Value) -> Option<T> {
        serde_json::from_value(v).ok()
    }
    Some(match kind.as_str() {
        "bots-changed" => Event::Bots(read(v["bots"].take())?),
        "agents-changed" => Event::Bots(read(v["agents"].take())?),
        "status" => Event::Status(read(v["status"].take())?),
        "usage-changed" => Event::Usage(read(v["usage"].take())?),
        "runtime-snapshot" => Event::Snapshot(read(v["snapshot"].take())?),
        "conversation-page" => Event::Page(read(v["page"].take())?),
        // A whole conversation has no paging, so fetch the newest page in its place.
        "conversation" => Event::ConversationChanged(bot(&v["snapshot"])),
        "conversation-invalidated" => Event::ConversationChanged(bot(&v)),
        "conversation-delta" => Event::Delta(read(v)?),
        "queue-changed" => Event::QueueChanged(bot(&v["snapshot"])),
        "queue-invalidated" => Event::QueueChanged(bot(&v)),
        "turn-started" => Event::TurnStarted(read(v)?),
        "turn-completed" => Event::TurnEnded(read(v)?),
        "turn-progress" => Event::Progress(read(v)?),
        "prompt" => Event::Prompt(read(v)?),
        "approval" => Event::Approval(read(v["approval"].take())?),
        "browser-takeover-requested" => Event::Takeover(read(v["request"].take())?),
        "agent-input-resolved" | "browser-takeover-resolved" => Event::Answered(v["requestId"].take()),
        "browser-changed" => Event::Browser(read(v)?),
        "channels-changed" => Event::ChannelsChanged(v["channelId"].as_str().unwrap_or_default().into()),
        "memories-changed" => Event::MemoriesChanged(bot(&v)),
        "routines-changed" => Event::RoutinesChanged(bot(&v)),
        "agent-tasks-changed" => Event::TasksChanged(read(v["snapshot"].take())?),
        "agent-task-conversation" => Event::TaskTalk(read(v)?),
        "live-voice" => Event::Voice(read(v)?),
        "error" => Event::Error(v["message"].as_str()?.into()),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nulls_and_both_names_for_a_bot() {
        let bot: Bot = serde_json::from_str(r#"{"id":"a","name":"Ada","preview":null,"avatarHue":null}"#).unwrap();
        assert_eq!((bot.name.as_str(), bot.preview.as_str()), ("Ada", ""));
        for key in ["botId", "agentId"] {
            let event = parse_event(&format!(r#"{{"type":"conversation-delta","{key}":"a","messageId":"m","delta":"hi"}}"#));
            let Some(Event::Delta(d)) = event else { panic!("{key}") };
            assert_eq!((d.bot_id.as_str(), d.delta.as_str()), ("a", "hi"));
            assert_eq!(parse_event(&format!(r#"{{"type":"queue-invalidated","{key}":"a"}}"#)), Some(Event::QueueChanged("a".into())));
        }
    }

    #[test]
    fn a_snapshot_carries_what_waits_for_the_user() {
        let event = parse_event(
            r#"{"type":"runtime-snapshot","snapshot":{"bots":[],"activeTurns":[{"botId":"a","turnId":"t"}],
            "pendingApprovals":[{"requestId":7,"botId":"a","kind":"command","command":"ls","cwd":null}],"pendingPrompts":[]}}"#,
        );
        let Some(Event::Snapshot(s)) = event else { panic!() };
        assert_eq!(s.active_turns[0].turn_id, "t");
        assert_eq!((s.pending_approvals[0].request_id.clone(), s.pending_approvals[0].command.as_str()), (Value::from(7), "ls"));
    }

    #[test]
    fn unknown_events_are_left_alone() {
        assert_eq!(parse_event(r#"{"type":"team-presence"}"#), None);
        assert_eq!(parse_event("not json"), None);
    }
}
