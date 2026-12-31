//! An MCP client: a server the user added runs here, as a program that talks over its input and output, or is
//! reached over HTTP. Each message is JSON-RPC; an HTTP server may answer as an event stream.
use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Mutex, mpsc, oneshot};

const VERSION: &str = "2025-06-18";
/// The longest a call waits. A tool that does real work can take a while.
const PATIENCE: Duration = Duration::from_secs(120);

pub enum Client {
    Stdio(Stdio),
    Http(Http),
}

pub struct Stdio {
    out: mpsc::UnboundedSender<String>,
    waiting: Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    next: AtomicU64,
    child: Mutex<tokio::process::Child>,
}

pub struct Http {
    pub url: String,
    http: reqwest::Client,
    session: Mutex<Option<String>>,
    next: AtomicU64,
    headers: Vec<(String, String)>,
}

/// Raised when a server wants a sign-in.
#[derive(Debug, thiserror::Error)]
#[error("This app needs you to sign in again.")]
pub struct NeedsSignIn;

/// Raised when a server forgot the session it gave: it did nothing, and a new connection may try again.
#[derive(Debug, thiserror::Error)]
#[error("The app forgot its session.")]
pub struct SessionGone;

/// An error the app gave about the call itself: the connection to it is fine.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct Failed(pub String);

/// Names and values, as the app sends them, a list of {key, value}, or as other apps write them, an object.
pub fn pairs(value: &Value) -> Vec<(String, String)> {
    let pair = |k: &str, v: &Value| Some((k.trim().to_owned(), v.as_str()?.to_owned())).filter(|(k, _)| !k.is_empty());
    match value {
        Value::Array(all) => all.iter().filter_map(|p| pair(p["key"].as_str()?, &p["value"])).collect(),
        Value::Object(all) => all.iter().filter_map(|(k, v)| pair(k, v)).collect(),
        _ => vec![],
    }
}

/// The app's address on the web, if it is there and not on this Mac. The app sends an empty one for a program.
pub fn url(config: &Value) -> Option<&str> {
    config["url"].as_str().map(str::trim).filter(|u| !u.is_empty())
}

impl Client {
    /// Starts a server from its config, and says hello to it.
    pub async fn connect(config: &Value, http: &reqwest::Client, token: Option<&str>) -> Result<Self> {
        let client = if let Some(url) = url(config) {
            let mut headers = pairs(&config["headers"]);
            if let Some(token) = token {
                headers.push(("Authorization".into(), format!("Bearer {token}")));
            }
            Self::Http(Http { url: url.into(), http: http.clone(), session: Mutex::default(), next: AtomicU64::new(1), headers })
        } else {
            let command = config["command"].as_str().context("This app has neither an address nor a program")?;
            let args: Vec<&str> = config["args"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let folder = config["workingDirectory"].as_str().map(str::trim).filter(|f| !f.is_empty());
            Self::Stdio(Stdio::start(command, &args, &pairs(&config["env"]), folder)?)
        };
        let hello = json!({"protocolVersion": VERSION, "capabilities": {}, "clientInfo": {"name": "Mochis", "version": env!("CARGO_PKG_VERSION")}});
        client.call("initialize", hello).await?;
        client.notify("notifications/initialized").await?;
        Ok(client)
    }

    pub async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let answer = match self {
            Self::Stdio(s) => s.call(method, params).await?,
            Self::Http(h) => h.call(method, params).await?,
        };
        if let Some(error) = answer.get("error") {
            return Err(Failed(error["message"].as_str().unwrap_or("The app failed.").to_owned()).into());
        }
        Ok(answer["result"].clone())
    }

    async fn notify(&self, method: &str) -> Result<()> {
        let message = json!({"jsonrpc": "2.0", "method": method});
        match self {
            Self::Stdio(s) => s.out.send(message.to_string()).map_err(|_| anyhow!("The app's program ended.")),
            Self::Http(h) => h.post(&message).await.map(drop),
        }
    }

    pub async fn tools(&self) -> Result<Vec<Value>> {
        let mut all = vec![];
        let mut cursor = Value::Null;
        for _ in 0..20 {
            let page = self.call("tools/list", if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) }).await?;
            all.extend(page["tools"].as_array().cloned().unwrap_or_default());
            cursor = page["nextCursor"].clone();
            if !cursor.is_string() {
                break;
            }
        }
        Ok(all)
    }

    /// Whether its program still runs. An app on the web always may be there.
    pub async fn alive(&self) -> bool {
        match self {
            Self::Stdio(s) => s.child.lock().await.try_wait().is_ok_and(|done| done.is_none()),
            Self::Http(_) => true,
        }
    }

    pub async fn stop(&self) {
        if let Self::Stdio(s) = self {
            let mut child = s.child.lock().await;
            if let Some(pid) = child.id() {
                // SAFETY: a signal to the process group it was started in, which is its own.
                unsafe { libc::kill(-(pid as i32), libc::SIGTERM) };
            }
            child.start_kill().ok();
        }
    }
}

impl Stdio {
    fn start(command: &str, args: &[&str], env: &[(String, String)], folder: Option<&str>) -> Result<Self> {
        let mut cmd = tokio::process::Command::new(command);
        if let Some(folder) = folder {
            cmd.current_dir(folder);
        }
        cmd.args(args)
            .envs(env.iter().map(|(k, v)| (k, v)))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .process_group(0)
            .kill_on_drop(true);
        let mut child = cmd.spawn().with_context(|| format!("{command} didn't start"))?;
        let (mut input, output) = (child.stdin.take().context("no input")?, child.stdout.take().context("no output")?);
        let (out, mut outgoing) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            while let Some(line) = outgoing.recv().await {
                if input.write_all(format!("{line}\n").as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let waiting: Arc<std::sync::Mutex<HashMap<u64, oneshot::Sender<Value>>>> = Arc::default();
        let all = waiting.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(output).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
                // Requests and notifications from the server are left unanswered: it gets none of the client's
                // abilities.
                if message.get("method").is_some() {
                    continue;
                }
                if let Some(answer) = message["id"].as_u64().and_then(|id| all.lock().unwrap().remove(&id)) {
                    answer.send(message).ok();
                }
            }
            all.lock().unwrap().clear();
        });
        Ok(Self { out, waiting, next: AtomicU64::new(1), child: Mutex::new(child) })
    }

    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (answer, answered) = oneshot::channel();
        self.waiting.lock().unwrap().insert(id, answer);
        self.out.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}).to_string()).map_err(|_| anyhow!("The app's program ended."))?;
        match tokio::time::timeout(PATIENCE, answered).await {
            Ok(Ok(answer)) => Ok(answer),
            Ok(Err(_)) => bail!("The app's program ended."),
            Err(_) => {
                self.waiting.lock().unwrap().remove(&id);
                bail!("The app didn't answer.")
            }
        }
    }
}

impl Http {
    async fn call(&self, method: &str, params: Value) -> Result<Value> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let answer = self.post(&json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params})).await?;
        answer.into_iter().find(|m| m["id"] == id).context("The app gave no answer.")
    }

    /// Posts one message, and reads what comes back: one JSON message, or a stream of them.
    async fn post(&self, message: &Value) -> Result<Vec<Value>> {
        let mut request = self.http.post(&self.url).json(message).header("Accept", "application/json, text/event-stream").header("MCP-Protocol-Version", VERSION);
        for (k, v) in &self.headers {
            request = request.header(k, v);
        }
        if let Some(session) = self.session.lock().await.clone() {
            request = request.header("Mcp-Session-Id", session);
        }
        let response = tokio::time::timeout(PATIENCE, request.send()).await.context("The app didn't answer.")??;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            return Err(NeedsSignIn.into());
        }
        // A server that ends a session answers 404 to it.
        if response.status() == reqwest::StatusCode::NOT_FOUND && self.session.lock().await.is_some() {
            return Err(SessionGone.into());
        }
        if !response.status().is_success() {
            bail!("The app answered {}.", response.status())
        }
        if let Some(session) = response.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
            *self.session.lock().await = Some(session.to_owned());
        }
        let stream = response.headers().get("content-type").and_then(|v| v.to_str().ok()).is_some_and(|t| t.starts_with("text/event-stream"));
        let body = tokio::time::timeout(PATIENCE, response.text()).await.context("The app didn't finish.")??;
        Ok(if stream { events(&body) } else { serde_json::from_str::<Value>(&body).ok().into_iter().collect() })
    }
}

/// The JSON messages in an event stream.
fn events(body: &str) -> Vec<Value> {
    // Lines may end in CR LF, or in CR alone.
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    body.split("\n\n")
        .filter_map(|event| {
            let data: Vec<&str> = event.lines().filter_map(|l| l.strip_prefix("data:").map(str::trim_start)).collect();
            serde_json::from_str(&data.join("\n")).ok()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_gives_its_messages() {
        let body = "event: message\ndata: {\"id\":1,\n\ndata: \"result\":{}}\n\nid: 2\ndata: {\"id\":2,\"result\":{\"ok\":true}}\n\n";
        assert_eq!(events(body), vec![json!({"id": 2, "result": {"ok": true}})]);
        let crlf = "event: message\r\ndata: {\"method\":\"log\"}\r\n\r\ndata: {\"id\":3,\"result\":{}}\r\n\r\n";
        assert_eq!(events(crlf), vec![json!({"method": "log"}), json!({"id": 3, "result": {}})]);
    }

    /// A program that answers MCP over its input and output: here, a few lines of shell.
    #[tokio::test]
    async fn a_program_is_an_app() {
        let script = r#"while read -r line; do
            id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
            case "$line" in
              *initialize*) printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":"2025-06-18","capabilities":{}}}\n' "$id" ;;
              *tools/list*) printf '{"jsonrpc":"2.0","id":%s,"result":{"tools":[{"name":"pears","inputSchema":{"type":"object"}}]}}\n' "$id" ;;
              *tools/call*) printf '{"jsonrpc":"2.0","id":%s,"result":{"content":[{"type":"text","text":"%s pears"}]}}\n' "$id" "$PEARS" ;;
            esac
          done"#;
        let config = json!({"command": "/bin/sh", "args": ["-c", script], "url": "", "env": [{"key": "PEARS", "value": "3"}]});
        let client = Client::connect(&config, &reqwest::Client::new(), None).await.unwrap();
        assert_eq!(client.tools().await.unwrap()[0]["name"], "pears");
        assert_eq!(client.call("tools/call", json!({"name": "pears"})).await.unwrap()["content"][0]["text"], "3 pears");
        assert!(client.alive().await);
        client.stop().await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!client.alive().await, "a program that ended isn't there");
    }

    #[test]
    fn names_and_values_come_in_either_form() {
        let want = vec![("A".to_owned(), "1".to_owned())];
        assert_eq!(pairs(&json!([{"key": "A", "value": "1"}, {"key": " ", "value": "x"}])), want);
        assert_eq!(pairs(&json!({"A": "1"})), want);
        assert_eq!(url(&json!({"url": " "})), None, "a program has no address");
    }
}
