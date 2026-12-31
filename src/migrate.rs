//! Brings this Mac's own bots to the gateway it has just connected to, if the user wants them there.
//!
//! Only what the gateway doesn't have is offered. Each bot has a Mochis id that stays the same wherever it is
//! copied, so a bot that went there before is known, even with another id. Such a bot is offered only if this
//! Mac's chat with it has more than the one there. The bots that move stay here too, with nothing that starts
//! by itself, and come back with the rest of this Mac's own bots if it disconnects.
use crate::api::{Api, encode};
use crate::backup;
use crate::engine::{Engine, Paths};
use crate::macs::{self, Gateway};
use crate::moving::{Own, Step, sweep};
use crate::prefs::{self, Layout};
use crate::shared;
use crate::state::State;
use crate::types::{Bot, Page};
use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What this Mac has that the gateway doesn't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offer {
    pub bots: Vec<Offered>,
    pub servers: Vec<OfferedServer>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Offered {
    pub id: String,
    pub name: String,
    pub origin: String,
    /// The gateway has this bot, but the chat here has more than the one there. It comes as a second bot.
    pub changed: bool,
    pub take: bool,
}

/// A tool for every bot that the user added on this Mac.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OfferedServer {
    pub name: String,
    config: Value,
    /// The program it starts, if the gateway doesn't have that.
    pub needs: Option<String>,
    pub take: bool,
}

impl Offer {
    pub fn is_empty(&self) -> bool {
        self.bots.is_empty() && self.servers.is_empty()
    }

    pub fn taken(&self) -> usize {
        self.bots.iter().filter(|b| b.take).count() + self.servers.iter().filter(|s| s.take).count()
    }
}

/// The offer, as the settings show it, and what goes on with it.
pub struct Migrating {
    pub offer: Offer,
    /// What is being done now. None while the offer waits for the user.
    pub step: Option<Step>,
    /// Whether the list is shown. Until then it is one quiet button.
    pub open: bool,
    on: Arc<AtomicBool>,
}

#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Migrating {
    let bot = |name: &str, changed| Offered { id: name.into(), name: name.into(), changed, take: true, ..Default::default() };
    let server = OfferedServer { name: "Linear".into(), needs: Some("npx".into()), take: true, ..Default::default() };
    Migrating { offer: Offer { bots: vec![bot("Ada", false), bot("Grace", true)], servers: vec![server] }, step: None, open: false, on: Arc::default() }
}

fn step(words: impl Into<String>) -> Step {
    Step { words: words.into(), part: None }
}

/// The last thing the user or the bot said in its chat, to find in another copy of it. Notes from the engine,
/// such as a routine that was paused when the bot moved, don't count.
fn last_said(api: &Api, bot: &str) -> Result<Option<(String, String)>> {
    let mut path = format!("/v1/agents/{}/conversation-page?limit=50", encode(bot));
    for _ in 0..40 {
        let page: Page = api.get(&path)?;
        if let Some(m) = page.messages.iter().rev().find(|m| m.author != "system" && !m.created_at.is_empty() && !m.text.is_empty()) {
            return Ok(Some((m.created_at.clone(), m.text.clone())));
        }
        if !page.page_info.has_older {
            return Ok(None);
        }
        path = format!("/v1/agents/{}/conversation-page?limit=50&before={}", encode(bot), encode(&crate::find::cursor(&page.page_info.older_cursor)))
    }
    Ok(None)
}

/// Whether a bot's chat there has this message. Older pages are read only as far back as its time.
fn has_said(api: &Api, bot: &str, (at, text): &(String, String)) -> Result<bool> {
    let mut path = format!("/v1/agents/{}/conversation-page?limit=50", encode(bot));
    for _ in 0..40 {
        let page: Page = api.get(&path)?;
        if page.messages.iter().any(|m| m.created_at == *at && m.text == *text) {
            return Ok(true);
        }
        let older = page.messages.first().is_some_and(|m| m.created_at < *at);
        if older || !page.page_info.has_older {
            return Ok(false);
        }
        path = format!("/v1/agents/{}/conversation-page?limit=50&before={}", encode(bot), encode(&crate::find::cursor(&page.page_info.older_cursor)))
    }
    Ok(false)
}

/// The tools for every bot, without the one that Mochis adds on each Mac by itself.
fn servers(api: &Api) -> Result<Vec<Value>> {
    Ok(servers_all(api)?.into_iter().filter(|c| !crate::computer::is_ours(c)).collect())
}

/// Every tool there, Mochis's own too.
fn servers_all(api: &Api) -> Result<Vec<Value>> {
    let all: Value = api.get("/v1/mcp-servers")?;
    let list = all.as_array().or(all["servers"].as_array()).cloned().unwrap_or_default();
    Ok(list.into_iter().map(|s| if s["config"].is_object() { s["config"].clone() } else { s }).collect())
}

/// Two tools are the same if they start the same way.
fn same_server(a: &Value, b: &Value) -> bool {
    ["transport", "command", "args", "url"].iter().all(|k| a[k] == b[k])
}

/// The ids of the bots there that are the same bot as this one.
fn copies<'a>(there: &'a Layout, origin: &'a str) -> impl Iterator<Item = &'a str> {
    there.origins.iter().filter(move |(_, o)| o == origin).map(|(id, _)| id.as_str())
}

/// Finds what this Mac has that the gateway doesn't. Gives this Mac's bots their Mochis ids if they had none.
fn scan(own: &Api, gateway: &Gateway, origins: &mut Vec<(String, String)>) -> Result<Offer> {
    let (_door, theirs) = gateway.connect()?;
    let there = gateway.layout("")?.map(|(_, layout)| layout).unwrap_or_default();
    let mut offer = Offer::default();
    let there_now: Vec<String> = theirs.get::<Vec<Bot>>("/v1/agents")?.into_iter().map(|b| b.id).collect();
    for bot in own.get::<Vec<Bot>>("/v1/agents")? {
        let origin = match prefs::origin_of(origins, &bot.id) {
            Some(origin) => origin.to_owned(),
            None => {
                let origin = prefs::origin();
                origins.push((bot.id.clone(), origin.clone()));
                origin
            }
        };
        let changed = match copies(&there, &origin).collect::<Vec<_>>() {
            found if found.is_empty() => false,
            found => {
                let Some(said) = last_said(own, &bot.id)? else { continue };
                let mut seen = false;
                // One that is gone there isn't a copy any more. Any other trouble stops the look, rather than
                // offer a second copy of a bot that is there.
                for id in found.into_iter().filter(|id| there_now.iter().any(|t| t == id)) {
                    if has_said(&theirs, id, &said)? {
                        seen = true;
                        break;
                    }
                }
                if seen {
                    continue;
                }
                true
            }
        };
        offer.bots.push(Offered { id: bot.id, name: bot.name, origin, changed, take: true })
    }
    let had = servers(&theirs)?;
    for config in servers(own)?.into_iter().filter(|c| !had.iter().any(|h| same_server(c, h))) {
        let program = config["command"].as_str().filter(|_| config["transport"] == "stdio").unwrap_or_default().to_owned();
        let needs = (!program.is_empty() && !gateway.has(&program)?).then_some(program);
        let name = config["name"].as_str().unwrap_or("A tool").to_owned();
        offer.servers.push(OfferedServer { name, config, needs, take: true })
    }
    Ok(offer)
}

/// What came of a move.
struct Moved {
    bots: usize,
    servers: usize,
    notes: Vec<String>,
    /// Whether the routines of every bot that moved are paused here.
    paused: bool,
}

/// Sends what was chosen to the gateway. Nothing is left there if it fails.
fn send(own: &Api, gateway: &Gateway, offer: &Offer, mine: &Layout, on: &AtomicBool, tell: &dyn Fn(Step)) -> Result<Moved> {
    let there = &gateway.name;
    let still = || if on.load(Ordering::SeqCst) { Ok(()) } else { Err(anyhow!("Stopped")) };
    let (_door, theirs) = gateway.connect()?;
    let bots: Vec<&Offered> = offer.bots.iter().filter(|b| b.take).collect();
    let id_of = |c: &Value| c["id"].as_str().unwrap_or_default().to_owned();
    // The bots bring every tool of this Mac's engine, turned off and without their values. Only those are
    // put right or taken away: a tool someone adds there meanwhile stays.
    let had: Vec<String> = servers_all(&theirs)?.iter().map(id_of).collect();
    let here = servers_all(own)?;
    let brought = |c: &Value| here.iter().any(|h| same_server(h, c) || h["name"] == c["name"]);
    let tagalongs = || -> Result<Vec<Value>> { Ok(servers_all(&theirs)?.into_iter().filter(|c| !had.contains(&id_of(c)) && brought(c)).collect()) };
    let bots_before: Vec<String> = theirs.get::<Vec<Bot>>("/v1/agents")?.into_iter().map(|b| b.id).collect();
    let mut came: Vec<(String, String)> = vec![];
    let mut notes = vec![];
    if !bots.is_empty() {
        tell(step("Packing the bots on this Mac"));
        let export = backup::export(own, &bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>(), false)?;
        let (mut at, mut done) = (0, 0);
        let next = || {
            still()?;
            if at == export.chunks.len() {
                tell(step(format!("Adding the bots to {there}")));
                return Ok(None);
            }
            tell(crate::moving::share(format!("Copying to {there}: {} of {} MB", crate::moving::mb(done), crate::moving::mb(export.size)), done, export.size));
            let bytes = export.chunk(own, at)?;
            (at, done) = (at + 1, done + bytes.len() as u64);
            Ok(Some(bytes))
        };
        let taken = backup::take_in(&theirs, export.size, &export.sha256, false, next);
        export.done(own);
        let back = match taken {
            Ok(back) => back,
            // It may have gone wrong after the bots arrived. Those that did, with the names of these, go again.
            Err(e) => {
                let names: Vec<&str> = bots.iter().map(|b| b.name.as_str()).collect();
                let arrived: Vec<String> = theirs.get::<Vec<Bot>>("/v1/agents").unwrap_or_default().into_iter().filter(|b| !bots_before.contains(&b.id) && names.contains(&b.name.as_str())).map(|b| b.id).collect();
                if let Err(left) = sweep(&theirs, &arrived) {
                    return Err(e.context(format!("Some bots may be left on {there}, and can be deleted there. {left:#}")));
                }
                return Err(e);
            }
        };
        notes.extend(back.notes.into_iter().filter(|n| !n.contains("MCP server")));
        came = back.bots
    }
    let new: Vec<String> = came.iter().map(|(_, new)| new.clone()).collect();
    let mut finish = || -> Result<()> {
        ensure!(came.len() == bots.len(), "Not every bot could be copied. {}", notes.join(" "));
        let (mine_now, theirs_now) = (own.get::<Vec<Bot>>("/v1/agents")?, theirs.get::<Vec<Bot>>("/v1/agents")?);
        let trees = gateway.trees("")?.context("It didn't list its files")?.1;
        for (at, (old, new)) in came.iter().enumerate() {
            still()?;
            let from = mine_now.iter().find(|b| b.id == *old).context("A bot is gone")?;
            ensure!(theirs_now.iter().any(|b| b.id == *new), "A bot didn't arrive");
            tell(crate::moving::share(format!("Checking the files of {}", from.name), at as u64, came.len() as u64));
            let had = trees.get(new).map(|(_, tree)| tree.clone()).unwrap_or_default();
            notes.extend(shared::push(gateway, new, &had, Path::new(&from.workspace_path), &|| on.load(Ordering::SeqCst))?)
        }
        still()?;
        tell(step(format!("Arranging the sidebar on {there}")));
        let (_, layout) = gateway.layout("")?.context("It didn't say its sidebar")?;
        gateway.set_layout(&layout, &join(layout.clone(), mine, offer, &came))?;
        Ok(())
    };
    let drop = |config: &Value| theirs.send("POST", "/v1/mcp-servers/delete", Some(json!({"mcpServerId": id_of(config)})));
    if let Err(e) = finish() {
        tell(step("Undoing"));
        let swept = sweep(&theirs, &new);
        for config in tagalongs().unwrap_or_default() {
            drop(&config).ok();
        }
        return Err(match swept {
            Ok(_) => e,
            Err(left) => e.context(format!("The bots that arrived may be left on {there}, and can be deleted there. {left:#}")),
        });
    }
    // The tools come last, as they do no harm without the bots. One that came along is put right, or
    // removed if it wasn't chosen. The bots are there by now, so what goes wrong from here is only said.
    let chosen: Vec<&OfferedServer> = offer.servers.iter().filter(|s| s.take).collect();
    let mut placed = vec![];
    let came_along = tagalongs().unwrap_or_else(|e| {
        notes.push(format!("Couldn't look at the tools there. {e:#}"));
        vec![]
    });
    for config in came_along {
        match chosen.iter().position(|s| same_server(&s.config, &config) || s.config["name"] == config["name"]) {
            Some(at) => placed.push((at, id_of(&config))),
            None => {
                if let Err(e) = drop(&config) {
                    notes.push(format!("{} came along, turned off, and couldn't be removed there. {e:#}", config["name"].as_str().unwrap_or("A tool")))
                }
            }
        }
    }
    let mut servers = 0;
    for (at, server) in chosen.iter().enumerate() {
        let mut config = server.config.clone();
        config["id"] = json!(placed.iter().find(|(of, _)| *of == at).map_or(String::new(), |(_, id)| id.clone()));
        if server.needs.is_some() {
            config["enabled"] = json!(false)
        }
        match theirs.post::<Value>("/v1/mcp-servers/save", json!({"config": config})) {
            Ok(_) => servers += 1,
            Err(e) => notes.push(format!("{} couldn't be added there. {e:#}", server.name)),
        }
        if let Some(program) = &server.needs {
            notes.push(format!("{} is off there until {program} is installed on {there}.", server.name))
        }
    }
    // The bots that moved are there now. Here they wait, with nothing that starts by itself.
    let mut paused = true;
    for (old, _) in &came {
        if let Err(e) = macs::pause_all_of(own, "agent", old) {
            paused = false;
            let name = bots.iter().find(|b| b.id == *old).map_or("A bot", |b| b.name.as_str());
            notes.push(format!("The routines of {name} couldn't be paused on this Mac, and may also run here if you disconnect. {e:#}"))
        }
    }
    Ok(Moved { bots: came.len(), servers, notes, paused })
}

/// The gateway's sidebar with the bots that came: in sections of the same name, pinned if they were, and with
/// their Mochis ids.
fn join(mut there: Layout, mine: &Layout, offer: &Offer, came: &[(String, String)]) -> Layout {
    let new = |old: &str| came.iter().find(|(id, _)| id == old).map(|(_, new)| new.clone());
    for (name, chats) in &mine.sections {
        let moved: Vec<String> = chats.iter().filter_map(|id| new(id)).collect();
        if moved.is_empty() {
            continue;
        }
        match there.sections.iter_mut().find(|(same, _)| same == name) {
            Some((_, all)) => all.extend(moved),
            None => there.sections.push((name.clone(), moved)),
        }
    }
    there.pinned.extend(mine.pinned.iter().filter_map(|id| new(id)));
    there.hidden.extend(mine.hidden.iter().filter_map(|id| new(id)));
    // The gateway may have given a bot that came an id of its own before it heard the real one.
    there.origins.retain(|(id, _)| !came.iter().any(|(_, new)| new == id));
    for (old, id) in came {
        if let Some(bot) = offer.bots.iter().find(|b| b.id == *old) {
            there.origins.push((id.clone(), bot.origin.clone()))
        }
    }
    there
}

fn words(moved: &Moved, there: &str) -> String {
    let count = |n: usize, one: &str, many: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
    let what = match (moved.bots, moved.servers) {
        (0, s) => count(s, "tool", "tools"),
        (b, 0) => count(b, "bot", "bots"),
        (b, s) => format!("{} and {}", count(b, "bot", "bots"), count(s, "tool", "tools")),
    };
    let first = format!("Moved {what} to {there}.");
    let kept = (moved.bots > 0).then(|| match moved.paused {
        true => "They stay on this Mac too, with their routines paused, and come back if you disconnect.".to_owned(),
        false => "They stay on this Mac too, and come back if you disconnect.".to_owned(),
    });
    [first].into_iter().chain(kept).chain(moved.notes.iter().cloned()).collect::<Vec<_>>().join(" ")
}

impl State {
    /// Whether this Mac's own bots are being moved. Then nothing else changes.
    pub fn is_migrating(&self) -> bool {
        self.macs.migrating.as_ref().is_some_and(|m| m.step.is_some() && !m.offer.is_empty())
    }

    /// Whether this Mac's engine is busy with its own bots, looking at them or moving them. Only looking
    /// lets the user go on with the gateway's bots.
    pub fn is_busy_with_own(&self) -> bool {
        self.macs.migrating.as_ref().is_some_and(|m| m.step.is_some())
    }

    /// Looks for what this Mac has that the gateway doesn't, and offers it if there is anything.
    pub fn look_for_own(&mut self) {
        self.look(false)
    }

    /// The same, when the user asks. Then it says if there is nothing to move.
    pub fn check_own(&mut self) {
        self.look(true)
    }

    fn look(&mut self, asked: bool) {
        let (Some(gateway), Some(app)) = (self.macs.gateway.clone(), self.app.clone()) else { return };
        if self.is_moving() || self.is_busy_with_own() {
            return;
        }
        let on = Arc::new(AtomicBool::new(true));
        self.macs.migrating = Some(Migrating { offer: Offer::default(), step: Some(step("Looking at this Mac's own bots")), open: false, on });
        let (engine, paths) = (self.engine.clone(), self.macs.paths.clone().unwrap_or_else(Paths::new));
        let mut origins = self.prefs.own_layout.clone().unwrap_or_default().origins;
        let stopping = self.macs.stopping.clone();
        std::thread::spawn(move || {
            let gone = stopping.wait_gone(std::time::Duration::from_secs(15));
            let result = if !gone {
                Err(anyhow!("The engine on this Mac is still stopping"))
            } else if paths.installed() { Own::start_on(&engine, &paths).and_then(|own| scan(&own.api, &gateway, &mut origins)) } else { Ok(Offer::default()) };
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                s.engine_done();
                if let Some(own) = &mut s.prefs.own_layout
                    && own.origins != origins
                {
                    own.origins = origins;
                    s.save_prefs()
                }
                s.macs.migrating = match result {
                    Ok(offer) if !offer.is_empty() => Some(Migrating { offer, step: None, open: asked, on: Arc::default() }),
                    Ok(_) => {
                        if asked {
                            s.notice = Some(format!("{} has everything this Mac has.", s.their_mac()))
                        }
                        None
                    }
                    Err(e) => {
                        eprintln!("Couldn't look at this Mac's own bots. {e:#}");
                        None
                    }
                };
                tx.instant()
            })
        });
    }

    /// Shows what there is to move, or hides it again.
    pub fn open_offer(&mut self) {
        if let Some(m) = self.macs.migrating.as_mut().filter(|m| m.step.is_none()) {
            m.open = !m.open
        }
    }

    /// Picks something to move, or leaves it here.
    pub fn flip_offered(&mut self, at: usize) {
        let Some(m) = self.macs.migrating.as_mut().filter(|m| m.step.is_none()) else { return };
        let bots = m.offer.bots.len();
        match m.offer.bots.get_mut(at) {
            Some(bot) => bot.take = !bot.take,
            None => {
                if let Some(server) = m.offer.servers.get_mut(at - bots) {
                    server.take = !server.take
                }
            }
        }
    }

    pub fn not_now(&mut self) {
        if !self.is_busy_with_own() {
            self.macs.migrating = None
        }
    }

    /// Moves what was picked to the gateway.
    pub fn migrate(&mut self) {
        let (Some(gateway), Some(app)) = (self.macs.gateway.clone(), self.app.clone()) else { return };
        let Some(m) = self.macs.migrating.as_mut().filter(|m| m.step.is_none() && m.offer.taken() > 0) else { return };
        if self.macs.away.is_some() || self.link.is_none() {
            self.macs.fault = Some(format!("{} has to be there for this.", gateway.name));
            return;
        }
        let (offer, on) = (m.offer.clone(), Arc::new(AtomicBool::new(true)));
        (m.step, m.on, self.macs.fault) = (Some(step("Starting the engine on this Mac")), on.clone(), None);
        let (engine, paths) = (self.engine.clone(), self.macs.paths.clone().unwrap_or_else(Paths::new));
        let mine = self.prefs.own_layout.clone().unwrap_or_default();
        std::thread::spawn(move || {
            let window = app.clone();
            let tell = move |step| {
                window.update(move |s: &mut State, tx: &mut rune::Tx| {
                    if let Some(m) = &mut s.macs.migrating
                        && m.step.is_some()
                    {
                        m.step = Some(step)
                    }
                    tx.instant()
                })
            };
            let result = Own::start_on(&engine, &paths).and_then(|own| send(&own.api, &gateway, &offer, &mine, &on, &tell));
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                s.engine_done();
                let there = s.their_mac();
                match result {
                    Ok(moved) => {
                        s.macs.migrating = None;
                        s.notice = Some(words(&moved, &there))
                    }
                    Err(e) => {
                        if let Some(m) = &mut s.macs.migrating {
                            m.step = None
                        }
                        if on.load(Ordering::SeqCst) {
                            // Only when everything was undone is it sure that nothing moved.
                            let text = format!("{e:#}");
                            s.macs.fault = Some(if text.contains("may be left on") { format!("The move didn't finish. {text}") } else { format!("Nothing was moved. {text}") })
                        }
                    }
                }
                tx.instant()
            })
        });
    }

    pub fn stop_migrating(&mut self) {
        if let Some(m) = &mut self.macs.migrating
            && m.step.is_some()
        {
            m.on.store(false, Ordering::SeqCst);
            m.step = Some(step("Stopping"))
        }
    }

    /// This Mac's engine has stopped for good, and the next one has to be new.
    fn engine_done(&mut self) {
        if !self.is_gateway() {
            self.engine = Engine::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_came_is_put_where_it_was() {
        let of = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let there = Layout { sections: vec![("Work".into(), of(&["x"]))], origins: vec![("x".into(), "ox".into())], ..Default::default() };
        let mine = Layout { sections: vec![("Work".into(), of(&["a", "b"])), ("Home".into(), of(&["c"])), ("Old".into(), of(&["d"]))], pinned: of(&["c", "d"]), ..Default::default() };
        let bot = |id: &str, origin: &str| Offered { id: id.into(), origin: origin.into(), take: true, ..Default::default() };
        let offer = Offer { bots: vec![bot("a", "oa"), bot("c", "oc")], servers: vec![] };
        let came = [("a".to_owned(), "A".to_owned()), ("c".to_owned(), "C".to_owned())];
        let joined = join(there, &mine, &offer, &came);
        assert_eq!(joined.sections, [("Work".to_owned(), of(&["x", "A"])), ("Home".to_owned(), of(&["C"]))]);
        assert_eq!(joined.pinned, of(&["C"]));
        assert_eq!(joined.origins, [("x".to_owned(), "ox".to_owned()), ("A".to_owned(), "oa".to_owned()), ("C".to_owned(), "oc".to_owned())]);
        // An id the gateway gave a bot that came, before it heard the real one, goes.
        let given = Layout { origins: vec![("A".into(), "made-up".into())], ..Default::default() };
        assert_eq!(join(given, &mine, &offer, &came).origins, [("A".to_owned(), "oa".to_owned()), ("C".to_owned(), "oc".to_owned())]);
    }

    #[test]
    fn the_offer_waits_quietly_and_moving_holds_everything() {
        let mut m = sample();
        assert!(!m.open && m.step.is_none());
        // Looking finds nothing yet: the engine is busy, but the user isn't stopped.
        let looking = Migrating { offer: Offer::default(), step: Some(step("Looking")), open: false, on: Arc::default() };
        assert!(looking.step.is_some() && looking.offer.is_empty());
        m.step = Some(step("Copying"));
        assert!(!m.offer.is_empty() && m.offer.taken() == 3);
        m.offer.bots[0].take = false;
        m.offer.servers[0].take = false;
        assert_eq!(m.offer.taken(), 1);
    }

    #[test]
    fn tools_are_the_same_if_they_start_the_same_way() {
        let a = json!({"name": "Linear", "transport": "stdio", "command": "npx", "args": ["linear-mcp"], "url": ""});
        let renamed = json!({"name": "Mine", "transport": "stdio", "command": "npx", "args": ["linear-mcp"], "url": "", "id": "other"});
        let other = json!({"name": "Linear", "transport": "stdio", "command": "npx", "args": ["other-mcp"], "url": ""});
        assert!(same_server(&a, &renamed) && !same_server(&a, &other))
    }

    #[test]
    fn the_notice_says_what_moved() {
        let moved = |bots, servers| Moved { bots, servers, notes: vec![], paused: true };
        assert!(words(&moved(2, 0), "Mac mini").starts_with("Moved 2 bots to Mac mini. They stay"));
        assert_eq!(words(&moved(0, 1), "Mac mini"), "Moved 1 tool to Mac mini.");
        assert!(words(&moved(1, 2), "Mac mini").starts_with("Moved 1 bot and 2 tools to Mac mini."));
        let unpaused = Moved { paused: false, notes: vec!["The routines of Ada couldn't be paused on this Mac.".into()], ..moved(1, 0) };
        let said = words(&unpaused, "Mac mini");
        assert!(!said.contains("routines paused") && said.contains("couldn't be paused"), "{said}")
    }
}
