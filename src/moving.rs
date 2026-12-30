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

fn share(words: impl Into<String>, done: u64, all: u64) -> Step {
    Step { words: words.into(), part: Some(if all == 0 { 1.0 } else { (done as f32 / all as f32).min(1.0) }) }
}

fn mb(bytes: u64) -> String {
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
}

/// This Mac's own engine, for as long as the move goes on.
struct Own {
    engine: Engine,
    api: Api,
}

impl Own {
    fn start(order: &Order) -> Result<Self> {
        let (send, get) = mpsc::channel();
        let (engine, paths, failed) = (order.engine.clone(), order.paths.clone(), send.clone());
        std::thread::spawn(move || {
            let report = |phase| if let Phase::Failed(why) = phase { failed.send(Err(anyhow!("{why}"))).ok(); };
            engine.supervise(&paths, report, move |api, _: &dyn Fn() -> bool| _ = send.send(Ok(api)))
        });
        let answer = get.recv_timeout(Duration::from_secs(120)).context("It took too long to start").and_then(|api| api);
        match answer {
            Ok(api) => Ok(Self { engine: order.engine.clone(), api }),
            Err(e) => {
                order.engine.stop();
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
fn sweep(api: &Api, ids: &[String]) -> Result<Vec<String>> {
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
        let export = backup::export(&theirs, &bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>())?;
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
        let taken = backup::take_in(&own.api, export.size, &export.sha256, next);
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
        let moved = Moved { ids: backup::ids(&names, &back), folders, notes: back.notes.clone() };
        o.server.offer(|invitation, joined| hold.switch(invitation, &moved, joined))?;
        Ok(moved)
    };
    finish().inspect_err(|_| {
        tell(step("Undoing"));
        if let Ok(left) = sweep(&own.api, &came) {
            o.server.set_strays(left).ok();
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
    let lists = [&mut prefs.pinned, &mut prefs.hidden, &mut prefs.marked, &mut prefs.unsuggested, &mut prefs.muted];
    lists.into_iter().flatten().chain(prefs.sections.iter_mut().flat_map(|s| &mut s.chats)).for_each(new);
    for path in &mut prefs.starred {
        if let Some((rest, new)) = moved.folders.iter().find_map(|(old, new)| Some((Path::new(path).strip_prefix(old).ok()?.to_owned(), new))) {
            *path = Path::new(new).join(rest).to_string_lossy().into_owned()
        }
    }
}

impl State {
    /// Keeps this window's choices for bots that have other ids now.
    pub fn rename_chats(&mut self, moved: &Moved) {
        rename(&mut self.prefs, moved);
        // The user has bots, so none has to be made for them.
        self.prefs.started = true;
        self.save_prefs()
    }

    /// Whether the bots are being moved to another Mac, or to this one. Nothing can be sent meanwhile.
    pub fn is_moving(&self) -> bool {
        self.macs.moving.is_some() || self.macs.leaving.is_some()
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
        self.rename_chats(&moved);
        self.become_gateway();
        let first = format!("This Mac is the gateway now, and {there} uses its bots. Turn on phones and backups here, and add any other Macs again.");
        self.notice = Some([first].into_iter().chain(moved.notes).collect::<Vec<_>>().join(" "))
    }

    /// Deletes what an earlier move left here: bots that are newer elsewhere, or that never got to work.
    pub fn sweep_strays(&mut self) {
        let Some(server) = self.macs.server.clone().filter(|_| self.is_gateway()) else { return };
        let ids = server.saved().strays;
        if !ids.is_empty() {
            self.ask(
                move |api| server.set_strays(sweep(api, &ids)?),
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
        let moved = Moved { ids: vec![("a".into(), "b".into()), ("g".into(), "h".into())], folders: vec![("/old/ada".into(), "/new/1".into())], notes: vec![] };
        rename(&mut prefs, &moved);
        assert_eq!((prefs.pinned, prefs.muted), (of(&["b", "x"]), of(&["h"])));
        assert_eq!(prefs.starred, of(&["/new/1/plan.md", "/old/adam/plan.md"]));
        assert!(prefs.sections[0].chats == of(&["h", "b"]) && prefs.sections[0].closed)
    }

    #[test]
    fn a_share_is_never_more_than_all() {
        assert_eq!(share("", 5, 10).part, Some(0.5));
        assert_eq!((share("", 0, 0).part, share("", 11, 10).part), (Some(1.0), Some(1.0)));
        assert_eq!((mb(2_460_000), mb(412_300_000)), ("2.5".into(), "412".into()))
    }
}
