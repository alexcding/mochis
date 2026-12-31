use super::{Gateway, Tool, text_input};
use crate::{Error, Result};
use serde_json::{Value, json};

pub const TOOLS: &[Tool] = &[
    Tool {
        name: "remember",
        about: "Keeps one fact for later chats. To correct a memory you have, give its id in replaces.",
        input: || {
            let fact = json!({"type": "string", "description": "One fact, in a sentence that makes sense by itself, with full dates."});
            text_input(json!({"text": fact, "replaces": {"type": "string", "description": "The id of the memory this corrects."}}), &["text"])
        },
        run: remember,
    },
    Tool {
        name: "recall",
        about: "Finds what you remember by words in it, with the ids.",
        input: || text_input(json!({"words": {"type": "string"}}), &["words"]),
        run: recall,
    },
    Tool {
        name: "forget",
        about: "Drops one memory, by its id. Use it when the user asks, or when it is no longer true.",
        input: || text_input(json!({"id": {"type": "string"}}), &["id"]),
        run: forget,
    },
];

fn word<'a>(input: &'a Value, key: &str) -> Result<&'a str> {
    input[key].as_str().filter(|v| !v.trim().is_empty()).ok_or_else(|| Error::Invalid(format!("{key} is missing.")))
}

fn changed(gateway: &Gateway, bot: &str) {
    gateway.tell(json!({"type": "memories-changed", "agentId": bot}))
}

fn remember(gateway: &Gateway, bot: &str, input: &Value) -> Result<String> {
    let text = word(input, "text")?;
    let id = match input["replaces"].as_str().filter(|id| !id.is_empty()) {
        Some(id) => {
            gateway.store.change_memory(bot, id, text)?;
            id.to_owned()
        }
        None => gateway.store.remember(bot, text, "bot")?.id,
    };
    changed(gateway, bot);
    Ok(format!("Remembered, as {id}."))
}

fn recall(gateway: &Gateway, bot: &str, input: &Value) -> Result<String> {
    let found = gateway.store.recall(bot, word(input, "words")?)?;
    if found.is_empty() {
        return Ok("You remember nothing with these words.".into());
    }
    Ok(found.iter().take(20).map(|m| format!("[{}] {} ({})", m.id, m.text, m.updated_at)).collect::<Vec<_>>().join("\n"))
}

fn forget(gateway: &Gateway, bot: &str, input: &Value) -> Result<String> {
    gateway.store.forget(bot, word(input, "id")?)?;
    changed(gateway, bot);
    Ok("Forgotten.".into())
}
