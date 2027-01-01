//! The user's standing answers: what a bot may always do, and what it has to ask about every time.
//! The engine decides when a bot asks. These only answer for the user, and leave anything unclear
//! to them.
use crate::types::Approval;
use serde::{Deserialize, Serialize};
use std::path::{Component, Path};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Command,
    Folder,
}

impl Kind {
    /// What the user means by these words. A path is a folder or file, unless it is of a program.
    pub fn of(words: &str) -> Self {
        use std::os::unix::fs::PermissionsExt;
        let words = words.trim();
        if !words.starts_with('/') && words != "~" && !words.starts_with("~/") {
            return Self::Command;
        }
        let first = expand(words.split_whitespace().next().unwrap_or_default());
        let runs = std::fs::metadata(first).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        if runs { Self::Command } else { Self::Folder }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    /// Whether this is something to ask about, rather than something to allow.
    pub ask: bool,
    pub kind: Kind,
    /// How the command starts, or the folder or file.
    pub words: String,
    /// The bot it is for, or empty for all of them.
    pub bot: String,
    /// Set for one exact command: the folder it ran in.
    pub only_in: Option<String>,
}

/// What can join a second command to the first, or run one inside it.
const JOINERS: [char; 12] = [';', '|', '&', '$', '<', '>', '`', '(', ')', '\n', '\r', '\\'];

/// The Mac's own shells. One from anywhere else could be any program.
const SHELLS: [&str; 3] = ["/bin/zsh", "/bin/bash", "/bin/sh"];

/// The command itself, without the shell that Codex wraps around it.
fn bare(command: &str) -> &str {
    let command = command.trim();
    let inner = || {
        let (shell, rest) = command.split_once(' ')?;
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("-lc ").or_else(|| rest.strip_prefix("-c "))?.trim();
        SHELLS.contains(&shell).then_some(())?;
        // Only one plain quoted text, or one word. Anything else stays as it is.
        ['\'', '"'].into_iter().find_map(|q| rest.strip_prefix(q)?.strip_suffix(q).filter(|text| !text.contains([q, '\\']))).or_else(|| {
            (!rest.contains(char::is_whitespace) && !rest.contains(['\'', '"'])).then_some(rest)
        })
    };
    inner().unwrap_or(command)
}

fn home() -> String {
    std::env::var("HOME").unwrap_or_default()
}

/// The words with the home folder written out, if they start with its short name.
pub fn expand(words: &str) -> String {
    let rest = words.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with(['/', ' ']));
    rest.map_or_else(|| words.to_owned(), |rest| home() + rest)
}

/// Whether the path is the folder, or in it.
fn within(path: &str, folder: &str) -> bool {
    let (path, folder) = (Path::new(path), Path::new(folder));
    let plain = |p: &Path| p.is_absolute() && p.components().all(|c| !matches!(c, Component::ParentDir));
    plain(path) && plain(folder) && path.starts_with(folder)
}

impl Rule {
    /// Whether this lets the bot go ahead.
    fn allows(&self, a: &Approval) -> bool {
        match self.kind {
            Kind::Folder => a.kind == "file-change" && within(&a.grant_root, &self.words),
            Kind::Command if a.kind != "command" || self.words.trim().is_empty() => false,
            Kind::Command => {
                if let Some(folder) = &self.only_in {
                    return a.command == self.words && a.cwd == *folder;
                }
                let command = bare(&a.command);
                let mut said = command.split_whitespace();
                !command.contains(JOINERS) && self.words.split_whitespace().all(|word| said.next().is_some_and(|said| expand(said) == expand(word)))
            }
        }
    }

    /// Whether the request has anything to do with this. It is wider than `allows`, as asking once
    /// too often does no harm.
    fn mentions(&self, a: &Approval) -> bool {
        // Case doesn't matter, as it doesn't on the Mac's disk.
        let (words, home) = (expand(self.words.trim()).to_lowercase(), home().to_lowercase());
        if words.is_empty() {
            return false;
        }
        let command = a.command.to_lowercase().replace("${home}", &home).replace("$home", &home).replace("~/", &format!("{home}/"));
        // A path counts however it comes up: as what is changed, and in a command. That goes for a
        // program too, which can be run and can be changed.
        let folder = self.kind == Kind::Folder;
        let place = if folder { words.as_str() } else { words.split_whitespace().next().unwrap_or_default() };
        if place.starts_with('/') {
            let place = if place.len() > 1 { place.trim_end_matches('/') } else { place };
            let (root, cwd) = (a.grant_root.to_lowercase(), a.cwd.to_lowercase());
            let from_here = || Path::new(place).strip_prefix(&cwd).is_ok_and(|rest| command.contains(&*rest.to_string_lossy()));
            if within(&root, place) || within(place, &root) || folder && a.kind == "command" && (command.contains(place) || within(&cwd, place) || from_here()) {
                return true;
            }
        }
        if folder {
            return false;
        }
        let split = |c: char| c.is_whitespace() || JOINERS.contains(&c) || ['\'', '"'].contains(&c);
        let list = |text: &str| text.split(split).filter(|w| !w.is_empty()).map(str::to_owned).collect::<Vec<_>>();
        let (said, words) = (list(&command), list(&words));
        let name = |word: &str| word.rsplit('/').next().unwrap_or_default().to_owned();
        // Options can stand between the words, as in "git -C there push".
        let mut said = said.iter();
        !words.is_empty() && words.iter().enumerate().all(|(at, word)| said.any(|said| said == word || at == 0 && name(said) == name(word)))
    }
}

/// Whether the rules let the bot go ahead without the user.
pub fn allow(rules: &[Rule], a: &Approval) -> bool {
    use crate::relocate::now;
    // The paths of the Mac that asks, and those kept here, as they are now: either may have moved its folder.
    let a = &Approval { command: now(&a.command), cwd: now(&a.cwd), grant_root: now(&a.grant_root), ..a.clone() };
    let rules: Vec<Rule> = rules.iter().map(|r| Rule { words: now(&r.words), only_in: r.only_in.as_deref().map(now), ..r.clone() }).collect();
    let rules = &rules[..];
    let mine = || rules.iter().filter(|r| r.bot.is_empty() || r.bot == a.bot_id);
    mine().any(|r| !r.ask && r.allows(a)) && !mine().any(|r| r.ask && r.mentions(a))
}

/// The rule that allows this bot this one thing from now on.
pub fn same_again(a: &Approval) -> Option<Rule> {
    let rule = Rule { bot: a.bot_id.clone(), ..Default::default() };
    match a.kind.as_str() {
        "command" if !a.command.is_empty() => Some(Rule { words: a.command.clone(), only_in: Some(a.cwd.clone()), ..rule }),
        "file-change" if within(&a.grant_root, "/") && a.grant_root != "/" => Some(Rule { kind: Kind::Folder, words: a.grant_root.clone(), ..rule }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(command: &str) -> Approval {
        Approval { bot_id: "a".into(), kind: "command".into(), command: command.into(), cwd: "/work".into(), ..Default::default() }
    }
    fn write(path: &str) -> Approval {
        Approval { bot_id: "a".into(), kind: "file-change".into(), grant_root: path.into(), ..Default::default() }
    }
    fn never(words: &str) -> Rule {
        Rule { words: words.into(), ..Default::default() }
    }
    fn always(words: &str) -> Rule {
        Rule { ask: true, words: words.into(), ..Default::default() }
    }

    #[test]
    fn a_folder_is_the_same_before_and_after_it_moved() {
        let (old, new) = ("/Users/a/Library/Application Support/Bots/agents/x", "/Users/a/Library/Application Support/Mochis/agents/x");
        let folder = |path: &str| Rule { kind: Kind::Folder, words: path.into(), ..Default::default() };
        // Kept here before the gateway moved its folder, or after, with the gateway not yet moved.
        assert!(allow(&[folder(old)], &write(&format!("{new}/plan.md"))));
        assert!(allow(&[folder(new)], &write(&format!("{old}/plan.md"))));
        let here = Rule { words: "make".into(), only_in: Some(new.into()), ..Default::default() };
        assert!(allow(&[here], &Approval { cwd: old.into(), ..run("make") }));
    }

    #[test]
    fn a_path_is_a_folder_unless_it_runs() {
        for words in ["/Users/you/Taxes", "~/Notes", " ~ ", "/usr/bin", "/My Files/a b"] {
            assert_eq!(Kind::of(words), Kind::Folder, "{words}")
        }
        for words in ["git push", "", "/bin/ls", "/bin/ls -l /tmp", "./run", "~you", "rm ~/Notes"] {
            assert_eq!(Kind::of(words), Kind::Command, "{words}")
        }
    }

    #[test]
    fn a_command_is_allowed_by_how_it_starts() {
        let rules = [never("cargo test")];
        for command in ["cargo test", "cargo  test --all", "/bin/zsh -lc 'cargo test --all'", "/bin/bash -lc \"cargo test\""] {
            assert!(allow(&rules, &run(command)), "{command}")
        }
        for command in ["cargo", "cargo tests", "sudo cargo test", "X=1 cargo test", ""] {
            assert!(!allow(&rules, &run(command)), "{command}")
        }
    }

    #[test]
    fn nothing_rides_along_with_an_allowed_command() {
        let rules = [never("cargo test")];
        for tail in ["; rm -rf ~", "&& rm x", "| sh", "$(rm x)", "`rm x`", "> ~/.zshrc", "< x", "\nrm x", "\rrm x", "*(e:rm:)", "\\\nx", "& rm x"] {
            for command in [format!("cargo test {tail}"), format!("/bin/zsh -lc 'cargo test {tail}'"), format!("/bin/zsh -lc \"cargo test {tail}\"")] {
                assert!(!allow(&rules, &run(&command)), "{command:?}")
            }
        }
        for command in ["/bin/zsh -lc 'cargo test' 'rm x'", "/bin/zsh -lc 'cargo test'; rm x", "/tmp/zsh -lc 'cargo test'", "zsh -lc 'cargo test'", "/bin/zsh -lc cargo test"] {
            assert!(!allow(&rules, &run(command)), "{command:?}")
        }
    }

    #[test]
    fn one_exact_command_is_only_that_one_in_its_folder() {
        let asked = run("git push && echo done");
        let rules = [same_again(&asked).unwrap()];
        assert!(allow(&rules, &asked));
        assert!(!allow(&rules, &run("git push && echo done --force")));
        assert!(!allow(&rules, &Approval { cwd: "/other".into(), ..asked.clone() }));
        assert!(!allow(&rules, &Approval { bot_id: "b".into(), ..asked }), "another bot still asks");
    }

    #[test]
    fn asking_beats_allowing() {
        let rules = [never("git"), always("git push")];
        assert!(allow(&rules, &run("git status")));
        for command in ["git push", "/usr/bin/git push", "GIT PUSH --force", "/bin/zsh -lc 'git push'"] {
            assert!(!allow(&rules, &run(command)), "{command}")
        }
        for command in ["git -C /work push", "git -c a=b push --force", "cd x && git --no-pager push"] {
            assert!(!allow(&rules, &run(command)), "{command}")
        }
        assert!(!allow(&[never("git"), always("/usr/bin/git push")], &run("git push")));
        let own = Rule { bot: "b".into(), ..always("git status") };
        assert!(allow(&[never("git"), own], &run("git status")), "a rule for another bot has no say");
    }

    #[test]
    fn a_folder_covers_what_is_in_it() {
        let folder = |words: &str| Rule { kind: Kind::Folder, ..never(words) };
        assert!(allow(&[folder("/Users/me/Notes")], &write("/Users/me/Notes/a.md")));
        for path in ["/Users/me/Notes2/a.md", "/Users/me/Notes/../.zshrc", "/Users/me", "", "Notes/a.md"] {
            assert!(!allow(&[folder("/Users/me/Notes")], &write(path)), "{path}")
        }
        assert!(!allow(&[folder("")], &write("/a")) && !allow(&[folder("Notes")], &write("/a")));
        assert!(!allow(&[never("")], &run("ls")) && !allow(&[folder("/")], &run("ls")));
        let kept = Rule { ask: true, ..folder("/Users/me/Notes/Taxes") };
        assert!(!allow(&[folder("/Users/me/Notes"), kept.clone()], &write("/Users/me/Notes/Taxes/a.md")));
        assert!(!allow(&[folder("/Users/me/Notes"), kept], &write("/Users/me/Notes")), "all of it has the kept part in it");
    }

    #[test]
    fn asking_about_a_path_covers_commands_and_changes() {
        let home = home();
        // A program that is a file of the user's own can be run and can be changed.
        for words in ["/bin/ls", "/bin/ls -l"] {
            let rules = [never("ls"), never("/bin/ls"), Rule { kind: Kind::Folder, ..never("/bin") }, always(words)];
            assert!(!allow(&rules, &write("/bin/ls")) && !allow(&rules, &write("/bin")), "{words}");
            assert!(!allow(&rules, &run("ls -l")) && allow(&rules, &write("/bin/cat")), "{words}")
        }
        let notes = Rule { kind: Kind::Folder, ..always(&format!("{home}/Notes/")) };
        let rules = [never("cat"), notes];
        for command in ["cat ~/Notes/a", "cat $HOME/Notes/a", "cat ~/notes/a", &format!("cat '{home}/Notes/a'")] {
            assert!(!allow(&rules, &run(command)), "{command}")
        }
        assert!(allow(&rules, &run("cat a")));
        for (cwd, command) in [(format!("{home}/Notes"), "cat a"), (home.clone(), "cat Notes/a")] {
            assert!(!allow(&rules, &Approval { cwd, ..run(command) }), "{command}")
        }
    }

    #[test]
    fn the_home_folder_has_a_short_name() {
        let home = home();
        assert_eq!(["~", "~/a b", "~you", "a ~/b"].map(expand), [home.clone(), format!("{home}/a b"), "~you".into(), "a ~/b".into()]);
        for (rule, command) in [("~/bin/deploy", format!("{home}/bin/deploy now")), (&*format!("{home}/bin/deploy"), "~/bin/deploy now".into())] {
            assert!(allow(&[never(rule)], &run(&command)), "{rule}")
        }
    }

    #[test]
    fn a_request_without_details_has_no_standing_answer() {
        assert_eq!(same_again(&write("")), None);
        assert_eq!(same_again(&write("/")), None);
        assert_eq!(same_again(&Approval { kind: "permissions".into(), ..Default::default() }), None);
    }
}
