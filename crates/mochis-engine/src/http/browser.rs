//! The bots' browser as the app shows it: its tabs, and a live view of one that the user can click and type in.
use super::events::{PROTOCOL, signed_in};
use crate::browser::{Browser, Conn, input};
use crate::{Error, Host, Result};
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};

pub fn router() -> Router<Host> {
    Router::new()
        .route("/v1/browser/display", get(display))
        .route("/v1/browser/open", post(open))
        .route("/v1/browser/activate", post(activate))
        .route("/v1/browser/close", post(close))
        .route("/v1/browser/navigate", post(navigate))
        .route("/v1/browser/reload", post(reload))
        .route("/v1/browser/view/sessions", post(view))
}

/// A WebSocket carries its token as a protocol, and checks it itself.
pub fn sockets() -> Router<Host> {
    Router::new().route("/v1/browser/view/{tab}", get(watch))
}

fn failed(e: anyhow::Error) -> Error {
    match e.downcast::<Error>() {
        Ok(e) => e,
        Err(e) => Error::Internal(e),
    }
}

async fn display(State(host): State<Host>) -> Json<Value> {
    Json(json!(host.browser().display()))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Open {
    url: String,
    owner_bot_id: Option<String>,
}

async fn open(State(host): State<Host>, Json(o): Json<Open>) -> Result<Json<Value>> {
    Ok(Json(json!(host.browser().open(&o.url, o.owner_bot_id.as_deref()).await.map_err(failed)?)))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Of {
    tab_id: String,
    #[serde(default)]
    direction: String,
}

async fn activate(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.browser().activate(&of.tab_id).map_err(failed)?;
    Ok(Json(json!({})))
}

async fn close(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.browser().close(&of.tab_id).await.map_err(failed)?;
    Ok(Json(json!({})))
}

async fn navigate(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    let how = if of.direction == "back" { "back" } else { "forward" };
    host.browser().go(&of.tab_id, how).await.map_err(failed)?;
    Ok(Json(json!({})))
}

async fn reload(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.browser().go(&of.tab_id, "reload").await.map_err(failed)?;
    Ok(Json(json!({})))
}

async fn view(State(host): State<Host>, Json(of): Json<Of>) -> Result<Json<Value>> {
    host.browser().activate(&of.tab_id).map_err(failed)?;
    Ok(Json(json!({"streamPath": format!("/v1/browser/view/{}", of.tab_id)})))
}

async fn watch(State(host): State<Host>, Path(tab): Path<String>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Result<Response> {
    signed_in(&host, &headers)?;
    let (conn, session) = host.browser().attach(&tab).await.map_err(failed)?;
    Ok(upgrade.protocols([PROTOCOL]).on_upgrade(async move |socket| {
        if let Err(e) = stream(&conn, &session, socket).await {
            tracing::debug!("a view of the browser ended: {e:#}")
        }
        Browser::detach(&conn, &session).await;
    }))
}

/// One frame for the app: `OBV1`, a 32-bit number, a 16-bit width and height, then the picture.
fn frame(number: u32, width: u16, height: u16, picture: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(12 + picture.len());
    bytes.extend(b"OBV1");
    bytes.extend(number.to_be_bytes());
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend(picture);
    bytes
}

/// Sends the page's pictures as it changes, and gives it the user's pointer and keys.
async fn stream(conn: &Conn, session: &str, mut socket: WebSocket) -> anyhow::Result<()> {
    let mut events = conn.listen();
    conn.call(session, "Page.enable", json!({})).await?;
    let cast = json!({"format": "jpeg", "quality": 70, "maxWidth": 1600, "maxHeight": 1600, "everyNthFrame": 1});
    conn.call(session, "Page.startScreencast", cast).await?;
    let (mut number, mut size) = (0u32, (f64::from(crate::browser::WIDTH), f64::from(crate::browser::HEIGHT)));
    let ended = loop {
        tokio::select! {
            event = events.recv() => {
                let event = match event {
                    Ok(e) => e,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break Ok(()),
                };
                if event.session != session {
                    continue;
                }
                match event.method.as_str() {
                    "Page.screencastFrame" => {
                        let p = &event.params;
                        conn.call(session, "Page.screencastFrameAck", json!({"sessionId": p["sessionId"]})).await.ok();
                        let Ok(picture) = base64::engine::general_purpose::STANDARD.decode(p["data"].as_str().unwrap_or_default()) else { continue };
                        size = (p["metadata"]["deviceWidth"].as_f64().unwrap_or(size.0), p["metadata"]["deviceHeight"].as_f64().unwrap_or(size.1));
                        number = number.wrapping_add(1);
                        socket.send(Message::Binary(frame(number, size.0 as u16, size.1 as u16, &picture).into())).await?;
                    }
                    "Inspector.detached" | "Target.detachedFromTarget" => break Ok(()),
                    _ => {}
                }
            }
            said = socket.recv() => match said {
                None | Some(Ok(Message::Close(_))) => break Ok(()),
                Some(Ok(Message::Text(text))) => {
                    let Ok(event) = serde_json::from_str::<Value>(&text) else { continue };
                    if let Some((method, params)) = input::command(&event, size.0, size.1) {
                        conn.call(session, method, params).await.ok();
                    }
                }
                Some(Ok(_)) => {}
                Some(Err(e)) => break Err(e.into()),
            }
        }
    };
    conn.call(session, "Page.stopScreencast", json!({})).await.ok();
    ended
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_frame_says_its_size() {
        assert_eq!(super::frame(7, 1280, 800, b"jpg"), b"OBV1\0\0\0\x07\x05\0\x03\x20jpg");
    }
}
