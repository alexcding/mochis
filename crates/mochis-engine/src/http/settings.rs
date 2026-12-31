use crate::model::SharedInstructions;
use crate::{Host, Result};
use axum::extract::State;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    // The app reads these when it connects. They stay empty: Mochis's own engine runs only Claude Code and Codex.
    let none = |answer: Value| {
        let answer = Json(answer);
        post(async move || answer)
    };
    Router::new()
        .route("/v1/admin/host/shared-instructions", post(shared))
        .route("/v1/admin/host/shared-instructions/update", post(set_shared))
        .route("/v1/admin/custom-agents/list", none(json!([])))
        .route("/v1/admin/provider-detection/scan-agents", none(json!({"agents": []})))
        .route("/v1/admin/provider-use/set", none(json!({})))
}

async fn shared(State(host): State<Host>) -> Result<Json<SharedInstructions>> {
    Ok(Json(host.shared()?))
}

async fn set_shared(State(host): State<Host>, Json(new): Json<SharedInstructions>) -> Result<Json<SharedInstructions>> {
    host.set_shared(&new).await?;
    Ok(Json(new))
}
