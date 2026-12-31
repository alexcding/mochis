use crate::schedule::Schedule;
use crate::store::RoutineChange;
use crate::{Host, Result};
use axum::extract::{Path, State};
use axum::routing::{get, patch, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/agents/{bot}/routines", get(list).post(add))
        .route("/v1/agents/{bot}/routines/{routine}", patch(change).delete(remove))
        .route("/v1/agents/{bot}/routines/{routine}/test", post(try_now))
        .route("/v1/channels/routines", post(group_list))
        .route("/v1/channels/routines/create", post(group_add))
        .route("/v1/channels/routines/update", post(group_change))
        .route("/v1/channels/routines/delete", post(group_remove))
        .route("/v1/channels/routines/test", post(group_try))
        .route("/v1/routines-once/create", post(add_once))
        .route("/v1/routines-once/list", post(list_once))
        .route("/v1/routines-once/update", post(change_once))
}

#[derive(Deserialize)]
struct New {
    name: String,
    instruction: String,
    #[serde(default = "yes")]
    active: bool,
    #[serde(default = "utc")]
    timezone: String,
    schedule: Schedule,
}

fn yes() -> bool {
    true
}

fn utc() -> String {
    "UTC".into()
}

/// A bot's routines, without those that run once, which are a list of their own.
async fn list(State(host): State<Host>, Path(bot): Path<String>) -> Result<Json<Vec<Value>>> {
    let all = host.store().routines(&bot)?;
    Ok(Json(all.iter().filter(|r| !matches!(r.schedule, Schedule::Once { .. })).map(|r| r.shown()).collect()))
}

async fn add(State(host): State<Host>, Path(bot): Path<String>, Json(n): Json<New>) -> Result<Json<Value>> {
    Ok(Json(host.add_routine(&bot, &n.name, &n.instruction, n.active, &n.timezone, n.schedule)?.shown()))
}

async fn change(State(host): State<Host>, Path((bot, id)): Path<(String, String)>, Json(c): Json<RoutineChange>) -> Result<Json<Value>> {
    Ok(Json(host.change_routine(&bot, &id, c)?.shown()))
}

async fn remove(State(host): State<Host>, Path((bot, id)): Path<(String, String)>) -> Result<()> {
    host.remove_routine(&bot, &id)
}

async fn try_now(State(host): State<Host>, Path((bot, id)): Path<(String, String)>) -> Result<()> {
    host.try_routine(&bot, &id).await
}

// A group's routines. The group's id comes with each request.

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupOf {
    channel_id: String,
    #[serde(default)]
    routine_id: String,
}

async fn group_list(State(host): State<Host>, Json(of): Json<GroupOf>) -> Result<Json<Vec<Value>>> {
    host.store().group(&of.channel_id)?;
    list(State(host), Path(of.channel_id)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupNew {
    channel_id: String,
    #[serde(flatten)]
    new: New,
}

async fn group_add(State(host): State<Host>, Json(n): Json<GroupNew>) -> Result<Json<Value>> {
    host.store().group(&n.channel_id)?;
    add(State(host), Path(n.channel_id), Json(n.new)).await
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GroupChange {
    channel_id: String,
    routine_id: String,
    #[serde(flatten)]
    change: RoutineChange,
}

async fn group_change(State(host): State<Host>, Json(c): Json<GroupChange>) -> Result<Json<Value>> {
    Ok(Json(host.change_routine(&c.channel_id, &c.routine_id, c.change)?.shown()))
}

async fn group_remove(State(host): State<Host>, Json(of): Json<GroupOf>) -> Result<Json<Value>> {
    host.remove_routine(&of.channel_id, &of.routine_id)?;
    Ok(Json(json!({})))
}

async fn group_try(State(host): State<Host>, Json(of): Json<GroupOf>) -> Result<Json<Value>> {
    host.try_routine(&of.channel_id, &of.routine_id).await?;
    Ok(Json(json!({})))
}

/// Whose a routine that runs once is: a bot's or a group's.
#[derive(Deserialize)]
struct Owner {
    id: String,
}

#[derive(Deserialize)]
struct NewOnce {
    owner: Owner,
    #[serde(flatten)]
    new: New,
}

async fn add_once(State(host): State<Host>, Json(n): Json<NewOnce>) -> Result<Json<Value>> {
    let r = host.add_routine(&n.owner.id, &n.new.name, &n.new.instruction, n.new.active, &n.new.timezone, n.new.schedule)?;
    Ok(Json(r.shown()))
}

#[derive(Deserialize)]
struct Of {
    owner: Owner,
}

async fn list_once(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    let all = host.store().routines(&of.owner.id)?;
    let once: Vec<_> = all.iter().filter(|r| matches!(r.schedule, Schedule::Once { .. })).map(|r| r.shown()).collect();
    Ok(Json(json!({"routines": once})))
}

#[derive(Deserialize)]
struct ChangeOnce {
    owner: Owner,
    id: String,
    #[serde(flatten)]
    change: RoutineChange,
}

async fn change_once(State(host): State<Host>, Json(c): Json<ChangeOnce>) -> Result<Json<Value>> {
    Ok(Json(host.change_routine(&c.owner.id, &c.id, c.change)?.shown()))
}
