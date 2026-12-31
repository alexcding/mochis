use super::Store;
use crate::model::now;
use crate::{Error, Result};
use rusqlite::{OptionalExtension, params};

#[derive(Clone, Debug, PartialEq)]
pub struct Side {
    pub id: String,
    pub bot: String,
    pub source_message: String,
    pub title: String,
    pub outcome: String,
}

fn read(r: &rusqlite::Row) -> rusqlite::Result<Side> {
    Ok(Side { id: r.get(0)?, bot: r.get(1)?, source_message: r.get(2)?, title: r.get(3)?, outcome: r.get(4)? })
}

impl Store {
    pub fn add_side(&self, id: &str, bot: &str, source_message: &str, title: &str) -> Result<Side> {
        self.db().execute("INSERT INTO sides (id, bot, source_message, title, created_at) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, bot, source_message, title, now()])?;
        self.side(id)
    }

    pub fn side(&self, id: &str) -> Result<Side> {
        let found = self.db().query_row("SELECT id, bot, source_message, title, outcome FROM sides WHERE id = ?", [id], read).optional()?;
        found.ok_or(Error::Gone("This thread"))
    }

    pub fn sides(&self, bot: &str) -> Result<Vec<Side>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT id, bot, source_message, title, outcome FROM sides WHERE bot = ? ORDER BY created_at")?;
        let sides = all.query_map([bot], read)?.collect::<rusqlite::Result<_>>()?;
        Ok(sides)
    }

    pub fn set_side_outcome(&self, id: &str, outcome: &str) -> Result<()> {
        self.db().execute("UPDATE sides SET outcome = ?2 WHERE id = ?1", [id, outcome])?;
        Ok(())
    }

    pub fn remove_side(&self, id: &str) -> Result<()> {
        let done = self.db().execute("DELETE FROM sides WHERE id = ?", [id])?;
        if done == 0 { Err(Error::Gone("This thread")) } else { Ok(()) }
    }

    /// Whose side thread this is.
    pub fn side_of(&self, thread: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT bot FROM sides WHERE id = ?", [thread], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
mod tests {
    use super::super::bots::tests::bot;
    use super::*;

    #[test]
    fn a_side_thread_is_the_bots() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        store.add_side("s", "a", "m1", "Hello").unwrap();
        assert_eq!((store.side_of("s").unwrap().as_deref(), store.bot_of("s").unwrap().as_deref()), (Some("a"), Some("a")));
        store.set_side_outcome("s", "completed").unwrap();
        assert_eq!(store.sides("a").unwrap()[0].outcome, "completed");
        store.remove_side("s").unwrap();
        assert!(store.side("s").is_err() && store.remove_side("s").is_err());
    }
}
