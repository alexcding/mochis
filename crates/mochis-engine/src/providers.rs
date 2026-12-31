//! Which of the command-line tools are on this Mac and signed in. The accounts are the tools' own.
use crate::model::Provider;
use serde_json::{Value, json};
use std::time::Duration;
use tokio::process::Command;

/// How hard each tool can think, by its own names, and what it does unless told.
fn efforts(provider: Provider) -> (&'static [&'static str], &'static str) {
    match provider {
        Provider::Claude => (&["low", "medium", "high"], "medium"),
        Provider::Codex => (&["low", "medium", "high", "xhigh"], "medium"),
    }
}

fn name(provider: Provider) -> &'static str {
    match provider {
        Provider::Claude => "Claude",
        Provider::Codex => "Codex",
    }
}

pub async fn status() -> Value {
    let (claude, codex) = tokio::join!(check(Provider::Claude), check(Provider::Codex));
    json!({"providers": [claude, codex]})
}

async fn check(provider: Provider) -> Value {
    let args: &[&str] = match provider {
        Provider::Claude => &["auth", "status"],
        Provider::Codex => &["login", "status"],
    };
    let run = Command::new(provider.id()).args(args).stdin(std::process::Stdio::null()).kill_on_drop(true).output();
    let (state, message) = match tokio::time::timeout(Duration::from_secs(15), run).await {
        Ok(Ok(out)) if out.status.success() => ("available", String::new()),
        Ok(Ok(_)) => ("signed-out", format!("Sign in to {} in Terminal.", name(provider))),
        Ok(Err(_)) => ("missing", format!("{} isn't on this Mac.", name(provider))),
        Err(_) => ("error", format!("{} didn't answer.", name(provider))),
    };
    json!({"id": provider.id(), "displayName": name(provider), "state": state, "message": message})
}

/// The models of every tool, as the app lists them.
pub fn models(chat: &[cascade_chat::ProviderInfo]) -> Value {
    let of = |provider: Provider| chat.iter().filter(move |i| i.provider == provider.kind()).flat_map(|i| &i.models);
    let all = Provider::ALL.into_iter().flat_map(|provider| {
        let (supported, default) = efforts(provider);
        of(provider).map(move |m| {
            json!({"provider": provider.id(), "id": m.slug, "name": m.name, "supportedReasoningEfforts": supported, "defaultReasoningEffort": default})
        })
    });
    Value::Array(all.collect())
}
