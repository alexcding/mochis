use crate::host::NewBot;
use crate::model::{Access, Bot, Memory};
use crate::store::Change;
use crate::{Host, Result, providers};
use axum::extract::{Path, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/agents", get(list).post(add))
        .route("/v1/agents/models", get(async |State(host): State<Host>| Json(host.models().await)))
        .route("/v1/agents/status", get(async || Json(providers::status().await)))
        .route("/v1/agents/usage", get(async |State(host): State<Host>| Json(host.usage())))
        .route("/v1/agents/{bot}", patch(change).delete(remove))
        .route("/v1/agents/{bot}/duplicate", post(duplicate))
        .route("/v1/agents/{bot}/memories", get(memories).post(remember))
        .route("/v1/agents/{bot}/memories/{memory}", patch(correct).delete(forget))
        .route("/v1/admin/agents/settings", post(access))
        .route("/v1/admin/agents/settings/update", post(set_access))
}

async fn list(State(host): State<Host>) -> Result<Json<Vec<Bot>>> {
    Ok(Json(host.bots()?))
}

async fn add(State(host): State<Host>, Json(new): Json<NewBot>) -> Result<Json<Bot>> {
    Ok(Json(host.add_bot(new).await?))
}

async fn change(State(host): State<Host>, Path(bot): Path<String>, Json(change): Json<Change>) -> Result<Json<Bot>> {
    Ok(Json(host.change_bot(&bot, change).await?))
}

async fn remove(State(host): State<Host>, Path(bot): Path<String>) -> Result<()> {
    host.remove_bot(&bot).await
}

async fn duplicate(State(host): State<Host>, Path(bot): Path<String>) -> Result<Json<Bot>> {
    Ok(Json(host.copy_bot(&bot).await?))
}

#[derive(Deserialize)]
struct Words {
    text: String,
}

async fn memories(State(host): State<Host>, Path(bot): Path<String>) -> Result<Json<Vec<Memory>>> {
    Ok(Json(host.store().memories(&bot)?))
}

async fn remember(State(host): State<Host>, Path(bot): Path<String>, Json(words): Json<Words>) -> Result<Json<Memory>> {
    host.bot(&bot)?;
    let memory = host.store().remember(&bot, &words.text, "user")?;
    learned(&host, &bot).await?;
    Ok(Json(memory))
}

async fn correct(State(host): State<Host>, Path((bot, memory)): Path<(String, String)>, Json(words): Json<Words>) -> Result<()> {
    host.store().change_memory(&bot, &memory, &words.text)?;
    learned(&host, &bot).await
}

async fn forget(State(host): State<Host>, Path((bot, memory)): Path<(String, String)>) -> Result<()> {
    host.store().forget(&bot, &memory)?;
    learned(&host, &bot).await
}

/// The user changed what a bot remembers, so the bot has to hear of it.
async fn learned(host: &Host, bot: &str) -> Result<()> {
    host.tell(json!({"type": "memories-changed", "agentId": bot}));
    host.retell(bot).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits {
    agent_id: String,
    #[serde(flatten)]
    access: Access,
}

fn shown(access: &Access) -> Json<Value> {
    Json(json!({"access": access.access, "autoApprove": access.auto_approve, "autoApproveLocked": false}))
}

async fn access(State(host): State<Host>, Json(of): Json<Limits>) -> Result<Json<Value>> {
    Ok(shown(&host.bot(&of.agent_id)?.access))
}

async fn set_access(State(host): State<Host>, Json(new): Json<Limits>) -> Result<Json<Value>> {
    Ok(shown(&host.set_access(&new.agent_id, &new.access)?))
}
