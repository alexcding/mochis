use crate::{Error, Host, Result};
use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, header};
use axum::response::Response;
use axum::routing::get;
use serde_json::json;
use tokio::sync::broadcast::Receiver;
use tokio::sync::broadcast::error::RecvError;

/// The protocol the app asks for, next to its token.
pub const PROTOCOL: &str = "openbot-team-v1";

pub fn router() -> Router<Host> {
    Router::new().route("/v1/events", get(open))
}

/// A WebSocket can't carry the usual header everywhere, so the token comes as one of the protocols.
pub fn signed_in(host: &Host, headers: &HeaderMap) -> Result<()> {
    let asked = headers.get_all(header::SEC_WEBSOCKET_PROTOCOL).into_iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(','));
    let token = asked.filter_map(|p| p.trim().strip_prefix("openbot-token.")).next();
    if token.is_some_and(|t| host.signed_in(t)) { Ok(()) } else { Err(Error::SignedOut) }
}

async fn open(State(host): State<Host>, headers: HeaderMap, upgrade: WebSocketUpgrade) -> Result<Response> {
    signed_in(&host, &headers)?;
    Ok(upgrade.protocols([PROTOCOL]).on_upgrade(async move |socket| {
        // Before the snapshot is taken, so that nothing falls between the two.
        let events = host.listen();
        if let Err(e) = send(&host, socket, events).await {
            tracing::debug!("the app's connection ended: {e:#}")
        }
    }))
}

async fn send(host: &Host, mut socket: WebSocket, mut events: Receiver<serde_json::Value>) -> anyhow::Result<()> {
    let now = json!({"type": "runtime-snapshot", "snapshot": host.snapshot().await?});
    socket.send(Message::text(now.to_string())).await?;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(event) => socket.send(Message::text(event.to_string())).await?,
                // The app reads everything again when it connects, which is what it needs after a gap.
                Err(RecvError::Lagged(_)) | Err(RecvError::Closed) => return Ok(socket.send(Message::Close(None)).await?),
            },
            said = socket.recv() => match said {
                None | Some(Ok(Message::Close(_))) => return Ok(()),
                Some(said) => _ = said?,
            }
        }
    }
}
