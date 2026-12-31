//! What the engine and the app talk about, as the app reads it.
use cascade_chat::contracts::orchestration::{ProviderKind, RuntimeMode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The tool a bot runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Claude,
    Codex,
}

impl Provider {
    pub const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.id() == id)
    }

    pub fn kind(self) -> ProviderKind {
        match self {
            Self::Claude => ProviderKind::ClaudeAgent,
            Self::Codex => ProviderKind::Codex,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub provider: Provider,
    pub model: String,
    pub reasoning_effort: String,
    pub avatar_seed: String,
    pub workspace_path: String,
    pub preview: String,
    pub created_at: String,
    pub updated_at: String,
    #[serde(skip)]
    pub access: Access,
}

impl Bot {
    /// The model and how hard it thinks, as `cascade-chat` takes them.
    pub fn selection(&self) -> Value {
        let mut selection = json!({"provider": self.provider.kind(), "model": self.model});
        if !self.reasoning_effort.is_empty() {
            let key = if self.provider == Provider::Claude { "effort" } else { "reasoningEffort" };
            selection["options"] = json!({key: self.reasoning_effort});
        }
        selection
    }
}

/// What a bot may do without asking.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Access {
    pub access: String,
    pub auto_approve: bool,
}

impl Access {
    /// A bot kept to its folder runs its commands in a sandbox; one that may go anywhere asks first, unless it was
    /// given everything.
    pub fn mode(&self) -> RuntimeMode {
        match (self.access.as_str(), self.auto_approve) {
            ("full", true) => RuntimeMode::FullAccess,
            ("full", false) => RuntimeMode::ApprovalRequired,
            _ => RuntimeMode::Sandboxed,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Memory {
    pub id: String,
    pub text: String,
    /// Who wrote it: `user` or `bot`.
    pub origin: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Message {
    pub id: String,
    pub turn_id: String,
    pub author: &'static str,
    pub text: String,
    pub created_at: String,
    pub status: &'static str,
    pub item_type: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question_prompt: Option<Value>,
    /// The files that came with it, as `{id, name}`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<Value>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reactions: Vec<Value>,
}

/// The rules every bot reads, and what the user says about themselves.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SharedInstructions {
    pub enabled: bool,
    pub about_user: String,
    pub rules: String,
}

pub fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_level_has_its_mode() {
        let mode = |access: &str, auto_approve| Access { access: access.into(), auto_approve }.mode();
        assert_eq!(mode("full", true), RuntimeMode::FullAccess);
        assert_eq!(mode("full", false), RuntimeMode::ApprovalRequired);
        for kept in [mode("workspace", true), mode("workspace", false), Access::default().mode()] {
            assert_eq!(kept, RuntimeMode::Sandboxed)
        }
    }
}
