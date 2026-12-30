//! The OpenBot Marketplace: agents, skills and apps, as OpenBot publishes them in its repository.
//!
//! Everything comes from one commit of that repository, so what is listed can't change under the user. Nothing
//! goes through OpenBot's account service, and no account is needed: a skill is put in the bot's folder as the
//! engine reads it, an agent is made as any bot is, and an app is a tool for every bot. OpenBot's own agents and
//! skills are under its noncommercial license, which goes with each skill. The adapted ones keep theirs.
use crate::api::{Api, encode};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

/// The commit of OpenBot's repository that everything comes from.
pub const COMMIT: &str = "30dd0b7c01bb3be87f5de496274f5922b6ab1c9d";
pub const REPO: &str = "openbot-hub/openbot";
pub const CATALOG: &str = "marketplace/production-catalog";
const APPS: &str = "resources/plugin-catalog";
/// The folders a provider reads a bot's skills from, as in `computer.rs`.
const SKILL_FOLDERS: [&str; 2] = [".claude/skills", ".agents/skills"];
/// The skills that are copies of other repositories, with their files at the commit. Every other skill is one
/// SKILL.md in `skills/`. Listed here, as GitHub lets few apps list a repository's files.
const BUNDLES: [(&str, &[&str]); 1] = [(
    "stripe-best-practices",
    &["LICENSE", "NOTICE.md", "SKILL.md", "references/atlas.md", "references/billing.md", "references/connect.md", "references/payments.md", "references/security.md", "references/tax.md", "references/treasury.md"],
)];
/// In a skill folder that came from here, with the commit it came from.
const MARK: &str = ".mochis-market";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Agents,
    Skills,
    Apps,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Agent {
    pub slug: String,
    pub name: String,
    pub title: String,
    pub category: String,
    /// Its instructions.
    pub description: String,
    pub hue: u32,
    pub skills: Vec<String>,
    pub routines: Vec<Routine>,
    pub featured: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Routine {
    pub name: String,
    pub instruction: String,
    pub schedule: Value,
    pub active: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum License {
    /// OpenBot's own, for noncommercial use.
    #[default]
    OpenBot,
    /// Adapted from another repository, under Apache 2.0.
    Apache,
    /// A copy that has its license in its folder.
    Own,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Skill {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub category: String,
    /// Its folder in the repository, and its files there.
    folder: String,
    files: Vec<String>,
    license: License,
    /// Where an adapted one comes from.
    source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct App {
    pub slug: String,
    pub name: String,
    pub tagline: String,
    pub description: String,
    pub category: String,
    pub featured: bool,
    pub server: Value,
    /// Its picture, on its maker's site.
    #[serde(default)]
    pub icon: String,
}

/// How an app is signed in to.
#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    Open,
    /// In a browser, which the engine opens.
    Browser,
    /// With values the user types: each field's id, name, hint and whether it is secret.
    Keys(Vec<Field>, String),
    /// A program on this Mac that has to run, with what to do first.
    Local(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub placeholder: String,
}

impl App {
    pub fn access(&self) -> Access {
        let auth = self.server["auth"].as_array().cloned().unwrap_or_default();
        if let Some(key) = auth.iter().find(|a| a["kind"] == "key") {
            let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
            let fields = key["fields"].as_array().into_iter().flatten().map(|f| Field { id: text(f, "id"), label: text(f, "label"), hint: text(f, "hint"), placeholder: text(f, "placeholder") });
            return Access::Keys(fields.collect(), text(key, "docsUrl"));
        }
        if let Some(local) = auth.iter().find(|a| a["kind"] == "local") {
            return Access::Local(local["steps"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect());
        }
        if auth.iter().any(|a| a["kind"] == "link") { Access::Browser } else { Access::Open }
    }

    /// The engine's settings for it, with the values typed for its keys.
    pub fn config(&self, values: &[(String, String)]) -> Value {
        let s = &self.server;
        let text = |k: &str| s[k].as_str().unwrap_or_default().to_owned();
        let mut env: Vec<Value> = s["env"].as_object().into_iter().flatten().map(|(k, v)| json!({"key": k, "value": v.as_str().unwrap_or_default()})).collect();
        let mut headers = vec![];
        let fields = s["auth"].as_array().into_iter().flatten().filter(|a| a["kind"] == "key").flat_map(|a| a["fields"].as_array().cloned().unwrap_or_default());
        for field in fields {
            let Some((_, value)) = values.iter().find(|(id, _)| field["id"].as_str() == Some(id)) else { continue };
            if let Some(name) = field["env"].as_str() {
                env.push(json!({"key": name, "value": value}))
            } else if let Some(name) = field["header"].as_str() {
                headers.push(json!({"key": name, "value": format!("{}{value}", field["prefix"].as_str().unwrap_or_default())}))
            }
        }
        json!({
            "id": "", "name": self.name.chars().take(80).collect::<String>(), "transport": text("transport"), "enabled": true,
            "command": text("command"), "args": s["args"].clone().as_array().cloned().unwrap_or_default(), "env": env,
            "envPassthrough": [], "workingDirectory": "", "url": text("url"), "headers": headers,
        })
    }

    /// Whether a tool in the engine is this app.
    pub fn is(&self, config: &Value) -> bool {
        let url = self.server["url"].as_str().unwrap_or_default();
        if !url.is_empty() {
            return config["url"].as_str() == Some(url);
        }
        config["command"] == self.server["command"] && config["args"] == self.server["args"]
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Catalog {
    pub agents: Vec<Agent>,
    pub skills: Vec<Skill>,
    pub apps: Vec<App>,
}

impl Skill {
    /// Whose it is, and under which license.
    pub fn license_words(&self) -> String {
        match self.license {
            License::OpenBot => "OpenBot's own, for noncommercial use".into(),
            License::Apache => format!("Adapted by OpenBot from {}, under Apache 2.0", self.source),
            License::Own => "Its license is in its folder".into(),
        }
    }
}

impl Catalog {
    pub fn skill(&self, slug: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.slug == slug)
    }
}

/// A file of the repository at the commit. Each is kept once it has come, as it never changes.
fn fetch(cache: &Path, path: &str) -> Result<Vec<u8>> {
    let here = cache.join(path);
    if let Ok(bytes) = std::fs::read(&here) {
        return Ok(bytes);
    }
    let bytes = download(&format!("https://raw.githubusercontent.com/{REPO}/{COMMIT}/{path}"))?;
    std::fs::create_dir_all(here.parent().context("No folder")?)?;
    let new = here.with_extension("new");
    std::fs::write(&new, &bytes)?;
    std::fs::rename(new, &here)?;
    Ok(bytes)
}

fn download(url: &str) -> Result<Vec<u8>> {
    let out = Command::new("/usr/bin/curl").args(["-fsSL", "--proto", "=https", "--retry", "2", "-m", "30", "-A", "Mochis", url]).output()?;
    ensure!(out.status.success(), "Couldn't reach GitHub. {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(out.stdout)
}

fn json_of(cache: &Path, path: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fetch(cache, path)?)?)
}

/// What a SKILL.md says of itself.
fn front(text: &str) -> (String, String) {
    let mut lines = text.lines();
    let (mut name, mut about) = (String::new(), String::new());
    if lines.next().map(str::trim) == Some("---") {
        for line in lines.take_while(|l| l.trim() != "---") {
            let value = |rest: &str| rest.trim().trim_matches('"').replace("\\\"", "\"");
            if let Some(rest) = line.strip_prefix("name:") {
                name = value(rest)
            } else if let Some(rest) = line.strip_prefix("description:") {
                about = value(rest)
            }
        }
    }
    (name, about)
}

/// The listing, from the cache if it was made before.
pub fn load(cache: &Path) -> Result<Catalog> {
    let made = cache.join("listing-2.json");
    if let Some(catalog) = std::fs::read(&made).ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        return Ok(catalog);
    }
    let index = json_of(cache, &format!("{CATALOG}/catalog.json"))?;
    let text = |v: &Value, k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let retired: Vec<String> = index["retired"]["agents"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect();
    let agents = index["agents"].as_array().into_iter().flatten().filter(|a| !retired.contains(&text(a, "slug"))).map(|a| Agent {
        slug: text(a, "slug"),
        name: text(a, "name"),
        title: text(a, "title"),
        category: text(a, "category"),
        description: text(a, "description"),
        hue: a["avatarHue"].as_u64().unwrap_or_default() as u32,
        skills: a["skills"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(str::to_owned)).collect(),
        routines: serde_json::from_value(a["routines"].clone()).unwrap_or_default(),
        featured: a["featured"] == true,
    });
    let agents: Vec<Agent> = agents.collect();
    let entries: Vec<Value> = index["skills"].as_array().cloned().unwrap_or_default();
    let sources = index["sources"].clone();
    let skills = parallel(&entries, |entry| {
        let slug = text(entry, "slug");
        let (folder, license, inside) = match BUNDLES.iter().find(|(name, _)| *name == slug) {
            Some((_, files)) => (format!("{CATALOG}/bundles/{slug}"), License::Own, files.iter().map(|f| (*f).to_owned()).collect()),
            None => (format!("{CATALOG}/skills/{slug}"), if entry["source"].is_string() { License::Apache } else { License::OpenBot }, vec!["SKILL.md".to_owned()]),
        };
        let (name, description) = front(&String::from_utf8_lossy(&fetch(cache, &format!("{folder}/SKILL.md"))?));
        let from = &sources[text(entry, "source")];
        let source = if license == License::Apache { format!("the {} skill in {} at commit {}", text(entry, "upstreamSkill"), text(from, "repository"), text(from, "commit")) } else { String::new() };
        Ok(Skill { name: if name.is_empty() { slug.clone() } else { name }, slug, description, category: text(entry, "category"), folder, files: inside, license, source })
    })?;
    let listed = json_of(cache, &format!("{APPS}/catalog.json"))?["plugins"].as_array().cloned().unwrap_or_default();
    let apps = parallel(&listed, |entry| {
        let d = json_of(cache, &format!("{APPS}/{}/{}.json", text(entry, "slug"), text(entry, "version")))?;
        let server = d["apps"][0]["server"].clone();
        ensure!(server.is_object(), "{} has no server", text(entry, "slug"));
        Ok(App { slug: text(&d, "slug"), name: text(&d, "name"), tagline: text(&d, "tagline"), description: text(&d, "description"), category: text(&d, "category"), featured: entry["featured"] == true, server, icon: Some(text(&d, "iconUrl")).filter(|u| u.starts_with("https://")).unwrap_or_default() })
    })?;
    let catalog = Catalog { agents, skills, apps };
    std::fs::write(&made, serde_json::to_vec(&catalog)?)?;
    Ok(catalog)
}

/// Does each, a few at a time.
fn parallel<T: Send>(items: &[Value], each: impl Fn(&Value) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done: Vec<std::sync::Mutex<Option<Result<T>>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|threads| {
        for _ in 0..8 {
            threads.spawn(|| {
                loop {
                    let at = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    let Some(item) = items.get(at) else { return };
                    *done[at].lock().unwrap_or_else(|e| e.into_inner()) = Some(each(item));
                }
            });
        }
    });
    done.into_iter().map(|d| d.into_inner().unwrap_or_else(|e| e.into_inner()).unwrap_or_else(|| Err(anyhow!("Not done")))).collect()
}

/// The license and notice that go with a skill.
fn papers(cache: &Path, skill: &Skill) -> Result<Vec<(String, Vec<u8>)>> {
    let place = format!("https://github.com/{REPO}/tree/{COMMIT}/{}", skill.folder);
    Ok(match skill.license {
        License::OpenBot => vec![
            ("LICENSE.txt".into(), fetch(cache, "LICENSE")?),
            ("NOTICE.txt".into(), format!("{} is an OpenBot Marketplace skill, from {place}.\nIt is for noncommercial use only, under the PolyForm Noncommercial License 1.0.0 in LICENSE.txt.\n", skill.name).into_bytes()),
        ],
        License::Apache => vec![
            ("LICENSE.txt".into(), fetch(cache, &format!("{CATALOG}/licenses/APACHE-2.0.txt"))?),
            ("NOTICE.txt".into(), format!("{} is an OpenBot Marketplace skill, from {place}.\nOpenBot adapted it from {}. It is under the Apache License 2.0 in LICENSE.txt.\n", skill.name, skill.source).into_bytes()),
        ],
        License::Own => vec![],
    })
}

/// Puts a skill in a bot's folder, or takes it out. A skill of the user's with the same name stays as it is.
pub fn place(cache: &Path, catalog: &Catalog, home: &Path, workspace: &Path, slug: &str, on: bool) -> Result<()> {
    let files = if on { Some(skill_files(cache, catalog, slug)?) } else { None };
    place_files(home, workspace, slug, files.as_deref())
}

/// A Marketplace skill's files, with its license.
pub fn skill_files(cache: &Path, catalog: &Catalog, slug: &str) -> Result<Vec<(String, Vec<u8>)>> {
    let skill = catalog.skill(slug).with_context(|| format!("{slug} isn't in the Marketplace"))?;
    let mut files = vec![];
    for name in &skill.files {
        files.push((name.clone(), fetch(cache, &format!("{}/{name}", skill.folder))?))
    }
    files.extend(papers(cache, skill)?);
    Ok(files)
}

/// Puts a Marketplace skill's files in a bot's folder, or takes it out. The files may come from another Mac.
pub fn place_files(home: &Path, workspace: &Path, slug: &str, files: Option<&[(String, Vec<u8>)]>) -> Result<()> {
    ensure!(workspace.starts_with(home) && workspace != home && !workspace.components().any(|c| c == Component::ParentDir), "This bot's folder isn't one of Mochis'");
    ensure!(is_slug(slug), "That isn't a skill's name");
    if let Some(files) = files {
        ensure!(files.iter().all(|(n, _)| Path::new(n).components().all(|c| matches!(c, Component::Normal(_)))), "A file of {slug} has a strange name");
        ensure!(files.iter().map(|(_, b)| b.len()).sum::<usize>() <= 8_000_000, "That skill is too large");
    }
    put_skill(workspace, slug, files, &format!("From the OpenBot Marketplace at commit {COMMIT}. Mochis removes it when you take it off the bot.\n"))
}

/// Puts a skill's files in a bot's folder, or takes them out when there are none. A folder of the same name
/// that Mochis didn't put there is the user's own, and is left alone.
fn put_skill(workspace: &Path, slug: &str, files: Option<&[(String, Vec<u8>)]>, mark: &str) -> Result<()> {
    let on = files.is_some();
    let files = files.unwrap_or_default();
    for folder in SKILL_FOLDERS {
        let dir = workspace.join(folder).join(slug);
        let ours = dir.join(MARK).is_file();
        if dir.exists() && !ours {
            if on {
                bail!("This bot has a skill of its own named {slug}")
            }
            continue;
        }
        if ours {
            std::fs::remove_dir_all(&dir)?
        }
        if !on {
            continue;
        }
        // The new one is put together aside, so the engine never reads half of it.
        let new = workspace.join(folder).join(format!(".{slug}.new"));
        std::fs::remove_dir_all(&new).ok();
        for (name, bytes) in files {
            let file = new.join(name);
            std::fs::create_dir_all(file.parent().context("No folder")?)?;
            std::fs::write(file, bytes)?
        }
        std::fs::write(new.join(MARK), mark)?;
        std::fs::rename(&new, &dir)?
    }
    Ok(())
}

/// A skill of the user's own: from a GitHub link, or written in Mochis. Text files only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnSkill {
    pub slug: String,
    pub name: String,
    pub description: String,
    pub files: Vec<(String, String)>,
}

/// The most a skill of one's own may hold.
const OWN_FILES: usize = 40;
const OWN_BYTES: usize = 1_500_000;

/// Puts a skill of the user's own in a bot's folder, or takes it out.
pub fn place_own(home: &Path, workspace: &Path, slug: &str, files: Option<&[(String, String)]>) -> Result<()> {
    ensure!(workspace.starts_with(home) && workspace != home && !workspace.components().any(|c| c == Component::ParentDir), "This bot's folder isn't one of Mochis'");
    ensure!(is_slug(slug), "That isn't a skill's name");
    let files: Option<Vec<(String, Vec<u8>)>> = files.map(|files| files.iter().map(|(n, text)| (n.clone(), text.clone().into_bytes())).collect());
    if let Some(files) = &files {
        ensure!(files.iter().any(|(n, _)| n == "SKILL.md"), "A skill needs a SKILL.md");
        ensure!(files.len() <= OWN_FILES && files.iter().map(|(_, b)| b.len()).sum::<usize>() <= OWN_BYTES, "That skill is too large");
        ensure!(files.iter().all(|(n, _)| Path::new(n).components().all(|c| matches!(c, Component::Normal(_)))), "A file of the skill has a strange name");
    }
    put_skill(workspace, slug, files.as_deref(), &format!("{OWN_MARK} Mochis removes it when you take it off the bot.\n"))
}

/// What a bot's folder says of a skill added in Mochis, as its own and not from the Marketplace.
const OWN_MARK: &str = "Added in Mochis.";

/// The skills of the user's own that Mochis added to a bot, and may take off again.
pub fn own_skills_in(workspace: &Path) -> Vec<String> {
    let mut all = vec![];
    for folder in SKILL_FOLDERS {
        for entry in std::fs::read_dir(workspace.join(folder)).into_iter().flatten().flatten() {
            let slug = entry.file_name().to_string_lossy().into_owned();
            let ours = std::fs::read_to_string(entry.path().join(MARK)).is_ok_and(|m| m.starts_with(OWN_MARK));
            if ours && is_slug(&slug) && !all.contains(&slug) {
                all.push(slug)
            }
        }
    }
    all
}

fn is_slug(slug: &str) -> bool {
    !slug.is_empty() && slug.len() <= 64 && slug.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !slug.starts_with('-')
}

/// A name made into a skill's folder name: "Weekly Notes!" becomes "weekly-notes".
pub fn slug_of(name: &str) -> String {
    let mut slug = String::new();
    for c in name.trim().to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            slug.push(c)
        } else if !slug.ends_with('-') && !slug.is_empty() {
            slug.push('-')
        }
    }
    slug.trim_end_matches('-').chars().take(64).collect()
}

/// A skill written in Mochis.
pub fn written_skill(name: &str, about: &str, words: &str) -> Result<OwnSkill> {
    ensure!(name.chars().any(char::is_alphanumeric), "Give it a name");
    // A name in another script, such as 周报, keeps its name, in a folder named for it.
    let slug = Some(slug_of(name)).filter(|s| !s.is_empty()).unwrap_or_else(|| {
        use sha2::Digest;
        format!("skill-{}", crate::phone::hex(&sha2::Sha256::digest(name.trim().as_bytes())[..4]))
    });
    ensure!(!about.trim().is_empty(), "Say when it's for, so the bot knows when to use it");
    ensure!(!words.trim().is_empty(), "Write what the bot should do");
    let one_line = about.split_whitespace().collect::<Vec<_>>().join(" ");
    let text = format!("---\nname: {slug}\ndescription: {}\n---\n\n# {}\n\n{}\n", serde_json::to_string(&one_line)?, name.trim(), words.trim());
    Ok(OwnSkill { slug, name: name.trim().into(), description: one_line, files: vec![("SKILL.md".into(), text)] })
}

/// A skill from a folder on GitHub, given its link, such as
/// https://github.com/owner/repo/tree/main/skills/notes. The folder must hold a SKILL.md.
pub fn github_skill(link: &str) -> Result<OwnSkill> {
    let rest = link.trim().trim_end_matches('/').strip_prefix("https://github.com/").context("Paste a link that starts with https://github.com/")?;
    let parts: Vec<&str> = rest.split('/').collect();
    ensure!(parts.len() >= 2 && parts[..2].iter().all(|p| !p.is_empty()), "That link doesn't name a repository");
    let (owner, repo) = (parts[0], parts[1].trim_end_matches(".git"));
    let (reference, mut folder) = match parts.get(2) {
        Some(&"tree") | Some(&"blob") => (parts.get(3).copied().unwrap_or_default().to_owned(), parts.get(4..).unwrap_or_default().join("/")),
        _ => (String::new(), String::new()),
    };
    if folder.ends_with("SKILL.md") {
        folder = folder.trim_end_matches("SKILL.md").trim_end_matches('/').to_owned()
    }
    let ok = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    ensure!(ok(owner) && ok(repo) && reference.chars().all(|c| c.is_ascii_alphanumeric() || "-_./".contains(c)), "That link has strange characters");
    let mut files = vec![];
    let mut size = 0;
    let mut todo = vec![(folder.clone(), String::new())];
    while let Some((path, inside)) = todo.pop() {
        let mut url = format!("https://api.github.com/repos/{owner}/{repo}/contents/{}", path.split('/').map(crate::api::encode).collect::<Vec<_>>().join("/"));
        if !reference.is_empty() {
            url = format!("{url}?ref={}", crate::api::encode(&reference))
        }
        let listed: Value = serde_json::from_slice(&download(&url).map_err(|_| anyhow!("Couldn't read that folder on GitHub. Check the link, and that the repository is public"))?)?;
        let entries = listed.as_array().context("That link is a file, not a skill's folder")?;
        for entry in entries {
            let name = entry["name"].as_str().unwrap_or_default();
            let here = if inside.is_empty() { name.to_owned() } else { format!("{inside}/{name}") };
            // Hidden files, such as .DS_Store, aren't part of a skill.
            if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
                continue;
            }
            match entry["type"].as_str() {
                Some("dir") if inside.matches('/').count() < 3 => todo.push((entry["path"].as_str().unwrap_or_default().to_owned(), here)),
                Some("file") => {
                    let url = entry["download_url"].as_str().unwrap_or_default();
                    ensure!(url.starts_with("https://raw.githubusercontent.com/"), "A file there can't be downloaded");
                    size += entry["size"].as_u64().unwrap_or_default() as usize;
                    ensure!(files.len() < OWN_FILES && size <= OWN_BYTES, "That folder is too large for a skill");
                    // Pictures and other files that aren't text are left out.
                    if let Ok(text) = String::from_utf8(download(url)?) {
                        files.push((here, text))
                    }
                }
                _ => {}
            }
        }
    }
    let skill = files.iter().find(|(n, _)| n == "SKILL.md").map(|(_, t)| t.clone()).context("That folder has no SKILL.md, so it isn't a skill")?;
    let (name, description) = front(&skill);
    let last = folder.rsplit('/').next().filter(|f| !f.is_empty()).unwrap_or(repo);
    let slug = Some(slug_of(&name)).filter(|s| !s.is_empty()).unwrap_or_else(|| slug_of(last));
    ensure!(!slug.is_empty(), "That skill has no name");
    Ok(OwnSkill { slug, name: if name.is_empty() { last.to_owned() } else { name }, description, files })
}

/// The parts of an app of one's own, as typed or pasted.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnApp {
    pub name: String,
    pub url: String,
    pub command: String,
    pub args: Vec<String>,
    /// Headers for one online, variables for one on this Mac.
    pub pairs: Vec<(String, String)>,
}

impl OwnApp {
    /// The engine's config for it, or what is missing.
    pub fn config(&self) -> Result<Value, &'static str> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err("Give it a name.");
        }
        let pairs: Vec<Value> = self.pairs.iter().filter(|(k, _)| !k.trim().is_empty()).map(|(k, v)| json!({"key": k.trim(), "value": v.trim()})).collect();
        let online = !self.url.trim().is_empty();
        if online && !(self.url.trim().starts_with("https://") || self.url.trim().starts_with("http://")) {
            return Err("Enter a server URL that starts with https://");
        }
        if !online && self.command.trim().is_empty() {
            return Err("Enter its server URL, or the command that starts it.");
        }
        Ok(json!({
            "id": "", "name": name.chars().take(80).collect::<String>(), "transport": if online { "http" } else { "stdio" }, "enabled": true,
            "command": if online { "" } else { self.command.trim() }, "args": if online { vec![] } else { self.args.clone() },
            "env": if online { vec![] } else { pairs.clone() }, "envPassthrough": [], "workingDirectory": "",
            "url": if online { self.url.trim() } else { "" }, "headers": if online { pairs } else { vec![] },
        }))
    }

    /// One from a pasted config, as other apps write them: {"mcpServers": {"name": {...}}}, {"name": {...}},
    /// or just {...} with a command or a url.
    pub fn pasted(text: &str) -> Option<OwnApp> {
        let v: Value = serde_json::from_str(text.trim()).ok()?;
        let looks = |v: &Value| v["command"].is_string() || v["url"].is_string() || v["serverUrl"].is_string();
        let (name, server) = if looks(&v) {
            (v["name"].as_str().unwrap_or_default().to_owned(), v.clone())
        } else {
            let all = v["mcpServers"].as_object().or(v["servers"].as_object()).or(v.as_object())?;
            let (name, server) = all.iter().find(|(_, s)| looks(s))?;
            (name.clone(), server.clone())
        };
        let strings = |v: &Value| v.as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.as_str().map(str::to_owned).unwrap_or_else(|| v.to_string()))).collect::<Vec<_>>();
        let url = server["url"].as_str().or(server["serverUrl"].as_str()).unwrap_or_default().to_owned();
        Some(OwnApp {
            name,
            pairs: if url.is_empty() { strings(&server["env"]) } else { strings(&server["headers"]) },
            url,
            command: server["command"].as_str().unwrap_or_default().to_owned(),
            args: server["args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_owned)).collect(),
        })
    }
}

/// Words typed as arguments, split where a shell would: spaces, unless quoted.
pub fn split_args(text: &str) -> Vec<String> {
    let (mut all, mut word, mut quote, mut any) = (vec![], String::new(), None::<char>, false);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            // A backslash keeps the next letter as it is, outside single quotes, as a shell does.
            (None | Some('"'), '\\') => {
                if let Some(next) = chars.next() {
                    word.push(next)
                }
                any = true
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => word.push(c),
            (None, '"' | '\'') => (quote, any) = (Some(c), true),
            (None, c) if c.is_whitespace() => {
                if any || !word.is_empty() {
                    all.push(std::mem::take(&mut word))
                }
                any = false
            }
            (None, c) => word.push(c),
        }
    }
    if any || !word.is_empty() {
        all.push(word)
    }
    all
}

/// Arguments written back as one line, to be read again by `split_args` as they were.
pub fn join_args(args: &[String]) -> String {
    let one = |a: &String| {
        if !a.is_empty() && !a.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '\\')) {
            a.clone()
        } else if !a.contains('\'') {
            format!("'{a}'")
        } else {
            format!("\"{}\"", a.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    args.iter().map(one).collect::<Vec<_>>().join(" ")
}

/// The skills that each bot has, by name.
pub fn skills_of(api: &Api, bot: &str) -> Result<Vec<String>> {
    let rows: Vec<Value> = api.post("/v1/admin/skills/list", json!({"agentId": bot}))?;
    Ok(rows.iter().filter_map(|r| r["slug"].as_str().map(str::to_owned)).collect())
}

/// Makes an agent's routines for a bot.
pub fn add_routines(api: &Api, bot: &str, agent: &Agent) -> Result<()> {
    for routine in &agent.routines {
        let body = json!({"name": routine.name, "instruction": routine.instruction, "schedule": routine.schedule, "active": routine.active, "timezone": crate::forms::time_zone()});
        api.send("POST", &format!("/v1/agents/{}/routines", encode(bot)), Some(body))?
    }
    Ok(())
}

/// The mochi an agent becomes: a shape of its own and the color nearest its hue.
pub fn look_of(agent: &Agent) -> crate::avatar::Look {
    let shape = agent.slug.bytes().fold(7usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize)) % crate::avatar::SHAPES.len();
    crate::avatar::Look { color: color_of(agent.hue), ..crate::avatar::Look::shaped(crate::avatar::MOCHI, shape) }
}

/// An app's picture, from its maker's site, kept here after the first time. None if it can't be had.
fn icon(cache: &Path, slug: &str, url: &str) -> Option<Vec<u8>> {
    use sha2::Digest;
    let name: String = crate::phone::hex(&sha2::Sha256::digest(url.as_bytes())[..6]);
    let here = cache.join("icons").join(format!("{slug}-{name}"));
    // An empty file says the server had no picture, and it is asked again a day later.
    let fresh = |at: &Path| std::fs::metadata(at).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() < 86_400));
    if let Ok(bytes) = std::fs::read(&here)
        && (!bytes.is_empty() || fresh(&here))
    {
        return (!bytes.is_empty()).then_some(bytes);
    }
    let out = Command::new("/usr/bin/curl").args(["-fsSL", "--proto", "=https", "--proto-redir", "=https", "--max-filesize", "1000000", "-m", "15", "-A", "Mochis", url]).output().ok()?;
    let bytes = match out.status.code() {
        Some(0) => out.stdout,
        // The server said no, or it is too large.
        Some(22 | 63) => vec![],
        // Offline, or the server was away: asked again next time.
        _ => return None,
    };
    std::fs::create_dir_all(here.parent()?).ok()?;
    std::fs::write(&here, &bytes).ok()?;
    (!bytes.is_empty()).then_some(bytes)
}

/// The color of the mochi nearest an agent's hue.
pub fn color_of(hue: u32) -> usize {
    // The palette's hues, as in `avatar::COLORS`, with gray for the hues it lacks.
    const HUES: [(u32, &str); 8] = [(0, "red"), (25, "orange"), (45, "amber"), (130, "green"), (175, "turquoise"), (215, "blue"), (275, "purple"), (325, "pink")];
    let away = |h: u32| (h as i32 - hue as i32).rem_euclid(360).min((hue as i32 - h as i32).rem_euclid(360));
    let name = HUES.iter().min_by_key(|(h, _)| away(*h)).map_or("gray", |(_, n)| n);
    crate::avatar::COLORS.iter().position(|c| *c == name).unwrap_or(0)
}

/// A small made-up listing, for pictures and tests.
#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Catalog {
    let routine = Routine { name: "Weekday digest".into(), instruction: "Sum up what changed.".into(), schedule: json!({"kind": "weekdays", "time": "09:00"}), active: true };
    let agent = |slug: &str, name: &str, title: &str, category: &str, featured| Agent {
        slug: slug.into(), name: name.into(), title: title.into(), category: category.into(), featured, hue: 215,
        description: format!("You are {name}. Your one job: {title}."), skills: vec!["meeting-actions".into()], routines: vec![routine.clone()],
    };
    let skill = |slug: &str, name: &str, about: &str, license| Skill { slug: slug.into(), name: name.into(), description: about.into(), category: "productivity".into(), folder: format!("x/{slug}"), files: vec!["SKILL.md".into()], license, source: "the doc skill in https://github.com/anthropics/skills at commit 3b3fad9".into() };
    let app = |slug: &str, name: &str, tagline: &str, server: Value, featured| App { slug: slug.into(), name: name.into(), tagline: tagline.into(), description: format!("{name} for your bots."), category: "productivity".into(), featured, server, icon: String::new() };
    Catalog {
        agents: vec![
            agent("research", "Research Desk", "Sourced, dated answers with facts kept apart from inference", "research", true),
            agent("review", "Change Reviewer", "Bugs that will break, with trigger and fix, before you merge", "coding", false),
            agent("ops", "Ops Digest", "One morning digest of what needs you today", "productivity", false),
        ],
        skills: vec![
            skill("meeting-actions", "Meeting Actions", "Turn meeting notes into decisions, owners and open questions.", License::OpenBot),
            skill("internal-communications", "Internal Communications", "Write updates, newsletters and FAQs for a team.", License::Apache),
        ],
        apps: vec![
            app("notion", "Notion", "Docs and knowledge base", json!({"transport": "http", "url": "https://mcp.notion.com/mcp", "auth": [{"kind": "link"}]}), true),
            app("posthog", "PostHog", "Product analytics", json!({"transport": "http", "url": "https://mcp.posthog.com/mcp", "auth": [{"kind": "key", "docsUrl": "https://posthog.com/docs/api",
                "fields": [{"id": "token", "label": "Personal API key", "header": "Authorization", "prefix": "Bearer ", "placeholder": "phx_…", "hint": "PostHog, Project settings, Personal API keys"}]}]}), false),
        ],
    }
}

pub fn cache_of(paths: &crate::engine::Paths) -> PathBuf {
    paths.market().join(COMMIT)
}

// The window

/// The Marketplace as the window shows it.
#[derive(Default)]
pub struct Desk {
    /// Which kind is shown, while it is open.
    pub open: Option<Kind>,
    pub catalog: Option<std::sync::Arc<Catalog>>,
    pub loading: bool,
    pub fault: Option<String>,
    pub query: rune::TextEdit,
    /// The one looked at, by its slug.
    pub picked: Option<String>,
    /// For a skill: which bots have it, once that is known, and which are ticked.
    pub has: Option<Vec<String>>,
    pub ticked: Vec<String>,
    /// For an app: what is typed for its keys.
    pub keys: Vec<(String, rune::TextEdit)>,
    /// The tools of every bot, as the engine has them.
    pub servers: Vec<Value>,
    /// What is being done, such as "Adding Research Desk".
    pub busy: Option<String>,
    /// The category the list is narrowed to.
    pub category: Option<String>,
    /// The apps' pictures that have come, by slug.
    pub icons: std::collections::HashMap<String, rune::Image>,
    pub icons_asked: bool,
    /// Which bots have each skill, by its slug, once known.
    pub skills_on: Option<std::collections::HashMap<String, Vec<String>>>,
    /// The skills of the user's own that Mochis added, and the bots that have them.
    pub own_skills: std::collections::HashMap<String, Vec<String>>,
    /// An app or skill of one's own being added.
    pub custom: Custom,
}

/// Where a bot's folder is, for its skills.
#[derive(Clone)]
enum Placer {
    Here { cache: PathBuf, home: PathBuf, catalog: std::sync::Arc<Catalog> },
    /// With the files of a Marketplace skill from here, so the gateway needn't fetch the whole catalog first.
    There(crate::macs::Gateway, Option<(PathBuf, std::sync::Arc<Catalog>)>),
}

impl Placer {
    fn place(&self, bot: &crate::types::Bot, slug: &str, on: bool) -> Result<()> {
        match self {
            Placer::Here { cache, home, catalog } => place(cache, catalog, home, Path::new(&bot.workspace_path), slug, on),
            Placer::There(gateway, Some((cache, catalog))) => {
                let files = if on { Some(skill_files(cache, catalog, slug)?) } else { None };
                gateway.market_skill(&bot.id, slug, on, files)
            }
            Placer::There(gateway, None) => gateway.market_skill(&bot.id, slug, on, None),
        }
    }

    /// Which bots have which skills of the user's own.
    fn own_skills(&self, bots: &[crate::types::Bot]) -> Result<std::collections::HashMap<String, Vec<String>>> {
        let mut all: std::collections::HashMap<String, Vec<String>> = Default::default();
        let found: Vec<(String, Vec<String>)> = match self {
            Placer::Here { .. } => bots.iter().map(|b| (b.id.clone(), own_skills_in(Path::new(&b.workspace_path)))).collect(),
            Placer::There(gateway, _) => gateway.own_skills()?,
        };
        for (bot, slugs) in found {
            for slug in slugs {
                all.entry(slug).or_default().push(bot.clone())
            }
        }
        Ok(all)
    }

    fn place_own(&self, bot: &crate::types::Bot, slug: &str, files: Option<&[(String, String)]>) -> Result<()> {
        match self {
            Placer::Here { home, .. } => place_own(home, Path::new(&bot.workspace_path), slug, files),
            Placer::There(gateway, _) => gateway.own_skill(&bot.id, slug, files),
        }
    }
}

/// The form for an app or skill of one's own. There is only ever one, so its size doesn't matter.
#[derive(Clone, Debug, Default)]
#[allow(clippy::large_enum_variant)]
pub enum Custom {
    #[default]
    None,
    App(AppForm),
    Skill(SkillForm),
}

#[derive(Clone, Debug, Default)]
pub struct AppForm {
    /// On this Mac, started by a command, rather than online at a URL.
    pub local: bool,
    pub name: rune::TextEdit,
    pub url: rune::TextEdit,
    pub command: rune::TextEdit,
    pub args: rune::TextEdit,
    /// Headers, or variables, as key and value.
    pub pairs: Vec<(rune::TextEdit, rune::TextEdit)>,
    pub paste: rune::TextEdit,
}

impl AppForm {
    pub fn app(&self) -> OwnApp {
        let pairs = self.pairs.iter().map(|(k, v)| (k.text.clone(), v.text.clone())).collect();
        match self.local {
            true => OwnApp { name: self.name.text.clone(), command: self.command.text.clone(), args: split_args(&self.args.text), pairs, ..Default::default() },
            false => OwnApp { name: self.name.text.clone(), url: self.url.text.clone(), pairs, ..Default::default() },
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SkillForm {
    /// Written here, rather than from GitHub.
    pub written: bool,
    pub link: rune::TextEdit,
    pub found: Option<OwnSkill>,
    pub name: rune::TextEdit,
    pub about: rune::TextEdit,
    pub words: rune::TextEdit,
    pub ticked: Vec<String>,
}

impl crate::state::State {
    fn market_paths(&self) -> crate::engine::Paths {
        self.macs.paths.clone().unwrap_or_else(crate::engine::Paths::new)
    }

    /// Nothing is added or taken away while bots are moving, or it could be left behind.
    fn market_held(&mut self) -> bool {
        let held = self.is_moving();
        if held {
            self.market.fault = Some("Bots are moving between your Macs. Try again when that is done.".into())
        }
        held
    }

    fn placer(&self) -> Option<Placer> {
        let paths = self.market_paths();
        if let Some(gateway) = self.macs.gateway.clone() {
            return Some(Placer::There(gateway, self.market.catalog.clone().map(|c| (cache_of(&paths), c))));
        }
        Some(Placer::Here { cache: cache_of(&paths), home: paths.workspaces(), catalog: self.market.catalog.clone()? })
    }

    pub fn open_market(&mut self) {
        self.show_market(self.market.open.unwrap_or_default())
    }

    pub fn show_market(&mut self, kind: Kind) {
        if self.market.open != Some(kind) {
            self.market.category = None
        }
        (self.market.open, self.market.picked, self.market.fault) = (Some(kind), None, None);
        self.load_servers();
        self.load_skills_on();
        if self.market.catalog.is_some() {
            return self.load_icons();
        }
        if self.market.loading {
            return;
        }
        let Some(app) = self.app.clone() else { return };
        self.market.loading = true;
        let cache = cache_of(&self.market_paths());
        std::thread::spawn(move || {
            let catalog = load(&cache);
            app.update(move |s: &mut crate::state::State, tx: &mut rune::Tx| {
                s.market.loading = false;
                match catalog {
                    Ok(catalog) => {
                        s.market.catalog = Some(std::sync::Arc::new(catalog));
                        s.load_icons()
                    }
                    Err(e) => s.market.fault = Some(format!("Couldn't load the Marketplace. {e:#}")),
                }
                tx.instant()
            })
        });
    }

    pub fn close_market(&mut self) {
        (self.market.open, self.market.picked, self.market.busy, self.market.custom) = (None, None, None, Custom::None)
    }

    /// Opens the form for an app or a skill of one's own, for the kind shown.
    pub fn add_own(&mut self) {
        let first = self.open_bot().map(|b| b.id.clone()).or_else(|| self.bots.first().map(|b| b.id.clone()));
        self.market.fault = None;
        self.market.custom = match self.market.open {
            Some(Kind::Apps) => Custom::App(AppForm::default()),
            Some(Kind::Skills) => Custom::Skill(SkillForm { ticked: first.into_iter().collect(), ..Default::default() }),
            _ => Custom::None,
        }
    }

    pub fn close_own(&mut self) {
        (self.market.custom, self.market.fault) = (Custom::None, None)
    }

    pub fn own_app_mut(&mut self) -> Option<&mut AppForm> {
        match &mut self.market.custom {
            Custom::App(form) => Some(form),
            _ => None,
        }
    }

    pub fn own_skill_mut(&mut self) -> Option<&mut SkillForm> {
        match &mut self.market.custom {
            Custom::Skill(form) => Some(form),
            _ => None,
        }
    }

    /// Fills the app form from a pasted config.
    pub fn fill_pasted(&mut self) {
        let Some(form) = self.own_app_mut() else { return };
        let Some(app) = OwnApp::pasted(&form.paste.text) else {
            return self.market.fault = Some("That isn't a config Mochis can read. Paste the JSON that starts with { and has a command or a url.".into());
        };
        let text = |s: &str| rune::TextEdit::new(s);
        *form = AppForm {
            local: app.url.is_empty(),
            name: text(&app.name),
            url: text(&app.url),
            command: text(&app.command),
            args: text(&join_args(&app.args)),
            pairs: app.pairs.iter().map(|(k, v)| (text(k), text(v))).collect(),
            paste: text(""),
        };
        self.market.fault = None
    }

    /// Adds an app of one's own as a tool for every bot. One online that needs a sign-in opens it.
    pub fn connect_own(&mut self) {
        if self.market_held() {
            return;
        }
        let Some(form) = self.own_app_mut() else { return };
        let app = form.app();
        let config = match app.config() {
            Ok(config) => config,
            Err(why) => return self.market.fault = Some(why.into()),
        };
        let sign_in = !app.url.trim().is_empty() && app.pairs.iter().all(|(k, _)| k.trim().is_empty());
        let name = app.name.trim().to_owned();
        self.save_tool(name, config, sign_in, true)
    }

    /// Takes away a tool that isn't from the Marketplace.
    pub fn remove_own(&mut self, id: &str) {
        if self.market_held() {
            return;
        }
        let id = id.to_owned();
        self.ask(
            move |api| api.send("POST", "/v1/mcp-servers/delete", Some(json!({"mcpServerId": id}))),
            |s, done, _| {
                if let Err(e) = done {
                    s.market.fault = Some(format!("Couldn't remove it. {e:#}"))
                }
                s.load_servers()
            },
        )
    }

    /// Looks up the skill at the GitHub link typed.
    pub fn find_own_skill(&mut self) {
        let (Some(app), Some(form)) = (self.app.clone(), self.own_skill_mut()) else { return };
        let link = form.link.text.clone();
        form.found = None;
        self.market.busy = Some("Looking".into());
        self.market.fault = None;
        std::thread::spawn(move || {
            let found = github_skill(&link);
            app.update(move |s: &mut crate::state::State, _| {
                s.market.busy = None;
                match found {
                    Ok(skill) => {
                        if let Some(form) = s.own_skill_mut() {
                            form.found = Some(skill)
                        }
                    }
                    Err(e) => s.market.fault = Some(format!("{e:#}")),
                }
            })
        });
    }

    pub fn tick_own(&mut self, bot: &str) {
        if let Some(form) = self.own_skill_mut() {
            crate::prefs::toggle(&mut form.ticked, bot)
        }
    }

    /// Puts the skill of one's own on the bots ticked.
    pub fn save_own_skill(&mut self) {
        if self.market_held() {
            return;
        }
        let Custom::Skill(form) = &self.market.custom else { return };
        let skill = match form.written {
            true => match written_skill(&form.name.text, &form.about.text, &form.words.text) {
                Ok(skill) => skill,
                Err(e) => return self.market.fault = Some(format!("{e:#}.")),
            },
            false => match &form.found {
                Some(skill) => skill.clone(),
                None => return self.market.fault = Some("Paste a link to the skill's folder, then press Find.".into()),
            },
        };
        let bots: Vec<crate::types::Bot> = self.bots.iter().filter(|b| form.ticked.contains(&b.id)).cloned().collect();
        if bots.is_empty() {
            return self.market.fault = Some("Pick a bot to have it.".into());
        }
        if self.market.catalog.as_ref().is_some_and(|c| c.skill(&skill.slug).is_some()) {
            return self.market.fault = Some(format!("The Marketplace has a skill named {}. Give yours another name.", skill.slug));
        }
        let Some(placer) = self.placer() else { return };
        self.market.busy = Some("Saving".into());
        self.ask(
            move |_| {
                let faults: Vec<String> = bots.iter().filter_map(|b| placer.place_own(b, &skill.slug, Some(&skill.files)).err().map(|e| format!("{}: {e:#}", b.name))).collect();
                Ok((skill.name.clone(), faults))
            },
            |s, done, _| {
                s.market.busy = None;
                match done {
                    Ok((name, faults)) if faults.is_empty() => {
                        (s.market.custom, s.market.fault) = (Custom::None, None);
                        s.notice = Some(format!("Added {name}."));
                        s.load_skills_on()
                    }
                    Ok((_, faults)) => s.market.fault = Some(faults.join(" ")),
                    Err(e) => s.market.fault = Some(format!("{e:#}")),
                }
            },
        )
    }

    /// Takes a skill of one's own off every bot that has it.
    pub fn remove_own_skill(&mut self, slug: &str) {
        if self.market_held() {
            return;
        }
        let Some(placer) = self.placer() else { return };
        let on = self.market.own_skills.get(slug).cloned().unwrap_or_default();
        let bots: Vec<crate::types::Bot> = self.bots.iter().filter(|b| on.contains(&b.id)).cloned().collect();
        let slug = slug.to_owned();
        self.ask(
            move |_| {
                for bot in &bots {
                    placer.place_own(bot, &slug, None)?
                }
                Ok(())
            },
            |s, done, _| {
                if let Err(e) = done {
                    s.market.fault = Some(format!("{e:#}"))
                }
                s.load_skills_on()
            },
        )
    }

    /// Shows only one category, or all.
    pub fn narrow_market(&mut self, category: Option<String>) {
        (self.market.category, self.market.picked) = (category, None)
    }

    /// Fetches the apps' pictures, a few at a time.
    fn load_icons(&mut self) {
        let (Some(app), Some(catalog)) = (self.app.clone(), self.market.catalog.clone()) else { return };
        if self.market.icons_asked || self.market.open != Some(Kind::Apps) {
            return;
        }
        self.market.icons_asked = true;
        let cache = cache_of(&self.market_paths());
        std::thread::spawn(move || {
            let wanted: Vec<Value> = catalog.apps.iter().filter(|a| !a.icon.is_empty()).map(|a| json!([a.slug, a.icon])).collect();
            parallel(&wanted, |pair| {
                let (slug, url) = (pair[0].as_str().unwrap_or_default().to_owned(), pair[1].as_str().unwrap_or_default());
                let Some(bytes) = icon(&cache, &slug, url) else { return Ok(()) };
                let image = rune::ImageCache::new(std::sync::Arc::new(|| {})).load(bytes);
                if image.wait().is_ok() {
                    app.update(move |s: &mut crate::state::State, tx: &mut rune::Tx| {
                        s.market.icons.insert(slug, image);
                        tx.instant()
                    })
                }
                Ok(())
            })
            .ok();
            // Those that couldn't be had are asked for again the next time the apps are shown. Those the
            // server had none for are quick to skip, as their empty files say so.
            let all = wanted.len();
            app.update(move |s: &mut crate::state::State, tx: &mut rune::Tx| {
                if s.market.icons.len() < all {
                    s.market.icons_asked = false
                }
                tx.instant()
            })
        });
    }

    /// Asks which bots have which skills.
    pub fn load_skills_on(&mut self) {
        if self.market.open != Some(Kind::Skills) {
            return;
        }
        let bots = self.bots.clone();
        let placer = self.placer();
        self.ask(
            move |api| {
                let mut on: std::collections::HashMap<String, Vec<String>> = Default::default();
                for bot in &bots {
                    for slug in skills_of(api, &bot.id).unwrap_or_default() {
                        on.entry(slug).or_default().push(bot.id.clone())
                    }
                }
                let own = match &placer {
                    Some(placer) => placer.own_skills(&bots).unwrap_or_default(),
                    None => Default::default(),
                };
                Ok((on, own))
            },
            |s, on, _| {
                if let Ok((on, own)) = on {
                    (s.market.skills_on, s.market.own_skills) = (Some(on), own)
                }
            },
        )
    }

    fn load_servers(&mut self) {
        self.ask(
            |api| {
                let all: Value = api.get("/v1/mcp-servers")?;
                let list = all.as_array().or(all["servers"].as_array()).cloned().unwrap_or_default();
                Ok(list.into_iter().map(|s| if s["config"].is_object() { s["config"].clone() } else { s }).collect::<Vec<_>>())
            },
            |s, servers, _| {
                if let Ok(servers) = servers {
                    s.market.servers = servers
                }
            },
        )
    }

    /// Looks at one listing.
    pub fn pick_listing(&mut self, slug: Option<String>) {
        (self.market.picked, self.market.has, self.market.fault) = (slug.clone(), None, None);
        self.market.keys.clear();
        let (Some(slug), Some(catalog)) = (slug, self.market.catalog.clone()) else { return };
        match self.market.open {
            Some(Kind::Skills) => {
                let bots: Vec<String> = self.bots.iter().map(|b| b.id.clone()).collect();
                let asked = slug.clone();
                self.ask(
                    move |api| Ok(bots.into_iter().filter(|bot| skills_of(api, bot).is_ok_and(|has| has.contains(&slug))).collect::<Vec<_>>()),
                    // An answer about a skill that isn't shown any more is too late.
                    move |s, has, _| match has {
                        _ if s.market.picked.as_deref() != Some(asked.as_str()) => {}
                        Ok(has) => (s.market.ticked, s.market.has) = (has.clone(), Some(has)),
                        Err(e) => s.market.fault = Some(format!("{e:#}")),
                    },
                )
            }
            Some(Kind::Apps) => {
                let fields = catalog.apps.iter().find(|a| a.slug == slug).map(App::access);
                self.market.keys = match fields {
                    Some(Access::Keys(fields, _)) => fields.into_iter().map(|f| (f.id, rune::TextEdit::new(""))).collect(),
                    _ => vec![],
                }
            }
            _ => {}
        }
    }

    pub fn tick_bot(&mut self, bot: &str) {
        crate::prefs::toggle(&mut self.market.ticked, bot)
    }

    /// Makes a bot from an agent, with its skills and routines.
    pub fn add_agent(&mut self, slug: &str) {
        if self.market_held() {
            return;
        }
        let Some(agent) = self.market.catalog.as_ref().and_then(|c| c.agents.iter().find(|a| a.slug == slug)).cloned() else { return };
        let (Some(placer), Some((model, effort))) = (self.placer(), self.usual_model()) else {
            return self.market.fault = Some("The engine hasn't listed any models yet. Try again in a moment.".into());
        };
        if self.market.busy.is_some() {
            return;
        }
        let Some((provider, model)) = model.split_once('/').map(|(p, m)| (p.to_owned(), m.to_owned())) else { return };
        self.market.busy = Some(format!("Adding {}", agent.name));
        let look = look_of(&agent);
        let body = json!({"name": agent.name, "description": agent.description, "provider": provider, "model": model, "reasoningEffort": effort, "avatarSeed": look.seed(), "avatarHue": null, "initialMessage": crate::forms::INTRODUCTION});
        self.ask(
            move |api| {
                let made: Value = api.post("/v1/agents", body).context("The bot wasn't made")?;
                let bot: crate::types::Bot = serde_json::from_value(made).context("The engine's answer was strange")?;
                api.send("PATCH", &format!("/v1/agents/{}", encode(&bot.id)), Some(json!({"title": agent.title}))).ok();
                let mut notes = vec![];
                for skill in &agent.skills {
                    if let Err(e) = placer.place(&bot, skill, true) {
                        notes.push(format!("{skill} couldn't be added. {e:#}"))
                    }
                }
                if let Err(e) = add_routines(api, &bot.id, &agent) {
                    notes.push(format!("Its routines couldn't be made. {e:#}"))
                }
                Ok((bot, agent.name.clone(), notes))
            },
            |s, made, _| {
                s.market.busy = None;
                match made {
                    Ok((bot, name, notes)) => {
                        let id = bot.id.clone();
                        if s.bot(&id).is_none() {
                            s.bots.push(bot)
                        }
                        s.set_level(&id, "workspace", true);
                        s.close_market();
                        s.show(crate::state::Chat::Bot(id));
                        s.notice = Some([format!("{name} is here, from the OpenBot Marketplace.")].into_iter().chain(notes).collect::<Vec<_>>().join(" "))
                    }
                    Err(e) => s.market.fault = Some(format!("Couldn't add it. {e:#}")),
                }
            },
        )
    }

    /// Gives the skill to the ticked bots, and takes it from the others.
    pub fn save_skill(&mut self, slug: &str) {
        if self.market_held() {
            return;
        }
        let (Some(placer), Some(has)) = (self.placer(), self.market.has.clone()) else { return };
        if self.market.busy.is_some() {
            return;
        }
        let ticked = self.market.ticked.clone();
        let changes: Vec<(crate::types::Bot, bool)> = self.bots.iter().filter(|b| has.contains(&b.id) != ticked.contains(&b.id)).map(|b| (b.clone(), ticked.contains(&b.id))).collect();
        if changes.is_empty() {
            return;
        }
        self.market.busy = Some("Saving".into());
        let slug = slug.to_owned();
        self.ask(
            move |_| {
                let mut faults = vec![];
                for (bot, on) in &changes {
                    if let Err(e) = placer.place(bot, &slug, *on) {
                        faults.push(format!("{}: {e:#}", bot.name))
                    }
                }
                Ok(faults)
            },
            move |s, faults, _| {
                s.market.busy = None;
                match faults {
                    Ok(faults) if faults.is_empty() => {
                        s.market.has = Some(ticked);
                        s.load_skills_on()
                    }
                    Ok(faults) => s.market.fault = Some(faults.join(" ")),
                    Err(e) => s.market.fault = Some(format!("{e:#}")),
                }
            },
        )
    }

    /// Adds an app as a tool for every bot. One that is signed in to in a browser opens there.
    pub fn connect_app(&mut self, slug: &str) {
        if self.market_held() {
            return;
        }
        let Some(app) = self.market.catalog.as_ref().and_then(|c| c.apps.iter().find(|a| a.slug == slug)).cloned() else { return };
        if self.market.busy.is_some() {
            return;
        }
        // An app that needs a key is connected from its page, where the key is typed.
        let shown = self.market.picked.as_deref() == Some(slug);
        if !shown && matches!(app.access(), Access::Keys(..)) {
            return self.pick_listing(Some(slug.to_owned()));
        }
        let values: Vec<(String, String)> = if shown { self.market.keys.iter().map(|(id, text)| (id.clone(), text.text.trim().to_owned())).collect() } else { vec![] };
        if values.iter().any(|(_, v)| v.is_empty()) {
            return self.market.fault = Some("Fill in every field first.".into());
        }
        let config = app.config(&values);
        let browser = app.access() == Access::Browser;
        self.save_tool(app.name.clone(), config, browser, false)
    }

    /// Saves a tool for every bot, and opens its sign-in page if it may need one.
    fn save_tool(&mut self, name: String, config: Value, sign_in: bool, own: bool) {
        self.market.busy = Some(format!("Connecting {name}"));
        let url = config["url"].as_str().unwrap_or_default().to_owned();
        let body = json!({"config": config.clone()});
        let wanted = (url.clone(), config["command"].clone(), config["args"].clone());
        let same = move |c: &Value| if wanted.0.is_empty() { c["command"] == wanted.1 && c["args"] == wanted.2 } else { c["url"].as_str() == Some(wanted.0.as_str()) };
        self.ask(
            move |api| {
                api.post::<Value>("/v1/mcp-servers/save", body)?;
                if !sign_in {
                    return Ok(None);
                }
                let all: Value = api.get("/v1/mcp-servers")?;
                let list = all.as_array().or(all["servers"].as_array()).cloned().unwrap_or_default();
                let saved = list.into_iter().map(|s| if s["config"].is_object() { s["config"].clone() } else { s }).find(|c| same(c)).context("It wasn't saved")?;
                api.post::<Value>("/v1/admin/mcp-servers/sign-in/start", json!({"config": saved}))?;
                for _ in 0..40 {
                    let status: Value = api.post("/v1/admin/mcp-servers/sign-in/status", json!({"url": url}))?;
                    if let Some(tab) = status["tabId"].as_str() {
                        return Ok(Some(tab.to_owned()));
                    }
                    if let Some(why) = status["result"]["error"].as_str() {
                        bail!("{why}")
                    }
                    if status["result"].is_object() {
                        return Ok(None);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250))
                }
                bail!("The sign-in page didn't open")
            },
            move |s, done, _| {
                s.market.busy = None;
                s.load_servers();
                match done {
                    Ok(Some(tab)) => {
                        s.close_market();
                        s.show_takeover(&tab);
                        s.notice = Some(format!("Sign in to {name} here. Your bots can use it once you have."))
                    }
                    Ok(None) => {
                        if own {
                            s.market.custom = Custom::None
                        }
                        s.notice = Some(format!("Your bots can use {name} now."))
                    }
                    Err(e) => s.market.fault = Some(format!("Couldn't connect {name}. {e:#}")),
                }
            },
        )
    }

    pub fn disconnect_app(&mut self, slug: &str) {
        if self.market_held() {
            return;
        }
        let Some(app) = self.market.catalog.as_ref().and_then(|c| c.apps.iter().find(|a| a.slug == slug)).cloned() else { return };
        let ids: Vec<String> = self.market.servers.iter().filter(|c| app.is(c)).filter_map(|c| c["id"].as_str().map(str::to_owned)).collect();
        self.ask(
            move |api| {
                for id in ids {
                    api.send("POST", "/v1/mcp-servers/delete", Some(json!({"mcpServerId": id})))?
                }
                Ok(())
            },
            |s, done, _| {
                if let Err(e) = done {
                    s.market.fault = Some(format!("{e:#}"))
                }
                s.load_servers()
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_skill_says_its_name() {
        let text = "---\nname: \"Meeting Actions\"\ndescription: \"Turn notes into \\\"actions\\\".\"\n---\n\n# Meeting";
        assert_eq!(front(text), ("Meeting Actions".into(), "Turn notes into \"actions\".".into()));
        assert_eq!(front("# No front"), (String::new(), String::new()))
    }

    #[test]
    fn an_app_takes_its_keys() {
        let server = json!({"name": "posthog", "transport": "http", "url": "https://mcp.posthog.com/mcp", "auth": [{"kind": "key", "docsUrl": "https://posthog.com",
            "fields": [{"id": "token", "label": "Personal API key", "header": "Authorization", "prefix": "Bearer ", "hint": "Settings"}]}]});
        let app = App { name: "PostHog".into(), server, ..Default::default() };
        let Access::Keys(fields, docs) = app.access() else { panic!("no keys") };
        assert_eq!((fields[0].id.as_str(), docs.as_str()), ("token", "https://posthog.com"));
        let config = app.config(&[("token".into(), "phx_1".into())]);
        assert_eq!(config["headers"], json!([{"key": "Authorization", "value": "Bearer phx_1"}]));
        assert!(app.is(&config) && config["name"] == "PostHog" && config["transport"] == "http");
        let stdio = App { server: json!({"transport": "stdio", "command": "npx", "args": ["-y", "a@1"], "env": {"BASE": "x"}, "auth": [{"kind": "key", "fields": [{"id": "t", "env": "TOKEN"}]}]}), ..Default::default() };
        let config = stdio.config(&[("t".into(), "s".into())]);
        assert_eq!(config["env"], json!([{"key": "BASE", "value": "x"}, {"key": "TOKEN", "value": "s"}]));
        assert!(stdio.is(&config) && !app.is(&config));
        assert_eq!(App { server: json!({"auth": [{"kind": "link"}]}), ..Default::default() }.access(), Access::Browser)
    }

    #[test]
    fn a_skill_goes_in_and_out_and_leaves_the_users_alone() {
        let root = std::env::temp_dir().join(format!("mochis-market-{}", std::process::id()));
        let (cache, home) = (root.join("cache"), root.join("agents"));
        let bot = home.join("agent-1");
        let skill = Skill { slug: "notes".into(), name: "Notes".into(), folder: "x/notes".into(), files: vec!["SKILL.md".into(), "refs/a.md".into()], license: License::Own, ..Default::default() };
        for (name, text) in [("x/notes/SKILL.md", "---\nname: Notes\n---\n"), ("x/notes/refs/a.md", "a")] {
            std::fs::create_dir_all(cache.join(name).parent().unwrap()).unwrap();
            std::fs::write(cache.join(name), text).unwrap()
        }
        std::fs::create_dir_all(&bot).unwrap();
        let catalog = Catalog { skills: vec![skill], ..Default::default() };
        place(&cache, &catalog, &home, &bot, "notes", true).unwrap();
        for folder in SKILL_FOLDERS {
            assert_eq!(std::fs::read_to_string(bot.join(folder).join("notes/refs/a.md")).unwrap(), "a");
            assert!(bot.join(folder).join("notes").join(MARK).is_file())
        }
        place(&cache, &catalog, &home, &bot, "notes", false).unwrap();
        assert!(!bot.join(".claude/skills/notes").exists());
        std::fs::create_dir_all(bot.join(".claude/skills/notes")).unwrap();
        assert!(place(&cache, &catalog, &home, &bot, "notes", true).is_err(), "the user's own stays");
        place(&cache, &catalog, &home, &bot, "notes", false).unwrap();
        assert!(bot.join(".claude/skills/notes").is_dir());
        assert!(place(&cache, &catalog, &home, &root, "notes", true).is_err(), "only in a bot's folder");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_hue_finds_its_mochi() {
        assert_eq!(crate::avatar::COLORS[color_of(215)], "blue");
        assert_eq!(crate::avatar::COLORS[color_of(330)], "pink");
        assert_eq!(crate::avatar::COLORS[color_of(10)], "red")
    }

    #[test]
    fn a_pasted_config_fills_the_form() {
        let app = OwnApp::pasted(r#"{"mcpServers": {"acme": {"command": "npx", "args": ["-y", "@acme/mcp"], "env": {"ACME_KEY": "k1"}}}}"#).unwrap();
        assert_eq!((app.name.as_str(), app.command.as_str(), app.args.len(), app.pairs[0].0.as_str()), ("acme", "npx", 2, "ACME_KEY"));
        let app = OwnApp::pasted(r#"{"plums": {"url": "https://plums.example/mcp", "headers": {"Authorization": "Bearer x"}}}"#).unwrap();
        assert_eq!((app.name.as_str(), app.url.as_str(), app.pairs[0].1.as_str()), ("plums", "https://plums.example/mcp", "Bearer x"));
        let config = app.config().unwrap();
        assert_eq!((config["transport"].as_str(), config["headers"][0]["key"].as_str(), config["command"].as_str()), (Some("http"), Some("Authorization"), Some("")));
        assert!(OwnApp::pasted("not json").is_none() && OwnApp::pasted(r#"{"a": 1}"#).is_none());
        assert_eq!(OwnApp { name: "x".into(), url: "ftp://x".into(), ..Default::default() }.config(), Err("Enter a server URL that starts with https://"));
        assert_eq!(OwnApp { name: "x".into(), ..Default::default() }.config(), Err("Enter its server URL, or the command that starts it."));
    }

    #[test]
    fn arguments_come_back_as_they_were() {
        for args in [vec!["--query", "it's \"big\""], vec!["", "a b", "c\\d", "'"], vec!["--json", "{\"a\": 1}"]] {
            let args: Vec<String> = args.into_iter().map(str::to_owned).collect();
            assert_eq!(split_args(&join_args(&args)), args, "{}", join_args(&args))
        }
    }

    #[test]
    fn arguments_split_as_a_shell_would() {
        assert_eq!(split_args(r#"-y "@acme/mcp server" --flag='a b' """#), ["-y", "@acme/mcp server", "--flag=a b", ""]);
        let args = split_args(r#"--dir "/My Notes" -v"#);
        assert_eq!(split_args(&join_args(&args)), args);
    }

    #[test]
    fn a_written_skill_has_a_name_and_says_when() {
        assert_eq!(slug_of("  Weekly Notes! v2 "), "weekly-notes-v2");
        let other = written_skill("周报", "Use for the weekly report.", "Write it.").unwrap();
        assert!(other.slug.starts_with("skill-") && is_slug(&other.slug) && other.name == "周报" && other.files[0].1.contains("# 周报"), "{other:?}");
        let skill = written_skill("Weekly Notes", "Use when asked:\nfor the week", "Sum it up.").unwrap();
        assert_eq!(skill.slug, "weekly-notes");
        assert_eq!(front(&skill.files[0].1), ("weekly-notes".into(), "Use when asked: for the week".into()));
        assert!(written_skill("!!", "a", "b").is_err() && written_skill("A", " ", "b").is_err());
        let home = std::env::temp_dir().join(format!("mochis-own-{}", std::process::id()));
        let bot = home.join("bot");
        std::fs::create_dir_all(bot.join(".claude/skills/mine")).unwrap();
        place_own(&home, &bot, &skill.slug, Some(&skill.files)).unwrap();
        assert!(bot.join(".agents/skills/weekly-notes/SKILL.md").is_file());
        assert!(place_own(&home, &bot, "mine", Some(&skill.files)).is_err(), "the user's own folder stays");
        place_own(&home, &bot, &skill.slug, None).unwrap();
        assert!(!bot.join(".claude/skills/weekly-notes").exists() && bot.join(".claude/skills/mine").exists());
        assert!(place_own(&home, &bot, "../x", None).is_err());
        std::fs::remove_dir_all(home).ok();
    }

    #[test]
    fn a_github_link_must_be_a_folder_there() {
        assert!(github_skill("https://gitlab.com/a/b").is_err());
        assert!(github_skill("https://github.com/a").is_err());
        assert!(github_skill("https://github.com/a/b;rm/tree/main/x").is_err());
    }
}
