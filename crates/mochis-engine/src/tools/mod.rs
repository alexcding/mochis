//! The tools every bot has besides its command-line tool's own. Each thread gets a key, which says whose it is, so a
//! bot can only reach what is its own.
mod mcp;
mod memory;

use crate::model::new_id;
use crate::store::Store;
use cascade_chat::contracts::{base::ThreadId, orchestration::ProviderKind};
use cascade_chat::{AgentGateway, GatewayConnection};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use tokio::sync::broadcast;

pub use mcp::router;

/// The name the bots' tools see. Claude calls one `mcp__mochis__remember`.
const NAME: &str = "mochis";

pub struct Gateway {
    store: Arc<Store>,
    folders: PathBuf,
    events: broadcast::Sender<Value>,
    pub url: String,
    /// The threads, by their keys.
    keys: Mutex<HashMap<String, ThreadId>>,
    pub apps: Arc<crate::apps::Apps>,
}

/// One tool: what the bot reads about it, and what it does.
struct Tool {
    name: &'static str,
    about: &'static str,
    input: fn() -> Value,
    run: fn(&Gateway, bot: &str, input: &Value) -> crate::Result<String>,
}

const TOOLS: &[&[Tool]] = &[memory::TOOLS];

impl Gateway {
    pub fn new(store: Arc<Store>, folders: PathBuf, events: broadcast::Sender<Value>, url: String) -> Self {
        let apps = Arc::new(crate::apps::Apps::new(store.clone()));
        Self { store, folders, events, url, keys: Mutex::default(), apps }
    }

    fn keys(&self) -> MutexGuard<'_, HashMap<String, ThreadId>> {
        self.keys.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The bot whose key this is.
    fn caller(&self, key: &str) -> Option<String> {
        let thread = self.keys().get(key)?.clone();
        self.store.bot_of(thread.as_str()).ok()?
    }

    fn tools() -> impl Iterator<Item = &'static Tool> {
        TOOLS.iter().copied().flatten()
    }

    fn tell(&self, event: Value) {
        self.events.send(event).ok();
    }
}

impl AgentGateway for Gateway {
    fn connection(&self, thread: &ThreadId, _: ProviderKind) -> Option<GatewayConnection> {
        let mut keys = self.keys();
        // A new key for each start, and the old one ends with it.
        keys.retain(|_, of| of != thread);
        let key = new_id();
        keys.insert(key.clone(), thread.clone());
        // Mochis's own tools change only the bot's own notes, and the browser's reading ones only look at pages. What
        // clicks or types on a page, where the bots may be signed in, and the user's apps, ask as the bot's limits say.
        let allowed_tools = Self::tools().map(|t| t.name).chain(crate::browser::tools::READING.iter().copied()).map(str::to_owned).collect();
        Some(GatewayConnection { name: NAME.into(), url: self.url.clone(), bearer_token: key, allowed_tools })
    }

    fn instructions(&self, thread: &ThreadId) -> Option<String> {
        let bot = self.store.bot_of(thread.as_str()).ok()??;
        let mut told = crate::host::told(&self.store, &self.folders, &bot).inspect_err(|e| tracing::error!("{bot} isn't told who it is: {e}")).ok()?;
        if let Ok(Some((group, _))) = self.store.group_of(thread.as_str())
            && let (Ok(group), Ok(bots)) = (self.store.group(&group), self.store.bots(&self.folders))
        {
            told.push_str(&crate::instructions::in_group(&group, &bots, &bot));
        }
        Some(told)
    }

    fn release(&self, thread: &ThreadId) {
        self.keys().retain(|_, of| of != thread)
    }
}

fn text_input(properties: Value, required: &[&str]) -> Value {
    json!({"type": "object", "properties": properties, "required": required, "additionalProperties": false})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_tools_that_change_nothing_outside_skip_asking() {
        let gateway = Gateway::new(Arc::new(Store::in_memory().unwrap()), PathBuf::new(), broadcast::channel(1).0, String::new());
        let allowed = gateway.connection(&ThreadId::new("t"), ProviderKind::ClaudeAgent).unwrap().allowed_tools;
        assert!(allowed.iter().any(|t| t == "remember") && allowed.iter().any(|t| t == "browser_look"), "{allowed:?}");
        for asks in ["browser_click", "browser_type", "browser_press"] {
            assert!(!allowed.iter().any(|t| t == asks), "{asks} acts on signed-in pages");
        }
    }
}
