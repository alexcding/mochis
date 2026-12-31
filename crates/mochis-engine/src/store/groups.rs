use super::Store;
use crate::model::{new_id, now};
use crate::{Error, Result};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub id: String,
    pub name: String,
    pub title: String,
    pub instructions: String,
    pub members: Vec<String>,
    pub lead: String,
    pub read_through: i64,
    pub created_at: String,
}

/// A group as the user fills it in.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Draft {
    pub name: String,
    pub title: String,
    pub instructions: String,
    pub members: Vec<MemberOf>,
    pub lead_agent_id: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MemberOf {
    pub agent_id: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Said {
    pub sequence: i64,
    pub id: String,
    /// Empty for the user.
    pub bot: String,
    pub text: String,
    pub task: String,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: String,
    #[serde(skip)]
    pub group: String,
    #[serde(rename = "ownerAgentId")]
    pub bot: String,
    pub instruction: String,
    pub state: String,
    pub error: String,
    #[serde(skip)]
    pub hops: i64,
    /// Whether its bot was given it, or it waits for the bot's task before.
    #[serde(skip)]
    pub started: bool,
}

impl Store {
    pub fn groups(&self) -> Result<Vec<Group>> {
        let ids: Vec<String> = {
            let db = self.db();
            let mut all = db.prepare_cached("SELECT id FROM groups ORDER BY created_at, id")?;
            all.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?
        };
        ids.iter().map(|id| self.group(id)).collect()
    }

    pub fn group(&self, id: &str) -> Result<Group> {
        let db = self.db();
        let found = db
            .query_row("SELECT id, name, title, instructions, lead, read_through, created_at FROM groups WHERE id = ?", [id], |r| {
                Ok(Group { id: r.get(0)?, name: r.get(1)?, title: r.get(2)?, instructions: r.get(3)?, lead: r.get(4)?, read_through: r.get(5)?, created_at: r.get(6)?, members: vec![] })
            })
            .optional()?;
        let mut group = found.ok_or(Error::Gone("This group"))?;
        let mut members = db.prepare_cached("SELECT bot FROM members WHERE grp = ? ORDER BY place")?;
        group.members = members.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(group)
    }

    /// Makes a group, or changes one. A bot that stays keeps its thread and what it has been told.
    pub fn save_group(&self, id: &str, d: &Draft) -> Result<Group> {
        let mut members: Vec<&str> = vec![];
        for m in &d.members {
            if !members.contains(&m.agent_id.as_str()) {
                members.push(&m.agent_id)
            }
        }
        if d.name.trim().is_empty() || members.is_empty() {
            return Err(Error::Invalid("A group needs a name and its bots.".into()));
        }
        let lead = if members.contains(&d.lead_agent_id.as_str()) { d.lead_agent_id.as_str() } else { members[0] };
        let mut db = self.db();
        let tx = db.transaction()?;
        tx.execute(
            "INSERT INTO groups (id, name, title, instructions, lead, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (id) DO UPDATE SET name = ?2, title = ?3, instructions = ?4, lead = ?5",
            params![id, d.name.trim(), d.title.trim(), d.instructions.trim(), lead, now()],
        )?;
        let kept = members.iter().map(|m| format!("'{}'", m.replace('\'', "''"))).collect::<Vec<_>>().join(",");
        tx.execute(&format!("DELETE FROM members WHERE grp = ? AND bot NOT IN ({kept})"), [id])?;
        for (place, bot) in members.iter().enumerate() {
            let known: bool = tx.query_row("SELECT count(*) FROM bots WHERE id = ?", [bot], |r| r.get(0))?;
            if !known {
                return Err(Error::Gone("A bot in this group"));
            }
            tx.execute(
                "INSERT INTO members (grp, bot, place) VALUES (?1, ?2, ?3) ON CONFLICT (grp, bot) DO UPDATE SET place = ?3",
                params![id, bot, place as i64],
            )?;
        }
        tx.commit()?;
        drop(db);
        self.group(id)
    }

    pub fn remove_group(&self, id: &str) -> Result<()> {
        let done = self.db().execute("DELETE FROM groups WHERE id = ?", [id])?;
        if done == 0 { Err(Error::Gone("This group")) } else { Ok(()) }
    }

    /// The thread a bot talks in for a group, if it has one yet.
    pub fn member_thread(&self, group: &str, bot: &str) -> Result<Option<String>> {
        let found: Option<Option<String>> = self.db().query_row("SELECT thread FROM members WHERE grp = ? AND bot = ?", [group, bot], |r| r.get(0)).optional()?;
        found.ok_or(Error::Gone("This bot in the group"))
    }

    pub fn set_member_thread(&self, group: &str, bot: &str, thread: &str) -> Result<()> {
        self.db().execute("UPDATE members SET thread = ?3 WHERE grp = ?1 AND bot = ?2", [group, bot, thread])?;
        Ok(())
    }

    /// The group and bot whose thread this is.
    pub fn group_of(&self, thread: &str) -> Result<Option<(String, String)>> {
        Ok(self.db().query_row("SELECT grp, bot FROM members WHERE thread = ?", [thread], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// What was said in a group after `after`, oldest first.
    pub fn said(&self, group: &str, after: i64) -> Result<Vec<Said>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT sequence, id, bot, text, task, created_at FROM said WHERE grp = ? AND sequence > ? ORDER BY sequence")?;
        let said = all
            .query_map(params![group, after], |r| Ok(Said { sequence: r.get(0)?, id: r.get(1)?, bot: r.get(2)?, text: r.get(3)?, task: r.get(4)?, created_at: r.get(5)? }))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(said)
    }

    pub fn say(&self, group: &str, bot: &str, text: &str, task: &str) -> Result<Said> {
        let (id, at) = (new_id(), now());
        let sequence: i64 = self.db().query_row(
            "INSERT INTO said SELECT ?1, coalesce(max(sequence), 0) + 1, ?2, ?3, ?4, ?5, ?6 FROM said WHERE grp = ?1 RETURNING sequence",
            params![group, id, bot, text, task, at],
            |r| r.get(0),
        )?;
        Ok(Said { sequence, id, bot: bot.into(), text: text.into(), task: task.into(), created_at: at })
    }

    /// What a bot hasn't been told of a group yet, and marks it told.
    pub fn untold(&self, group: &str, bot: &str) -> Result<Vec<Said>> {
        let seen: i64 = self.db().query_row("SELECT seen FROM members WHERE grp = ? AND bot = ?", [group, bot], |r| r.get(0))?;
        let new = self.said(group, seen)?;
        if let Some(last) = new.last() {
            self.db().execute("UPDATE members SET seen = ?3 WHERE grp = ?1 AND bot = ?2", params![group, bot, last.sequence])?;
        }
        Ok(new.into_iter().filter(|s| s.bot != bot).collect())
    }

    pub fn read_group(&self, group: &str, through: i64) -> Result<()> {
        self.db().execute("UPDATE groups SET read_through = max(read_through, ?2) WHERE id = ?1", params![group, through])?;
        Ok(())
    }

    pub fn add_task(&self, group: &str, bot: &str, instruction: &str, hops: i64) -> Result<Task> {
        let task = Task { id: new_id(), group: group.into(), bot: bot.into(), instruction: instruction.into(), state: "running".into(), error: String::new(), hops, started: false };
        self.db().execute(
            "INSERT INTO tasks (id, grp, bot, instruction, state, hops, created_at) VALUES (?1, ?2, ?3, ?4, 'running', ?5, ?6)",
            params![task.id, group, bot, instruction, hops, now()],
        )?;
        Ok(task)
    }

    pub fn tasks(&self, group: &str) -> Result<Vec<Task>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT id, grp, bot, instruction, state, error, hops, started FROM tasks WHERE grp = ? ORDER BY created_at, rowid")?;
        let tasks = all
            .query_map([group], |r| Ok(Task { id: r.get(0)?, group: r.get(1)?, bot: r.get(2)?, instruction: r.get(3)?, state: r.get(4)?, error: r.get(5)?, hops: r.get(6)?, started: r.get(7)? }))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    /// Tasks that were running when the engine stopped: no turn will end them now.
    pub fn fail_running_tasks(&self, why: &str) -> Result<usize> {
        Ok(self.db().execute("UPDATE tasks SET state = 'failed', error = ? WHERE state = 'running'", [why])?)
    }

    /// The tasks of one bot that run, in any group, or one group.
    pub fn running_tasks(&self, bot: &str, group: Option<&str>) -> Result<Vec<Task>> {
        let db = self.db();
        let mut all = db.prepare_cached("SELECT id, grp, bot, instruction, state, error, hops, started FROM tasks WHERE bot = ?1 AND state = 'running' AND (?2 IS NULL OR grp = ?2) ORDER BY created_at, rowid")?;
        let tasks = all
            .query_map(params![bot, group], |r| Ok(Task { id: r.get(0)?, group: r.get(1)?, bot: r.get(2)?, instruction: r.get(3)?, state: r.get(4)?, error: r.get(5)?, hops: r.get(6)?, started: r.get(7)? }))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(tasks)
    }

    /// Notes that a task's bot was given it.
    pub fn start_task(&self, id: &str) -> Result<()> {
        self.db().execute("UPDATE tasks SET started = 1 WHERE id = ?", [id])?;
        Ok(())
    }

    /// Ends a task. Only one that runs, so that a late end doesn't undo a stop.
    pub fn end_task(&self, id: &str, state: &str, error: &str) -> Result<bool> {
        Ok(self.db().execute("UPDATE tasks SET state = ?2, error = ?3 WHERE id = ?1 AND state = 'running'", [id, state, error])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::super::bots::tests::bot;
    use super::*;

    fn draft(members: &[&str], lead: &str) -> Draft {
        Draft { name: "Team".into(), members: members.iter().map(|m| MemberOf { agent_id: (*m).into() }).collect(), lead_agent_id: lead.into(), ..Default::default() }
    }

    #[test]
    fn a_group_has_routines_of_its_own() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t-a").unwrap();
        store.save_group("g", &draft(&["a"], "a")).unwrap();
        let daily = crate::schedule::Schedule::Daily { time: "09:00".into() };
        let r = store.add_routine("g", "Standup", "Say what's next.", true, "UTC", daily.clone()).unwrap();
        assert_eq!((r.group.as_deref(), r.bot.as_str()), (Some("g"), ""));
        store.add_routine("a", "Own", "Tea.", true, "UTC", daily).unwrap();
        assert_eq!(store.routines("g").unwrap().len(), 1, "a bot's aren't the group's");
        assert_eq!(store.routines("a").unwrap().len(), 1);
        store.remove_group("g").unwrap();
        assert!(store.routines("g").unwrap().is_empty(), "they end with it");
    }

    #[test]
    fn a_removed_bot_leaves_its_groups_with_a_lead_and_no_work() {
        let store = Store::in_memory().unwrap();
        for id in ["a", "b"] {
            store.add_bot(&bot(id), &format!("t-{id}")).unwrap();
        }
        store.save_group("g", &draft(&["a", "b"], "a")).unwrap();
        let task = store.add_task("g", "a", "Plan it", 0).unwrap();
        store.add_task("g", "b", "Check it", 0).unwrap();
        store.remove_bot("a").unwrap();
        let g = store.group("g").unwrap();
        assert_eq!((g.members, g.lead), (vec!["b".to_owned()], "b".to_owned()));
        let tasks = store.tasks("g").unwrap();
        assert_eq!(tasks.iter().find(|t| t.id == task.id).unwrap().state, "stopped");
        assert_eq!(store.running_tasks("b", Some("g")).unwrap().len(), 1, "the others' work goes on");
        assert_eq!(store.fail_running_tasks("restarted").unwrap(), 1);
        assert!(store.running_tasks("b", None).unwrap().is_empty());
    }

    #[test]
    fn a_group_keeps_its_bots_and_what_each_was_told() {
        let store = Store::in_memory().unwrap();
        for id in ["a", "b", "c"] {
            store.add_bot(&bot(id), &format!("t-{id}")).unwrap();
        }
        let g = store.save_group("g", &draft(&["a", "b", "b"], "z")).unwrap();
        assert_eq!((g.members.clone(), g.lead.as_str()), (vec!["a".to_owned(), "b".to_owned()], "a"), "no repeats, and a lead from the group");
        assert!(store.save_group("h", &draft(&[], "")).is_err() && store.save_group("h", &draft(&["nobody"], "")).is_err());
        store.set_member_thread("g", "b", "tb").unwrap();
        assert_eq!(store.group_of("tb").unwrap(), Some(("g".into(), "b".into())));

        store.say("g", "", "Hello", "").unwrap();
        store.say("g", "a", "Hi", "").unwrap();
        let told: Vec<_> = store.untold("g", "a").unwrap().into_iter().map(|s| s.text).collect();
        assert_eq!(told, ["Hello"], "not its own");
        assert!(store.untold("g", "a").unwrap().is_empty(), "nothing twice");
        assert_eq!(store.untold("g", "b").unwrap().len(), 2);

        let g = store.save_group("g", &draft(&["b", "c"], "c")).unwrap();
        assert_eq!((g.members.len(), g.lead.as_str()), (2, "c"));
        assert_eq!(store.member_thread("g", "b").unwrap().as_deref(), Some("tb"), "b stayed");
        assert!(store.member_thread("g", "a").is_err(), "a left");
        store.remove_group("g").unwrap();
        assert!(store.group("g").is_err() && store.group_of("tb").unwrap().is_none());
    }

    #[test]
    fn a_task_ends_once() {
        let store = Store::in_memory().unwrap();
        store.add_bot(&bot("a"), "t").unwrap();
        store.save_group("g", &draft(&["a"], "a")).unwrap();
        let t = store.add_task("g", "a", "Do it", 0).unwrap();
        assert!(store.end_task(&t.id, "stopped", "").unwrap());
        assert!(!store.end_task(&t.id, "completed", "").unwrap(), "a late end doesn't undo a stop");
        assert_eq!(store.tasks("g").unwrap()[0].state, "stopped");
    }
}
