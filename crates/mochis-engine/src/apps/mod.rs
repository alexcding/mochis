//! The apps the user gave the bots: MCP servers on this Mac or on the web. The bots reach them through Mochis's own
//! tools, which pass each call on, so that sign-ins stay with the engine and every bot gets the same apps.
mod client;
pub mod oauth;

use crate::store::Store;
use crate::model::new_id;
use crate::{Error, Result};
use client::{Client, Failed, NeedsSignIn, SessionGone};
use oauth::Token;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::Mutex;

const SERVERS: &str = "apps";
const SIGN_INS: &str = "app-sign-ins";

struct Live {
    client: Client,
    tools: Vec<Value>,
}

pub struct Apps {
    store: Arc<Store>,
    pub http: reqwest::Client,
    live: Mutex<HashMap<String, Arc<Live>>>,
    /// The sign-ins under way, and how the last one of each app ended, by the app's address.
    pub sign_ins: std::sync::Mutex<HashMap<String, SignIn>>,
}

#[derive(Clone, Debug, Default)]
pub struct SignIn {
    pub pending: Option<oauth::Pending>,
    /// The bots' browser's tab that shows the sign-in page.
    pub tab: Option<String>,
    pub result: Option<Value>,
}

/// A tool's name as the bots see it: the app's, then the tool's.
fn exposed(app: &str, tool: &str) -> String {
    let clean = |s: &str, most: usize| s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '_' }).take(most).collect::<String>();
    format!("{}_{}", clean(app, 16).trim_matches('_'), clean(tool, 40))
}

impl Apps {
    pub fn new(store: Arc<Store>) -> Self {
        let http = reqwest::Client::builder().user_agent("Mochis").timeout(std::time::Duration::from_secs(150)).build().unwrap_or_default();
        Self { store, http, live: Mutex::default(), sign_ins: Default::default() }
    }

    pub fn list(&self) -> Result<Vec<Value>> {
        self.store.setting(SERVERS)
    }

    /// Adds an app, or changes the one with the same address or program.
    pub async fn save(&self, mut config: Value) -> Result<Value> {
        let filled = |key: &str| config[key].as_str().is_some_and(|v| !v.trim().is_empty());
        let on_web = filled("url");
        if !on_web && !filled("command") {
            return Err(Error::Invalid("An app needs an address or a program.".into()));
        }
        let mut all = self.list()?;
        // The app it names, or else the one at the same address, or with the same program and arguments.
        let named = config["id"].as_str().filter(|id| !id.is_empty() && all.iter().any(|c| c["id"] == *id)).map(str::to_owned);
        let same = |c: &Value| if on_web { c["url"] == config["url"] } else { c["url"].as_str().is_none_or(str::is_empty) && c["command"] == config["command"] && c["args"] == config["args"] };
        let id = named.or_else(|| all.iter().find(|c| same(c)).and_then(|c| c["id"].as_str().map(str::to_owned))).unwrap_or_else(new_id);
        config["id"] = json!(id);
        if config["name"].as_str().is_none_or(str::is_empty) {
            config["name"] = json!(config["url"].as_str().filter(|u| !u.is_empty()).or(config["command"].as_str()).unwrap_or("app").rsplit('/').find(|p| !p.is_empty()).unwrap_or("app"));
        }
        all.retain(|c| c["id"] != id.as_str());
        all.push(config.clone());
        self.store.set_setting(SERVERS, &all)?;
        self.forget(&id).await;
        Ok(config)
    }

    pub async fn remove(&self, id: &str) -> Result<()> {
        let mut all = self.list()?;
        let before = all.len();
        all.retain(|c| c["id"] != id);
        if all.len() == before {
            return Err(Error::Gone("This app"));
        }
        self.store.set_setting(SERVERS, &all)?;
        self.forget(id).await;
        Ok(())
    }

    async fn forget(&self, id: &str) {
        if let Some(live) = self.live.lock().await.remove(id) {
            live.client.stop().await
        }
    }

    pub async fn forget_url(&self, url: &str) {
        for c in self.list().unwrap_or_default().iter().filter(|c| c["url"] == url) {
            self.forget(c["id"].as_str().unwrap_or_default()).await
        }
    }

    pub fn keep_sign_in(&self, url: &str, token: &Token) -> Result<()> {
        let mut all: HashMap<String, Token> = self.store.setting(SIGN_INS)?;
        all.insert(url.into(), token.clone());
        self.store.set_setting(SIGN_INS, &all)
    }

    /// The token for an app on the web, renewed first if it has run out.
    async fn token(&self, url: &str) -> Option<String> {
        let all: HashMap<String, Token> = self.store.setting(SIGN_INS).ok()?;
        let token = all.get(url)?;
        if !token.stale() {
            return Some(token.access.clone());
        }
        let fresh = oauth::renew(&self.http, token).await.inspect_err(|e| tracing::warn!("a sign-in to {url} wasn't renewed: {e:#}")).ok()?;
        self.keep_sign_in(url, &fresh).ok()?;
        Some(fresh.access)
    }

    /// The apps the bots use: all but those the user turned off.
    fn used(&self) -> Vec<Value> {
        self.list().unwrap_or_default().into_iter().filter(|c| c["enabled"] != false).collect()
    }

    async fn connected(&self, config: &Value) -> anyhow::Result<Arc<Live>> {
        let id = config["id"].as_str().unwrap_or_default().to_owned();
        let known = self.live.lock().await.get(&id).cloned();
        if let Some(live) = known {
            if live.client.alive().await {
                return Ok(live);
            }
            // Its program ended: it starts again.
            self.forget(&id).await;
        }
        let token = match client::url(config) {
            Some(url) => self.token(url).await,
            None => None,
        };
        let client = tokio::time::timeout(std::time::Duration::from_secs(20), Client::connect(config, &self.http, token.as_deref())).await??;
        let tools = client.tools().await?;
        let live = Arc::new(Live { client, tools });
        self.live.lock().await.insert(id, live.clone());
        Ok(live)
    }

    /// Every app's tools, as the bots see them. An app that can't be reached is left out.
    pub async fn tools(&self) -> Vec<Value> {
        let mut all = vec![];
        for config in self.used() {
            let name = config["name"].as_str().unwrap_or("app");
            match self.connected(&config).await {
                Ok(live) => all.extend(live.tools.iter().map(|t| {
                    let mut t = t.clone();
                    t["name"] = json!(exposed(name, t["name"].as_str().unwrap_or_default()));
                    t["description"] = json!(format!("{name}: {}", t["description"].as_str().unwrap_or_default()));
                    t
                })),
                Err(e) => tracing::info!("the app {name} isn't there: {e:#}"),
            }
        }
        all
    }

    /// Passes a bot's call on to its app. None when no app has this tool.
    pub async fn call(&self, tool: &str, arguments: &Value) -> Option<anyhow::Result<Value>> {
        for config in self.used() {
            let (name, id) = (config["name"].as_str().unwrap_or("app"), config["id"].as_str().unwrap_or_default());
            let Ok(mut live) = self.connected(&config).await else { continue };
            let Some(theirs) = live.tools.iter().filter_map(|t| t["name"].as_str()).find(|t| exposed(name, t) == tool).map(str::to_owned) else { continue };
            let call = json!({"name": theirs, "arguments": arguments});
            let mut called = live.client.call("tools/call", call.clone()).await;
            // A sign-in that ran out, or a session the app forgot, turned the call down before it did anything: on a
            // new connection, with a renewed sign-in, it is tried once more.
            if called.as_ref().is_err_and(|e| e.is::<NeedsSignIn>() || e.is::<SessionGone>()) {
                self.forget(id).await;
                match self.connected(&config).await {
                    Ok(again) => {
                        live = again;
                        called = live.client.call("tools/call", call).await
                    }
                    Err(e) => called = Err(e),
                }
            }
            // Anything else but the app's own answer may have left the connection broken: the next call makes a new one.
            if called.as_ref().is_err_and(|e| !e.is::<Failed>()) {
                self.forget(id).await;
            }
            return Some(called);
        }
        None
    }

    pub async fn stop(&self) {
        for (_, live) in self.live.lock().await.drain() {
            live.client.stop().await
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_names_say_their_app() {
        assert_eq!(exposed("Notion", "search"), "notion_search");
        assert_eq!(exposed("My Pears!", "count.all"), "my_pears_count_all");
    }

    #[tokio::test]
    async fn an_app_is_kept_once_by_its_address() {
        let apps = Apps::new(Arc::new(Store::in_memory().unwrap()));
        let first = apps.save(json!({"url": "https://a.example/mcp", "name": "A"})).await.unwrap();
        let again = apps.save(json!({"url": "https://a.example/mcp", "name": "A2"})).await.unwrap();
        assert_eq!((first["id"].clone(), apps.list().unwrap().len()), (again["id"].clone(), 1));
        assert!(apps.save(json!({"name": "nothing"})).await.is_err());
        apps.remove(again["id"].as_str().unwrap()).await.unwrap();
        assert!(apps.list().unwrap().is_empty());
    }

    #[tokio::test]
    async fn an_app_that_ended_starts_again_and_one_turned_off_is_left_out() {
        let apps = Apps::new(Arc::new(Store::in_memory().unwrap()));
        let script = r#"while read -r line; do
            id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
            case "$line" in
              *initialize*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}\n' "$id" ;;
              *tools/list*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"once","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
              *tools/call*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[]}}\n' "$id"; exit 0 ;;
            esac
          done"#;
        let app = apps.save(json!({"name": "Once", "command": "/bin/sh", "args": ["-c", script], "url": "", "enabled": true})).await.unwrap();
        for _ in 0..2 {
            assert!(apps.call("once_once", &json!({})).await.unwrap().is_ok(), "it answers, and again after its program ended");
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        let mut off = app.clone();
        off["enabled"] = json!(false);
        apps.save(off).await.unwrap();
        assert!(apps.tools().await.is_empty());
        assert!(apps.call("once_once", &json!({})).await.is_none());
        apps.stop().await;
    }

    #[tokio::test]
    async fn programs_with_other_arguments_are_other_apps() {
        let apps = Apps::new(Arc::new(Store::in_memory().unwrap()));
        let app = |name: &str, args: &str| json!({"id": "", "name": name, "transport": "stdio", "command": "/bin/cat", "args": [args], "url": ""});
        let plums = apps.save(app("Plums", "--plums")).await.unwrap();
        apps.save(app("Quinces", "--quinces")).await.unwrap();
        assert_eq!(apps.list().unwrap().len(), 2);
        let mut renamed = plums.clone();
        (renamed["name"], renamed["args"]) = (json!("Plums 2"), json!(["--more"]));
        assert_eq!(apps.save(renamed).await.unwrap()["id"], plums["id"], "an app keeps its id when it changes");
        assert_eq!(apps.list().unwrap().len(), 2);
    }
}
