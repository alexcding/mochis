use super::Store;
use crate::model::{Access, Bot, Provider, now};
use crate::{Error, Result};
use rusqlite::{OptionalExtension, Row, params};
use serde::Deserialize;
use std::path::Path;

/// What can be changed about a bot. What is left out stays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Change {
    pub name: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    pub provider: Option<Provider>,
    pub model: Option<String>,
    pub reasoning_effort: Option<String>,
    pub avatar_seed: Option<String>,
}

const COLUMNS: &str = "id, name, title, description, provider, model, effort, avatar, access, auto_approve, preview, created_at, updated_at";

fn read(row: &Row, folders: &Path) -> rusqlite::Result<Bot> {
    let id: String = row.get(0)?;
    Ok(Bot {
        workspace_path: folders.join(&id).to_string_lossy().into_owned(),
        id,
        name: row.get(1)?,
        title: row.get(2)?,
        description: row.get(3)?,
        provider: Provider::parse(&row.get::<_, String>(4)?).unwrap_or(Provider::Claude),
        model: row.get(5)?,
        reasoning_effort: row.get(6)?,
        avatar_seed: row.get(7)?,
        access: Access { access: row.get(8)?, auto_approve: row.get(9)? },
        preview: row.get(10)?,
        created_at: row.get(11)?,
        updated_at: row.get(12)?,
    })
}

impl Store {
    pub fn bots(&self, folders: &Path) -> Result<Vec<Bot>> {
        let db = self.db();
        let mut all = db.prepare_cached(&format!("SELECT {COLUMNS} FROM bots ORDER BY created_at, id"))?;
        let bots = all.query_map([], |r| read(r, folders))?.collect::<rusqlite::Result<_>>()?;
        Ok(bots)
    }

    pub fn bot(&self, id: &str, folders: &Path) -> Result<Bot> {
        let found = self.db().query_row(&format!("SELECT {COLUMNS} FROM bots WHERE id = ?"), [id], |r| read(r, folders)).optional()?;
        found.ok_or(Error::Gone("This bot"))
    }

    pub fn add_bot(&self, b: &Bot, thread: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO bots (id, name, title, description, provider, model, effort, avatar, access, auto_approve, read_at, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11, ?11)",
            params![
                b.id, b.name, b.title, b.description, b.provider.id(), b.model, b.reasoning_effort, b.avatar_seed, b.access.access,
                b.access.auto_approve, b.created_at
            ],
        )?;
        tx.execute("INSERT INTO threads VALUES (?, ?, 0)", [thread, &b.id])?;
        Ok(tx.commit()?)
    }

    pub fn change_bot(&self, id: &str, c: &Change) -> Result<()> {
        let done = self.db().execute(
            "UPDATE bots SET name = coalesce(?2, name), title = coalesce(?3, title), description = coalesce(?4, description),
             provider = coalesce(?5, provider), model = coalesce(?6, model), effort = coalesce(?7, effort), avatar = coalesce(?8, avatar)
             WHERE id = ?1",
            params![id, c.name, c.title, c.description, c.provider.map(Provider::id), c.model, c.reasoning_effort, c.avatar_seed],
        )?;
        if done == 0 { Err(Error::Gone("This bot")) } else { Ok(()) }
    }

    pub fn set_access(&self, id: &str, a: &Access) -> Result<()> {
        let done = self.db().execute("UPDATE bots SET access = ?2, auto_approve = ?3 WHERE id = ?1", params![id, a.access, a.auto_approve])?;
        if done == 0 { Err(Error::Gone("This bot")) } else { Ok(()) }
    }

    /// Ends a bot, with its parts in groups: its tasks stop, and a group it led gets its next bot as the lead.
    pub fn remove_bot(&self, id: &str) -> Result<()> {
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute("UPDATE tasks SET state = 'stopped', error = 'The bot was removed.' WHERE bot = ? AND state = 'running'", [id])?;
        tx.execute("DELETE FROM bots WHERE id = ?", [id])?;
        tx.execute(
            "UPDATE groups SET lead = (SELECT bot FROM members WHERE grp = groups.id ORDER BY place LIMIT 1)
             WHERE lead = ?1 AND EXISTS (SELECT 1 FROM members WHERE grp = groups.id)",
            [id],
        )?;
        Ok(tx.commit()?)
    }

    /// A bot's parts in groups start again in new threads, which are told all the group said.
    pub fn forget_member_threads(&self, bot: &str) -> Result<()> {
        self.db().execute("UPDATE members SET thread = NULL, seen = 0 WHERE bot = ?", [bot])?;
        Ok(())
    }

    /// The last thing said, for the list of chats.
    pub fn set_preview(&self, id: &str, text: &str) -> Result<()> {
        self.db().execute("UPDATE bots SET preview = ?2, updated_at = ?3 WHERE id = ?1", [id, text, &now()])?;
        Ok(())
    }

    pub fn read_at(&self, id: &str) -> Result<String> {
        Ok(self.db().query_row("SELECT read_at FROM bots WHERE id = ?", [id], |r| r.get(0))?)
    }

    pub fn set_read(&self, id: &str, at: &str) -> Result<()> {
        self.db().execute("UPDATE bots SET read_at = max(read_at, ?2) WHERE id = ?1", [id, at])?;
        Ok(())
    }

    /// A bot's threads, oldest first. The last is the one it talks in.
    pub fn threads(&self, bot: &str) -> Result<Vec<String>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT id FROM threads WHERE bot = ? ORDER BY place")?;
        let threads: Vec<String> = all.query_map([bot], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        if threads.is_empty() { Err(Error::Gone("This bot")) } else { Ok(threads) }
    }

    pub fn add_thread(&self, bot: &str, thread: &str) -> Result<()> {
        self.db().execute("INSERT INTO threads SELECT ?1, ?2, max(place) + 1 FROM threads WHERE bot = ?2", [thread, bot])?;
        Ok(())
    }

    /// A bot's threads besides its chat: its part in each group, and its side threads.
    pub fn other_threads(&self, bot: &str) -> Result<Vec<String>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT thread FROM members WHERE bot = ?1 AND thread IS NOT NULL UNION SELECT id FROM sides WHERE bot = ?1")?;
        let threads = all.query_map([bot], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(threads)
    }

    /// Whose thread this is: a bot's chat, or its part in a group.
    pub fn bot_of(&self, thread: &str) -> Result<Option<String>> {
        Ok(self.db().query_row("SELECT bot FROM threads WHERE id = ?1 UNION SELECT bot FROM members WHERE thread = ?1 UNION SELECT bot FROM sides WHERE id = ?1", [thread], |r| r.get(0)).optional()?)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn bot(id: &str) -> Bot {
        Bot {
            id: id.into(),
            name: "Ada".into(),
            title: String::new(),
            description: String::new(),
            provider: Provider::Claude,
            model: "haiku".into(),
            reasoning_effort: "low".into(),
            avatar_seed: String::new(),
            workspace_path: format!("/bots/{id}"),
            preview: String::new(),
            created_at: "2026-01-01T00:00:00.000Z".into(),
            updated_at: "2026-01-01T00:00:00.000Z".into(),
            access: Access { access: "workspace".into(), auto_approve: false },
        }
    }

    #[test]
    fn a_bot_is_kept_changed_and_removed_with_what_is_its_own() {
        let (store, folders) = (Store::in_memory().unwrap(), Path::new("/bots"));
        store.add_bot(&bot("a"), "t1").unwrap();
        assert_eq!(store.bot("a", folders).unwrap(), bot("a"));
        store.change_bot("a", &Change { title: Some("Cook".into()), provider: Some(Provider::Codex), ..Default::default() }).unwrap();
        let changed = store.bot("a", folders).unwrap();
        assert_eq!((&*changed.name, &*changed.title, changed.provider), ("Ada", "Cook", Provider::Codex));

        store.add_thread("a", "t2").unwrap();
        assert_eq!(store.threads("a").unwrap(), ["t1", "t2"]);
        assert_eq!(store.bot_of("t2").unwrap().as_deref(), Some("a"));
        store.remember("a", "Likes tea", "user").unwrap();
        store.remove_bot("a").unwrap();
        assert!(matches!(store.bot("a", folders), Err(Error::Gone(_))));
        assert!(store.bot_of("t2").unwrap().is_none() && store.memories("a").unwrap().is_empty());
        assert!(store.change_bot("a", &Change::default()).is_err());
    }

    #[test]
    fn what_was_read_stays_read() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        store.set_read("a", "2026-03-01T00:00:00.000Z").unwrap();
        store.set_read("a", "2026-02-01T00:00:00.000Z").unwrap();
        assert_eq!(store.read_at("a").unwrap(), "2026-03-01T00:00:00.000Z");
    }
}
