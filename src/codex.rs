//! Dictation through the Codex command-line tool, with the account it is signed in to. Codex takes
//! the sound over a call of its own (see `call.rs`) and says here what it hears.
use crate::engine::{find, inherited, search_path};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

/// What Codex says about the sound it gets.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    /// The other half of the call's setup.
    Answer(String),
    /// More words of the sentence being spoken.
    More(String),
    /// The whole sentence, once it is over.
    Sentence(String),
    Ended(Option<String>),
}

/// A running Codex, which ends when this goes.
pub struct Listener(Arc<Mutex<Child>>);

impl Drop for Listener {
    fn drop(&mut self) {
        let mut child = self.0.lock().unwrap_or_else(|e| e.into_inner());
        child.kill().ok();
        child.wait().ok();
    }
}

const ONLY_LISTEN: &str = "You take dictation. The user dictates a text meant for somebody else and never talks to you. \
    Never speak, never answer, never delegate. Stay silent the whole time.";

/// Starts Codex on a call's offer. `tell` hears from it on another thread, first with the answer.
pub fn listen(offer: String, tell: impl Fn(Heard) + Send + 'static) -> Result<Listener> {
    let path = search_path();
    let codex = find("codex", &path).context("Codex isn't installed.")?;
    let folder = std::env::temp_dir().join("bots-dictation");
    std::fs::create_dir_all(&folder)?;
    let mut command = Command::new(codex);
    for (key, _) in std::env::vars_os() {
        if !inherited(&key.to_string_lossy()) {
            command.env_remove(key);
        }
    }
    let mut child = command
        .arg("app-server")
        .env("PATH", path)
        .current_dir(folder)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Codex didn't start.")?;
    let (input, output) = (child.stdin.take().context("no input")?, child.stdout.take().context("no output")?);
    std::thread::spawn(move || {
        let end = talk(input, BufReader::new(output), offer, &tell).err().map(|e| e.to_string());
        tell(Heard::Ended(end))
    });
    Ok(Listener(Arc::new(Mutex::new(child))))
}

/// Sets the call up, and then reads until Codex or the call ends.
fn talk(mut input: impl Write, mut output: impl BufRead, offer: String, tell: &impl Fn(Heard)) -> Result<()> {
    let mut last = 0;
    let mut call = |method: &str, params: Value| -> Result<Value> {
        last += 1;
        write(&mut input, json!({"id": last, "method": method, "params": params}))?;
        loop {
            let message = read(&mut output)?.context("Codex stopped.")?;
            if message["id"] == last && message["method"].is_null() {
                if let Some(why) = message["error"]["message"].as_str() {
                    bail!("{why}")
                }
                return Ok(message["result"].clone());
            }
            if let Some(heard) = heard(&message) {
                tell(heard)
            }
        }
    };
    call("initialize", json!({"clientInfo": {"name": "mochis", "version": env!("CARGO_PKG_VERSION")}, "capabilities": {"experimentalApi": true}}))?;
    // None of the user's own servers are needed to listen, so none are started.
    let config = call("config/read", json!({"includeLayers": false}))?;
    let servers = config["config"]["mcp_servers"].as_object().map(|all| all.keys().map(|name| (name.clone(), json!({"enabled": false}))).collect());
    let servers: serde_json::Map<String, Value> = servers.unwrap_or_default();
    let thread = call(
        "thread/start",
        json!({
            "ephemeral": true, "sandbox": "read-only", "approvalPolicy": "never", "baseInstructions": "Reply only: ok.",
            "config": {"mcp_servers": servers, "web_search": "disabled", "model_reasoning_effort": "low"},
        }),
    )?;
    let thread = thread["thread"]["id"].as_str().context("Codex started no session.")?.to_owned();
    call(
        "thread/realtime/start",
        json!({
            "threadId": thread, "outputModality": "audio", "version": "v3", "transport": {"type": "webrtc", "sdp": offer},
            "includeStartupContext": false, "delegationAckFiller": false, "prompt": ONLY_LISTEN,
        }),
    )?;
    while let Some(message) = read(&mut output)? {
        // Codex may still take a dictated question for a task. It must not work on it.
        if message["method"] == "turn/started" {
            let turn = &message["params"]["turn"]["id"];
            write(&mut input, json!({"id": 0, "method": "turn/interrupt", "params": {"threadId": thread, "turnId": turn}}))?
        }
        match heard(&message) {
            Some(Heard::Ended(None)) => return Ok(()),
            Some(Heard::Ended(Some(why))) => bail!("{why}"),
            Some(heard) => tell(heard),
            None => {}
        }
    }
    Ok(())
}

fn write(input: &mut impl Write, message: Value) -> Result<()> {
    input.write_all(format!("{message}\n").as_bytes())?;
    Ok(input.flush()?)
}

fn read(output: &mut impl BufRead) -> Result<Option<Value>> {
    let mut line = String::new();
    loop {
        line.clear();
        if output.read_line(&mut line)? == 0 {
            return Ok(None);
        }
        if let Ok(message) = serde_json::from_str(&line) {
            return Ok(Some(message));
        }
    }
}

fn heard(message: &Value) -> Option<Heard> {
    let params = &message["params"];
    let words = |name: &str| params[name].as_str().map(str::to_owned).filter(|_| params["role"] == "user");
    match message["method"].as_str()?.strip_prefix("thread/realtime/")? {
        "sdp" => Some(Heard::Answer(params["sdp"].as_str()?.into())),
        "transcript/delta" => words("delta").map(Heard::More),
        "transcript/done" => words("text").map(Heard::Sentence),
        "error" => Some(Heard::Ended(Some(params["message"].as_str().unwrap_or("Codex stopped listening.").into()))),
        "closed" => Some(Heard::Ended(None)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn listens_and_never_works_on_the_words() {
        let said = [
            r#"{"id":1,"result":{}}"#,
            r#"{"id":2,"result":{"config":{"mcp_servers":{"mail":{"command":"mail"}}}}}"#,
            "not json",
            r#"{"id":3,"result":{"thread":{"id":"t"}}}"#,
            r#"{"id":4,"result":{}}"#,
            r#"{"method":"thread/realtime/sdp","params":{"threadId":"t","sdp":"v=0"}}"#,
            r#"{"method":"thread/realtime/transcript/delta","params":{"role":"user","delta":" Buy"}}"#,
            r#"{"method":"turn/started","params":{"turn":{"id":"u"}}}"#,
            r#"{"method":"thread/realtime/transcript/delta","params":{"role":"assistant","delta":"Sure"}}"#,
            r#"{"method":"thread/realtime/transcript/done","params":{"role":"user","text":" Buy milk."}}"#,
            r#"{"method":"thread/realtime/closed","params":{}}"#,
        ];
        let (mut sent, heard) = (vec![], RefCell::new(vec![]));
        talk(&mut sent, said.join("\n").as_bytes(), "offer".into(), &|h| heard.borrow_mut().push(h)).unwrap();
        assert_eq!(heard.into_inner(), [Heard::Answer("v=0".into()), Heard::More(" Buy".into()), Heard::Sentence(" Buy milk.".into())]);
        let sent: Vec<Value> = String::from_utf8(sent).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(sent[2]["params"]["config"]["mcp_servers"], json!({"mail": {"enabled": false}}));
        assert_eq!((&sent[4]["method"], &sent[4]["params"]["turnId"]), (&json!("turn/interrupt"), &json!("u")));
    }

    #[test]
    fn a_refusal_is_told_in_codexs_words() {
        let said = "{\"id\":1,\"error\":{\"message\":\"Sign in first.\"}}\n";
        let error = talk(vec![], said.as_bytes(), String::new(), &|_| {}).unwrap_err();
        assert_eq!(error.to_string(), "Sign in first.");
    }
}
