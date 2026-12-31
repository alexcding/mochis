//! Chrome's DevTools protocol over the two pipes of `--remote-debugging-pipe`: JSON messages, each ended by a NUL
//! byte. A pipe and not a port, so that no other program on the Mac can drive a browser that is signed in to sites.
//! After Alma's `iabchrome/cdp.go` (MIT, yetone).
use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};

/// Something the browser said by itself. `session` is the page's, or empty for the browser's own.
#[derive(Clone, Debug)]
pub struct Event {
    pub session: String,
    pub method: String,
    pub params: Value,
}

type Waiting = Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Result<Value>>>>>;

#[derive(Clone)]
pub struct Conn {
    out: mpsc::UnboundedSender<Vec<u8>>,
    waiting: Waiting,
    next: Arc<AtomicU64>,
    events: broadcast::Sender<Event>,
    closed: Arc<Mutex<bool>>,
}

/// The longest a command waits for its answer.
const PATIENCE: Duration = Duration::from_secs(30);

impl Conn {
    pub fn new(from: impl AsyncRead + Unpin + Send + 'static, mut to: impl AsyncWrite + Unpin + Send + 'static) -> Self {
        let (out, mut outgoing) = mpsc::unbounded_channel::<Vec<u8>>();
        let waiting: Waiting = Arc::default();
        let (events, _) = broadcast::channel(1024);
        let closed = Arc::new(Mutex::new(false));
        tokio::spawn(async move {
            while let Some(bytes) = outgoing.recv().await {
                if to.write_all(&bytes).await.is_err() {
                    break;
                }
            }
        });
        let (heard, all, gone) = (events.clone(), waiting.clone(), closed.clone());
        tokio::spawn(async move {
            let mut from = BufReader::with_capacity(1 << 16, from);
            let mut bytes = Vec::new();
            loop {
                bytes.clear();
                match from.read_until(0, &mut bytes).await {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
                let Ok(message) = serde_json::from_slice::<Value>(bytes.strip_suffix(&[0]).unwrap_or(&bytes)) else { continue };
                match message["id"].as_u64() {
                    Some(id) => {
                        let Some(answer) = all.lock().unwrap().remove(&id) else { continue };
                        let error = &message["error"];
                        let reply = if error.is_null() {
                            Ok(message["result"].clone())
                        } else {
                            Err(anyhow!("{} {}", error["message"].as_str().unwrap_or("failed"), error["data"].as_str().unwrap_or("")))
                        };
                        answer.send(reply).ok();
                    }
                    None => {
                        let session = message["sessionId"].as_str().unwrap_or_default().to_owned();
                        let method = message["method"].as_str().unwrap_or_default().to_owned();
                        heard.send(Event { session, method, params: message["params"].clone() }).ok();
                    }
                }
            }
            *gone.lock().await = true;
            // Those still waiting hear that it is gone.
            all.lock().unwrap().clear();
        });
        Self { out, waiting, next: Arc::new(AtomicU64::new(1)), events, closed }
    }

    pub fn listen(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub async fn alive(&self) -> bool {
        !*self.closed.lock().await
    }

    /// Sends a command to the browser, or to a page when `session` names one, and waits for its answer.
    pub async fn call(&self, session: &str, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, answer);
        let mut message = json!({"id": id, "method": method, "params": params});
        if !session.is_empty() {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message)?;
        bytes.push(0);
        if self.out.send(bytes).is_err() {
            self.waiting.lock().unwrap().remove(&id);
            bail!("the browser closed")
        }
        match tokio::time::timeout(PATIENCE, answered).await {
            Ok(Ok(reply)) => reply,
            Ok(Err(_)) => bail!("the browser closed"),
            Err(_) => {
                self.waiting.lock().unwrap().remove(&id);
                bail!("the browser didn't answer {method}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn answers_find_their_commands_and_events_go_to_listeners() {
        let (ours, theirs) = tokio::io::duplex(1 << 16);
        let (from, to) = tokio::io::split(ours);
        let conn = Conn::new(from, to);
        let mut events = conn.listen();
        let (their_from, mut their_to) = tokio::io::split(theirs);
        tokio::spawn(async move {
            let mut lines = BufReader::new(their_from);
            let mut bytes = vec![];
            lines.read_until(0, &mut bytes).await.unwrap();
            let asked: Value = serde_json::from_slice(&bytes[..bytes.len() - 1]).unwrap();
            let id = asked["id"].as_u64().unwrap();
            let said = format!("{}\0{}\0", json!({"method": "Page.loadEventFired", "sessionId": "s", "params": {}}), json!({"id": id, "result": {"ok": asked["params"]["n"]}}));
            their_to.write_all(said.as_bytes()).await.unwrap();
        });
        assert_eq!(conn.call("", "Test.echo", json!({"n": 7})).await.unwrap(), json!({"ok": 7}));
        let event = events.recv().await.unwrap();
        assert_eq!((event.session.as_str(), event.method.as_str()), ("s", "Page.loadEventFired"));
    }
}
