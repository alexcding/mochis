use crate::{Error, Host, Result};
use axum::extract::{Request, State};
use axum::http::header;
use axum::middleware::Next;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new().route("/v1/compatibility", get(compatibility)).route("/v1/auth/login", post(login))
}

/// What the app asks before it signs in. `own-identity-v1` says that the bots know who they are.
async fn compatibility() -> Json<Value> {
    Json(json!({"appVersion": env!("CARGO_PKG_VERSION"), "capabilities": ["own-identity-v1"]}))
}

#[derive(Deserialize)]
struct Login {
    password: String,
}

async fn login(State(host): State<Host>, Json(login): Json<Login>) -> Result<Json<Value>> {
    Ok(Json(json!({"sessionToken": host.sign_in(&login.password)?})))
}

/// Who signed in: the app asks it to see that the engine answers, and that its sign-in still holds.
pub fn me() -> Router<Host> {
    Router::new().route("/v1/me", get(async || Json(json!({"username": "owner"}))))
}

/// Lets in only who signed in.
pub async fn check(State(host): State<Host>, request: Request, next: Next) -> Result<Response> {
    let token = request.headers().get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()?.strip_prefix("Bearer "));
    if !token.is_some_and(|t| host.signed_in(t)) {
        return Err(Error::SignedOut);
    }
    Ok(next.run(request).await)
}
