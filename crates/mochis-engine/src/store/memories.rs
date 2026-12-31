use super::Store;
use crate::model::{Memory, new_id, now};
use crate::{Error, Result};
use rusqlite::{Row, params};

/// The longest a memory gets. It is a note, not a document.
pub const LONGEST: usize = 2000;

fn read(row: &Row) -> rusqlite::Result<Memory> {
    Ok(Memory { id: row.get(0)?, text: row.get(1)?, origin: row.get(2)?, updated_at: row.get(3)? })
}

fn checked(text: &str) -> Result<&str> {
    match text.trim() {
        "" => Err(Error::Invalid("A memory needs words.".into())),
        text if text.chars().count() > LONGEST => Err(Error::Invalid(format!("Keep a memory under {LONGEST} characters."))),
        text => Ok(text),
    }
}

impl Store {
    /// Sets or clears the user's reaction to a message.
    pub fn react(&self, bot: &str, message: &str, emoji: Option<&str>) -> Result<()> {
        match emoji.map(str::trim).filter(|e| !e.is_empty()) {
            Some(emoji) => self.db().execute(
                "INSERT INTO reactions VALUES (?1, ?2, ?3) ON CONFLICT (message) DO UPDATE SET emoji = ?3",
                params![message, bot, emoji.chars().take(16).collect::<String>()],
            )?,
            None => self.db().execute("DELETE FROM reactions WHERE message = ?1 AND bot = ?2", params![message, bot])?,
        };
        Ok(())
    }

    /// The user's reactions in a bot's chat, by message.
    pub fn reactions(&self, bot: &str) -> Result<std::collections::HashMap<String, String>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT message, emoji FROM reactions WHERE bot = ?")?;
        let found = all.query_map([bot], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(found)
    }

    /// Newest first.
    pub fn memories(&self, bot: &str) -> Result<Vec<Memory>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT id, text, origin, updated_at FROM memories WHERE bot = ? ORDER BY updated_at DESC, rowid DESC")?;
        let memories = all.query_map([bot], read)?.collect::<rusqlite::Result<_>>()?;
        Ok(memories)
    }

    /// Keeps a memory. The same words twice are one.
    pub fn remember(&self, bot: &str, text: &str, origin: &str) -> Result<Memory> {
        let text = checked(text)?;
        if let Some(known) = self.memories(bot)?.into_iter().find(|m| m.text == text) {
            return Ok(known);
        }
        let memory = Memory { id: new_id(), text: text.into(), origin: origin.into(), updated_at: now() };
        self.db().execute(
            "INSERT INTO memories (id, bot, text, origin, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![memory.id, bot, memory.text, memory.origin, memory.updated_at],
        )?;
        Ok(memory)
    }

    pub fn change_memory(&self, bot: &str, id: &str, text: &str) -> Result<()> {
        let done = self.db().execute("UPDATE memories SET text = ?3, updated_at = ?4 WHERE id = ?2 AND bot = ?1", [bot, id, checked(text)?, &now()])?;
        if done == 0 { Err(Error::Gone("This memory")) } else { Ok(()) }
    }

    pub fn forget(&self, bot: &str, id: &str) -> Result<()> {
        let done = self.db().execute("DELETE FROM memories WHERE id = ?2 AND bot = ?1", [bot, id])?;
        if done == 0 { Err(Error::Gone("This memory")) } else { Ok(()) }
    }

    /// The memories with any of these words, the ones with most of them first.
    pub fn recall(&self, bot: &str, words: &str) -> Result<Vec<Memory>> {
        let words: Vec<String> = words.split_whitespace().map(str::to_lowercase).collect();
        let score = |m: &Memory| {
            let text = m.text.to_lowercase();
            words.iter().filter(|w| text.contains(*w)).count()
        };
        let mut found: Vec<_> = self.memories(bot)?.into_iter().map(|m| (score(&m), m)).filter(|(n, _)| *n > 0).collect();
        found.sort_by_key(|(n, _)| std::cmp::Reverse(*n));
        Ok(found.into_iter().map(|(_, m)| m).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::super::bots::tests::bot;
    use super::*;

    #[test]
    fn a_bot_reaches_only_its_own_memories() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "ta").unwrap();
        store.add_bot(&bot("b"), "tb").unwrap();
        let tea = store.remember("a", " Likes green tea ", "bot").unwrap();
        assert_eq!(store.remember("a", "Likes green tea", "bot").unwrap().id, tea.id);
        store.remember("a", "Drinks tea at nine", "bot").unwrap();
        assert_eq!(store.recall("a", "GREEN tea").unwrap()[0].id, tea.id);
        assert!(store.recall("a", "coffee").unwrap().is_empty() && store.recall("b", "tea").unwrap().is_empty());
        assert!(store.forget("b", &tea.id).is_err() && store.change_memory("b", &tea.id, "x").is_err());
        store.change_memory("a", &tea.id, "Likes coffee").unwrap();
        store.forget("a", &tea.id).unwrap();
        assert_eq!(store.memories("a").unwrap().len(), 1);
    }

    #[test]
    fn a_memory_has_words_and_an_end() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        assert!(store.remember("a", "  ", "bot").is_err() && store.remember("a", &"é".repeat(LONGEST + 1), "bot").is_err());
        assert!(store.remember("a", &"é".repeat(LONGEST), "bot").is_ok());
    }
}
