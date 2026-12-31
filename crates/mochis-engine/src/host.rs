//! What the app can ask for. HTTP and the bots' tools both come through here.
use crate::conversation::{self, Kind, Waiting};
use crate::model::{Access, Bot, Provider, SharedInstructions, new_id, now};
use crate::browser::Browser;
use crate::schedule::Schedule;
use crate::store::{Change, Routine, RoutineChange, Store};
use crate::tools::Gateway;
use crate::{Config, Error, Result, instructions, providers, relay};
use anyhow::{Context, anyhow};
use cascade_chat::contracts::base::ThreadId;
use cascade_chat::contracts::orchestration::{ClientThreadCommand, OrchestrationThread, ProviderUserInputAnswer};
use cascade_chat::{ChatEngine, ChatEngineConfig};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::{Notify, broadcast, mpsc};

pub(crate) const SHARED: &str = "shared-instructions";
/// How many events an app that reads slowly may be behind before it has to read everything again.
const BEHIND: usize = 4096;

#[derive(Clone)]
pub struct Host(Arc<Inner>);

struct Inner {
    config: Config,
    id: String,
    store: Arc<Store>,
    chat: ChatEngine,
    gateway: Arc<Gateway>,
    events: broadcast::Sender<Value>,
    live: Mutex<Live>,
    /// Wakes the scheduler when routines change.
    routines: Arc<Notify>,
    browser: Browser,
    /// What each bot's Claude Code or Codex starts with: Codex's home is the bots' own.
    provider_options: Value,
    transfers: crate::transfer::Transfers,
    /// How much of each tool's plan is used, by the tool, as it last said.
    usage: std::sync::Mutex<std::collections::BTreeMap<&'static str, Value>>,
}

/// What is true only while the engine runs.
#[derive(Default)]
struct Live {
    /// The turn each busy bot is in.
    turns: HashMap<String, String>,
    /// Busy bots whose instructions changed, and who hear of it with their next turn.
    stale: HashSet<String>,
    /// The apps that signed in.
    sessions: HashSet<String>,
    /// The turns in a bot's threads other than its chat, in groups or on the side: the bot, and the turn, by thread.
    thread_turns: HashMap<String, (String, String)>,
    /// Those of these threads that are told again when their turn ends.
    stale_threads: HashSet<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewBot {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub provider: Provider,
    pub model: String,
    #[serde(default)]
    pub reasoning_effort: String,
    #[serde(default)]
    pub avatar_seed: String,
    #[serde(default)]
    pub initial_message: String,
}

fn command(body: Value) -> Result<ClientThreadCommand> {
    let mut body = body;
    (body["commandId"], body["createdAt"]) = (json!(new_id()), json!(now()));
    Ok(serde_json::from_value(body).context("a command for the chat")?)
}

impl Host {
    /// Opens what was kept and starts the chats. `url` is where the bots' tools will be.
    pub async fn start(config: Config, url: &str) -> Result<Self> {
        std::fs::create_dir_all(&config.data)?;
        std::fs::create_dir_all(&config.bots)?;
        let store = Arc::new(Store::open(&config.data.join("bots.db"))?);
        let (events, _) = broadcast::channel(BEHIND);
        let gateway = Arc::new(Gateway::new(store.clone(), config.bots.clone(), events.clone(), format!("{url}/mcp")));
        let (said, heard) = mpsc::unbounded_channel();
        let mut chat = ChatEngineConfig::new(config.data.join("chats"), Arc::new(move |e| _ = said.send(e)));
        chat.agent_gateway = Some(gateway.clone());
        std::fs::create_dir_all(&chat.data_dir)?;
        let chat = ChatEngine::start(chat).await?;
        let mut id: String = store.setting("id")?;
        if id.is_empty() {
            id = new_id();
            store.set_setting("id", &id)?
        }
        let routines = Arc::new(Notify::new());
        let codex_home = crate::homes::codex(&config.data, crate::homes::users_codex().as_deref(), std::env::home_dir().as_deref())?;
        let provider_options = json!({"codex": {"environment": {"CODEX_HOME": codex_home}}});
        let told = events.clone();
        let config_data = config.data.clone();
        let browser = Browser::new(&config.data, move |shown| {
            let mut event = serde_json::to_value(shown).unwrap_or_default();
            event["type"] = json!("browser-changed");
            told.send(event).ok();
        });
        // A group task that ran when the engine stopped has no turn left to end it.
        store.fail_running_tasks("Mochis stopped while the bot was at work.")?;
        let host = Self(Arc::new(Inner { config, id, store, chat, gateway, events, live: Mutex::default(), routines: routines.clone(), browser, provider_options, transfers: crate::transfer::Transfers::new(&config_data), usage: Default::default() }));
        tokio::spawn(relay::run(host.clone(), heard));
        tokio::spawn(crate::scheduler::run(host.clone(), routines));
        Ok(host)
    }

    pub async fn shutdown(&self) {
        self.0.browser.stop().await;
        self.0.gateway.apps.stop().await;
        self.0.chat.shutdown().await
    }

    pub fn browser(&self) -> &Browser {
        &self.0.browser
    }

    pub fn id(&self) -> &str {
        &self.0.id
    }

    pub fn store(&self) -> &Store {
        &self.0.store
    }

    pub(crate) fn transfer_state(&self) -> &crate::transfer::Transfers {
        &self.0.transfers
    }

    pub fn usage(&self) -> Value {
        json!({"limits": self.0.usage.lock().unwrap().values().cloned().collect::<Vec<_>>()})
    }

    pub(crate) fn note_usage(&self, report: &Value) {
        let Some((tool, limit)) = crate::usage::read(report) else { return };
        let changed = self.0.usage.lock().unwrap().insert(tool, limit.clone()).as_ref() != Some(&limit);
        if changed {
            self.tell(json!({"type": "usage-changed", "usage": self.usage()}))
        }
    }

    /// The engine's own files.
    pub(crate) fn data(&self) -> &std::path::Path {
        &self.0.config.data
    }

    /// Where each bot's folder is made.
    pub(crate) fn bots_folder(&self) -> &std::path::Path {
        &self.0.config.bots
    }

    pub(crate) fn chat(&self) -> &cascade_chat::ChatEngine {
        &self.0.chat
    }

    /// Whether a thread other than a chat has a turn running.
    pub(crate) fn thread_busy(&self, thread: &str) -> bool {
        self.live().thread_turns.contains_key(thread)
    }

    pub fn gateway(&self) -> &Gateway {
        &self.0.gateway
    }

    fn live(&self) -> MutexGuard<'_, Live> {
        self.0.live.lock().unwrap_or_else(|e| e.into_inner())
    }

    // The app's connection.

    pub fn sign_in(&self, secret: &str) -> Result<String> {
        if secret != self.0.config.secret {
            return Err(Error::SignedOut);
        }
        let token = new_id();
        self.live().sessions.insert(token.clone());
        Ok(token)
    }

    pub fn signed_in(&self, token: &str) -> bool {
        self.live().sessions.contains(token)
    }

    /// Tells every app. Without one, nobody needs to know.
    pub fn tell(&self, event: Value) {
        self.0.events.send(event).ok();
    }

    pub fn listen(&self) -> broadcast::Receiver<Value> {
        self.0.events.subscribe()
    }

    /// What runs or waits for the user now.
    pub async fn snapshot(&self) -> Result<Value> {
        let (mut approvals, mut prompts) = (vec![], vec![]);
        let turns = self.live().turns.clone();
        for (bot, thread) in self.busy().await? {
            for w in conversation::all_waiting(&bot, &thread) {
                if w.kind == Kind::Approval { approvals.push(w.shown) } else { prompts.push(w.shown) }
            }
        }
        let turns: Vec<_> = turns.iter().map(|(bot, turn)| json!({"agentId": bot, "turnId": turn})).collect();
        Ok(json!({"activeTurns": turns, "pendingApprovals": approvals, "pendingPrompts": prompts, "pendingBrowserTakeovers": []}))
    }

    // Bots.

    pub fn bots(&self) -> Result<Vec<Bot>> {
        self.0.store.bots(&self.0.config.bots)
    }

    pub fn bot(&self, id: &str) -> Result<Bot> {
        self.0.store.bot(id, &self.0.config.bots)
    }

    fn tell_bots(&self) -> Result<()> {
        self.tell(json!({"type": "agents-changed", "agents": self.bots()?}));
        Ok(())
    }

    pub async fn add_bot(&self, new: NewBot) -> Result<Bot> {
        let name = new.name.trim();
        if name.is_empty() || new.model.is_empty() {
            return Err(Error::Invalid("A bot needs a name and a model.".into()));
        }
        let (id, at) = (new_id(), now());
        let bot = Bot {
            workspace_path: self.0.config.bots.join(&id).to_string_lossy().into_owned(),
            id,
            name: name.into(),
            title: String::new(),
            description: new.description,
            provider: new.provider,
            model: new.model,
            reasoning_effort: new.reasoning_effort,
            avatar_seed: new.avatar_seed,
            preview: String::new(),
            created_at: at.clone(),
            updated_at: at,
            access: Access { access: "workspace".into(), auto_approve: false },
        };
        self.keep_bot(&bot).await?;
        if !new.initial_message.trim().is_empty() {
            self.send(&bot.id, &new.initial_message).await?;
        }
        Ok(bot)
    }

    pub(crate) async fn keep_bot(&self, bot: &Bot) -> Result<()> {
        std::fs::create_dir_all(&bot.workspace_path)?;
        let thread = self.new_thread(bot).await?;
        self.0.store.add_bot(bot, &thread)?;
        self.tell_bots()
    }

    /// Another bot like this one, with what it remembers but none of its chats.
    pub async fn copy_bot(&self, id: &str) -> Result<Bot> {
        let old = self.bot(id)?;
        let (id, at) = (new_id(), now());
        let workspace_path = self.0.config.bots.join(&id).to_string_lossy().into_owned();
        let name = format!("{} copy", old.name);
        let bot = Bot { id, name, workspace_path, preview: String::new(), created_at: at.clone(), updated_at: at, ..old.clone() };
        self.keep_bot(&bot).await?;
        for m in self.0.store.memories(&old.id)?.iter().rev() {
            self.0.store.remember(&bot.id, &m.text, &m.origin)?;
        }
        Ok(bot)
    }

    pub async fn change_bot(&self, id: &str, change: Change) -> Result<Bot> {
        if change.name.as_ref().is_some_and(|n| n.trim().is_empty()) {
            return Err(Error::Invalid("A bot needs a name.".into()));
        }
        let before = self.bot(id)?;
        let switched = change.provider.is_some_and(|p| p != before.provider);
        if switched && (self.live().turns.contains_key(id) || !self.0.store.running_tasks(id, None)?.is_empty()) {
            return Err(Error::Busy("The bot is still at work."));
        }
        self.0.store.change_bot(id, &change)?;
        if switched {
            self.switched_tool(id).await?
        }
        if change.name.is_some() || change.title.is_some() || change.description.is_some() {
            self.retell(id).await?
        }
        self.tell_bots()?;
        self.bot(id)
    }

    /// A thread keeps the command-line tool it started with, so a bot that changes tools goes on in new ones: its
    /// chat starts afresh, and its parts in groups start again and are told all the group said. Its side threads
    /// keep their own tool.
    async fn switched_tool(&self, id: &str) -> Result<()> {
        let (bot, old) = (self.bot(id)?, self.talking(id)?);
        let thread = self.new_thread(&bot).await?;
        self.0.store.add_thread(id, &thread)?;
        let members: Vec<String> = self.0.store.other_threads(id)?.into_iter().filter(|t| self.0.store.group_of(t).ok().flatten().is_some()).collect();
        self.0.store.forget_member_threads(id)?;
        for old in members.iter().chain([&old]) {
            self.dispatch(json!({"type": "thread.session.stop", "threadId": old})).await.ok();
        }
        Ok(())
    }

    /// Ends a bot, with its parts in groups and its side threads. Its folder stays, as the user's own files may be
    /// in it.
    pub async fn remove_bot(&self, id: &str) -> Result<()> {
        let groups: Vec<String> = self.0.store.groups()?.into_iter().filter(|g| g.members.iter().any(|m| m == id)).map(|g| g.id).collect();
        let chats = self.0.store.threads(id)?;
        let others = self.0.store.other_threads(id)?;
        self.0.store.remove_bot(id)?;
        {
            let mut live = self.live();
            live.turns.remove(id);
            live.thread_turns.retain(|_, (bot, _)| bot != id);
        }
        // Each stops what it does: a bot that is gone does nothing more.
        for thread in chats.iter().chain(&others) {
            if let Err(e) = self.dispatch(json!({"type": "thread.delete", "threadId": thread})).await {
                tracing::warn!("a thread of a removed bot stayed: {e}")
            }
        }
        for group in groups {
            self.tell(json!({"type": "channels-changed", "channelId": group}))
        }
        self.tell_bots()
    }

    pub fn set_access(&self, id: &str, access: &Access) -> Result<Access> {
        if !["workspace", "full"].contains(&access.access.as_str()) {
            return Err(Error::Invalid("There is no such limit.".into()));
        }
        // It takes hold with the next turn, which says what the bot may do.
        self.0.store.set_access(id, access)?;
        Ok(self.bot(id)?.access)
    }

    // Chats.

    pub(crate) async fn dispatch(&self, body: Value) -> Result<()> {
        self.0.chat.dispatch(command(body)?).await?;
        Ok(())
    }

    async fn new_thread(&self, bot: &Bot) -> Result<String> {
        self.open_thread(bot, &bot.name).await
    }

    pub(crate) async fn open_thread(&self, bot: &Bot, title: &str) -> Result<String> {
        let id = new_id();
        self.dispatch(json!({
            "type": "thread.create", "threadId": id, "projectId": "mochis", "title": title, "modelSelection": bot.selection(),
            "runtimeMode": bot.access.mode(), "branch": null, "worktreePath": bot.workspace_path
        }))
        .await?;
        Ok(id)
    }

    pub async fn thread(&self, id: &str) -> Result<Option<OrchestrationThread>> {
        Ok(self.0.chat.thread(ThreadId::new(id)).await?)
    }

    /// The thread a bot talks in.
    pub(crate) fn talking(&self, bot: &str) -> Result<String> {
        self.0.store.threads(bot)?.pop().ok_or(Error::Gone("This bot"))
    }

    async fn current(&self, bot: &str) -> Result<Option<OrchestrationThread>> {
        self.thread(&self.talking(bot)?).await
    }

    pub(crate) async fn messages(&self, bot: &str) -> Result<Vec<crate::model::Message>> {
        let mut threads = vec![];
        for id in self.0.store.threads(bot)? {
            threads.extend(self.thread(&id).await?)
        }
        let mut all = conversation::messages(&threads, &self.0.store.runs(bot)?);
        let reactions = self.0.store.reactions(bot)?;
        for m in all.iter_mut() {
            if let Some(emoji) = reactions.get(&m.id) {
                m.reactions = vec![json!({"emoji": emoji})]
            }
        }
        Ok(all)
    }

    pub async fn react(&self, bot: &str, message: &str, emoji: Option<&str>) -> Result<()> {
        self.bot(bot)?;
        self.0.store.react(bot, message, emoji)?;
        self.tell(json!({"type": "conversation-invalidated", "agentId": bot}));
        Ok(())
    }

    pub async fn page(&self, bot: &str, before: Option<&str>, limit: usize) -> Result<Value> {
        // Asked for first: a page can then be newer than its number, never older.
        let mut revision = 0;
        for id in self.0.store.threads(bot)? {
            revision += self.0.chat.thread_sequence(ThreadId::new(id)).await?
        }
        let all = self.messages(bot).await?;
        let (messages, more) = conversation::page(&all, before, limit);
        let turn = self.live().turns.get(bot).cloned();
        let older = messages.first().filter(|_| more).map(|m| m.id.clone());
        Ok(json!({"agentId": bot, "activeTurnId": turn, "revision": revision, "messages": messages, "pageInfo": {"hasOlder": more, "olderCursor": older}}))
    }

    /// Sends a message. A busy bot gets to it after what it does now.
    pub async fn send(&self, id: &str, text: &str) -> Result<Value> {
        self.send_as(id, text, new_id()).await
    }

    async fn send_as(&self, id: &str, text: &str, message: String) -> Result<Value> {
        if text.trim().is_empty() {
            return Err(Error::Invalid("Write something first.".into()));
        }
        let bot = self.bot(id)?;
        self.start_turn(&self.talking(id)?, &bot, text, &message).await?;
        Ok(json!({"messageId": message}))
    }

    /// Gives a bot's thread a message. A busy one gets to it after what it does now.
    pub(crate) async fn start_turn(&self, thread: &str, bot: &Bot, text: &str, message: &str) -> Result<()> {
        // A thread that has talked keeps its command-line tool: a side thread of a bot that changed tools goes on
        // with the one it had.
        let mut selection = bot.selection();
        if let Some(t) = self.thread(thread).await?
            && t.latest_turn.is_some()
        {
            let theirs = serde_json::to_value(&t.model_selection).unwrap_or_default();
            if theirs["provider"] != selection["provider"] {
                selection = theirs
            }
        }
        self.dispatch(json!({
            "type": "thread.turn.start", "threadId": thread,
            "message": {"messageId": message, "role": "user", "text": text, "attachments": []},
            "modelSelection": selection, "providerOptions": self.0.provider_options, "assistantDeliveryMode": "streaming", "dispatchMode": "queue",
            "runtimeMode": bot.access.mode(), "interactionMode": "default"
        }))
        .await
    }

    pub(crate) async fn interrupt(&self, thread: &str) -> Result<()> {
        self.dispatch(json!({"type": "thread.turn.interrupt", "threadId": thread, "turnId": null})).await
    }

    /// Sends again the message that started a turn that broke off: the user's, with its files, or a routine's run.
    pub async fn retry(&self, bot: &str, turn: &str) -> Result<Value> {
        let all = self.messages(bot).await?;
        let broke = all.iter().position(|m| m.turn_id == turn && m.author == "assistant").ok_or(Error::Gone("This reply"))?;
        let asked = all[..broke].iter().rev().find(|m| m.author == "user" || m.item_type == "routine-run-event").ok_or(Error::Gone("This message"))?;
        // As it was sent, with the lines that name its files, which the page leaves out.
        let mut raw = None;
        for id in self.0.store.threads(bot)? {
            if let Some(t) = self.thread(&id).await? {
                raw = raw.or_else(|| t.messages.iter().find(|m| m.id.as_str() == asked.id).map(|m| m.text.clone()));
            }
        }
        let message = new_id();
        if asked.item_type == "routine-run-event" {
            self.0.store.copy_run(&asked.id, &message)?;
        }
        self.send_as(bot, &raw.unwrap_or_else(|| asked.text.clone()), message).await
    }

    pub async fn stop(&self, bot: &str, turn: Option<&str>) -> Result<()> {
        self.dispatch(json!({"type": "thread.turn.interrupt", "threadId": self.talking(bot)?, "turnId": turn})).await
    }

    /// Starts the bot's chat afresh. What was said stays on the page, and what it remembers stays with it.
    pub async fn clear(&self, id: &str) -> Result<()> {
        if self.live().turns.contains_key(id) {
            return Err(Error::Busy("The bot is still at work."));
        }
        let (bot, old) = (self.bot(id)?, self.talking(id)?);
        let thread = self.new_thread(&bot).await?;
        self.0.store.add_thread(id, &thread)?;
        self.dispatch(json!({"type": "thread.session.stop", "threadId": old})).await
    }

    /// The threads that are busy now, with whose they are: each busy bot's chat, and its parts in groups.
    async fn busy(&self) -> Result<Vec<(String, OrchestrationThread)>> {
        let (chats, groups): (Vec<String>, Vec<(String, String)>) = {
            let live = self.live();
            (live.turns.keys().cloned().collect(), live.thread_turns.iter().map(|(thread, (bot, _))| (bot.clone(), thread.clone())).collect())
        };
        let mut all = vec![];
        for bot in chats {
            all.extend(self.current(&bot).await?.map(|t| (bot, t)));
        }
        for (bot, thread) in groups {
            all.extend(self.thread(&thread).await?.map(|t| (bot, t)));
        }
        Ok(all)
    }

    async fn waiting(&self, request: &str) -> Result<(String, Waiting)> {
        for (bot, thread) in self.busy().await? {
            if let Some(w) = conversation::all_waiting(&bot, &thread).into_iter().find(|w| w.request == request) {
                return Ok((thread.id.to_string(), w));
            }
        }
        Err(Error::Gone("This question"))
    }

    pub async fn decide(&self, request: &str, accept: bool) -> Result<()> {
        let (thread, w) = self.waiting(request).await?;
        let decision = if accept { "accept" } else { "decline" };
        self.dispatch(json!({
            "type": "thread.approval.respond", "threadId": thread, "requestId": request, "lifecycleGeneration": w.generation, "decision": decision
        }))
        .await
    }

    pub async fn answer(&self, request: &str, answers: BTreeMap<String, Vec<String>>) -> Result<()> {
        let (thread, w) = self.waiting(request).await?;
        let answers: BTreeMap<_, _> = answers.into_iter().map(|(id, mut all)| {
            let answer = if all.len() == 1 { ProviderUserInputAnswer::Text(all.remove(0)) } else { ProviderUserInputAnswer::Many(all) };
            (id, answer)
        }).collect();
        self.dispatch(json!({
            "type": "thread.user-input.respond", "threadId": thread, "requestId": request, "lifecycleGeneration": w.generation, "answers": answers
        }))
        .await
    }

    // Routines.

    fn routines_changed(&self, bot: &str) {
        self.0.routines.notify_one();
        self.tell(json!({"type": "routines-changed", "agentId": bot}))
    }

    /// `bot` is the routine's owner: a bot, or a group.
    pub fn add_routine(&self, bot: &str, name: &str, instruction: &str, active: bool, timezone: &str, schedule: Schedule) -> Result<Routine> {
        if self.bot(bot).is_err() {
            self.0.store.group(bot)?;
        }
        let routine = self.0.store.add_routine(bot, name, instruction, active, timezone, schedule)?;
        self.routines_changed(bot);
        Ok(routine)
    }

    pub fn change_routine(&self, bot: &str, id: &str, change: RoutineChange) -> Result<Routine> {
        let routine = self.0.store.change_routine(bot, id, change)?;
        self.routines_changed(bot);
        Ok(routine)
    }

    pub fn remove_routine(&self, bot: &str, id: &str) -> Result<()> {
        self.0.store.remove_routine(bot, id)?;
        self.routines_changed(bot);
        Ok(())
    }

    /// Runs a routine now, outside its schedule.
    pub async fn try_routine(&self, bot: &str, id: &str) -> Result<()> {
        self.start_routine(&self.0.store.routine(bot, id)?).await
    }

    /// Gives the bot what the routine says to do, as a message in its chat that shows as the routine's run.
    pub(crate) async fn start_routine(&self, routine: &Routine) -> Result<()> {
        let text = format!("[Routine \"{}\", run by itself] {}", routine.name, routine.instruction);
        // A group's goes to the group, to its lead.
        if let Some(group) = &routine.group {
            return self.say_in_group(group, &text, None).await;
        }
        let message = new_id();
        self.0.store.add_run(&message, routine)?;
        self.send_as(&routine.bot, &text, message).await?;
        Ok(())
    }

    // What has been read.

    pub async fn unread(&self) -> Result<Value> {
        let mut all = serde_json::Map::new();
        for bot in self.bots()? {
            let read = self.0.store.read_at(&bot.id)?;
            let new = self.messages(&bot.id).await?.iter().filter(|m| m.author == "assistant" && m.created_at > read).count();
            all.insert(bot.id, json!({"unreadCount": new}));
        }
        Ok(Value::Object(all))
    }

    pub async fn read(&self, bot: &str, through: &str) -> Result<()> {
        let all = self.messages(bot).await?;
        let last = all.iter().find(|m| m.id == through).ok_or(Error::Gone("This message"))?;
        self.0.store.set_read(bot, &last.created_at)
    }

    // What bots are told.

    pub fn shared(&self) -> Result<SharedInstructions> {
        self.0.store.setting(SHARED)
    }

    pub async fn set_shared(&self, shared: &SharedInstructions) -> Result<()> {
        self.0.store.set_setting(SHARED, shared)?;
        for bot in self.bots()? {
            self.retell(&bot.id).await?
        }
        Ok(())
    }

    /// Has a bot read its instructions again. They are given when its tool starts, so that is stopped, once it is
    /// idle, and the next message starts it where it was.
    pub async fn retell(&self, bot: &str) -> Result<()> {
        {
            let mut live = self.live();
            if live.turns.contains_key(bot) {
                live.stale.insert(bot.into());
                return Ok(());
            }
        }
        self.dispatch(json!({"type": "thread.session.stop", "threadId": self.talking(bot)?})).await?;
        // Its groups and side threads too: each starts again with what it is told now, after its turn if it has one.
        for thread in self.0.store.other_threads(bot)? {
            let busy = {
                let mut live = self.live();
                let busy = live.thread_turns.contains_key(&thread);
                if busy {
                    live.stale_threads.insert(thread.clone());
                }
                busy
            };
            if !busy {
                self.dispatch(json!({"type": "thread.session.stop", "threadId": thread})).await.ok();
            }
        }
        Ok(())
    }

    pub async fn models(&self) -> Value {
        providers::models(&self.0.chat.providers().await)
    }

    // For the relay.

    /// Notes a bot's turn in a group, and gives back the one before.
    pub(crate) fn forget_thread_turn(&self, thread: &str) {
        let mut live = self.live();
        live.thread_turns.remove(thread);
        live.stale_threads.remove(thread);
    }

    pub(crate) fn set_thread_turn(&self, thread: &str, bot: &str, turn: Option<String>) -> Option<String> {
        let mut live = self.live();
        let before = match turn {
            Some(turn) => live.thread_turns.insert(thread.into(), (bot.into(), turn)),
            None => live.thread_turns.remove(thread),
        };
        if before.is_some() && !live.thread_turns.contains_key(thread) && live.stale_threads.remove(thread) {
            let (host, thread) = (self.clone(), thread.to_owned());
            tokio::spawn(async move { host.dispatch(json!({"type": "thread.session.stop", "threadId": thread})).await.ok() });
        }
        before.map(|(_, turn)| turn)
    }

    pub(crate) fn set_turn(&self, bot: &str, turn: Option<String>) -> Option<String> {
        let mut live = self.live();
        match turn {
            Some(turn) => live.turns.insert(bot.into(), turn),
            None => live.turns.remove(bot),
        }
    }

    pub(crate) async fn turn_ended(&self, bot: &str) -> Result<()> {
        if let Some(last) = self.messages(bot).await?.iter().rev().find(|m| m.author == "assistant" && !m.text.is_empty()) {
            let line: String = last.text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
            self.0.store.set_preview(bot, &line)?;
            self.tell_bots()?
        }
        let stale = self.live().stale.remove(bot);
        if stale { self.retell(bot).await } else { Ok(()) }
    }
}

/// What a bot is told when its tool starts, for the gateway.
pub(crate) fn told(store: &Store, folders: &std::path::Path, bot: &str) -> Result<String> {
    let shared: SharedInstructions = store.setting(SHARED)?;
    Ok(instructions::compose(&store.bot(bot, folders)?, &store.memories(bot)?, &shared))
}

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Self::Internal(anyhow!(e))
    }
}
