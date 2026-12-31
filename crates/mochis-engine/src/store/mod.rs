//! Bots, their memories and the settings, in one SQLite file. Each call is a few rows on this Mac, so it is made
//! where it is needed, and the lock is never held across an await.
mod bots;
mod groups;
mod memories;
mod sides;
mod routines;

pub use bots::Change;
pub use groups::{Draft, Group, MemberOf, Said, Task};
pub use sides::Side;
pub use routines::{Routine, RoutineChange};

use crate::Result;
use anyhow::Context;
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// Raised with each change of the tables, together with what brings an older file up to it.
const VERSION: i64 = 3;

pub struct Store(Mutex<Connection>);

impl Store {
    pub fn open(file: &Path) -> Result<Self> {
        Self::prepare(Connection::open(file).with_context(|| format!("open {}", file.display()))?)
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?)
    }

    fn prepare(db: Connection) -> Result<Self> {
        db.execute_batch("PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        if version > VERSION {
            return Err(anyhow::anyhow!("these bots were kept by a newer Mochis").into());
        }
        db.execute_batch(include_str!("schema.sql"))?;
        // Version 1 had routines for bots only.
        let for_groups: bool = db.query_row("SELECT count(*) FROM pragma_table_info('routines') WHERE name = 'grp'", [], |r| r.get::<_, i64>(0))? > 0;
        if !for_groups {
            let table = include_str!("schema.sql");
            let start = table.find("CREATE TABLE IF NOT EXISTS routines").expect("the routines' table");
            let new = &table[start..start + table[start..].find(") STRICT;").expect("its end") + ") STRICT;".len()];
            db.execute_batch(&format!(
                "BEGIN; ALTER TABLE routines RENAME TO routines_v1; {new}
                 INSERT INTO routines (id, bot, name, instruction, active, timezone, schedule, next_run_at, counts_from, created_at)
                 SELECT id, bot, name, instruction, active, timezone, schedule, next_run_at, counts_from, created_at FROM routines_v1;
                 DROP TABLE routines_v1;
                 CREATE INDEX IF NOT EXISTS routines_due ON routines (next_run_at) WHERE active = 1; COMMIT;"
            ))?;
        }
        // Version 2 gave each task to its bot at once.
        let waits: bool = db.query_row("SELECT count(*) FROM pragma_table_info('tasks') WHERE name = 'started'", [], |r| r.get::<_, i64>(0))? > 0;
        if !waits {
            db.execute_batch("ALTER TABLE tasks ADD COLUMN started INTEGER NOT NULL DEFAULT 1")?;
        }
        db.pragma_update(None, "user_version", VERSION)?;
        Ok(Self(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        // A panic between statements leaves the file as it was, so what a poisoned lock guards is still good.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn setting<T: DeserializeOwned + Default>(&self, key: &str) -> Result<T> {
        let text: Option<String> = self.db().query_row("SELECT value FROM settings WHERE key = ?", [key], |r| r.get(0)).optional()?;
        Ok(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default())
    }

    pub fn set_setting(&self, key: &str, value: &impl Serialize) -> Result<()> {
        let text = serde_json::to_string(value).context("write a setting")?;
        self.db().execute("INSERT INTO settings VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = ?2", [key, &text])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn tasks_from_version_2_count_as_given() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bots.db");
        {
            let db = rusqlite::Connection::open(&file).unwrap();
            db.execute_batch(
                "CREATE TABLE tasks (id TEXT PRIMARY KEY, grp TEXT NOT NULL, bot TEXT NOT NULL, instruction TEXT NOT NULL,
                 state TEXT NOT NULL, error TEXT NOT NULL DEFAULT '', hops INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL) STRICT;
                 INSERT INTO tasks VALUES ('t', 'g', 'b', 'Plan', 'completed', '', 0, '2026'); PRAGMA user_version = 2;",
            )
            .unwrap();
        }
        let store = super::Store::open(&file).unwrap();
        let started: bool = store.db().query_row("SELECT started FROM tasks WHERE id = 't'", [], |r| r.get(0)).unwrap();
        assert!(started);
    }

    #[test]
    fn routines_from_version_1_stay() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("bots.db");
        let old = rusqlite::Connection::open(&file).unwrap();
        old.execute_batch(
            "CREATE TABLE bots (id TEXT PRIMARY KEY, name TEXT NOT NULL, title TEXT NOT NULL DEFAULT '', description TEXT NOT NULL DEFAULT '',
               provider TEXT NOT NULL, model TEXT NOT NULL, effort TEXT NOT NULL DEFAULT '', avatar TEXT NOT NULL DEFAULT '',
               access TEXT NOT NULL DEFAULT 'workspace', auto_approve INTEGER NOT NULL DEFAULT 0, preview TEXT NOT NULL DEFAULT '',
               read_at TEXT NOT NULL, created_at TEXT NOT NULL, updated_at TEXT NOT NULL) STRICT;
             CREATE TABLE routines (id TEXT PRIMARY KEY, bot TEXT NOT NULL REFERENCES bots (id) ON DELETE CASCADE, name TEXT NOT NULL,
               instruction TEXT NOT NULL, active INTEGER NOT NULL, timezone TEXT NOT NULL, schedule TEXT NOT NULL, next_run_at TEXT,
               counts_from TEXT NOT NULL, created_at TEXT NOT NULL) STRICT;
             INSERT INTO bots (id, name, provider, model, read_at, created_at, updated_at) VALUES ('a', 'Ada', 'claude', 'haiku', '', '', '');
             INSERT INTO routines VALUES ('r', 'a', 'Tea', 'Make tea.', 1, 'UTC', '{\"kind\":\"daily\",\"time\":\"09:00\"}', NULL, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z');
             PRAGMA user_version = 1;",
        )
        .unwrap();
        drop(old);
        let store = super::Store::open(&file).unwrap();
        let kept = store.routines("a").unwrap();
        assert_eq!((kept.len(), kept[0].name.as_str(), kept[0].group.is_none()), (1, "Tea", true));
    }
}
