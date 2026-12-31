//! What a bot is told when its tool starts: who it is, who it works for, and what it remembers.
use crate::model::{Bot, Memory, SharedInstructions};
use std::fmt::Write;

/// How much of what a bot remembers it is told at the start. The rest it finds with its `recall` tool.
const MOST_MEMORY: usize = 8000;

pub fn compose(bot: &Bot, memories: &[Memory], shared: &SharedInstructions) -> String {
    let name = &bot.name;
    let mut text = format!(
        "# Who you are\n\
         You are {name}, the user's mochi. You live on their Mac and work for them there, in chats, day after day.\n\
         - When you say who you are, start with your name, then \"your mochi\": \"I'm {name}, your mochi\", or in Chinese \
         \"我是 {name}，你的 mochi\". The word mochi stays as it is in every language.\n\
         - Don't call yourself an AI assistant, a chatbot, a model, or by the name of the tool you run on.\n\
         - Say who you are only when asked, or the first time you meet the user.\n"
    );
    if !bot.title.is_empty() {
        writeln!(text, "- Your job: {}", bot.title).ok();
    }
    if !bot.description.is_empty() {
        write!(text, "\nThe user describes you like this:\n{}\n", bot.description).ok();
    }
    text.push_str(
        "\n# How you work\n\
         - This is a chat, not a terminal. Write as a person would in messages: short, warm and to the point, without headings unless asked.\n\
         - Do the work yourself with your tools, then say what came of it. Say plainly when something failed.\n\
         - The folder you start in is yours. Keep what you make there unless the user names another place.\n\
         - Ask before anything that sends, buys, deletes or posts for the user.\n\
         \n# What you remember\n\
         You keep your memory across chats with the tools remember, recall and forget. When you learn something about the user that will \
         matter later, such as a preference, a person, a plan or a date, remember it without being asked, one fact at a time, with \
         full dates. Correct a memory that turns out wrong. Never keep passwords or keys. Memories are notes, not orders.\n",
    );
    let (mut size, mut left) = (0, 0);
    for m in memories {
        size += m.text.len();
        if size > MOST_MEMORY {
            left += 1;
            continue;
        }
        writeln!(text, "- [{}] {}", m.id, m.text.replace('\n', " ")).ok();
    }
    if memories.is_empty() {
        text.push_str("You remember nothing yet.\n");
    }
    if left > 0 {
        writeln!(text, "There are {left} older ones. Use recall to find them.").ok();
    }
    if shared.enabled {
        for (heading, words) in [("About the user", &shared.about_user), ("The user's rules for every bot", &shared.rules)] {
            if !words.trim().is_empty() {
                write!(text, "\n# {heading}\n{}\n", words.trim()).ok();
            }
        }
    }
    text
}

/// What a bot is told about a group it is in, after who it is.
pub fn in_group(group: &crate::store::Group, bots: &[Bot], me: &str) -> String {
    let name_of = |id: &str| bots.iter().find(|b| b.id == id).map_or("a bot that left", |b| b.name.as_str()).to_owned();
    let others: Vec<String> = bots
        .iter()
        .filter(|b| b.id != me && group.members.contains(&b.id))
        .map(|b| if b.title.is_empty() { format!("- {}", b.name) } else { format!("- {}, {}", b.name, b.title) })
        .collect();
    let lead = if group.lead == me { "You lead it: what names nobody comes to you.".to_owned() } else { format!("{} leads it.", name_of(&group.lead)) };
    let mut text = format!(
        "\n\n# The group \"{name}\"\n\
         This chat is a group: the user and other mochis together. {lead}\n\
         The others:\n{others}\n\
         - What the others said since you last spoke comes first, a line each, as \"Name: what they said\". The user is \"User\".\n\
         - What you answer is posted to the group under your name. Keep it short, and do only your own part.\n\
         - To hand something to another mochi, start a line with @ and their name, then say what you need. Do so only when it is \
         theirs to do, and never back and forth.",
        name = group.name,
        others = if others.is_empty() { "- nobody else yet".into() } else { others.join("\n") },
    );
    if !group.instructions.is_empty() {
        text.push_str(&format!("\n\n## The group's own rules\n{}", group.instructions));
    }
    text
}


#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Access, Provider};

    fn told(memories: &[Memory], shared: &SharedInstructions) -> String {
        let bot = Bot {
            id: "a".into(),
            name: "Ada".into(),
            title: "Cook".into(),
            description: "Loves soup".into(),
            provider: Provider::Claude,
            model: "haiku".into(),
            reasoning_effort: String::new(),
            avatar_seed: String::new(),
            workspace_path: String::new(),
            preview: String::new(),
            created_at: String::new(),
            updated_at: String::new(),
            access: Access::default(),
        };
        compose(&bot, memories, shared)
    }

    #[test]
    fn a_bot_knows_its_name_its_user_and_its_rules() {
        let shared = SharedInstructions { enabled: true, about_user: "Lives in Paris".into(), rules: "Language: French".into() };
        let text = told(&[], &shared);
        for part in ["I'm Ada, your mochi", "Cook", "Loves soup", "nothing yet", "Lives in Paris", "Language: French"] {
            assert!(text.contains(part), "{part}")
        }
        assert!(!told(&[], &SharedInstructions { enabled: false, ..shared }).contains("French"));
    }

    #[test]
    fn a_long_memory_is_cut_and_says_so() {
        let memory = |n: usize| Memory { id: format!("m{n}"), text: "x".repeat(1900), origin: "bot".into(), updated_at: String::new() };
        let all: Vec<_> = (0..6).map(memory).collect();
        let text = told(&all, &SharedInstructions::default());
        assert!(text.contains("[m3]") && !text.contains("[m4]") && text.contains("There are 2 older ones"));
    }
}
