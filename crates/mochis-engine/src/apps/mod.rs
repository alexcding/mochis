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
    /// Apps that couldn't be reached lately, by id: they are tried again after a while, not by each bot that starts.
    failed: std::sync::Mutex<HashMap<String, std::time::Instant>>,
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

/// The longest name of a tool the bots see. Claude puts `mcp__mochis__` in front, and model APIs take 64 characters.
const LONGEST: usize = 50;
/// How long an app that couldn't be reached is left alone, and how long one is waited for.
const RETRY: std::time::Duration = std::time::Duration::from_secs(30);
const WAIT: std::time::Duration = std::time::Duration::from_secs(10);

fn clean(s: &str, most: usize) -> String {
    let cleaned: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '_' }).take(most).collect();
    cleaned.trim_matches('_').to_owned()
}

/// Each app's prefix for its tools: its name, made plain. One whose name leaves nothing, or the same as one before
/// it, gets its id's start too, so that each is its own.
fn prefixes(configs: &[Value]) -> Vec<String> {
    let mut all: Vec<String> = vec![];
    for c in configs {
        let name = clean(c["name"].as_str().unwrap_or_default(), 16);
        let id: String = c["id"].as_str().unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).take(6).collect::<String>().to_lowercase();
        let own = if name.is_empty() { format!("app_{id}") } else if all.contains(&name) { format!("{name}_{id}") } else { name };
        all.push(own)
    }
    all
}

/// A tool's name as the bots see it: its app's prefix, then the tool's own, cut to fit with a mark of the whole.
fn exposed(prefix: &str, tool: &str) -> String {
    let whole = format!("{prefix}_{}", clean(tool, 200));
    if whole.len() <= LONGEST {
        return whole;
    }
    let mark = format!("{:08x}", whole.bytes().fold(0x811c9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x01000193)));
    format!("{}_{mark}", &whole[..LONGEST - mark.len() - 1])
}

/// The tools of the apps that were reached, as the bots see them.
fn named_tools(configs: &[Value], found: &[(usize, Arc<Live>)]) -> Vec<Value> {
    let prefixes = prefixes(configs);
    let mut all = vec![];
    for (at, live) in found {
        let name = configs[*at]["name"].as_str().unwrap_or("app");
        all.extend(live.tools.iter().map(|t| {
            let mut t = t.clone();
            t["name"] = json!(exposed(&prefixes[*at], t["name"].as_str().unwrap_or_default()));
            t["description"] = json!(format!("{name}: {}", t["description"].as_str().unwrap_or_default()));
            t
        }))
    }
    all
}

impl Apps {
    pub fn new(store: Arc<Store>) -> Self {
        let http = reqwest::Client::builder().user_agent("Mochis").timeout(std::time::Duration::from_secs(150)).build().unwrap_or_default();
        Self { store, http, live: Mutex::default(), failed: Default::default(), sign_ins: Default::default() }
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

    /// Every app's tools, as the bots see them. The apps are reached at once, each for a short while, and one
    /// that can't be is left out, and not tried again for a while: a bot's tools don't wait on it.
    pub async fn tools(self: &Arc<Self>) -> Vec<Value> {
        let configs = self.used();
        let mut reaching = tokio::task::JoinSet::new();
        for (at, config) in configs.iter().cloned().enumerate() {
            let id = config["id"].as_str().unwrap_or_default().to_owned();
            if self.failed.lock().unwrap().get(&id).is_some_and(|when| when.elapsed() < RETRY) {
                continue;
            }
            let apps = self.clone();
            reaching.spawn(async move {
                let found = tokio::time::timeout(WAIT, apps.connected(&config)).await.map_err(|_| anyhow::anyhow!("it didn't answer in time")).flatten();
                if found.is_err() {
                    apps.failed.lock().unwrap().insert(id, std::time::Instant::now());
                }
                (at, found)
            });
        }
        let mut found: Vec<(usize, Arc<Live>)> = vec![];
        while let Some(done) = reaching.join_next().await {
            let Ok((at, done)) = done else { continue };
            match done {
                Ok(live) => found.push((at, live)),
                Err(e) => tracing::info!("the app {} isn't there: {e:#}", configs[at]["name"].as_str().unwrap_or("app")),
            }
        }
        found.sort_by_key(|(at, _)| *at);
        named_tools(&configs, &found)
    }

    /// Passes a bot's call on to its app. None when no app has this tool. Only the app whose prefix the tool
    /// carries is reached.
    pub async fn call(&self, tool: &str, arguments: &Value) -> Option<anyhow::Result<Value>> {
        let configs = self.used();
        let prefixes = prefixes(&configs);
        // The longest that fits, as one app's prefix can start another's.
        let at = (0..configs.len()).filter(|at| tool.strip_prefix(prefixes[*at].as_str()).is_some_and(|rest| rest.starts_with('_'))).max_by_key(|at| prefixes[*at].len())?;
        let config = configs[at].clone();
        {
            let id = config["id"].as_str().unwrap_or_default();
            let Ok(mut live) = self.connected(&config).await else { return None };
            let theirs = live.tools.iter().filter_map(|t| t["name"].as_str()).find(|t| exposed(&prefixes[at], t) == tool).map(str::to_owned)?;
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
            Some(called)
        }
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
        let named = |names: &[&str]| prefixes(&names.iter().enumerate().map(|(at, n)| json!({"name": n, "id": format!("id{at}xyz")})).collect::<Vec<_>>());
        assert_eq!(named(&["Notion", "My Pears!"]), ["notion", "my_pears"]);
        assert_eq!(named(&["日历", "邮件", "Mail", "Mail"]), ["app_id0xyz", "app_id1xyz", "mail", "mail_id3xyz"], "each is its own");
        assert_eq!(exposed("notion", "count.all"), "notion_count_all");
        let long = exposed("my_pears_and_mor", &"a".repeat(80));
        assert!(long.len() <= LONGEST && long != exposed("my_pears_and_mor", &"a".repeat(81)), "{long}");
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
        let apps = Arc::new(Apps::new(Arc::new(Store::in_memory().unwrap())));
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
    async fn an_app_that_never_answers_holds_up_nothing_for_long() {
        let apps = Arc::new(Apps::new(Arc::new(Store::in_memory().unwrap())));
        let answers = r#"while read -r line; do
            id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
            case "$line" in
              *initialize*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}\n' "$id" ;;
              *tools/list*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"look","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
            esac
          done"#;
        apps.save(json!({"name": "Mute", "command": "/bin/sleep", "args": ["100"], "url": ""})).await.unwrap();
        apps.save(json!({"name": "Eyes", "command": "/bin/sh", "args": ["-c", answers], "url": ""})).await.unwrap();
        let start = std::time::Instant::now();
        let names: Vec<Value> = apps.tools().await.into_iter().map(|t| t["name"].clone()).collect();
        assert_eq!(names, [json!("eyes_look")]);
        assert!(start.elapsed() < WAIT + std::time::Duration::from_secs(2), "{:?}", start.elapsed());
        let again = std::time::Instant::now();
        apps.tools().await;
        assert!(again.elapsed() < std::time::Duration::from_secs(1), "the one that didn't answer is left alone a while");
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
