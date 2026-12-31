//! Bots packed into one file and unpacked again: for backups, and for moving bots to another Mac. The file is our
//! own: a gzipped tar with `bots.json` first, then each bot's folder under `files/<key>/`. The app reads and sends
//! it in parts, and never looks inside.
use crate::model::{Access, Bot, Provider, new_id, now};
use crate::schedule::Schedule;
use crate::store::Draft;
use crate::{Error, Host, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;

const FORMAT: &str = "mochis-bots";
const VERSION: u32 = 1;
/// How big each part is that the app reads or sends.
pub const PART: usize = 4 << 20;
/// What never goes into the file: what a program can make again, and what only this Mac needs.
const LEFT_OUT: [&str; 3] = ["node_modules", ".DS_Store", ".Trash"];

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

// What the file holds.

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Manifest {
    pub format: String,
    pub version: u32,
    pub created_at: String,
    pub bots: Vec<PackedBot>,
    pub groups: Vec<PackedGroup>,
    pub preferences: Option<Preferences>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PackedBot {
    /// The bot's id where it was packed. Groups name their bots by it.
    pub key: String,
    pub name: String,
    pub title: String,
    pub description: String,
    pub provider: String,
    pub model: String,
    pub reasoning_effort: String,
    pub avatar_seed: String,
    pub access: Option<Access>,
    pub memories: Vec<PackedMemory>,
    pub routines: Vec<PackedRoutine>,
    /// Its chat, oldest first.
    pub history: Vec<Line>,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PackedMemory {
    pub text: String,
    pub origin: String,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct PackedRoutine {
    pub name: String,
    pub instruction: String,
    pub active: bool,
    pub timezone: String,
    pub schedule: Schedule,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct Line {
    /// `user` or `assistant`.
    pub role: String,
    pub text: String,
    pub created_at: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PackedGroup {
    pub key: String,
    pub name: String,
    pub title: String,
    pub instructions: String,
    pub lead: String,
    pub members: Vec<String>,
    /// What was said, oldest first. `bot` is a bot's key, or empty for the user.
    pub said: Vec<PackedSaid>,
    pub routines: Vec<PackedRoutine>,
    /// Where its files were, which what was said names. They come under `files/group-<key>/`.
    pub folder: String,
}

#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct PackedSaid {
    pub bot: String,
    pub text: String,
}

/// The engine's own settings, which only a whole copy takes along.
#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub shared_instructions: Value,
    pub apps: Vec<Value>,
}

/// What the app asks to pack.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Order {
    pub agent_ids: Vec<String>,
    pub include_files: bool,
    pub include_settings: bool,
    pub include_history: bool,
    pub include_channel_messages: bool,
    pub include_server_preferences: bool,
}

/// What the app asks to unpack.
#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Pick {
    pub token: String,
    pub keys: Vec<String>,
    pub include_settings: bool,
    pub include_server_preferences: bool,
}

// What is under way.

struct Export {
    file: PathBuf,
    parts: Vec<String>,
}

struct Upload {
    folder: PathBuf,
    size: u64,
    sha256: String,
    received: HashSet<usize>,
}

struct Ready {
    file: PathBuf,
    manifest: Manifest,
}

/// The files being read, sent and unpacked, by their ids. All of them live in one folder, which is emptied when
/// the engine starts.
pub struct Transfers {
    folder: PathBuf,
    exports: Mutex<HashMap<String, Export>>,
    uploads: Mutex<HashMap<String, Upload>>,
    ready: Mutex<HashMap<String, Ready>>,
}

impl Transfers {
    pub fn new(data: &Path) -> Self {
        let folder = data.join("transfers");
        std::fs::remove_dir_all(&folder).ok();
        Self { folder, exports: Default::default(), uploads: Default::default(), ready: Default::default() }
    }
}

fn gone(what: &'static str) -> Error {
    Error::Gone(what)
}

async fn blocking<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|e| Error::Internal(e.into()))?
}

/// A path inside a bot's folder, as the file names it, if it stays inside.
fn inside(path: &Path) -> Option<PathBuf> {
    let mut clean = PathBuf::new();
    for part in path.components() {
        match part {
            Component::Normal(p) => clean.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!clean.as_os_str().is_empty()).then_some(clean)
}

/// Writes the file: the manifest, then each bot's folder.
fn pack(file: &Path, manifest: &Manifest, folders: &[(String, PathBuf)]) -> Result<()> {
    let out = BufWriter::new(File::create(file)?);
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(out, flate2::Compression::fast()));
    tar.follow_symlinks(false);
    let text = serde_json::to_vec_pretty(manifest).map_err(|e| Error::Internal(e.into()))?;
    let mut header = tar::Header::new_gnu();
    header.set_size(text.len() as u64);
    header.set_mode(0o600);
    header.set_mtime(chrono::Utc::now().timestamp().max(0) as u64);
    tar.append_data(&mut header, "bots.json", text.as_slice())?;
    for (key, folder) in folders {
        let mut todo = vec![folder.clone()];
        while let Some(dir) = todo.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            for entry in entries.flatten() {
                let (path, name) = (entry.path(), entry.file_name());
                let Ok(kind) = entry.file_type() else { continue };
                if LEFT_OUT.iter().any(|l| name == *l) || kind.is_symlink() {
                    continue;
                }
                let Ok(rel) = path.strip_prefix(folder) else { continue };
                if kind.is_dir() {
                    todo.push(path)
                } else if kind.is_file() {
                    tar.append_path_with_name(&path, Path::new("files").join(key).join(rel))?
                }
            }
        }
    }
    tar.into_inner()?.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(())
}

fn read_manifest(file: &Path) -> Result<Manifest> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(File::open(file)?)));
    let mut first = tar.entries()?.next().ok_or_else(|| Error::Invalid("This file is empty.".into()))??;
    if first.path()?.as_ref() != Path::new("bots.json") {
        return Err(Error::Invalid("This isn't a file of Mochis's bots.".into()));
    }
    let mut text = vec![];
    first.read_to_end(&mut text)?;
    let manifest: Manifest = serde_json::from_slice(&text).map_err(|_| Error::Invalid("This file of bots is damaged.".into()))?;
    if manifest.format != FORMAT || manifest.version > VERSION {
        return Err(Error::Invalid("This file of bots comes from a newer Mochis. Update Mochis, then try again.".into()));
    }
    Ok(manifest)
}

/// Puts the bots' files in their new folders.
fn unpack_files(file: &Path, folders: &HashMap<String, PathBuf>) -> Result<()> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(BufReader::new(File::open(file)?)));
    for entry in tar.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?.into_owned();
        let Ok(rest) = path.strip_prefix("files") else { continue };
        let mut parts = rest.components();
        let Some(Component::Normal(key)) = parts.next() else { continue };
        let (Some(folder), Some(rel)) = (folders.get(&*key.to_string_lossy()), inside(parts.as_path())) else { continue };
        let to = folder.join(rel);
        std::fs::create_dir_all(to.parent().unwrap_or(folder))?;
        entry.unpack(&to)?;
    }
    Ok(())
}

fn packed_routines(all: Vec<crate::store::Routine>) -> Vec<PackedRoutine> {
    all.into_iter().map(|r| PackedRoutine { name: r.name, instruction: r.instruction, active: r.active, timezone: r.timezone, schedule: r.schedule }).collect()
}

impl Host {
    pub(crate) fn transfers(&self) -> &Transfers {
        self.transfer_state()
    }

    // Packing.

    async fn packed_bot(&self, bot: &Bot, order: &Order) -> Result<PackedBot> {
        let store = self.store();
        let memories = store.memories(&bot.id)?.into_iter().rev().map(|m| PackedMemory { text: m.text, origin: m.origin }).collect();
        let routines = packed_routines(store.routines(&bot.id)?);
        let mut history = vec![];
        if order.include_history {
            for thread in store.threads(&bot.id)? {
                let Some(thread) = self.chat().thread(cascade_chat::contracts::base::ThreadId::new(thread)).await.map_err(Error::Internal)? else { continue };
                for m in thread.messages.iter().filter(|m| !m.text.trim().is_empty()) {
                    let role = serde_json::to_value(m.role).ok().and_then(|r| r.as_str().map(str::to_owned)).unwrap_or_default();
                    if role == "user" || role == "assistant" {
                        history.push(Line { role, text: m.text.clone(), created_at: m.created_at.to_string() })
                    }
                }
            }
        }
        Ok(PackedBot {
            key: bot.id.clone(),
            name: bot.name.clone(),
            title: bot.title.clone(),
            description: bot.description.clone(),
            provider: bot.provider.id().into(),
            model: bot.model.clone(),
            reasoning_effort: bot.reasoning_effort.clone(),
            avatar_seed: bot.avatar_seed.clone(),
            access: order.include_settings.then(|| bot.access.clone()),
            memories,
            routines,
            history,
        })
    }

    /// Packs some bots into a file of their own, and says how to read it in parts.
    pub async fn export(&self, order: Order) -> Result<Value> {
        let mut bots = vec![];
        for id in &order.agent_ids {
            bots.push(self.bot(id)?)
        }
        let mut manifest = Manifest { format: FORMAT.into(), version: VERSION, created_at: now(), ..Default::default() };
        for bot in &bots {
            manifest.bots.push(self.packed_bot(bot, &order).await?)
        }
        if order.include_channel_messages {
            let ids: HashSet<&str> = order.agent_ids.iter().map(String::as_str).collect();
            for g in self.store().groups()? {
                // A group goes along when all its bots do.
                if !g.members.iter().all(|m| ids.contains(m.as_str())) {
                    continue;
                }
                let said = self.store().said(&g.id, 0)?.into_iter().map(|s| PackedSaid { bot: s.bot, text: s.text }).collect();
                let routines = packed_routines(self.store().routines(&g.id)?);
                let folder = self.group_folder(&g.id).to_string_lossy().into_owned();
                manifest.groups.push(PackedGroup { key: g.id, name: g.name, title: g.title, instructions: g.instructions, lead: g.lead, members: g.members, said, routines, folder });
            }
        }
        if order.include_server_preferences {
            let shared: Value = self.store().setting(crate::host::SHARED)?;
            manifest.preferences = Some(Preferences { shared_instructions: shared, apps: self.gateway().apps.list()? });
        }
        let mut folders: Vec<(String, PathBuf)> = vec![];
        if order.include_files {
            folders.extend(bots.iter().map(|b| (b.id.clone(), PathBuf::from(&b.workspace_path))));
            folders.extend(manifest.groups.iter().map(|g| (format!("group-{}", g.key), PathBuf::from(&g.folder))).filter(|(_, f)| f.is_dir()));
        }
        let id = new_id();
        let folder = self.transfers().folder.clone();
        let file = folder.join(format!("{id}.export"));
        let written = file.clone();
        let (size, sha256, parts) = blocking(move || {
            std::fs::create_dir_all(&folder)?;
            pack(&written, &manifest, &folders)?;
            let (mut whole, mut parts, mut size) = (Sha256::new(), vec![], 0u64);
            let mut input = File::open(&written)?;
            let mut buffer = vec![0; PART];
            loop {
                let mut filled = 0;
                while filled < PART {
                    match input.read(&mut buffer[filled..])? {
                        0 => break,
                        n => filled += n,
                    }
                }
                if filled == 0 {
                    break;
                }
                whole.update(&buffer[..filled]);
                parts.push(hex(&Sha256::digest(&buffer[..filled])));
                size += filled as u64;
            }
            Ok((size, hex(&whole.finalize()), parts))
        })
        .await?;
        self.transfers().exports.lock().unwrap().insert(id.clone(), Export { file, parts: parts.clone() });
        Ok(json!({"exportId": id, "size": size, "sha256": sha256, "chunks": parts}))
    }

    pub async fn export_part(&self, id: &str, at: usize) -> Result<Vec<u8>> {
        let file = self.transfers().exports.lock().unwrap().get(id).filter(|e| at < e.parts.len()).map(|e| e.file.clone()).ok_or(gone("This part"))?;
        blocking(move || {
            use std::io::{Seek, SeekFrom};
            let mut input = File::open(file)?;
            input.seek(SeekFrom::Start((at * PART) as u64))?;
            let mut part = vec![];
            input.take(PART as u64).read_to_end(&mut part)?;
            Ok(part)
        })
        .await
    }

    pub fn export_done(&self, id: &str) {
        if let Some(export) = self.transfers().exports.lock().unwrap().remove(id) {
            std::fs::remove_file(export.file).ok();
        }
    }

    // Unpacking.

    pub fn upload_begin(&self, size: u64, sha256: &str) -> Result<Value> {
        let id = new_id();
        let folder = self.transfers().folder.join(format!("{id}.upload"));
        std::fs::create_dir_all(&folder)?;
        self.transfers().uploads.lock().unwrap().insert(id.clone(), Upload { folder, size, sha256: sha256.to_lowercase(), received: HashSet::new() });
        Ok(json!({"uploadId": id, "chunkBytes": PART, "received": []}))
    }

    pub fn upload_part(&self, id: &str, at: usize, sha256: &str, bytes: &[u8]) -> Result<()> {
        if hex(&Sha256::digest(bytes)) != sha256.to_lowercase() {
            return Err(Error::Invalid("A part was damaged on the way.".into()));
        }
        let mut uploads = self.transfers().uploads.lock().unwrap();
        let upload = uploads.get_mut(id).ok_or(gone("This upload"))?;
        if bytes.len() > PART || (at as u64) * (PART as u64) >= upload.size.max(1) {
            return Err(Error::Invalid("That part doesn't belong to this file.".into()));
        }
        std::fs::write(upload.folder.join(format!("{at:08}")), bytes)?;
        upload.received.insert(at);
        Ok(())
    }

    pub fn upload_abort(&self, id: &str) {
        if let Some(upload) = self.transfers().uploads.lock().unwrap().remove(id) {
            std::fs::remove_dir_all(upload.folder).ok();
        }
    }

    /// Puts the parts together, checks them, and says which bots the file holds.
    pub async fn upload_finish(&self, id: &str) -> Result<Value> {
        let upload = self.transfers().uploads.lock().unwrap().remove(id).ok_or(gone("This upload"))?;
        let file = self.transfers().folder.join(format!("{id}.import"));
        let (whole, folder) = (file.clone(), upload.folder.clone());
        let checked = blocking(move || {
            let count = (upload.size as usize).div_ceil(PART);
            if (0..count).any(|at| !upload.received.contains(&at)) {
                return Err(Error::Invalid("Some of the file didn't arrive.".into()));
            }
            let (mut out, mut sum, mut size) = (BufWriter::new(File::create(&whole)?), Sha256::new(), 0u64);
            for at in 0..count {
                let part = std::fs::read(upload.folder.join(format!("{at:08}")))?;
                sum.update(&part);
                size += part.len() as u64;
                out.write_all(&part)?;
            }
            out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            if size != upload.size || hex(&sum.finalize()) != upload.sha256 {
                return Err(Error::Invalid("The file was damaged on the way.".into()));
            }
            read_manifest(&whole)
        })
        .await;
        std::fs::remove_dir_all(folder).ok();
        let manifest = checked.inspect_err(|_| {
            std::fs::remove_file(&file).ok();
        })?;
        let agents: Vec<Value> = manifest.bots.iter().map(|b| json!({"key": b.key, "name": b.name, "provider": b.provider, "model": b.model})).collect();
        let token = new_id();
        self.transfers().ready.lock().unwrap().insert(token.clone(), Ready { file, manifest });
        Ok(json!({"token": token, "agents": agents, "warnings": []}))
    }

    /// Makes the picked bots, with new ids and folders, and the groups whose bots all came.
    pub async fn apply(&self, pick: Pick) -> Result<Value> {
        let Ready { file, manifest } = self.transfers().ready.lock().unwrap().remove(&pick.token).ok_or(gone("This file of bots"))?;
        let done = self.apply_manifest(&file, manifest, &pick).await;
        std::fs::remove_file(&file).ok();
        done
    }

    async fn apply_manifest(&self, file: &Path, manifest: Manifest, pick: &Pick) -> Result<Value> {
        let (mut agents, mut skipped, mut warnings, mut new_ids, mut folders) = (vec![], vec![], vec![], HashMap::new(), HashMap::new());
        for key in &pick.keys {
            let Some(packed) = manifest.bots.iter().find(|b| &b.key == key) else { continue };
            match self.restore_bot(packed, pick.include_settings).await {
                Ok(bot) => {
                    folders.insert(key.clone(), PathBuf::from(&bot.workspace_path));
                    new_ids.insert(key.clone(), bot.id.clone());
                    agents.push(json!({"key": key, "agentId": bot.id, "name": bot.name}));
                }
                Err(e) => {
                    warnings.push(format!("{}: {e}", packed.name));
                    skipped.push(json!({"key": key, "name": packed.name}))
                }
            }
        }
        // Each group that comes gets its id now, so that its files go to its folder.
        let group_ids: HashMap<&str, String> = manifest.groups.iter().map(|g| (g.key.as_str(), new_id())).collect();
        for g in &manifest.groups {
            folders.insert(format!("group-{}", g.key), self.group_folder(&group_ids[g.key.as_str()]));
        }
        let file_owned = file.to_owned();
        let wanted = folders.clone();
        if let Err(e) = blocking(move || unpack_files(&file_owned, &wanted)).await {
            warnings.push(format!("Some files couldn't be put back: {e}"))
        }
        for g in &manifest.groups {
            let members: Option<Vec<&String>> = g.members.iter().map(|m| new_ids.get(m)).collect();
            let (Some(members), Some(lead)) = (members, new_ids.get(&g.lead)) else { continue };
            let draft = Draft {
                name: g.name.clone(),
                title: g.title.clone(),
                instructions: g.instructions.clone(),
                members: members.iter().map(|m| crate::store::MemberOf { agent_id: (*m).clone() }).collect(),
                lead_agent_id: lead.clone(),
            };
            let id = group_ids[g.key.as_str()].clone();
            let (old, new) = (g.folder.clone(), self.group_folder(&id).to_string_lossy().into_owned());
            match self.save_group(&id, &draft).await {
                Ok(_) => {
                    for s in &g.said {
                        let bot = if s.bot.is_empty() { "" } else { new_ids.get(&s.bot).map(String::as_str).unwrap_or("") };
                        // The files it names are in the group's new folder.
                        let text = if old.is_empty() { s.text.clone() } else { s.text.replace(&old, &new) };
                        self.store().say(&id, bot, &text, "")?;
                    }
                    let last = self.store().said(&id, 0)?.last().map_or(0, |s| s.sequence);
                    self.store().read_group(&id, last)?;
                    for r in &g.routines {
                        self.add_routine(&id, &r.name, &r.instruction, r.active, &r.timezone, r.schedule.clone())?;
                    }
                }
                Err(e) => warnings.push(format!("The group {} couldn't be made again: {e}", g.name)),
            }
        }
        if pick.include_server_preferences
            && let Some(prefs) = &manifest.preferences
        {
            if !prefs.shared_instructions.is_null() {
                self.store().set_setting(crate::host::SHARED, &prefs.shared_instructions)?
            }
            for app in &prefs.apps {
                if let Err(e) = self.gateway().apps.save(app.clone()).await {
                    warnings.push(format!("The app {} couldn't be added: {e}", app["name"].as_str().unwrap_or("")))
                }
            }
            for bot in self.bots()? {
                self.retell(&bot.id).await.ok();
            }
        }
        Ok(json!({"agents": agents, "skipped": skipped, "warnings": warnings}))
    }

    async fn restore_bot(&self, packed: &PackedBot, settings: bool) -> Result<Bot> {
        let provider: Provider = serde_json::from_value(json!(packed.provider)).map_err(|_| Error::Invalid(format!("Mochis can't run bots that use {}.", packed.provider)))?;
        let (id, at) = (new_id(), now());
        let mut bot = Bot {
            workspace_path: self.bots_folder().join(&id).to_string_lossy().into_owned(),
            id,
            name: packed.name.clone(),
            title: packed.title.clone(),
            description: packed.description.clone(),
            provider,
            model: packed.model.clone(),
            reasoning_effort: packed.reasoning_effort.clone(),
            avatar_seed: packed.avatar_seed.clone(),
            preview: packed.history.iter().rev().find(|l| l.role == "assistant").map(|l| l.text.chars().take(200).collect()).unwrap_or_default(),
            created_at: at.clone(),
            updated_at: at,
            access: Access { access: "workspace".into(), auto_approve: false },
        };
        if settings && let Some(access) = &packed.access {
            bot.access = access.clone()
        }
        self.keep_bot(&bot).await?;
        if bot.access.access != "workspace" || bot.access.auto_approve {
            self.store().set_access(&bot.id, &bot.access)?
        }
        for m in &packed.memories {
            self.store().remember(&bot.id, &m.text, &m.origin)?;
        }
        for r in &packed.routines {
            self.add_routine(&bot.id, &r.name, &r.instruction, r.active, &r.timezone, r.schedule.clone())?;
        }
        if !packed.history.is_empty() {
            let thread = self.talking(&bot.id)?;
            let messages: Vec<Value> = packed
                .history
                .iter()
                .map(|l| {
                    let at = if l.created_at.is_empty() { now() } else { l.created_at.clone() };
                    json!({"messageId": new_id(), "role": l.role, "text": l.text, "createdAt": at, "updatedAt": at})
                })
                .collect();
            let command = serde_json::from_value(json!({"commandId": new_id(), "threadId": thread, "messages": messages, "createdAt": now()}))
                .map_err(|e| Error::Internal(e.into()))?;
            self.chat().import_messages(command).await?;
            self.store().set_preview(&bot.id, &bot.preview)?;
        }
        Ok(bot)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_stays_in_its_folder() {
        assert_eq!(inside(Path::new("a/./b.txt")), Some(PathBuf::from("a/b.txt")));
        for out in ["../x", "/etc/passwd", "a/../../x", ""] {
            assert_eq!(inside(Path::new(out)), None, "{out}");
        }
    }

    #[test]
    fn a_packed_file_has_its_bots_and_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("ada");
        std::fs::create_dir_all(folder.join("notes/node_modules")).unwrap();
        std::fs::write(folder.join("notes/plan.md"), "Thursday").unwrap();
        std::fs::write(folder.join("notes/node_modules/big.js"), "x").unwrap();
        std::os::unix::fs::symlink("/etc/hosts", folder.join("link")).unwrap();
        let manifest = Manifest { format: FORMAT.into(), version: VERSION, bots: vec![PackedBot { key: "a".into(), name: "Ada".into(), ..Default::default() }], ..Default::default() };
        let file = dir.path().join("out");
        pack(&file, &manifest, &[("a".into(), folder)]).unwrap();
        assert_eq!(read_manifest(&file).unwrap().bots[0].name, "Ada");
        let to = dir.path().join("new");
        unpack_files(&file, &HashMap::from([("a".to_owned(), to.clone())])).unwrap();
        assert_eq!(std::fs::read_to_string(to.join("notes/plan.md")).unwrap(), "Thursday");
        assert!(!to.join("notes/node_modules").exists() && !to.join("link").exists());
    }

    #[test]
    fn a_file_from_elsewhere_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("x");
        std::fs::write(&file, b"not a tar").unwrap();
        assert!(read_manifest(&file).is_err());
    }
}
