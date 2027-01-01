//! Makes this Mac the gateway in place of the one it uses.
//!
//! Everything comes here first: the engine there writes out what it knows, and the engine here takes it in.
//! Only when every file has arrived do the two change places. Until then the old gateway stays the gateway, and
//! it takes nothing new, so nothing is left behind. It keeps what it had, unused.
use crate::api::{Api, encode};
use crate::backup::{self, Back};
use crate::engine::{self, Engine, Paths, Phase};
use crate::macs::{self, Gateway, Server};
use crate::prefs::Prefs;
use crate::rules::Rule;
use crate::shared;
use crate::state::State;
use crate::types::{Bot, Channel, Status};
use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

/// What is going on, and how much of it is done if that is known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub words: String,
    pub part: Option<f32>,
}

fn step(words: impl Into<String>) -> Step {
    Step { words: words.into(), part: None }
}

pub fn share(words: impl Into<String>, done: u64, all: u64) -> Step {
    Step { words: words.into(), part: Some(if all == 0 { 1.0 } else { (done as f32 / all as f32).min(1.0) }) }
}

pub fn mb(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        n if n < 10.0 => format!("{n:.1}"),
        n => format!("{n:.0}"),
    }
}

/// A move that goes on, as the settings show it.
pub struct Move {
    pub step: Step,
    on: Arc<AtomicBool>,
}

#[cfg(any(test, feature = "previews"))]
pub fn sample() -> Move {
    Move { step: share("Copying from Mac Studio: 164 of 412 MB", 164, 412), on: Arc::default() }
}

struct Order {
    gateway: Gateway,
    server: Arc<Server>,
    engine: Engine,
    paths: Paths,
    me: String,
}

/// What is different once this Mac is the gateway. Both windows have to know.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Moved {
    /// The old and new id of every bot and group.
    ids: Vec<(String, String)>,
    /// The old and new folder of every bot.
    folders: Vec<(String, String)>,
    notes: Vec<String>,
    /// The standing answers of the old gateway, and its home folder. Only the new one needs them.
    #[serde(skip)]
    rules: Vec<Rule>,
    #[serde(skip)]
    home: String,
}

/// This Mac's own engine, for as long as the move goes on.
pub struct Own {
    engine: Engine,
    pub api: Api,
}

impl Own {
    fn start(order: &Order) -> Result<Self> {
        Self::start_on(&order.engine, &order.paths)
    }

    pub fn start_on(engine: &Engine, paths: &Paths) -> Result<Self> {
        let own = engine.clone();
        let (send, get) = mpsc::channel();
        let (engine, paths, failed) = (engine.clone(), paths.clone(), send.clone());
        std::thread::spawn(move || {
            let report = |phase| if let Phase::Failed(why) = phase { failed.send(Err(anyhow!("{why}"))).ok(); };
            engine.supervise(&paths, report, move |api, _: &dyn Fn() -> bool| _ = send.send(Ok(api)))
        });
        let answer = get.recv_timeout(Duration::from_secs(120)).context("It took too long to start").and_then(|api| api);
        match answer {
            Ok(api) => Ok(Self { engine: own, api }),
            Err(e) => {
                own.stop();
                Err(e.context("The engine on this Mac didn't start"))
            }
        }
    }
}

impl Drop for Own {
    fn drop(&mut self) {
        self.engine.stop()
    }
}

/// Deletes bots and groups by id, and says which are still there.
pub fn sweep(api: &Api, ids: &[String]) -> Result<Vec<String>> {
    let has = || -> Result<(Vec<String>, Vec<String>)> {
        let of = |id: &String| ids.contains(id);
        let groups = api.get::<Vec<Channel>>("/v1/channels")?.into_iter().map(|c| c.id).filter(of).collect();
        Ok((groups, api.get::<Vec<Bot>>("/v1/agents")?.into_iter().map(|b| b.id).filter(of).collect()))
    };
    if ids.is_empty() {
        return Ok(vec![]);
    }
    let (groups, bots) = has()?;
    for id in groups {
        api.send("POST", "/v1/channels/delete", Some(json!({"channelId": id}))).ok();
    }
    for id in bots {
        api.send("DELETE", &format!("/v1/agents/{}", encode(&id)), None).ok();
    }
    let (groups, bots) = has()?;
    Ok(groups.into_iter().chain(bots).collect())
}

/// Makes sure that the bots can work here, as they come without logins.
fn check_tools(own: &Api, bots: &[Bot]) -> Result<()> {
    let start = Instant::now();
    let tools = loop {
        let tools = own.get::<Status>("/v1/agents/status")?.providers;
        let busy = tools.is_empty() || tools.iter().any(|p| matches!(p.state.as_str(), "not-started" | "checking"));
        if !busy || start.elapsed() > Duration::from_secs(40) {
            break tools;
        }
        std::thread::sleep(Duration::from_millis(500))
    };
    for bot in bots {
        let tool = tools.iter().find(|p| p.id == bot.provider);
        if tool.is_none_or(|p| p.state != "available") {
            bail!("Sign in to {} on this Mac first. {} works with it.", tool.map_or(bot.provider.as_str(), |p| p.name()), bot.name)
        }
    }
    Ok(())
}

fn run(o: &Order, on: &AtomicBool, tell: &dyn Fn(Step)) -> Result<Moved> {
    let there = &o.gateway.name;
    let go = || on.load(Ordering::SeqCst);
    let still = || if go() { Ok(()) } else { Err(anyhow!("Stopped")) };
    if !o.paths.installed() {
        engine::install(&o.paths, |phase| {
            if let Phase::Downloading(done, all) = phase {
                tell(share(format!("Downloading the engine: {} of {} MB", mb(done), mb(all)), done, all))
            } else {
                tell(step("Checking the download"))
            }
        })?
    }
    still()?;
    tell(step("Starting the engine on this Mac"));
    let own = Own::start(o)?;
    if let Err(e) = o.server.pause_old(&own.api) {
        eprintln!("Couldn't pause the routines yet. {e:#}")
    }
    let (_door, theirs) = o.gateway.connect()?;
    check_tools(&own.api, &theirs.get::<Vec<Bot>>("/v1/agents")?)?;

    // From here on nothing changes there.
    tell(step(format!("Waiting for {there}")));
    let hold = o.gateway.hold(&o.me)?;
    tell(step("Syncing the files on this Mac"));
    shared::settle(&o.gateway, &o.paths.shared(), &o.me, &go)?;
    still()?;
    let before = o.gateway.trees("")?.context("It didn't list its files")?.1;
    let bots: Vec<Bot> = theirs.get("/v1/agents")?;
    let groups: Vec<Channel> = theirs.get("/v1/channels")?;
    let mut back = Back::default();
    if !bots.is_empty() {
        tell(step(format!("{there} is packing its bots")));
        let export = backup::export(&theirs, &bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>(), true)?;
        let (mut at, mut done) = (0, 0);
        let next = || {
            still()?;
            if at == export.chunks.len() {
                tell(step("Adding the bots to this Mac"));
                return Ok(None);
            }
            tell(share(format!("Copying from {there}: {} of {} MB", mb(done), mb(export.size)), done, export.size));
            let bytes = export.chunk(&theirs, at)?;
            (at, done) = (at + 1, done + bytes.len() as u64);
            Ok(Some(bytes))
        };
        let taken = backup::take_in(&own.api, export.size, &export.sha256, true, next);
        export.done(&theirs);
        back = taken?
    }
    let came: Vec<String> = back.bots.iter().map(|(_, new)| new.clone()).chain(back.groups.iter().map(|g| g.id.clone())).collect();
    // If Mochis quits now, they are deleted the next time this Mac runs its own bots.
    o.server.note_strays(&came)?;
    let finish = || -> Result<Moved> {
        ensure!(back.bots.len() == bots.len(), "Not every bot could be copied. {}", back.notes.join(" "));
        ensure!(back.groups.len() == groups.len(), "Not every group could be copied. {}", back.notes.join(" "));
        let (now, mine) = (o.gateway.trees("")?.context("It didn't list its files")?.1, own.api.get::<Vec<Bot>>("/v1/agents")?);
        let mut folders = vec![];
        for (at, (old, new)) in back.bots.iter().enumerate() {
            still()?;
            let (from, to) = (bots.iter().find(|b| b.id == *old).context("A bot is gone")?, mine.iter().find(|b| b.id == *new).context("A bot didn't arrive")?);
            tell(share(format!("Checking the files of {}", from.name), at as u64, back.bots.len() as u64));
            if let Some((_, tree)) = now.get(old) {
                shared::fill(&o.gateway, old, before.get(old).map(|(_, tree)| tree), tree, Path::new(&to.workspace_path), &go)?
            }
            folders.push((from.workspace_path.clone(), to.workspace_path.clone()))
        }
        still()?;
        tell(step("Switching"));
        let names: Vec<_> = groups.iter().map(|g| (g.id.clone(), g.name.clone())).collect();
        let mut notes = back.notes.clone();
        let left = shared::left_out(&o.paths.shared());
        if !left.is_empty() {
            let more = if left.len() > 5 { format!(" and {} more", left.len() - 5) } else { String::new() };
            notes.push(format!("Some things never sync, such as hidden files, links and node_modules. These went to the Trash with the old folders in ~/Mochis: {}{more}.", left[..left.len().min(5)].join(", ")))
        }
        let mut moved = Moved { ids: backup::ids(&names, &back), folders, notes, rules: hold.rules.clone(), home: hold.home.clone() };
        // Nothing after this may fail, as what came would be deleted.
        if !o.server.offer(&came, |invitation, joined| hold.switch(invitation, &moved, joined))? {
            moved.notes.push("That couldn't be saved yet. Make room on the disk, and keep Mochis open until then.".into())
        }
        Ok(moved)
    };
    finish().inspect_err(|_| {
        tell(step("Undoing"));
        if let Ok(left) = sweep(&own.api, &came) {
            o.server.swept(&came, &left).ok();
        }
    })
}

/// Gives the bots in this window's choices the ids they have now.
fn rename(prefs: &mut Prefs, moved: &Moved) {
    let new = |id: &mut String| {
        if let Some((_, new)) = moved.ids.iter().find(|(old, _)| old == id) {
            id.clone_from(new)
        }
    };
    for (id, _) in &mut prefs.origins {
        new(id)
    }
    let lists = [&mut prefs.pinned, &mut prefs.hidden, &mut prefs.marked, &mut prefs.unsuggested, &mut prefs.muted];
    lists.into_iter().flatten().chain(prefs.sections.iter_mut().flat_map(|s| &mut s.chats)).for_each(new);
    let folders: Vec<(String, String)> = moved.folders.iter().map(|(old, new)| (crate::relocate::now(old), crate::relocate::now(new))).collect();
    for path in &mut prefs.starred {
        if let Some((rest, new)) = folders.iter().find_map(|(old, new)| Some((Path::new(path).strip_prefix(old).ok()?.to_owned(), new))) {
            *path = Path::new(new).join(rest).to_string_lossy().into_owned()
        }
    }
}

fn rename_rule(rule: &mut Rule, moved: &Moved) {
    if let Some((_, new)) = moved.ids.iter().find(|(old, _)| *old == rule.bot) {
        rule.bot.clone_from(new)
    }
    for text in [Some(&mut rule.words), rule.only_in.as_mut()].into_iter().flatten() {
        *text = crate::relocate::now(text);
        for (old, new) in moved.folders.iter().filter(|(old, _)| !old.is_empty()) {
            *text = text.replace(&crate::relocate::now(old), &crate::relocate::now(new))
        }
    }
}

/// The standing answers on a Mac that takes over: those of the old gateway, as they are about the same bots.
/// Of its own it keeps what has to be asked, and what is only about bots it had before. Those that are `gone`
/// are older versions of what came, whose rules came too.
fn join_rules(mine: &[Rule], moved: &Moved, gone: &[String]) -> Vec<Rule> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut all: Vec<Rule> = moved.rules.clone();
    for rule in &mut all {
        rename_rule(rule, moved);
        if !moved.home.is_empty() && moved.home != home {
            for text in [Some(&mut rule.words), rule.only_in.as_mut()].into_iter().flatten() {
                *text = if *text == moved.home { home.clone() } else { text.replace(&format!("{}/", moved.home), &format!("{home}/")) }
            }
        }
    }
    let came = |id: &String| moved.ids.iter().any(|(old, new)| old == id || new == id);
    for rule in mine.iter().filter(|r| !gone.contains(&r.bot)) {
        let mut rule = rule.clone();
        let own = rule.ask || !rule.bot.is_empty() && !came(&rule.bot);
        rename_rule(&mut rule, moved);
        if own && !all.contains(&rule) {
            all.push(rule)
        }
    }
    all
}

impl State {
    /// Keeps this window's choices for bots that have other ids now. The rules stay as they are: on a Mac that
    /// uses a gateway they do nothing, and its own bots need them if it ever goes back to those.
    pub fn rename_chats(&mut self, moved: &Moved) {
        rename(&mut self.prefs, moved);
        // The user has bots, so none has to be made for them.
        self.prefs.started = true;
        self.save_prefs()
    }

    /// Whether the bots are being moved to another Mac, or to this one. Nothing can be sent meanwhile.
    pub fn is_moving(&self) -> bool {
        self.macs.moving.is_some() || self.macs.leaving.is_some() || self.is_migrating()
    }

    /// Brings everything from the gateway to this Mac, and then makes this one the gateway.
    pub fn take_over(&mut self) {
        let (Some(gateway), Some(server), Some(app)) = (self.macs.gateway.clone(), self.macs.server.clone(), self.app.clone()) else { return };
        if self.macs.moving.is_some() {
            return;
        }
        self.macs.fault = if self.macs.away.is_some() || self.link.is_none() {
            Some(format!("{} has to be there for this.", gateway.name))
        } else if !self.macs.outbox.all.is_empty() {
            Some("Some messages haven't been sent. Send or remove them first.".into())
        } else {
            None
        };
        if self.macs.fault.is_some() {
            return;
        }
        let on = Arc::new(AtomicBool::new(true));
        self.macs.moving = Some(Move { step: step("Starting"), on: on.clone() });
        let (engine, paths) = (self.engine.clone(), self.macs.paths.clone().unwrap_or_else(Paths::new));
        std::thread::spawn(move || {
            let order = Order { gateway, server, engine, paths, me: macs::name() };
            let window = app.clone();
            let tell = move |step| {
                window.update(move |s: &mut State, tx: &mut rune::Tx| {
                    if let Some(moving) = &mut s.macs.moving {
                        moving.step = step
                    }
                    tx.instant()
                })
            };
            let result = run(&order, &on, &tell);
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                s.macs.moving = None;
                match result {
                    Ok(moved) => s.took_over(moved),
                    Err(e) => {
                        // Its engine has stopped for good. The next try needs a new one.
                        s.engine = Engine::default();
                        if on.load(Ordering::SeqCst) {
                            s.macs.fault = Some(format!("{} is still the gateway. {e:#}", s.their_mac()))
                        }
                    }
                }
                tx.instant()
            })
        });
    }

    pub fn stop_moving(&mut self) {
        if let Some(moving) = &mut self.macs.moving {
            moving.on.store(false, Ordering::SeqCst);
            moving.step = step("Stopping")
        }
    }

    fn took_over(&mut self, moved: Moved) {
        let there = self.their_mac();
        let gone = self.macs.server.as_ref().map(|s| s.saved().strays).unwrap_or_default();
        self.prefs.rules = join_rules(&self.prefs.rules, &moved, &gone);
        self.rename_chats(&moved);
        self.become_gateway();
        let first = format!("This Mac is the gateway now, and {there} uses its bots. Your rules came along. Turn on phones and backups here, and add any other Macs again.");
        self.notice = Some([first].into_iter().chain(moved.notes).collect::<Vec<_>>().join(" "))
    }

    /// Bots that moved away and run here again start nothing by themselves.
    pub fn pause_old(&mut self) {
        let Some(server) = self.macs.server.clone().filter(|s| self.is_gateway() && s.saved().waits_to_pause()) else { return };
        self.ask(
            move |api| server.pause_old(api),
            |s, answer, _| {
                if let Err(e) = answer {
                    s.notice = Some(format!("Couldn't pause every routine. Another Mac runs these bots too, so pause them yourself. {e:#}"))
                }
            },
        )
    }

    /// Deletes what an earlier move left here: bots that are newer elsewhere, or that never got to work.
    pub fn sweep_strays(&mut self) {
        let Some(server) = self.macs.server.clone().filter(|_| self.is_gateway()) else { return };
        let ids = server.saved().strays;
        if !ids.is_empty() {
            self.ask(
                move |api| server.swept(&ids, &sweep(api, &ids)?),
                |_, answer, _| {
                    if let Err(e) = answer {
                        eprintln!("Couldn't delete the old bots. {e:#}")
                    }
                },
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::Section;

    #[test]
    fn the_window_keeps_its_choices_under_the_new_ids() {
        let of = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        let mut prefs = Prefs { pinned: of(&["a", "x"]), muted: of(&["g"]), starred: of(&["/old/ada/plan.md", "/old/adam/plan.md"]), ..Default::default() };
        prefs.sections = vec![Section { name: "Work".into(), chats: of(&["g", "a"]), closed: true }];
        let moved = Moved { ids: vec![("a".into(), "b".into()), ("g".into(), "h".into())], folders: vec![("/old/ada".into(), "/new/1".into())], ..Default::default() };
        rename(&mut prefs, &moved);
        assert_eq!((prefs.pinned, prefs.muted), (of(&["b", "x"]), of(&["h"])));
        assert_eq!(prefs.starred, of(&["/new/1/plan.md", "/old/adam/plan.md"]));
        assert!(prefs.sections[0].chats == of(&["h", "b"]) && prefs.sections[0].closed)
    }

    #[test]
    fn rules_come_along_and_never_get_weaker() {
        let rule = |ask, words: &str, bot: &str| Rule { ask, words: words.into(), bot: bot.into(), ..Default::default() };
        let moved = Moved {
            ids: vec![("a".into(), "b".into())],
            folders: vec![("/Users/old/Bots/a".into(), "/new/b".into())],
            rules: vec![rule(true, "git push", ""), rule(false, "/Users/old/Bots/a/run.sh", "a"), rule(true, "/Users/old/Taxes", "")],
            home: "/Users/old".into(),
            ..Default::default()
        };
        // This Mac allowed more, to every bot and to this one before. It also asked about something.
        let mine = [rule(true, "make", "older"), rule(false, "git", ""), rule(false, "rm", "a"), rule(true, "sudo", ""), rule(false, "ls", "own"), rule(true, "git push", "")];
        let home = std::env::var("HOME").unwrap();
        let all = [rule(true, "git push", ""), rule(false, "/new/b/run.sh", "b"), rule(true, &format!("{home}/Taxes"), ""), rule(true, "sudo", ""), rule(false, "ls", "own")];
        assert_eq!(join_rules(&mine, &moved, &["older".into()]), all)
    }

    #[test]
    fn a_share_is_never_more_than_all() {
        assert_eq!(share("", 5, 10).part, Some(0.5));
        assert_eq!((share("", 0, 0).part, share("", 11, 10).part), (Some(1.0), Some(1.0)));
        assert_eq!((mb(2_460_000), mb(412_300_000)), ("2.5".into(), "412".into()))
    }
}
