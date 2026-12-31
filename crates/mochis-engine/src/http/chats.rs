use crate::{Error, Host, Result};
use axum::extract::{Path, Query, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::BTreeMap;

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/agents/conversation-reads", get(async |State(host): State<Host>| Ok::<_, Error>(Json(host.unread().await?))))
        .route("/v1/agents/{bot}/conversation-page", get(page))
        .route("/v1/agents/{bot}/conversation/read", post(read))
        .route("/v1/agents/{bot}/messages", post(send))
        .route("/v1/attachments", post(upload).layer(axum::extract::DefaultBodyLimit::max(crate::attachments::LARGEST)))
        .route("/v1/agents/{bot}/queue", get(queue))
        .route("/v1/agents/{bot}/reactions", post(react))
        .route("/v1/agents/{bot}/interrupt", post(stop))
        .route("/v1/agents/{bot}/retry-turn", post(retry))
        .route("/v1/agent-context/clear", post(clear))
        .route("/v1/approvals/respond", post(decide))
        .route("/v1/prompts/respond", post(answer))
}

#[derive(Deserialize)]
struct Asked {
    before: Option<String>,
    limit: Option<usize>,
}

async fn page(State(host): State<Host>, Path(bot): Path<String>, Query(asked): Query<Asked>) -> Result<Json<Value>> {
    Ok(Json(host.page(&bot, asked.before.as_deref(), asked.limit.unwrap_or(50).min(200)).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Through {
    through_message_id: String,
}

async fn read(State(host): State<Host>, Path(bot): Path<String>, Json(read): Json<Through>) -> Result<()> {
    host.read(&bot, &read.through_message_id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[derive(Default)]
struct Draft {
    text: String,
    attachment_draft_ids: Vec<String>,
}

async fn send(State(host): State<Host>, Path(bot): Path<String>, Json(draft): Json<Draft>) -> Result<Json<Value>> {
    let folder = std::path::PathBuf::from(host.bot(&bot)?.workspace_path);
    let text = host.attach(&draft.text, &draft.attachment_draft_ids, &folder.join("Attachments"), Some(&folder))?;
    Ok(Json(host.send(&bot, &text).await?))
}

#[derive(Deserialize)]
struct Upload {
    name: String,
    #[serde(default)]
    mime: String,
}

async fn upload(State(host): State<Host>, axum::extract::Query(u): axum::extract::Query<Upload>, body: axum::body::Bytes) -> Result<Json<Value>> {
    Ok(Json(host.upload(&u.name, &u.mime, &body)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Reaction {
    message_id: String,
    emoji: Option<String>,
}

async fn react(State(host): State<Host>, Path(bot): Path<String>, Json(r): Json<Reaction>) -> Result<Json<Value>> {
    host.react(&bot, &r.message_id, r.emoji.as_deref()).await?;
    Ok(Json(json!({})))
}

/// A message to a busy bot is in the chat at once, so nothing waits outside it.
async fn queue(Path(bot): Path<String>) -> Json<Value> {
    Json(json!({"agentId": bot, "deliveries": []}))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    turn_id: String,
}

async fn stop(State(host): State<Host>, Path(bot): Path<String>, Json(turn): Json<Turn>) -> Result<()> {
    host.stop(&bot, Some(&turn.turn_id)).await
}

async fn retry(State(host): State<Host>, Path(bot): Path<String>, Json(turn): Json<Turn>) -> Result<Json<Value>> {
    Ok(Json(host.retry(&bot, &turn.turn_id).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Of {
    agent_id: String,
}

async fn clear(State(host): State<Host>, Json(of): Json<Of>) -> Result<()> {
    host.clear(&of.agent_id).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Decision {
    request_id: String,
    decision: String,
}

async fn decide(State(host): State<Host>, Json(d): Json<Decision>) -> Result<()> {
    host.decide(&d.request_id, d.decision == "accept").await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Answers {
    request_id: String,
    answers: BTreeMap<String, Vec<String>>,
}

async fn answer(State(host): State<Host>, Json(a): Json<Answers>) -> Result<()> {
    host.answer(&a.request_id, a.answers).await
}
