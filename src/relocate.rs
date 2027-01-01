//! Moves what Mochis keeps from `Application Support/Bots`, where it was before the app had its name, to
//! `Application Support/Mochis`. It happens once, when the app starts, before anything opens the folder.
//!
//! The paths that point into the folder go along: the engine keeps each bot's folder in its database, Claude
//! keeps a bot's sessions under a name made from that folder, and the window's rules and stars name files
//! in it. If any of this fails, the folder goes back, and the app uses it where it is.
use anyhow::{Context, Result, bail};
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const OLD: &str = "Library/Application Support/Bots";
const NEW: &str = "Library/Application Support/Mochis";

/// Where everything is kept: the new folder, or the old one while it couldn't be moved.
pub fn root(home: &Path) -> PathBuf {
    let (old, new) = (home.join(OLD), home.join(NEW));
    if old.is_dir() && !new.exists() { old } else { new }
}

/// Moves the old folder, if there is one to move and nothing uses it now.
pub fn run() {
    if std::env::var_os("MOCHIS_DATA").is_some() {
        return;
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    if !home.join(OLD).is_dir() || home.join(NEW).exists() {
        return;
    }
    if let Some(why) = in_use(&home.join(OLD)) {
        return eprintln!("The data folder stays in Bots for now: {why}.");
    }
    let claude = std::env::var_os("CLAUDE_CONFIG_DIR").map_or_else(|| home.join(".claude"), PathBuf::from);
    match relocate(&home, &claude) {
        Ok(()) => eprintln!("Moved the data folder from {} to {}.", home.join(OLD).display(), home.join(NEW).display()),
        Err(e) => eprintln!("The data folder stays in Bots. {e:#}"),
    }
}

/// Another copy of Mochis, or an engine that still runs from the old folder.
fn in_use(old: &Path) -> Option<String> {
    let me = std::process::id().to_string();
    let others = |args: &[&str]| {
        let out = Command::new("/usr/bin/pgrep").args(args).output().ok()?;
        let pids: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(str::to_owned).filter(|p| *p != me).collect();
        (!pids.is_empty()).then_some(pids)
    };
    if others(&["-x", "Mochis"]).or_else(|| others(&["-x", "mochis"])).is_some() {
        return Some("another copy of Mochis is open".into());
    }
    others(&["-f", &format!("{}/", old.display())]).map(|_| "a program still runs from it".into())
}

fn relocate(home: &Path, claude: &Path) -> Result<()> {
    let (old, new) = (home.join(OLD), home.join(NEW));
    fs::rename(&old, &new).context("Couldn't move it")?;
    let (from, to) = (old.to_string_lossy().into_owned(), new.to_string_lossy().into_owned());
    let db = new.join("data/openbot.db");
    let done = (|| {
        // Each of its own files is read first: one that can't be changes nothing.
        let own = read_own(&new, &from, &to)?;
        rewrite_database(&db, &from, &to)?;
        if let Err(e) = write_own(&own, |(_, _, changed)| changed) {
            // Everything goes back to naming the old folder, as the folder does.
            write_own(&own, |(_, was, _)| was).ok();
            if let Err(back) = rewrite_database(&db, &to, &from) {
                eprintln!("The engine's database still names {to}. {back:#}")
            }
            return Err(e);
        }
        Ok(())
    })();
    if let Err(e) = done {
        // The paths still name the old folder, so it goes back to where they point.
        fs::rename(&new, &old).ok();
        return Err(e);
    }
    move_sessions(&claude.join("projects"), &from, &to);
    Ok(())
}

/// The engine's paths, in every table but those of chat messages: what was said stays as it was said.
/// Search indexes are left to the engine, which keeps them itself.
fn rewrite_database(db: &Path, from: &str, to: &str) -> Result<()> {
    if !db.is_file() {
        return Ok(());
    }
    let list = |sql: &str| -> Result<Vec<Vec<String>>> {
        let out = Command::new("/usr/bin/sqlite3").args(["-batch", "-separator", "\t"]).arg(db).arg(sql).output().context("Couldn't run sqlite3")?;
        if !out.status.success() {
            bail!("sqlite3 couldn't read the engine's database. {}", String::from_utf8_lossy(&out.stderr).trim())
        }
        Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| l.split('\t').map(str::to_owned).collect()).collect())
    };
    let indexes: Vec<String> = list("SELECT name FROM sqlite_master WHERE type = 'table' AND sql LIKE 'CREATE VIRTUAL%'")?.into_iter().map(|r| r.join("")).collect();
    let columns = list(
        "SELECT m.name, p.name FROM sqlite_master m JOIN pragma_table_info(m.name) p \
         WHERE m.type = 'table' AND m.name NOT LIKE 'sqlite_%' AND m.sql NOT LIKE 'CREATE VIRTUAL%'",
    )?;
    let quote = |text: &str| text.replace('\'', "''");
    let name = |text: &str| text.replace('"', "\"\"");
    let (from, to) = (quote(from), quote(to));
    let mut script = String::from(".bail on\nPRAGMA busy_timeout = 10000;\nBEGIN IMMEDIATE;\n");
    let mut tables = HashSet::new();
    for row in &columns {
        let [table, column] = &row[..] else { continue };
        let index = indexes.iter().any(|i| table.starts_with(&format!("{i}_")));
        if index || table.to_lowercase().contains("message") {
            continue;
        }
        tables.insert(table.clone());
        let (t, c) = (name(table), name(column));
        script += &format!(
            "UPDATE \"{t}\" SET \"{c}\" = replace(\"{c}\", '{from}/', '{to}/') WHERE typeof(\"{c}\") = 'text' AND instr(\"{c}\", '{from}/') > 0;\n\
             UPDATE \"{t}\" SET \"{c}\" = '{to}' WHERE typeof(\"{c}\") = 'text' AND \"{c}\" = '{from}';\n"
        );
    }
    script += "COMMIT;\nPRAGMA wal_checkpoint(TRUNCATE);\n";
    let mut sqlite = Command::new("/usr/bin/sqlite3").arg("-batch").arg(db).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    sqlite.stdin.take().context("sqlite3 has no input")?.write_all(script.as_bytes())?;
    let out = sqlite.wait_with_output()?;
    if !out.status.success() {
        bail!("Couldn't change the paths in the engine's database. {}", String::from_utf8_lossy(&out.stderr).trim())
    }
    Ok(())
}

/// Mochis's own files: the window's rules and stars, and the others beside them.
/// Its own files that name the old folder: each, as it was, and as it will be.
type Own = Vec<(PathBuf, Vec<u8>, Vec<u8>)>;

fn read_own(root: &Path, from: &str, to: &str) -> Result<Own> {
    let mut own = vec![];
    for entry in fs::read_dir(root)? {
        let path = entry?.path();
        if path.extension().is_none_or(|e| e != "json") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else { continue };
        if !text.contains(from) {
            continue;
        }
        let mut value: Value = serde_json::from_str(&text).with_context(|| format!("Couldn't read {}", path.display()))?;
        replace(&mut value, from, to);
        own.push((path, text.into_bytes(), serde_json::to_vec_pretty(&value)?))
    }
    Ok(own)
}

fn write_own(own: &Own, which: impl Fn(&(PathBuf, Vec<u8>, Vec<u8>)) -> &Vec<u8>) -> Result<()> {
    for file in own {
        // Written beside it first, so the file is whole at any moment. Its permissions stay, as some are private.
        let (path, next) = (&file.0, file.0.with_extension("json.moving"));
        let written = fs::copy(path, &next).and_then(|_| fs::write(&next, which(file))).and_then(|()| fs::rename(&next, path));
        if let Err(e) = written {
            fs::remove_file(&next).ok();
            return Err(e).with_context(|| format!("Couldn't change {}", path.display()));
        }
    }
    Ok(())
}

fn replace(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::String(text) if text == from => *text = to.to_owned(),
        Value::String(text) => *text = text.replace(&format!("{from}/"), &format!("{to}/")),
        Value::Array(all) => all.iter_mut().for_each(|v| replace(v, from, to)),
        Value::Object(all) => all.values_mut().for_each(|v| replace(v, from, to)),
        _ => {}
    }
}

/// Claude keeps a folder's sessions under a name made from its path. The bots' go with their folders, so
/// that they go on with what they were doing. One that can't be moved only starts afresh.
fn move_sessions(projects: &Path, from: &str, to: &str) {
    let (from, to) = (key(from), key(to));
    let Ok(all) = fs::read_dir(projects) else { return };
    for entry in all.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix(&from).filter(|rest| rest.starts_with('-')) else { continue };
        let there = projects.join(format!("{to}{rest}"));
        if there.exists() {
            continue;
        }
        if let Err(e) = fs::rename(entry.path(), &there) {
            eprintln!("Couldn't move Claude's sessions in {name}. {e}")
        }
    }
}

/// Claude's name for a folder: its path, with everything but letters and digits made a dash.
fn key(path: &str) -> String {
    path.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sqlite(db: &Path, sql: &str) -> String {
        let out = Command::new("/usr/bin/sqlite3").arg(db).arg(sql).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    #[test]
    fn claude_names_folders_as_it_does() {
        assert_eq!(key("/Users/a/.cascade/worktrees/Bots-24ff9bc2"), "-Users-a--cascade-worktrees-Bots-24ff9bc2");
        assert_eq!(key("/Users/a/Library/Application Support/Bots"), "-Users-a-Library-Application-Support-Bots");
    }

    #[test]
    fn the_folder_moves_with_what_points_into_it() {
        let home = std::env::temp_dir().join(format!("mochis-relocate-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        let (old, new) = (home.join(OLD), home.join(NEW));
        let (from, to) = (old.to_string_lossy().into_owned(), new.to_string_lossy().into_owned());
        let bot = format!("{from}/agents/Agents/agent-1");
        fs::create_dir_all(old.join("data")).unwrap();
        fs::create_dir_all(&bot).unwrap();
        let db = old.join("data/openbot.db");
        sqlite(&db, &format!(
            "PRAGMA journal_mode = wal;
             CREATE TABLE projection_agents (agent_id TEXT, agent_json TEXT, sort_order INTEGER);
             CREATE TABLE projection_thread_messages (id TEXT, message_json TEXT);
             CREATE VIRTUAL TABLE search USING fts5(body);
             INSERT INTO projection_agents VALUES ('1', '{{\"workspacePath\":\"{bot}\"}}', 1), ('2', '{from}', 2), ('3', '{from} Backup', 3);
             INSERT INTO projection_thread_messages VALUES ('m', 'I looked in {bot}');
             INSERT INTO search VALUES ('{bot}');"
        ));
        fs::write(old.join("window.json"), serde_json::to_vec(&serde_json::json!({"rules": [{"words": format!("{bot}/run.sh"), "only_in": bot}], "theme": "dark"})).unwrap()).unwrap();
        fs::write(old.join("macs.json"), "{\"on\": false}").unwrap();
        let projects = home.join(".claude/projects");
        let session = projects.join(format!("{}-agents-Agents-agent-1", key(&from)));
        fs::create_dir_all(&session).unwrap();
        fs::create_dir_all(projects.join("-Users-a-elsewhere")).unwrap();

        assert_eq!(root(&home), old);
        relocate(&home, &home.join(".claude")).unwrap();
        assert!(!old.exists() && new.join("agents/Agents/agent-1").is_dir());
        assert_eq!(root(&home), new);
        let db = new.join("data/openbot.db");
        let moved = format!("{to}/agents/Agents/agent-1");
        assert_eq!(sqlite(&db, "SELECT agent_json FROM projection_agents ORDER BY sort_order"), format!("{{\"workspacePath\":\"{moved}\"}}\n{to}\n{from} Backup"));
        // What was said, and the search index, stay as they were.
        assert_eq!(sqlite(&db, "SELECT message_json FROM projection_thread_messages"), format!("I looked in {bot}"));
        assert_eq!(sqlite(&db, "SELECT body FROM search"), bot);
        let window: Value = serde_json::from_slice(&fs::read(new.join("window.json")).unwrap()).unwrap();
        assert_eq!((window["rules"][0]["words"].as_str().unwrap(), window["rules"][0]["only_in"].as_str().unwrap()), (format!("{moved}/run.sh").as_str(), moved.as_str()));
        assert_eq!(fs::read_to_string(new.join("macs.json")).unwrap(), "{\"on\": false}");
        assert!(!session.exists() && projects.join(format!("{}-agents-Agents-agent-1", key(&to))).is_dir());
        assert!(projects.join("-Users-a-elsewhere").is_dir());
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_folder_that_cant_be_changed_goes_back() {
        let home = std::env::temp_dir().join(format!("mochis-relocate-back-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        let old = home.join(OLD);
        fs::create_dir_all(old.join("data")).unwrap();
        fs::write(old.join("data/openbot.db"), "not a database").unwrap();
        assert!(relocate(&home, &home.join(".claude")).is_err());
        assert!(old.join("data/openbot.db").is_file() && !home.join(NEW).exists());
        assert_eq!(root(&home), old);
        fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn a_file_that_cant_be_written_takes_the_database_back() {
        use std::os::unix::fs::PermissionsExt;
        let home = std::env::temp_dir().join(format!("mochis-relocate-undo-{}", std::process::id()));
        fs::remove_dir_all(&home).ok();
        let old = home.join(OLD);
        let from = old.to_string_lossy().into_owned();
        fs::create_dir_all(old.join("data")).unwrap();
        let db = old.join("data/openbot.db");
        sqlite(&db, &format!("CREATE TABLE projection_agents (agent_json TEXT); INSERT INTO projection_agents VALUES ('{from}/agents/a');"));
        let settings = format!("{{\"folder\": \"{from}/agents/a\"}}");
        fs::write(old.join("window.json"), &settings).unwrap();
        // Nothing new can be written in the folder itself, which is where each file is written first.
        fs::set_permissions(&old, fs::Permissions::from_mode(0o555)).unwrap();
        let moved = relocate(&home, &home.join(".claude"));
        fs::set_permissions(&old, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(moved.is_err() && !home.join(NEW).exists());
        assert_eq!(sqlite(&db, "SELECT agent_json FROM projection_agents"), format!("{from}/agents/a"));
        assert_eq!(fs::read_to_string(old.join("window.json")).unwrap(), settings);
        fs::remove_dir_all(&home).ok();
    }
}
