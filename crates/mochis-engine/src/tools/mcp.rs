//! MCP over HTTP: one JSON-RPC message to a request, answered at once. There are no streams and no sessions, as every
//! tool answers right away. The protocol part follows Cascade's gateway.
use super::{Gateway, NAME};
use crate::Host;
use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use serde_json::{Value, json};

/// The versions of the protocol this speaks, newest first.
const VERSIONS: [&str; 3] = ["2025-06-18", "2025-03-26", "2024-11-05"];

pub fn router() -> Router<Host> {
    Router::new().route("/mcp", post(take))
}

async fn take(State(host): State<Host>, headers: HeaderMap, Json(message): Json<Value>) -> Response {
    let key = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    let Some(bot) = key.and_then(|k| host.gateway().caller(k)) else { return StatusCode::UNAUTHORIZED.into_response() };
    if let Some(answer) = for_browser(&host, &bot, &message).await {
        return Json(answer).into_response();
    }
    if let Some(answer) = for_apps(host.gateway(), &message).await {
        return Json(answer).into_response();
    }
    match answer(host.gateway(), &bot, &message) {
        Some(answer) => Json(answer).into_response(),
        None => StatusCode::ACCEPTED.into_response(),
    }
}

/// The bot's own browser. Its tools join the list in `for_apps`.
async fn for_browser(host: &Host, bot: &str, message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    let name = message["params"]["name"].as_str().filter(|n| message["method"] == "tools/call" && crate::browser::tools::names().any(|t| t == *n))?;
    let (text, failed) = match crate::browser::tools::run(host.browser(), bot, name, &message["params"]["arguments"]).await {
        Ok(text) => (text, false),
        Err(e) => (format!("{e:#}"), true),
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": failed}}))
}

/// The user's apps' part: their tools join the list, and a call to one is passed on.
async fn for_apps(gateway: &Gateway, message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    match message["method"].as_str()? {
        "tools/list" => {
            let mut list = answer(gateway, "", message)?;
            list["result"]["tools"].as_array_mut()?.extend(crate::browser::tools::list());
            let apps = gateway.apps.tools().await;
            list["result"]["tools"].as_array_mut()?.extend(apps);
            Some(list)
        }
        "tools/call" if !Gateway::tools().any(|t| message["params"]["name"] == t.name) => {
            let name = message["params"]["name"].as_str()?;
            let result = match gateway.apps.call(name, &message["params"]["arguments"]).await {
                Some(Ok(result)) => result,
                Some(Err(e)) => json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true}),
                None => return None,
            };
            Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
        }
        _ => None,
    }
}

/// Answers one message. A notification has no id and needs no answer.
fn answer(gateway: &Gateway, bot: &str, message: &Value) -> Option<Value> {
    let id = message.get("id").filter(|id| !id.is_null())?;
    let params = &message["params"];
    let result = match message["method"].as_str()? {
        "initialize" => {
            let asked = params["protocolVersion"].as_str().filter(|v| VERSIONS.contains(v)).unwrap_or(VERSIONS[0]);
            let server = json!({"name": NAME, "version": env!("CARGO_PKG_VERSION")});
            Ok(json!({"protocolVersion": asked, "capabilities": {"tools": {}}, "serverInfo": server}))
        }
        "ping" => Ok(json!({})),
        "tools/list" => {
            // They change only Mochis's own notes, which is what a tool that asks first wants to know.
            let hints = json!({"readOnlyHint": false, "destructiveHint": false, "openWorldHint": false});
            let list = |t: &super::Tool| json!({"name": t.name, "description": t.about, "inputSchema": (t.input)(), "annotations": hints});
            Ok(json!({"tools": Gateway::tools().map(list).collect::<Vec<_>>()}))
        }
        "tools/call" => match Gateway::tools().find(|t| params["name"] == t.name) {
            Some(tool) => {
                let (text, failed) = match (tool.run)(gateway, bot, &params["arguments"]) {
                    Ok(text) => (text, false),
                    Err(e) => (e.to_string(), true),
                };
                Ok(json!({"content": [{"type": "text", "text": text}], "isError": failed}))
            }
            None => Err((-32602, "There is no such tool.")),
        },
        _ => Err((-32601, "This server doesn't do that.")),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err((code, why)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}}),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Access, Bot, Provider, now};
    use crate::store::Store;
    use cascade_chat::AgentGateway;
    use cascade_chat::contracts::{base::ThreadId, orchestration::ProviderKind};
    use std::sync::Arc;

    fn gateway() -> Gateway {
        let store = Store::in_memory().unwrap();
        for id in ["a", "b"] {
            let bot = Bot {
                id: id.into(),
                name: id.into(),
                title: String::new(),
                description: String::new(),
                provider: Provider::Claude,
                model: "haiku".into(),
                reasoning_effort: String::new(),
                avatar_seed: String::new(),
                workspace_path: String::new(),
                preview: String::new(),
                created_at: now(),
                updated_at: now(),
                access: Access::default(),
            };
            store.add_bot(&bot, &format!("t{id}")).unwrap();
        }
        Gateway::new(Arc::new(store), "/bots".into(), tokio::sync::broadcast::channel(8).0, "http://x/mcp".into())
    }

    fn call(g: &Gateway, bot: &str, name: &str, arguments: Value) -> (String, bool) {
        let message = json!({"id": 1, "method": "tools/call", "params": {"name": name, "arguments": arguments}});
        let result = answer(g, bot, &message).unwrap()["result"].take();
        (result["content"][0]["text"].as_str().unwrap().into(), result["isError"] == true)
    }

    #[test]
    fn a_bot_remembers_corrects_and_forgets_only_for_itself() {
        let g = gateway();
        assert!(!call(&g, "a", "remember", json!({"text": "Likes tea"})).1);
        let id = g.store.memories("a").unwrap()[0].id.clone();
        assert!(call(&g, "b", "forget", json!({"id": id})).1);
        assert!(!call(&g, "a", "remember", json!({"text": "Likes coffee", "replaces": id})).1);
        assert!(call(&g, "a", "recall", json!({"words": "coffee"})).0.contains("Likes coffee"));
        assert!(call(&g, "a", "remember", json!({})).1);
        call(&g, "a", "forget", json!({"id": id}));
        assert!(g.store.memories("a").unwrap().is_empty());
    }

    #[test]
    fn a_key_says_whose_it_is_until_the_next_start() {
        let (g, thread) = (gateway(), ThreadId::new("ta"));
        let first = g.connection(&thread, ProviderKind::ClaudeAgent).unwrap().bearer_token;
        assert_eq!(g.caller(&first).as_deref(), Some("a"));
        let second = g.connection(&thread, ProviderKind::ClaudeAgent).unwrap().bearer_token;
        assert!(g.caller(&first).is_none() && g.caller(&second).is_some());
        g.release(&thread);
        assert!(g.caller(&second).is_none() && g.caller("").is_none());
        assert!(g.instructions(&thread).unwrap().contains("You are a, the user's mochi"));
    }

    #[test]
    fn it_speaks_the_protocol() {
        let g = gateway();
        let ask = |method: &str| answer(&g, "a", &json!({"id": 1, "method": method, "params": {"protocolVersion": "2025-03-26"}}));
        assert_eq!(ask("initialize").unwrap()["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(ask("tools/list").unwrap()["result"]["tools"].as_array().unwrap().len(), 3);
        assert_eq!(ask("nonsense").unwrap()["error"]["code"], -32601);
        assert!(answer(&g, "a", &json!({"method": "notifications/initialized"})).is_none());
    }
}
