//! The bots' own home for Codex. A bot starts knowing nothing but what Mochis tells it: none of the user's own
//! Codex setup (their settings, memories, plugins, hooks, skills, `AGENTS.md` and history) is there. Only the
//! sign-in is shared, through links to the user's own files: Codex follows a link when it saves a renewed sign-in,
//! and takes the lock through it, so the bots and the user's own Codex keep one sign-in between them.
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

/// The files of the user's own Codex home that the bots' home links to.
const SHARED: [&str; 2] = ["auth.json", "auth.lock"];

/// Where Codex keeps the user's own things: `CODEX_HOME`, or `~/.codex`.
pub fn users_codex() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME").filter(|h| !h.is_empty()).map(PathBuf::from).or_else(|| std::env::home_dir().map(|h| h.join(".codex")))
}

/// Makes the bots' Codex home in `data`, and gives back its path.
pub fn codex(data: &Path, users: Option<&Path>, user_home: Option<&Path>) -> io::Result<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, symlink};
    let home = data.join("codex-home");
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&home)?;
    if let Some(users) = users.filter(|u| *u != home) {
        for name in SHARED {
            let (here, there) = (home.join(name), users.join(name));
            if std::fs::read_link(&here).is_ok_and(|to| to == there) {
                continue;
            }
            match std::fs::remove_file(&here) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
            symlink(&there, &here)?
        }
    }
    std::fs::write(home.join("config.toml"), config(user_home))?;
    Ok(home)
}

/// What Codex reads for the bots, in place of the user's own `config.toml`.
fn config(user_home: Option<&Path>) -> String {
    let mut text = String::from(
        "# Mochis writes this file each time it starts. Codex reads it for the bots, in place of your own config.toml.\n\
         check_for_update_on_startup = false\n\
         project_doc_max_bytes = 0\n\n\
         [history]\npersistence = \"none\"\n\n\
         [features]\n",
    );
    // Off: what remembers, what reaches the user's own setup and accounts, and Codex's own browser and computer use
    // (a bot has Mochis's).
    for feature in [
        "memories", "external_agent_memory_import", "hooks", "plugins", "remote_plugin", "plugin_sharing", "apps",
        "tool_suggest", "recommended_plugins", "goals", "pets", "pets_creation", "computer_use", "browser_use",
        "browser_use_external", "in_app_browser", "in_app_local_automation", "skill_mcp_dependency_install",
    ] {
        writeln!(text, "{feature} = false").unwrap();
    }
    // Codex finds the user's own skills in ~/.agents/skills whatever its home is: each is turned off here. A bot's
    // own skills, in its folder, stay on.
    let skills = user_home.map(|h| h.join(".agents/skills")).and_then(|d| std::fs::read_dir(d).ok());
    for entry in skills.into_iter().flatten().flatten() {
        let page = entry.path().join("SKILL.md");
        if page.is_file() {
            let path = page.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"");
            write!(text, "\n[[skills.config]]\npath = \"{path}\"\nenabled = false\n").unwrap();
        }
    }
    text
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_bots_home_shares_only_the_sign_in() {
        let (data, users, me) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(users.path().join("auth.json"), "{}").unwrap();
        std::fs::write(users.path().join("AGENTS.md"), "secret").unwrap();
        std::fs::create_dir_all(me.path().join(".agents/skills/pears")).unwrap();
        std::fs::write(me.path().join(".agents/skills/pears/SKILL.md"), "x").unwrap();
        for _ in 0..2 {
            let home = super::codex(data.path(), Some(users.path()), Some(me.path())).unwrap();
            assert_eq!(std::fs::read_link(home.join("auth.json")).unwrap(), users.path().join("auth.json"));
            assert!(std::fs::read_link(home.join("auth.lock")).is_ok() && !home.join("AGENTS.md").exists());
            let config = std::fs::read_to_string(home.join("config.toml")).unwrap();
            assert!(config.contains("memories = false") && config.contains("pears/SKILL.md\"\nenabled = false"), "{config}");
        }
    }
}
