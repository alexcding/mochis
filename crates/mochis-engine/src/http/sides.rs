//! Side threads, which the app calls tasks and branches, and search.
use crate::{Host, Result};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/agent-threads/branch", post(branch))
        .route("/v1/agent-threads/branches", post(branches))
        .route("/v1/agent-threads/delete", post(delete))
        .route("/v1/agent-tasks/list", post(list))
        .route("/v1/agent-tasks/read", post(read))
        .route("/v1/agent-tasks/send", post(send))
        .route("/v1/agent-tasks/stop", post(stop))
        .route("/v1/messages/search-threads", post(search))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Of {
    agent_id: String,
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    message_id: String,
    #[serde(default)]
    text: String,
}

impl Of {
    fn task(&self) -> &str {
        self.task_id.as_deref().unwrap_or_default()
    }
}

async fn branch(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    Ok(Json(host.branch(&of.agent_id, &of.message_id).await?))
}

async fn branches(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    Ok(Json(host.side_branches(&of.agent_id)?))
}

async fn delete(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.remove_side(&of.agent_id, of.task()).await?;
    Ok(Json(json!({})))
}

async fn list(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    Ok(Json(host.side_list(&of.agent_id)?))
}

async fn read(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    Ok(Json(host.side_page(&of.agent_id, of.task()).await?))
}

async fn send(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.say_on_side(&of.agent_id, of.task(), &of.text).await?;
    Ok(Json(json!({})))
}

async fn stop(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.stop_side(&of.agent_id, of.task()).await?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    query: String,
    agent_id: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

async fn search(State(host): State<Host>, Json(s): Json<Search>) -> Result<Json<Value>> {
    Ok(Json(host.search(&s.query, s.agent_id.as_deref(), s.limit.unwrap_or(20).min(200)).await?))
}
