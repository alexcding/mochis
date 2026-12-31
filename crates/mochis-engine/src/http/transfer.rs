//! Packing bots into a file and unpacking them, in parts: for backups and moving to another Mac.
use crate::transfer::{Order, Pick};
use crate::{Error, Host, Result};
use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::response::IntoResponse;
use axum::routing::post;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/instance-transfer-large/export/begin", post(export))
        .route("/v1/instance-transfer-chunks/export/chunk", post(export_part))
        .route("/v1/instance-transfer-chunks/export/done", post(export_done))
        .route("/v1/instance-transfer-large/upload/begin", post(upload_begin))
        .route("/v1/instance-transfer-chunks/upload/chunk", post(upload_part).put(upload_part))
        .route("/v1/instance-transfer-chunks/upload/finish", post(upload_finish))
        .route("/v1/instance-transfer-chunks/upload/abort", post(upload_abort))
        .route("/v1/instance-transfer-full-copy/apply", post(apply))
}

async fn export(State(host): State<Host>, Json(order): Json<Order>) -> Result<Json<Value>> {
    Ok(Json(host.export(order).await?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Part {
    export_id: String,
    index: usize,
}

async fn export_part(State(host): State<Host>, Json(p): Json<Part>) -> Result<impl IntoResponse> {
    let bytes = host.export_part(&p.export_id, p.index).await?;
    Ok(([(axum::http::header::CONTENT_TYPE, "application/octet-stream")], bytes))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportOf {
    export_id: String,
}

async fn export_done(State(host): State<Host>, Json(e): Json<ExportOf>) -> Json<Value> {
    host.export_done(&e.export_id);
    Json(json!({}))
}

#[derive(Deserialize)]
struct Begin {
    size: u64,
    sha256: String,
}

async fn upload_begin(State(host): State<Host>, Json(b): Json<Begin>) -> Result<Json<Value>> {
    Ok(Json(host.upload_begin(b.size, &b.sha256)?))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Chunk {
    upload_id: String,
    index: usize,
    sha256: String,
}

async fn upload_part(State(host): State<Host>, Query(c): Query<Chunk>, body: Bytes) -> Result<Json<Value>> {
    host.upload_part(&c.upload_id, c.index, &c.sha256, &body)?;
    Ok(Json(json!({})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct UploadOf {
    upload_id: String,
}

async fn upload_finish(State(host): State<Host>, Json(u): Json<UploadOf>) -> Result<Json<Value>> {
    Ok(Json(host.upload_finish(&u.upload_id).await?))
}

async fn upload_abort(State(host): State<Host>, Json(u): Json<UploadOf>) -> Json<Value> {
    host.upload_abort(&u.upload_id);
    Json(json!({}))
}

async fn apply(State(host): State<Host>, Json(pick): Json<Pick>) -> Result<Json<Value>> {
    if pick.token.is_empty() {
        return Err(Error::Invalid("Say which file of bots to use.".into()));
    }
    Ok(Json(host.apply(pick).await?))
}
