//! The engine's loopback API: JSON over HTTP, and a WebSocket for events.
use crate::types::{Event, parse_event};
use crate::keep::{Kept, Missing};
use anyhow::{Context, Result, bail};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{ClientRequestBuilder, Message, WebSocket};

/// The newest protocol this app was written for. Older ones drop fields such as a bot's provider.
const PROTOCOL: u32 = 10;

#[derive(Clone)]
pub struct Api {
    base: String,
    secret: String,
    token: String,
    version: String,
    capabilities: Vec<String>,
    agent: ureq::Agent,
    /// Answers from a copy, while the Mac that runs the bots is away.
    kept: Option<Arc<Kept>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Compatibility {
    app_version: String,
    capabilities: Vec<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Login {
    session_token: String,
}

/// The engine answered, and said no.
#[derive(Debug)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// A read that didn't reach the engine, or whose connection dropped. That passes: the window connects again by
/// itself, and reads everything again.
#[derive(Debug)]
pub struct Unreachable;

impl std::fmt::Display for Unreachable {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("The engine didn't answer")
    }
}

impl Api {
    /// Whether this talks to the same engine, signed in the same way, as `other`.
    pub fn same(&self, other: &Self) -> bool {
        (&self.base, &self.token, self.kept.is_some()) == (&other.base, &other.token, other.kept.is_some())
    }

    pub fn connect(url: &str, secret: &str) -> Result<Self> {
        let agent = ureq::Agent::new_with_config(
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                // Loopback only. A system proxy must never see these requests.
                .proxy(None)
                .timeout_global(Some(Duration::from_secs(90)))
                .build(),
        );
        let mut api =
            Self { base: url.trim_end_matches('/').into(), secret: secret.into(), token: String::new(), version: String::new(), capabilities: vec![], agent, kept: None };
        let host: Compatibility = api.get("/v1/compatibility")?;
        api.version = host.app_version;
        api.capabilities = host.capabilities;
        // The engine has these too, but leaves them out of the list it gives a client it doesn't know.
        api.capabilities.extend(["open-providers-v1", "custom-agents-v1", "provider-detection-v1", "provider-use-v1", "prompt-multi-select-v1", "prompt-detail-v1", "agent-tasks-v1", "live-voice-v1", "live-voice-unsent-words-v1", "instance-transfer-v1", "instance-transfer-chunks-v1", "instance-transfer-full-copy-v1", "instance-transfer-large-v1", "host-shared-instructions-v1"].map(str::to_owned));
        let login: Login = api.request("POST", "/v1/auth/login", Some(json!({"username": "owner", "password": secret})))?;
        api.token = login.session_token;
        Ok(api)
    }

    /// Reads what a copy has, and turns down everything else.
    pub fn away(kept: Arc<Kept>) -> Self {
        let agent = ureq::Agent::new_with_defaults();
        Self { base: String::new(), secret: String::new(), token: String::new(), version: String::new(), capabilities: vec![], agent, kept: Some(kept) }
    }

    /// Where the engine is on this Mac, and what it asks for, for the user's other Macs.
    pub fn place(&self) -> Result<&str> {
        self.base.strip_prefix("http://").context("The engine has no address")
    }

    pub fn secret(&self) -> &str {
        &self.secret
    }

    /// Whether the engine's bots know who they are. OpenBot's have to be told that they are mochis.
    pub fn knows_mochis(&self) -> bool {
        self.capabilities.iter().any(|c| c == "own-identity-v1")
    }

    pub fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        self.request("GET", path, None)
    }

    pub fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        self.request("POST", path, Some(body))
    }

    /// A request whose answer doesn't matter beyond its success.
    pub fn send(&self, method: &str, path: &str, body: Option<Value>) -> Result<()> {
        self.request::<Value>(method, path, body).map(|_| ())
    }

    pub fn upload<T: DeserializeOwned>(&self, name: &str, mime: &str, bytes: Vec<u8>) -> Result<T> {
        let path = format!("/v1/attachments?name={}&mime={}", encode(name), encode(mime));
        self.exchange("POST", &path, "application/octet-stream", bytes)
    }

    /// A request that may keep the engine busy for a while.
    pub fn slow_post<T: DeserializeOwned>(&self, path: &str, body: Value, patience: Duration) -> Result<T> {
        understood(path, &self.answer("POST", path, "application/json", body.to_string().into_bytes(), Some(patience))?)
    }

    /// A request that is answered with a file.
    pub fn bytes(&self, path: &str, body: Value) -> Result<Vec<u8>> {
        self.answer("POST", path, "application/json", body.to_string().into_bytes(), None)
    }

    /// A file the engine serves, as it is.
    pub fn file(&self, path: &str) -> Result<Vec<u8>> {
        self.answer("GET", path, "", vec![], None)
    }

    pub fn send_bytes(&self, path: &str, bytes: Vec<u8>) -> Result<()> {
        self.exchange::<Value>("POST", path, "application/octet-stream", bytes).map(|_| ())
    }

    fn request<T: DeserializeOwned>(&self, method: &str, path: &str, body: Option<Value>) -> Result<T> {
        self.exchange(method, path, "application/json", body.map(|b| b.to_string().into_bytes()).unwrap_or_default())
    }

    fn exchange<T: DeserializeOwned>(&self, method: &str, path: &str, mime: &str, body: Vec<u8>) -> Result<T> {
        understood(path, &self.answer(method, path, mime, body, None)?)
    }

    fn answer(&self, method: &str, path: &str, mime: &str, body: Vec<u8>, patience: Option<Duration>) -> Result<Vec<u8>> {
        // What only reads: a GET, and a group's messages, which are asked for with a POST.
        let reads = method == "GET" || path == "/v1/channels/read";
        if let Some(kept) = &self.kept {
            let asked = serde_json::from_slice(&body).unwrap_or_default();
            return match kept.read(path, &asked) {
                Some(answer) if reads => Ok(answer),
                _ if method == "GET" => Err(Missing.into()),
                _ => bail!("{} is away. This works again once it is back.", kept.name),
            };
        }
        let mut body = Some(body);
        let mut send = || {
            let mut request = ureq::http::Request::builder().method(method).uri(format!("{}{path}", self.base));
            if !self.token.is_empty() {
                request = request.header("Authorization", format!("Bearer {}", self.token));
            }
            if !self.version.is_empty() {
                request = request
                    .header("OpenBot-Protocol-Version", PROTOCOL.to_string())
                    .header("OpenBot-App-Version", &self.version)
                    .header("OpenBot-Capabilities", self.capabilities.join(","));
            }
            // Only reads are sent twice, and a group's messages are read with a POST, whose body goes again too.
            let body = if reads { body.clone() } else { body.take() }.unwrap_or_default();
            if body.is_empty() && method != "POST" {
                self.agent.run(request.body(())?)
            } else {
                let request = request.header("Content-Type", mime).body(body)?;
                match patience {
                    Some(_) => self.agent.run(self.agent.configure_request(request).timeout_global(patience).build()),
                    None => self.agent.run(request),
                }
            }
        };
        let response = match send() {
            // A connection that was kept for the next request may have just been closed. Reading
            // again does no harm, while a change could be made twice, so only reads are tried again.
            // One that took too long would take as long again.
            Err(e) if reads && !matches!(e, ureq::Error::Timeout(_)) => {
                std::thread::sleep(Duration::from_millis(300));
                send()
            }
            answer => answer,
        };
        // A read that didn't come is read again, so it needn't be told. A change that didn't go through is,
        // as nothing makes it again. So is one whose answer broke off, as it may have been made.
        let unreachable = |e: anyhow::Error| if reads { e.context(Unreachable) } else { e.context(Unreachable.to_string()) };
        let mut response = response.map_err(|e| unreachable(e.into()))?;
        let status = response.status();
        let bytes = response.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| unreachable(e.into()))?;
        if !status.is_success() {
            let why = serde_json::from_slice::<Value>(&bytes).ok().and_then(|v| v["error"].as_str().map(str::to_owned));
            let why = why.unwrap_or_else(|| format!("The engine refused this ({}).", status.as_u16()));
            // These say nothing about what was asked, only that it can't be taken now.
            if [401, 429, 503].contains(&status.as_u16()) {
                bail!("{why}")
            }
            return Err(Refused(why).into());
        }
        Ok(bytes)
    }

    /// Opens a WebSocket on one of the engine's paths.
    pub fn socket(&self, path: &str) -> Result<WebSocket<MaybeTlsStream<TcpStream>>> {
        if self.kept.is_some() {
            return Err(Missing.into());
        }
        let uri = format!("{}{path}", self.base.replacen("http", "ws", 1)).parse()?;
        let request = ClientRequestBuilder::new(uri)
            .with_sub_protocol("openbot-team-v1")
            .with_sub_protocol(format!("openbot-token.{}", self.token));
        Ok(tungstenite::connect(request)?.0)
    }

    /// Reads events until the connection ends.
    pub fn events(&self, mut each: impl FnMut(Event)) -> Result<()> {
        let mut socket = self.socket("/v1/events")?;
        let scope = json!({"type": "agent-event-scope", "includeConversations": true, "capabilities": self.capabilities});
        socket.send(Message::text(scope.to_string()))?;
        loop {
            match socket.read()? {
                Message::Text(text) => {
                    if let Some(event) = parse_event(&text) {
                        each(event)
                    }
                }
                Message::Close(_) => return Ok(()),
                _ => {}
            }
        }
    }
}

fn understood<T: DeserializeOwned>(path: &str, bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(if bytes.is_empty() { b"null" } else { bytes }).with_context(|| format!("Unexpected answer from {path}"))
}

/// Percent-encodes one part of a URL.
pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};

    #[test]
    fn encodes_url_parts() {
        assert_eq!(super::encode("a b/ç.txt"), "a%20b%2F%C3%A7.txt");
    }

    /// An engine that lets the window sign in, then drops every connection without answering, or part way
    /// through an answer to `/v1/half`.
    fn dropping() -> super::Api {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut to = stream.unwrap();
                let mut from = BufReader::new(to.try_clone().unwrap());
                let mut first = String::new();
                from.read_line(&mut first).unwrap_or(0);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if from.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap()
                    }
                }
                std::io::Read::read_exact(&mut from, &mut vec![0; length]).ok();
                let body = match first.split(' ').nth(1).unwrap_or_default() {
                    "/v1/compatibility" => br#"{"appVersion": "1", "capabilities": []}"#.to_vec(),
                    "/v1/auth/login" => br#"{"sessionToken": "t"}"#.to_vec(),
                    "/v1/half" => {
                        write!(to, "HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\n[1, ").unwrap();
                        continue;
                    }
                    _ => continue,
                };
                write!(to, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                to.write_all(&body).unwrap()
            }
        });
        super::Api::connect(&url, "secret").unwrap()
    }

    #[test]
    fn only_a_change_that_didnt_go_through_is_told() {
        let api = dropping();
        // A read is read again once the link is back.
        let read = api.get::<serde_json::Value>("/v1/bots").unwrap_err();
        assert!(read.is::<super::Unreachable>(), "{read:#}");
        // So is one that broke off, and a group's messages, which are read with a POST.
        let half = api.get::<serde_json::Value>("/v1/half").unwrap_err();
        assert!(half.is::<super::Unreachable>(), "{half:#}");
        let channel = api.post::<serde_json::Value>("/v1/channels/read", serde_json::json!({"channelId": "c"})).unwrap_err();
        assert!(channel.is::<super::Unreachable>(), "{channel:#}");
        // A change isn't made again, so it is told, in the same words.
        let change = api.send("POST", "/v1/bots", Some(serde_json::json!({"name": "Ada"}))).unwrap_err();
        assert!(!change.is::<super::Unreachable>() && format!("{change:#}").starts_with("The engine didn't answer"), "{change:#}");
    }

    #[test]
    fn a_read_sent_again_says_what_it_did_the_first_time() {
        // An engine that drops the first read of a group's messages, as a connection kept for it may have
        // just closed, and answers the second with what it was asked.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let mut dropped = false;
            for stream in listener.incoming() {
                let mut to = stream.unwrap();
                let mut from = BufReader::new(to.try_clone().unwrap());
                let mut first = String::new();
                from.read_line(&mut first).unwrap_or(0);
                let mut length = 0;
                loop {
                    let mut line = String::new();
                    if from.read_line(&mut line).unwrap_or(0) == 0 || line.trim().is_empty() {
                        break;
                    }
                    if let Some(size) = line.to_lowercase().strip_prefix("content-length:") {
                        length = size.trim().parse().unwrap()
                    }
                }
                let mut asked = vec![0; length];
                std::io::Read::read_exact(&mut from, &mut asked).ok();
                let body = match first.split(' ').nth(1).unwrap_or_default() {
                    "/v1/compatibility" => br#"{"appVersion": "1", "capabilities": []}"#.to_vec(),
                    "/v1/auth/login" => br#"{"sessionToken": "t"}"#.to_vec(),
                    "/v1/channels/read" if !std::mem::replace(&mut dropped, true) => continue,
                    "/v1/channels/read" => serde_json::json!({"asked": String::from_utf8_lossy(&asked)}).to_string().into_bytes(),
                    _ => continue,
                };
                write!(to, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                to.write_all(&body).unwrap()
            }
        });
        let api = super::Api::connect(&url, "secret").unwrap();
        let answer: serde_json::Value = api.post("/v1/channels/read", serde_json::json!({"channelId": "c"})).unwrap();
        assert_eq!(answer["asked"], r#"{"channelId":"c"}"#);
    }
}
