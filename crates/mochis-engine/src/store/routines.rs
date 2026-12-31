use super::Store;
use crate::model::{new_id, now};
use crate::schedule::{Schedule, zone};
use crate::{Error, Result};
use chrono::{DateTime, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Routine {
    pub id: String,
    #[serde(rename = "agentId")]
    pub bot: String,
    pub name: String,
    pub instruction: String,
    pub active: bool,
    pub timezone: String,
    #[serde(skip)]
    pub schedule: Schedule,
    #[serde(skip)]
    pub next_run_at: Option<String>,
    #[serde(skip)]
    counts_from: String,
    /// The group it belongs to, in place of a bot.
    #[serde(rename = "channelId", skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

impl Routine {
    /// As the app reads it: the schedule and the next run together.
    pub fn shown(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["trigger"] = json!({"schedule": self.schedule, "nextRunAt": self.next_run_at});
        v["pausedByRun"] = serde_json::Value::Null;
        v
    }

    /// When it runs next after `after`, if it still does.
    fn next_after(&self, after: DateTime<Utc>) -> Option<String> {
        let from = DateTime::parse_from_rfc3339(&self.counts_from).map_or(after, |t| t.with_timezone(&Utc));
        let next = self.schedule.next(zone(&self.timezone), after, from)?;
        Some(next.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    }
}

/// What can be changed about a routine. What is left out stays.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RoutineChange {
    pub name: Option<String>,
    pub instruction: Option<String>,
    pub active: Option<bool>,
    pub timezone: Option<String>,
    pub schedule: Option<Schedule>,
}

const COLUMNS: &str = "id, bot, name, instruction, active, timezone, schedule, next_run_at, counts_from, grp";

fn read(row: &Row) -> rusqlite::Result<Routine> {
    let schedule: String = row.get(6)?;
    Ok(Routine {
        id: row.get(0)?,
        bot: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
        name: row.get(2)?,
        instruction: row.get(3)?,
        active: row.get(4)?,
        timezone: row.get(5)?,
        schedule: serde_json::from_str(&schedule).unwrap_or(Schedule::Once { date: "1970-01-01".into(), time: "00:00".into() }),
        next_run_at: row.get(7)?,
        counts_from: row.get(8)?,
        group: row.get(9)?,
    })
}

fn checked(name: &str, instruction: &str, schedule: &Schedule) -> Result<()> {
    if name.trim().is_empty() || instruction.trim().is_empty() {
        return Err(Error::Invalid("A routine needs a name and what to do.".into()));
    }
    schedule.check().map_err(|why| Error::Invalid(why.into()))
}

// Each of these takes the routine's owner: a bot's id, or a group's.
impl Store {
    pub fn routines(&self, bot: &str) -> Result<Vec<Routine>> {
        let db = self.db();
        let mut all = db.prepare_cached(&format!("SELECT {COLUMNS} FROM routines WHERE bot = ?1 OR grp = ?1 ORDER BY created_at, id"))?;
        let routines = all.query_map([bot], read)?.collect::<rusqlite::Result<_>>()?;
        Ok(routines)
    }

    pub fn routine(&self, bot: &str, id: &str) -> Result<Routine> {
        let found = self.db().query_row(&format!("SELECT {COLUMNS} FROM routines WHERE id = ?1 AND (bot = ?2 OR grp = ?2)"), [id, bot], read).optional()?;
        found.ok_or(Error::Gone("This routine"))
    }

    pub fn add_routine(&self, bot: &str, name: &str, instruction: &str, active: bool, timezone: &str, schedule: Schedule) -> Result<Routine> {
        checked(name, instruction, &schedule)?;
        let at = now();
        let group = self.db().query_row("SELECT EXISTS (SELECT 1 FROM groups WHERE id = ?)", [bot], |r| r.get::<_, bool>(0))?;
        let mut routine = Routine {
            group: group.then(|| bot.to_owned()),
            id: new_id(),
            bot: if group { String::new() } else { bot.into() },
            name: name.trim().into(),
            instruction: instruction.trim().into(),
            active,
            timezone: timezone.into(),
            schedule,
            next_run_at: None,
            counts_from: at.clone(),
        };
        routine.next_run_at = routine.next_after(Utc::now()).filter(|_| active);
        self.db().execute(
            &format!("INSERT INTO routines ({COLUMNS}, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?9)"),
            params![
                routine.id, (!group).then_some(&routine.bot), routine.name, routine.instruction, routine.active, routine.timezone,
                serde_json::to_string(&routine.schedule).map_err(anyhow::Error::from)?, routine.next_run_at, at, routine.group
            ],
        )?;
        Ok(routine)
    }

    pub fn change_routine(&self, bot: &str, id: &str, c: RoutineChange) -> Result<Routine> {
        let old = self.routine(bot, id)?;
        let timing = c.schedule.is_some() || c.timezone.is_some();
        let mut new = Routine {
            name: c.name.map_or(old.name.clone(), |n| n.trim().into()),
            instruction: c.instruction.map_or(old.instruction.clone(), |i| i.trim().into()),
            active: c.active.unwrap_or(old.active),
            timezone: c.timezone.unwrap_or(old.timezone.clone()),
            schedule: c.schedule.unwrap_or(old.schedule.clone()),
            counts_from: if timing { now() } else { old.counts_from.clone() },
            ..old.clone()
        };
        checked(&new.name, &new.instruction, &new.schedule)?;
        // One that was paused or changed counts from now; one that runs on keeps its next run.
        new.next_run_at = match (new.active, old.active && !timing) {
            (false, _) => None,
            (true, true) => old.next_run_at.clone(),
            (true, false) => new.next_after(Utc::now()),
        };
        self.db().execute(
            "UPDATE routines SET name = ?3, instruction = ?4, active = ?5, timezone = ?6, schedule = ?7, next_run_at = ?8, counts_from = ?9
             WHERE id = ?1 AND (bot = ?2 OR grp = ?2)",
            params![
                id, bot, new.name, new.instruction, new.active, new.timezone,
                serde_json::to_string(&new.schedule).map_err(anyhow::Error::from)?, new.next_run_at, new.counts_from
            ],
        )?;
        Ok(new)
    }

    pub fn remove_routine(&self, bot: &str, id: &str) -> Result<()> {
        let done = self.db().execute("DELETE FROM routines WHERE id = ?1 AND (bot = ?2 OR grp = ?2)", [id, bot])?;
        if done == 0 { Err(Error::Gone("This routine")) } else { Ok(()) }
    }

    /// The routines whose time has come.
    pub fn due(&self, now: DateTime<Utc>) -> Result<Vec<Routine>> {
        let db = self.db();
        let at = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut all = db.prepare_cached(&format!("SELECT {COLUMNS} FROM routines WHERE active = 1 AND next_run_at <= ? ORDER BY next_run_at"))?;
        let due = all.query_map([at], read)?.collect::<rusqlite::Result<_>>()?;
        Ok(due)
    }

    /// When the next routine of all runs.
    pub fn next_due(&self) -> Result<Option<DateTime<Utc>>> {
        let next: Option<String> = self.db().query_row("SELECT min(next_run_at) FROM routines WHERE active = 1", [], |r| r.get(0))?;
        Ok(next.and_then(|t| DateTime::parse_from_rfc3339(&t).ok()).map(|t| t.with_timezone(&Utc)))
    }

    /// Moves a routine past a run. One that runs once is then done.
    pub fn ran(&self, routine: &Routine, now: DateTime<Utc>) -> Result<()> {
        let next = routine.next_after(now);
        let active = next.is_some();
        self.db().execute("UPDATE routines SET next_run_at = ?2, active = ?3 WHERE id = ?1", params![routine.id, next, active])?;
        Ok(())
    }

    pub fn add_run(&self, message: &str, routine: &Routine) -> Result<()> {
        self.db().execute("INSERT INTO runs VALUES (?1, ?2, ?3, ?4, ?5)", params![message, routine.id, routine.bot, routine.name, now()])?;
        Ok(())
    }

    /// A message sent again for a routine's run shows as that run too.
    pub fn copy_run(&self, from: &str, to: &str) -> Result<()> {
        self.db().execute("INSERT INTO runs SELECT ?2, routine, bot, name, ?3 FROM runs WHERE message = ?1", params![from, to, now()])?;
        Ok(())
    }

    /// The names of the routines that sent each message, by the message.
    pub fn runs(&self, bot: &str) -> Result<HashMap<String, String>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT message, name FROM runs WHERE bot = ?")?;
        let runs = all.query_map([bot], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        Ok(runs)
    }
}

#[cfg(test)]
mod tests {
    use super::super::bots::tests::bot;
    use super::*;

    fn daily() -> Schedule {
        Schedule::Daily { time: "09:00".into() }
    }

    #[test]
    fn a_routine_is_kept_paused_and_moved_past_its_runs() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        let r = store.add_routine("a", " Tea ", "Make tea", true, "Europe/Oslo", daily()).unwrap();
        assert_eq!(store.routine("a", &r.id).unwrap(), r);
        assert!(r.next_run_at.as_deref().is_some_and(|t| t.contains("T08:00:00") || t.contains("T07:00:00")), "{:?}", r.next_run_at);
        assert!(store.routine("b", &r.id).is_err(), "only its own bot's");

        let paused = store.change_routine("a", &r.id, RoutineChange { active: Some(false), ..Default::default() }).unwrap();
        assert!(paused.next_run_at.is_none() && store.next_due().unwrap().is_none());
        let back = store.change_routine("a", &r.id, RoutineChange { active: Some(true), name: Some("Tea time".into()), ..Default::default() }).unwrap();
        assert_eq!((back.name.as_str(), back.next_run_at.is_some()), ("Tea time", true));

        let when = DateTime::parse_from_rfc3339(back.next_run_at.as_ref().unwrap()).unwrap().with_timezone(&Utc);
        assert!(store.due(when - chrono::Duration::seconds(1)).unwrap().is_empty());
        let due = store.due(when).unwrap();
        store.ran(&due[0], when).unwrap();
        let after = store.routine("a", &r.id).unwrap();
        assert_eq!(after.next_run_at.unwrap(), (when + chrono::Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
    }

    #[test]
    fn once_is_done_after_its_run_and_runs_name_their_messages() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        let once = Schedule::Once { date: "2099-01-01".into(), time: "04:00".into() };
        let r = store.add_routine("a", "Later", "Say hi", true, "UTC", once).unwrap();
        store.ran(&r, DateTime::parse_from_rfc3339("2099-01-01T04:00:00Z").unwrap().with_timezone(&Utc)).unwrap();
        assert!(!store.routine("a", &r.id).unwrap().active);
        store.add_run("m1", &r).unwrap();
        assert_eq!(store.runs("a").unwrap()["m1"], "Later");
        assert!(store.add_routine("a", "", "x", true, "UTC", daily()).is_err());
        store.remove_routine("a", &r.id).unwrap();
        assert!(store.remove_routine("a", &r.id).is_err());
    }
}
