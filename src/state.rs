//! The window's state. Events from the engine change it, and what the user does is sent back.
use crate::api::{Api, encode};
use crate::browser;
use crate::engine::Phase;
use crate::avatar::{self, Look, Mood};
use crate::forms::{BotForm, GroupForm, Sheet};
use crate::alerts::Why;
use crate::find::{self, Find};
use crate::prefs::{self, Prefs, Theme};
use crate::rules::{self, Rule};
use crate::threads::Thread;
use crate::types::*;
use anyhow::Result;
use rune::{AppHandle, TextEdit, Tx};
use rune_kit::shell::PaneState;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc;

#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Chat {
    Bot(String),
    Channel(String),
}

impl Chat {
    pub fn id(&self) -> &str {
        match self {
            Self::Bot(id) | Self::Channel(id) => id,
        }
    }
}

/// A page of the details panel. Every other one goes back to `Home`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Panel {
    /// Who is in a group.
    Members,
    Home,
    Settings,
    Memory,
    Screen,
    Routine(String),
    Thread(String),
}

/// A page of the app's settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    General,
    Permissions,
    Computer,
    Phone,
    Macs,
    Backup,
    Shortcuts,
    About,
}

/// What is being renamed in the details panel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Naming {
    Name,
    Label,
}

/// A bot the engine is still making.
pub struct Making {
    pub name: String,
    pub look: Look,
    /// Whether its chat is the one on screen.
    pub shown: bool,
}

/// Where a dragged chat or section would land.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    Pins,
    Section(Option<usize>),
}

/// Something the word after an @ could name.
#[derive(Clone, Debug, PartialEq)]
pub enum Offer {
    Bot(String),
    /// A routine's name and when it runs.
    Routine(String, String),
}

/// A file in a bot's folder.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct File {
    pub name: String,
    pub path: PathBuf,
    /// In seconds since 1970.
    pub changed: i64,
}

/// The message the next one answers.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Reply {
    pub message: String,
    /// The bot that wrote it.
    pub bot: String,
    pub text: String,
}

/// An answer to a question that hasn't gone out.
#[derive(Default)]
pub struct Typed {
    /// The choices ticked, when it takes several.
    pub ticked: Vec<String>,
    pub words: TextEdit,
}

/// A message that hasn't gone out.
#[derive(Default)]
pub struct Draft {
    pub text: String,
    pub files: Vec<Attachment>,
    pub reply: Option<Reply>,
}

/// The jump box: what was typed, the messages with those words, and which result is picked.
#[derive(Default)]
pub struct Jump {
    pub query: TextEdit,
    pub hits: Vec<Hit>,
    pub at: usize,
}

/// A rule being written.
#[derive(Default)]
pub struct RuleForm {
    pub rule: Rule,
    pub words: TextEdit,
}

/// The sidebar's usual width, and the narrowest it goes, which still has room for names.
const SIDEBAR: f32 = 280.0;
const NAMES: f32 = 240.0;

type Job = Box<dyn FnOnce() + Send>;

/// The connection to a running engine.
#[derive(Clone)]
pub struct Link {
    pub api: Api,
    pub app: AppHandle<State>,
    /// Changes go out one at a time, so two quick messages arrive in order.
    changes: mpsc::Sender<Job>,
}

impl Link {
    pub fn new(api: Api, app: AppHandle<State>) -> Self {
        let (changes, jobs) = mpsc::channel::<Job>();
        std::thread::spawn(move || jobs.into_iter().for_each(|job| job()));
        Self { api, app, changes }
    }
}

pub struct State {
    pub phase: Phase,
    pub link: Option<Link>,
    /// Whether everything is read again as soon as the engine answers, after a read that didn't come.
    pub reading_again: bool,
    /// How many times in a row everything was read again for a read that didn't come, and when it last was.
    rereads: Rereads,
    pub log: PathBuf,
    /// The app's handle and a way to start the engine, set once the window is ready.
    pub launch: Option<fn(&mut State)>,
    pub app: Option<AppHandle<State>>,
    pub engine: crate::engine::Engine,
    pub faces: crate::motion::Faces,
    /// How long the message was at the last frame, to notice typing.
    pub typed: usize,

    pub bots: Vec<Bot>,
    /// Whether the engine has said which bots there are.
    listed: bool,
    /// Whether the first bot is being made.
    first: bool,
    pub channels: Vec<Channel>,
    pub models: Vec<Model>,
    pub providers: Vec<Provider>,
    /// Tools the user added, others the engine found on this Mac, and the one being added.
    pub tools: Vec<Tool>,
    pub found: Vec<Tool>,
    pub adding: Option<crate::tools::Adding>,
    /// When the tools were last looked for.
    pub looked: Option<std::time::Instant>,
    pub usage: Usage,
    pub unread: HashMap<String, usize>,

    pub open: Option<Chat>,
    pub page: Page,
    pub channel: ChannelPage,
    pub queue: Vec<Delivery>,
    fetching: bool,
    stale: bool,

    /// Each running bot's turn, and what it says it is doing.
    pub turns: HashMap<String, String>,
    pub doing: HashMap<String, String>,
    pub prompts: Vec<Prompt>,
    pub approvals: Vec<Approval>,
    pub takeovers: Vec<Takeover>,
    /// Requests the rules have answered. The engine may list them again before it hears.
    answered: HashSet<String>,
    /// New bots whose limits haven't taken hold yet. Nothing is sent to them until they have.
    pub settling: HashSet<String>,
    /// Answers picked so far, by request and question.
    pub answers: HashMap<(String, String), Vec<String>>,
    /// The voice chat or dictation that is on, and how many there have been.
    pub talk: Option<crate::voice::Talk>,
    pub talks: u64,
    /// What is ticked and typed for each open question, by request and question. Each has its own, so
    /// that a password meant for one is never in the box of another.
    pub replies: HashMap<(String, String), Typed>,
    /// Calls that are over. The engine can still have something to say about them.
    pub hung_up: HashSet<String>,

    pub composer: TextEdit,
    pub drafts: HashMap<Chat, Draft>,
    pub attachments: Vec<Attachment>,
    /// The pictures that came with messages, as they come.
    pub pictures: crate::pictures::Pictures,
    /// The picture shown large, over the chat.
    pub viewing: Option<crate::pictures::Viewing>,
    pub reply_to: Option<Reply>,
    /// Runs of messages between bots that are open, by their first message.
    pub expanded: HashSet<String>,

    pub panel: Panel,
    pub memories: Vec<Memory>,
    pub memory: TextEdit,
    pub editing_memory: Option<String>,
    pub routines: Vec<Routine>,
    /// The open bot's files, newest first, and what to look for in their names.
    pub files: Vec<File>,
    pub file_search: TextEdit,
    pub browser: Display,
    pub address: TextEdit,
    pub view: Option<browser::View>,
    /// The gateway's screen, on a Mac that uses one.
    pub look: Option<crate::look::Look>,
    /// Whether the window has focus.
    pub focused: bool,
    /// Whether the window is on screen: not closed, minimised or covered.
    pub visible: bool,
    /// The gateway's screen filled the window as it went off screen.
    pub refill: bool,
    /// Until when the gateway's screen stays connected after it closed, so that opening it again is quick.
    pub look_until: Option<std::time::Instant>,

    pub prefs: Prefs,
    /// The user's phones, and the page for them.
    pub phones: crate::phone::Desk,
    pub computer: crate::computer::Desk,
    pub market: crate::market::Desk,
    pub backup: crate::backup::Desk,
    pub macs: crate::macs::Desk,
    pub prefs_file: Option<PathBuf>,
    /// The section being renamed.
    pub section: Option<(usize, TextEdit)>,
    /// The Mac user's name.
    pub user: String,
    /// How many messages were unread when the chat was opened, and then the first of them.
    fresh: usize,
    pub new_from: Option<String>,
    pub show_hidden: bool,
    /// The chat whose menu is open, and where.
    pub context: Option<(Chat, f32, f32)>,
    /// Whether that menu shows the sections to move to.
    pub moving: bool,
    /// Where the menu for sections is open, and the section it is for.
    pub section_menu: Option<(Option<usize>, f32, f32)>,
    /// The chat being dragged, and where it would land.
    pub dragging: Option<String>,
    pub over: Option<Spot>,
    /// Whether the chat is scrolled up from its latest message.
    pub away: bool,
    /// Chats in the order they were opened, and the place in it.
    visited: Vec<Chat>,
    place: usize,

    pub sheet: Sheet,
    /// The open bot's settings, or the first bot before there is one.
    pub form: Option<BotForm>,
    /// A bot on its way.
    pub creating: Option<Making>,
    /// What is typed in the panel that ⌥Space opens, and whether it has been sent.
    pub quick: TextEdit,
    pub quick_sent: bool,
    /// Whether a part of the screen is being picked.
    pub pointing: bool,
    /// Our hold on ⌥Space.
    pub quick_key: Option<rune::ShortcutId>,
    /// A group being put together.
    pub group: Option<GroupForm>,
    pub naming: Option<(Naming, TextEdit)>,
    pub settings: Option<Pane>,
    pub jump: Option<Jump>,
    /// The search in the open chat, and the message it is on.
    pub find: Option<Find>,
    pub hit: Option<String>,
    /// A message to show once its chat has loaded.
    pub seek: Option<String>,
    pub searches: find::Turn,
    /// The open bot's threads, and what is typed in the one on screen.
    pub threads: Vec<Thread>,
    pub thread_text: TextEdit,
    /// Whether a new thread is on its way, and the threads of any bot that are at work.
    pub branching: bool,
    pub busy_threads: HashSet<String>,
    /// The rule being written, and whether the Mac lets notifications through.
    pub rule: Option<RuleForm>,
    pub permission: Option<rune_notify::Permission>,
    /// The open select or menu.
    pub menu: Option<String>,
    /// The library file whose menu a right click opened, and where.
    pub file_menu: Option<(PathBuf, f32, f32)>,
    pub notice: Option<String>,
    /// The version of an update that has downloaded and waits to be installed.
    pub update_ready: Option<String>,
    /// The user pressed it once already, and was told that a bot is at work.
    pub update_sure: bool,
    pub sidebar: PaneState,
    pub inspector: PaneState,
    #[cfg(test)]
    pub sent: Vec<(String, String, Value)>,
    /// The notifications so far, and whether the window counts as in front.
    #[cfg(test)]
    pub alerts: Vec<(String, String)>,
    #[cfg(test)]
    pub watching: bool,
}

impl State {
    pub fn new() -> Self {
        Self {
            phase: Phase::Starting,
            link: None,
            reading_again: false,
            rereads: Rereads::default(),
            log: PathBuf::new(),
            launch: None,
            app: None,
            engine: Default::default(),
            faces: Default::default(),
            typed: 0,
            bots: vec![],
            listed: false,
            first: false,
            channels: vec![],
            models: vec![],
            providers: vec![],
            tools: vec![],
            found: vec![],
            adding: None,
            looked: None,
            usage: Usage::default(),
            unread: HashMap::new(),
            open: None,
            page: Page::default(),
            channel: ChannelPage::default(),
            queue: vec![],
            fetching: false,
            stale: false,
            turns: HashMap::new(),
            doing: HashMap::new(),
            prompts: vec![],
            approvals: vec![],
            takeovers: vec![],
            answered: HashSet::new(),
            settling: HashSet::new(),
            talk: None,
            talks: 0,
            answers: HashMap::new(),
            replies: HashMap::new(),
            hung_up: HashSet::new(),
            composer: TextEdit::new(""),
            drafts: HashMap::new(),
            attachments: vec![],
            pictures: Default::default(),
            viewing: None,
            reply_to: None,
            expanded: HashSet::new(),
            panel: Panel::Home,
            memories: vec![],
            memory: TextEdit::new(""),
            editing_memory: None,
            routines: vec![],
            files: vec![],
            file_search: TextEdit::new(""),
            browser: Display::default(),
            address: TextEdit::new(""),
            view: None,
            look: None,
            focused: true,
            visible: true,
            refill: false,
            look_until: None,
            prefs: Prefs::default(),
            phones: Default::default(),
            computer: Default::default(),
            market: Default::default(),
            backup: Default::default(),
            macs: Default::default(),
            prefs_file: None,
            section: None,
            user: String::new(),
            fresh: 0,
            new_from: None,
            show_hidden: false,
            context: None,
            moving: false,
            section_menu: None,
            dragging: None,
            over: None,
            away: false,
            visited: vec![],
            place: 0,
            sheet: Sheet::None,
            form: None,
            creating: None,
            quick: TextEdit::new(""),
            quick_sent: false,
            pointing: false,
            quick_key: None,
            group: None,
            naming: None,
            settings: None,
            jump: None,
            find: None,
            hit: None,
            seek: None,
            searches: Default::default(),
            threads: vec![],
            thread_text: TextEdit::new(""),
            branching: false,
            busy_threads: HashSet::new(),
            rule: None,
            permission: None,
            menu: None,
            file_menu: None,
            notice: None,
            update_ready: None,
            update_sure: false,
            sidebar: PaneState::new(SIDEBAR).range(NAMES, 400.0).auto_collapse(false),
            inspector: PaneState::new(320.0).range(280.0, 900.0).collapsed(),
            #[cfg(test)]
            sent: vec![],
            #[cfg(test)]
            alerts: vec![],
            #[cfg(test)]
            watching: false,
        }
    }

    // Requests

    /// Reads something off the main thread.
    pub fn ask<T: Send + 'static>(
        &self,
        work: impl FnOnce(&Api) -> Result<T> + Send + 'static,
        done: impl FnOnce(&mut State, Result<T>, &mut Tx) + Send + 'static,
    ) {
        let Some(link) = self.link.clone() else { return };
        std::thread::spawn(move || {
            let answer = work(&link.api);
            link.app.update(move |s, tx| {
                done(s, answer, tx);
                s.phones.bell.ring();
                tx.instant()
            });
        });
    }

    /// Reads something that `refresh` reads too, so that one that didn't come is read again with everything.
    fn load<T: serde::de::DeserializeOwned + Send + 'static>(&self, path: String, done: impl FnOnce(&mut State, T) + Send + 'static) {
        self.ask(
            move |api| api.get::<T>(&path),
            move |s, answer, _| match answer {
                Ok(value) => done(s, value),
                Err(e) => s.missed(e),
            },
        );
    }

    /// Sends a change. `done` runs once the engine has accepted it.
    pub fn change(&mut self, method: &'static str, path: String, body: Value, done: impl FnOnce(&mut State, Value) + Send + 'static) {
        self.try_change(method, path, body, move |s, answer| match answer {
            Ok(value) => done(s, value),
            Err(e) => s.fail(e),
        })
    }

    pub fn try_change(
        &mut self,
        method: &'static str,
        path: String,
        body: Value,
        done: impl FnOnce(&mut State, Result<Value>) + Send + 'static,
    ) {
        // What changes now would stay behind.
        if self.is_moving() && !lets_finish(&path, &body) {
            return done(self, Err(anyhow::anyhow!("The bots are moving to another Mac. Try again once that is done.")));
        }
        #[cfg(test)]
        self.sent.push((method.into(), path.clone(), body.clone()));
        let Some(link) = self.link.clone() else { return };
        let (api, app) = (link.api.clone(), link.app.clone());
        let job: Job = Box::new(move || {
            let answer = if method == "DELETE" {
                api.send(method, &path, None).map(|_| Value::Null)
            } else if method == "PATCH" {
                api.send(method, &path, Some(body)).map(|_| Value::Null)
            } else {
                api.post::<Value>(&path, body)
            };
            app.update(move |s, tx| {
                done(s, answer);
                s.phones.bell.ring();
                tx.instant()
            });
        });
        link.changes.send(job).ok();
    }

    pub fn fail(&mut self, error: anyhow::Error) {
        // What a copy lacks is simply not shown.
        if error.is::<crate::keep::Missing>() {
            return;
        }
        self.notice = Some(format!("{error:#}"));
    }

    /// A read that `refresh` makes too didn't work. A link that dropped comes back by itself, and everything is
    /// read again once it has. One that didn't drop, as when the engine was only slow, doesn't, so everything is
    /// read again as soon as the engine answers. Only a read that keeps failing is told. Anything else that
    /// wasn't read, as earlier messages, is told at once with `fail`, as nothing would read it again.
    fn missed(&mut self, error: anyhow::Error) {
        if error.is::<crate::api::Unreachable>() {
            eprintln!("{error:#}");
            return self.read_again(error);
        }
        self.fail(error)
    }

    /// Reads everything again once the engine answers, if the link doesn't first, waiting longer each time in a
    /// row, and says why once it has tried a few times. Reads that fail together ask once.
    fn read_again(&mut self, error: anyhow::Error) {
        let (Some(app), Some(api)) = (self.app.clone(), self.link.as_ref().map(|l| l.api.clone())) else { return };
        if self.reading_again {
            return;
        }
        let Some(wait) = self.rereads.next(std::time::Instant::now()) else {
            return self.fail(error);
        };
        self.reading_again = true;
        std::thread::spawn(move || {
            std::thread::sleep(wait);
            let answers = api.get::<serde_json::Value>("/v1/me").is_ok();
            app.update(move |s: &mut State, tx: &mut rune::Tx| {
                s.reading_again = false;
                // The same engine, still: after another, everything was read anyway.
                if answers && s.link.as_ref().is_some_and(|l| l.api.same(&api)) {
                    s.refresh()
                }
                tx.instant()
            })
        });
    }

    // Loading

    pub fn connected(&mut self, link: Link) {
        self.rereads = Rereads::default();
        // What didn't come while it was away is asked for again.
        self.pictures.ask_again();
        self.lend(&link.api);
        self.link = Some(link);
        self.phase = Phase::Ready;
        // A new engine starts every session with the limits it saved.
        self.settling.clear();
        self.answered.clear();
        self.busy_threads.clear();
        self.branching = false;
        self.restart_outbox();
        self.refresh();
        self.pause_old();
        self.start_computer();
        self.tell_language(false);
        self.follow_layout();
        self.sweep_strays()
    }

    /// Forgets one Mac's bots and connects to another's. What belongs to this window stays.
    pub fn start_over(&mut self) {
        let old = std::mem::replace(self, Self::new());
        old.macs.turn.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(door) = &old.macs.door {
            door.shut()
        }
        // It gets time to finish, which the window doesn't wait for.
        let engine = old.engine;
        std::thread::spawn(move || engine.stop());
        (self.app, self.launch, self.log, self.faces) = (old.app, old.launch, old.log, old.faces);
        (self.prefs, self.prefs_file, self.user) = (old.prefs, old.prefs_file, old.user);
        (self.phones, self.backup, self.macs, self.computer) = (old.phones, old.backup, old.macs, old.computer);
        (self.sidebar, self.inspector) = (old.sidebar, old.inspector);
        (self.quick_key, self.permission, self.settings, self.update_ready) = (old.quick_key, old.permission, old.settings, old.update_ready);
        let server = self.macs.server.as_ref().map(|s| s.saved()).unwrap_or_default();
        (self.macs.on, self.macs.macs, self.macs.gateway) = (false, server.macs, server.gateway);
        (self.macs.kept, self.macs.away, self.macs.outbox) = (None, None, Default::default());
        (self.macs.door, self.macs.code, self.macs.fault, self.macs.invitation) = (None, None, None, TextEdit::new(""));
        self.settle_phones();
        self.start_computer();
        self.sync_menu_bar();
        if let Some(launch) = self.launch {
            launch(self)
        }
    }

    /// Reads everything again, after connecting or a gap in the events.
    pub fn refresh(&mut self) {
        (self.fetching, self.stale) = (false, false);
        self.load("/v1/agents".into(), |s, bots: Vec<Bot>| s.set_bots(bots));
        self.look_for_tools();
        self.view = None;
        self.load("/v1/browser/display".into(), |s, v| {
            s.browser = v;
            s.watch()
        });
        self.load_channels();
        self.load_unread();
        self.load_open();
        self.send_waiting()
    }

    /// Reads which tools are signed in, their models, and how much of their plans is used.
    pub fn load_tools(&self) {
        self.load_models();
        self.load("/v1/agents/status".into(), |s, v: Status| {
            s.providers = v.providers;
            s.make_first()
        });
        self.load("/v1/agents/usage".into(), |s, v| s.usage = v)
    }

    fn load_models(&self) {
        self.load("/v1/agents/models".into(), |s, v| {
            s.models = v;
            s.make_first()
        })
    }

    /// The user is back, perhaps from signing in to a tool or from System Settings.
    pub fn back(&mut self) {
        self.look_for_tools();
        self.check_computer();
        self.check_alerts()
    }

    fn set_bots(&mut self, bots: Vec<Bot>) {
        if self.bots.is_empty() {
            avatar::warm(bots.iter().map(|b| Look::new(if b.avatar_seed.is_empty() { &b.id } else { &b.avatar_seed })))
        }
        self.bots = bots;
        self.listed = true;
        self.give_origins();
        self.place_skills();
        self.sync_menu_bar();
        if let Some(Chat::Bot(id)) = &self.open
            && self.bot(id).is_none()
        {
            self.open = None
        }
        if self.bots.is_empty() {
            return self.make_first();
        }
        self.first = false;
        if !self.prefs.started && self.is_gateway() {
            self.prefs.started = true;
            self.save_prefs()
        }
        if self.open.is_none()
            && self.group.is_none()
            && let Some(first) = self.roster().into_iter().next()
        {
            self.show(first)
        }
    }

    /// Makes the first bot by itself, once the engine has said there are none, who is signed in and
    /// what models there are.
    fn make_first(&mut self) {
        if !self.is_gateway() || self.prefs.started || !self.listed || !self.bots.is_empty() || !self.signed_in() || self.choices().next().is_none() {
            return;
        }
        (self.prefs.started, self.first) = (true, true);
        let mut form = self.blank_bot();
        (form.name, form.look) = (TextEdit::new("Bot"), Look::shaped(crate::avatar::MOCHI, 0));
        self.form = Some(form);
        self.create_bot();
        self.first = self.creating.is_some()
    }

    /// The bot being made didn't come.
    pub fn not_made(&mut self, e: anyhow::Error) {
        self.first = false;
        self.fail(e)
    }

    pub fn load_channels(&self) {
        self.load("/v1/channels".into(), |s, v: Vec<Channel>| s.set_channels(v));
    }

    fn load_unread(&self) {
        self.load("/v1/agents/conversation-reads".into(), |s, v: HashMap<String, ReadState>| {
            s.unread = v.into_iter().map(|(id, r)| (id, r.unread_count)).filter(|(_, n)| *n > 0).collect();
            s.mark_read();
        });
    }

    fn load_open(&mut self) {
        match self.open.clone() {
            Some(Chat::Bot(id)) => {
                self.load_page();
                self.load_queue(&id);
                self.load_panel();
                self.load_threads()
            }
            Some(Chat::Channel(_)) => {
                self.watch();
                self.load_channel()
            }
            None => {}
        }
    }

    /// Reads the open bot's newest messages. One read runs at a time, and changes that arrive
    /// meanwhile cause one more.
    fn load_page(&mut self) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        if self.fetching {
            self.stale = true;
            return;
        }
        self.fetching = self.link.is_some();
        let path = format!("/v1/agents/{}/conversation-page?limit=50", encode(&id));
        self.ask(
            move |api| api.get::<Page>(&path),
            move |s, answer, tx| {
                s.fetching = false;
                match answer {
                    Ok(page) => s.merge_page(page),
                    Err(e) => s.missed(e),
                }
                if s.open == Some(Chat::Bot(s.page.bot_id.clone()))
                    && let Some(wanted) = s.seek.take()
                {
                    s.reveal(wanted, tx)
                }
                if std::mem::take(&mut s.stale) || s.open.as_ref().is_some_and(|c| *c != Chat::Bot(id) && s.page.bot_id.is_empty()) {
                    s.load_page()
                }
            },
        );
    }

    /// Takes the newest page, keeping earlier messages already read and text that streamed in
    /// while the page was on its way.
    fn merge_page(&mut self, mut page: Page) {
        if self.open != Some(Chat::Bot(page.bot_id.clone())) {
            return;
        }
        // A reply can be older than a page that came as an event while it was on its way.
        if self.page.bot_id == page.bot_id && page.revision < self.page.revision {
            return;
        }
        let old = std::mem::take(&mut self.page);
        if old.bot_id == page.bot_id {
            for m in &mut page.messages {
                if let Some(seen) = old.messages.iter().find(|o| o.id == m.id)
                    && m.status != "completed"
                    && seen.text.len() > m.text.len()
                    && seen.text.starts_with(&m.text)
                {
                    m.text = seen.text.clone()
                }
            }
            if let Some(at) = page.messages.first().and_then(|first| old.messages.iter().position(|o| o.id == first.id))
                && at > 0
            {
                page.messages.splice(0..0, old.messages[..at].iter().cloned());
                page.page_info = old.page_info;
            }
        }
        self.page = page;
        self.mark_read();
    }

    pub fn load_older(&mut self) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        let cursor = find::cursor(&self.page.page_info.older_cursor);
        // Nothing reads these again, so one that didn't come is told.
        let path = format!("/v1/agents/{}/conversation-page?limit=50&before={}", encode(&id), encode(&cursor));
        self.ask(
            move |api| api.get(&path),
            |s, answer, _| match answer {
                Ok(page) => s.add_older(page),
                Err(e) => s.fail(e),
            },
        );
    }

    fn mark_read(&mut self) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        if self.macs.away.is_some() || self.page.bot_id != id || self.unread.get(&id).is_none_or(|n| *n == 0) {
            return;
        }
        if let Some(last) = self.page.messages.last().map(|m| m.id.clone()) {
            if let Some(nth) = std::mem::take(&mut self.fresh).checked_sub(1) {
                self.new_from = self.page.messages.iter().rev().filter(|m| m.author != "user").nth(nth).map(|m| m.id.clone())
            }
            self.unread.remove(&id);
            self.change("POST", format!("/v1/agents/{}/conversation/read", encode(&id)), json!({"throughMessageId": last}), |_, _| {});
        }
    }

    fn load_queue(&self, id: &str) {
        self.load(format!("/v1/agents/{}/queue", encode(id)), |s, queue: Queue| {
            if s.open == Some(Chat::Bot(queue.bot_id)) {
                s.queue = queue.deliveries.into_iter().filter(|d| d.status == "queued").collect()
            }
        });
    }

    pub fn load_channel(&self) {
        let Some(Chat::Channel(id)) = self.open.clone() else { return };
        self.ask(
            move |api| api.post::<ChannelPage>("/v1/channels/read", json!({"channelId": id})),
            |s, answer, _| match answer {
                Ok(page) if s.open == Some(Chat::Channel(page.channel.id.clone())) => {
                    let (id, through) = (page.channel.id.clone(), page.through_sequence);
                    s.channel = page;
                    let unread = s.channels.iter_mut().find(|c| c.id == id && c.unread_count > 0).filter(|_| s.macs.away.is_none());
                    if let Some(channel) = unread {
                        channel.unread_count = 0;
                        s.command(&id, json!({"type": "read", "throughSequence": through}));
                    }
                }
                Ok(_) => {}
                Err(e) => s.missed(e),
            },
        );
    }

    /// Reads what the open side panel shows.
    pub fn load_panel(&mut self) {
        self.watch();
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        if !self.inspector.is_open() {
            return;
        }
        match self.panel {
            Panel::Screen => {}
            _ => {
                match &self.form {
                    None => self.edit_bot(&id),
                    // The gateway was away when they opened.
                    Some(form) if form.level.is_empty() => self.load_level(&id),
                    _ => {}
                }
                self.load(format!("/v1/agents/{}/memories", encode(&id)), |s, v| s.memories = v);
                self.load(format!("/v1/agents/{}/routines", encode(&id)), |s, v| s.routines = v);
                if self.panel == Panel::Memory {
                    self.load_files()
                }
            }
        }
    }

    /// Takes in what a comparison with the gateway's files did.
    pub fn files_moved(&mut self, report: crate::shared::Report) {
        let moved = report.moved;
        self.macs.shared = report;
        if moved && self.panel == Panel::Memory {
            self.load_files()
        }
    }

    /// Reads the names of the open bot's files. While the gateway is away, they come from the folder here.
    fn load_files(&mut self) {
        let Some(bot) = self.open_bot().filter(|b| !b.workspace_path.is_empty()) else { return };
        let (id, folder) = (bot.id.clone(), PathBuf::from(&bot.workspace_path));
        let gateway = self.macs.gateway.clone();
        let here = self.macs.shared.folders.get(&id).filter(|_| self.macs.away.is_some()).cloned();
        let of = id.clone();
        self.ask(
            move |_| match (gateway, here) {
                (Some(_), Some(here)) => {
                    let mut found = files(&here);
                    // Each goes by its path on the gateway, as always.
                    found.iter_mut().for_each(|f| f.path = folder.join(f.path.strip_prefix(&here).unwrap_or(&f.path)));
                    Ok(found)
                }
                (Some(gateway), None) => gateway.files(&of),
                (None, _) => Ok(files(&folder)),
            },
            move |s, found, _| {
                if let (Ok(found), true) = (found, s.open == Some(Chat::Bot(id))) {
                    s.files = found
                }
            },
        );
    }

    /// Fetches a file of the open bot from the Mac it is on, and shows the copy.
    pub fn fetch(&mut self, path: &std::path::Path, open: bool) {
        let (Some(gateway), Some(bot)) = (self.macs.gateway.clone(), self.open_bot().map(|b| b.id.clone())) else { return };
        let path = path.to_path_buf();
        self.ask(
            move |_| gateway.fetch(&bot, &path),
            move |s, copy, tx| match copy {
                Ok(copy) => crate::ui::show_file(s, tx, &copy, open),
                Err(e) => s.fail(e),
            },
        )
    }

    // Events

    pub fn apply(&mut self, event: Event) {
        let is_open = |s: &Self, id: &str| s.open == Some(Chat::Bot(id.into()));
        self.phones.bell.ring();
        self.backup.changed |= matches!(
            event,
            Event::Bots(_) | Event::ConversationChanged(_) | Event::TurnEnded(_) | Event::ChannelsChanged(_) | Event::MemoriesChanged(_) | Event::RoutinesChanged(_) | Event::TasksChanged(_)
        );
        if let Some(leaving) = &mut self.macs.leaving {
            // A list of bots also comes when only their last words changed.
            let same = |bots: &[Bot]| {
                let what = |b: &Bot| [&b.id, &b.name, &b.title, &b.description, &b.provider, &b.model, &b.reasoning_effort, &b.avatar_seed].map(String::clone);
                bots.len() == self.bots.len() && bots.iter().all(|b| self.bots.iter().any(|old| what(old) == what(b)))
            };
            leaving.changed |= matches!(&event, Event::Bots(bots) if !same(bots));
            leaving.changed |= matches!(event, Event::ConversationChanged(_) | Event::TurnEnded(_) | Event::ChannelsChanged(_) | Event::MemoriesChanged(_) | Event::RoutinesChanged(_) | Event::TasksChanged(_))
        }
        if let Some(kept) = &self.macs.kept
            && !matches!(event, Event::Delta(_) | Event::Progress(_) | Event::Browser(_) | Event::Voice(_) | Event::Usage(_))
        {
            kept.changed()
        }
        match event {
            Event::Bots(bots) => self.set_bots(bots),
            Event::Status(status) => {
                let on = |all: &[Provider]| all.iter().filter(|p| p.state == "available").map(|p| p.id.clone()).collect::<Vec<_>>();
                let same = on(&self.providers) == on(&status.providers);
                self.providers = status.providers;
                if !same {
                    self.load_models()
                }
                self.make_first()
            }
            Event::Usage(usage) => self.usage = usage,
            Event::Snapshot(now) => {
                self.turns = now.active_turns.into_iter().map(|t| (t.bot_id, t.turn_id)).collect();
                self.doing.retain(|id, _| self.turns.contains_key(id));
                self.prompts = now.pending_prompts;
                self.approvals.clear();
                now.pending_approvals.into_iter().for_each(|a| _ = self.asked(a));
                self.takeovers = now.pending_browser_takeovers;
            }
            Event::Page(page) => self.merge_page(page),
            Event::ConversationChanged(id) => {
                if is_open(self, &id) {
                    self.load_page()
                }
            }
            Event::Delta(delta) => self.stream(delta),
            Event::QueueChanged(id) => {
                if is_open(self, &id) {
                    self.load_queue(&id)
                }
            }
            Event::TurnStarted(turn) => {
                self.turns.insert(turn.bot_id, turn.turn_id);
            }
            Event::TurnEnded(turn) => {
                self.doing.remove(&turn.bot_id);
                // A newer turn may already have started.
                if self.turns.get(&turn.bot_id) == Some(&turn.turn_id) {
                    self.turns.remove(&turn.bot_id);
                }
                if is_open(self, &turn.bot_id) {
                    self.load_page()
                }
                self.load_unread();
                self.alert_reply(turn.bot_id, turn.turn_id)
            }
            Event::Progress(p) => {
                if p.running && !p.detail.is_empty() {
                    self.doing.insert(p.bot_id, p.detail);
                }
            }
            Event::Prompt(prompt) => {
                let known = self.prompts.iter().any(|p| p.request_id == prompt.request_id);
                self.prompts.retain(|p| p.request_id != prompt.request_id);
                if let Some(first) = prompt.questions.first().filter(|_| !known) {
                    self.alert(Chat::Bot(prompt.bot_id.clone()), Why::Asks, &first.question)
                }
                self.prompts.push(prompt);
            }
            Event::Approval(approval) => {
                let known = self.approvals.iter().any(|a| a.request_id == approval.request_id);
                self.approvals.retain(|a| a.request_id != approval.request_id);
                if self.asked(approval.clone()) && !known {
                    self.alert_approval(&approval)
                }
            }
            Event::Takeover(takeover) => {
                let known = self.takeovers.iter().any(|t| t.request_id == takeover.request_id);
                self.takeovers.retain(|t| t.request_id != takeover.request_id);
                if !known {
                    self.alert(Chat::Bot(takeover.bot_id.clone()), Why::Asks, "It needs you in its browser.")
                }
                self.takeovers.push(takeover);
            }
            Event::Answered(id) => self.forget(&id),
            Event::Browser(display) => {
                self.browser = display;
                self.watch()
            }
            Event::ChannelsChanged(id) => {
                self.load_channels();
                if self.open == Some(Chat::Channel(id)) {
                    self.load_channel()
                }
            }
            Event::MemoriesChanged(id) | Event::RoutinesChanged(id) => {
                if is_open(self, &id) {
                    self.load_panel()
                }
            }
            Event::TasksChanged(now) => self.tasks_changed(now),
            Event::TaskTalk(talk) => self.thread_said(talk),
            Event::Voice(line) => self.voice_line(line),
            Event::Error(message) => self.notice = Some(message),
        }
    }

    /// Takes a request, and answers it if the rules do. Says whether it is left to the user.
    fn asked(&mut self, a: Approval) -> bool {
        if self.answered.contains(&a.request_id.to_string()) {
            return false;
        }
        // The Mac that runs the bots has the rules.
        if self.is_gateway() && rules::allow(&self.prefs.rules, &a) {
            self.answered.insert(a.request_id.to_string());
            let id = a.request_id.clone();
            let body = json!({"requestId": id, "decision": "accept"});
            // If that fails, the user gets to answer after all.
            self.try_change("POST", "/v1/approvals/respond".into(), body, move |s, answer| match answer {
                Ok(_) => s.forget(&id),
                Err(_) => s.leave_to_user(a),
            });
            return false;
        }
        self.approvals.push(a);
        true
    }

    /// Takes back an answer of the rules that didn't reach the engine.
    fn leave_to_user(&mut self, a: Approval) {
        self.answered.remove(&a.request_id.to_string());
        self.approvals.retain(|old| old.request_id != a.request_id);
        self.alert_approval(&a);
        self.approvals.push(a)
    }

    /// Allows this, and the same again from now on.
    pub fn always(&mut self, id: Value) {
        let Some(rule) = self.approvals.iter().find(|a| a.request_id == id).and_then(rules::same_again) else { return };
        if !self.prefs.rules.contains(&rule) {
            self.prefs.rules.push(rule);
            self.save_prefs()
        }
        self.decide(id, true)
    }

    /// Keeps the rule being written.
    pub fn save_rule(&mut self) {
        let Some(form) = self.rule.take() else { return };
        let words = rules::expand(form.words.text.trim());
        let kind = rules::Kind::of(&words);
        let rule = Rule { kind, words, ..form.rule };
        if !rule.words.is_empty() && !self.prefs.rules.contains(&rule) {
            self.prefs.rules.push(rule);
            self.save_prefs()
        }
    }

    /// Takes the groups, and tells of new words in one that isn't on screen.
    fn set_channels(&mut self, now: Vec<Channel>) {
        let old = std::mem::replace(&mut self.channels, now);
        let news = self.channels.iter().filter_map(|c| {
            let last = c.last_message.as_ref().filter(|_| c.unread_count > 0)?;
            let before = old.iter().find(|o| o.id == c.id)?;
            let over = c.active_tasks == 0 && (c.unread_count > before.unread_count || before.active_tasks > 0);
            over.then(|| (c.id.clone(), format!("{}: {}", last.author_name, last.text)))
        });
        for (id, words) in news.collect::<Vec<_>>() {
            self.alert(Chat::Channel(id), Why::Done, &words)
        }
    }

    fn stream(&mut self, d: Delta) {
        if self.page.bot_id != d.bot_id {
            return;
        }
        match self.page.messages.iter_mut().rfind(|m| m.id == d.message_id) {
            Some(m) => m.text.push_str(&d.delta),
            None => self.page.messages.push(Message {
                id: d.message_id,
                turn_id: d.turn_id,
                author: "assistant".into(),
                text: d.delta,
                created_at: d.created_at,
                status: "streaming".into(),
                item_type: d.item_type,
                ..Default::default()
            }),
        }
    }

    fn forget(&mut self, id: &Value) {
        self.prompts.retain(|p| p.request_id != *id);
        self.approvals.retain(|a| a.request_id != *id);
        self.takeovers.retain(|t| t.request_id != *id);
        self.answers.retain(|(request, _), _| *request != id.to_string());
        self.replies.retain(|(request, _), _| *request != id.to_string());
    }

    // What the window shows

    pub fn bot(&self, id: &str) -> Option<&Bot> {
        self.bots.iter().find(|b| b.id == id)
    }
    pub fn name(&self, id: &str) -> String {
        self.bot(id).map_or_else(|| "Deleted bot".into(), |b| b.name.clone())
    }
    pub fn open_bot(&self) -> Option<&Bot> {
        matches!(&self.open, Some(Chat::Bot(_))).then_some(())?;
        let Some(Chat::Bot(id)) = &self.open else { return None };
        self.bot(id)
    }
    /// Whether the bot has a question or approval for the user.
    pub fn waits(&self, id: &str) -> bool {
        self.approvals.iter().any(|a| a.bot_id == id)
            || self.prompts.iter().any(|p| p.bot_id == id)
            || self.takeovers.iter().any(|t| t.bot_id == id)
    }
    pub fn signed_in(&self) -> bool {
        self.providers.iter().any(|p| p.state == "available")
    }
    /// Whether the first bot has been asked for and isn't here yet.
    pub fn making(&self) -> bool {
        self.first
    }

    /// Whether the engine is still finding out who is signed in, which takes it a few seconds.
    pub fn checking_accounts(&self) -> bool {
        self.providers.is_empty() || self.providers.iter().any(|p| matches!(p.state.as_str(), "not-started" | "checking"))
    }

    /// What a bot's face should show.
    pub fn mood(&self, id: &str) -> Mood {
        if self.waits(id) {
            Mood::Listen
        } else if !self.turns.contains_key(id) {
            Mood::Idle
        } else if self.page.bot_id == id && self.page.messages.last().is_some_and(|m| m.status == "streaming") {
            Mood::Speak
        } else if self.doing.contains_key(id) {
            Mood::Work
        } else {
            Mood::Think
        }
    }

    // The sidebar

    pub fn channel(&self, id: &str) -> Option<&Channel> {
        self.channels.iter().find(|c| c.id == id)
    }

    /// A chat's name, and when something last happened in it.
    pub fn title(&self, chat: &Chat) -> String {
        match chat {
            Chat::Bot(id) => self.name(id),
            Chat::Channel(id) => self.channel(id).map_or_else(String::new, |c| c.name.clone()),
        }
    }
    pub fn latest(&self, chat: &Chat) -> &str {
        match chat {
            Chat::Bot(id) => self.bot(id).map_or("", |b| &b.updated_at),
            Chat::Channel(id) => {
                self.channel(id).map_or("", |c| c.last_message.as_ref().map(|m| m.at.as_str()).filter(|at| !at.is_empty()).unwrap_or(&c.created_at))
            }
        }
    }

    fn chats(&self) -> Vec<Chat> {
        let groups = self.channels.iter().filter(|c| !c.archived).map(|c| Chat::Channel(c.id.clone()));
        let mut all: Vec<Chat> = self.bots.iter().map(|b| Chat::Bot(b.id.clone())).chain(groups).collect();
        all.sort_by(|a, b| self.latest(b).cmp(self.latest(a)));
        all
    }

    /// The pinned chats, in the order they were pinned.
    pub fn pinned(&self) -> Vec<Chat> {
        let all = self.chats();
        self.prefs.pinned.iter().filter_map(|id| all.iter().find(|c| c.id() == id).cloned()).collect()
    }

    /// Everything else, newest first.
    pub fn others(&self, hidden: bool) -> Vec<Chat> {
        let of = |list: &[String], c: &Chat| list.iter().any(|id| id == c.id());
        self.chats().into_iter().filter(|c| !of(&self.prefs.pinned, c) && of(&self.prefs.hidden, c) == hidden).collect()
    }

    /// The chats that aren't pinned or hidden, by section. The last part, with no place in the
    /// preferences, is for chats in none.
    pub fn sections(&self) -> Vec<(Option<usize>, Vec<Chat>)> {
        let all = self.others(false);
        let place = |c: &Chat| self.prefs.sections.iter().position(|s| s.chats.iter().any(|id| id == c.id()));
        let parts = (0..self.prefs.sections.len()).map(Some).chain([None]);
        parts.map(|at| (at, all.iter().filter(|c| place(c) == at).cloned().collect())).collect()
    }

    /// Moves a chat to a section, or to none.
    pub fn move_to(&mut self, id: &str, to: Option<usize>) {
        self.prefs.hidden.retain(|h| h != id);
        for section in &mut self.prefs.sections {
            section.chats.retain(|c| c != id)
        }
        if let Some(section) = to.and_then(|to| self.prefs.sections.get_mut(to)) {
            section.chats.push(id.to_owned())
        }
        self.prefs.pinned.retain(|p| p != id);
        self.save_prefs()
    }

    /// Makes a section above the one at `before`, or below them all, ready to be named.
    pub fn new_section(&mut self, before: Option<usize>, chat: Option<&str>) {
        let last = self.prefs.sections.len();
        let at = before.unwrap_or(last).min(last);
        self.prefs.sections.insert(at, prefs::Section { name: "New section".into(), ..Default::default() });
        match chat {
            Some(id) => self.move_to(id, Some(at)),
            None => self.save_prefs(),
        }
        self.name_section(at)
    }

    /// Moves a section up or down by one.
    pub fn shift_section(&mut self, at: usize, up: bool) {
        let to = if up { at.checked_sub(1) } else { Some(at + 1) };
        if let Some(to) = to.filter(|to| at.max(*to) < self.prefs.sections.len()) {
            self.prefs.sections.swap(at, to);
            self.save_prefs()
        }
    }

    /// Puts a section where another one is.
    pub fn move_section(&mut self, from: usize, to: usize) {
        if from != to && from.max(to) < self.prefs.sections.len() {
            let section = self.prefs.sections.remove(from);
            self.prefs.sections.insert(to, section);
            self.save_prefs()
        }
    }

    /// Shows only a section's name, or its chats again.
    pub fn fold(&mut self, at: usize) {
        if let Some(section) = self.prefs.sections.get_mut(at) {
            section.closed = !section.closed;
            self.save_prefs()
        }
    }

    /// Pins a chat ahead of another pin, or after them all.
    pub fn pin_at(&mut self, id: &str, before: Option<&str>) {
        if before == Some(id) {
            return;
        }
        self.prefs.pinned.retain(|p| p != id);
        self.prefs.hidden.retain(|h| h != id);
        let at = self.prefs.pinned.iter().position(|p| Some(p.as_str()) == before).unwrap_or(self.prefs.pinned.len());
        self.prefs.pinned.insert(at, id.to_owned());
        self.save_prefs()
    }

    /// Marks a chat as unread, or takes the mark away.
    pub fn mark(&mut self, id: &str) {
        prefs::toggle(&mut self.prefs.marked, id);
        self.save_prefs()
    }

    pub fn name_section(&mut self, at: usize) {
        let Some(section) = self.prefs.sections.get(at) else { return };
        let mut edit = TextEdit::new(&section.name);
        (edit.anchor, edit.focus, edit.focused) = (0, edit.text.len(), true);
        self.section = Some((at, edit))
    }

    pub fn save_section(&mut self) {
        let Some((at, edit)) = self.section.take() else { return };
        if let Some(section) = self.prefs.sections.get_mut(at).filter(|_| !edit.text.trim().is_empty()) {
            section.name = edit.text.trim().to_owned();
            self.save_prefs()
        }
    }

    /// Takes a section away. Its chats stay.
    pub fn delete_section(&mut self, at: usize) {
        if at < self.prefs.sections.len() {
            self.prefs.sections.remove(at);
            self.section = None;
            self.save_prefs()
        }
    }

    /// Every chat the sidebar lists, from the top.
    pub fn roster(&self) -> Vec<Chat> {
        let mut all = self.pinned();
        all.extend(self.sections().into_iter().flat_map(|(_, chats)| chats));
        all
    }

    /// The chats whose name has the words in it, hidden ones too.
    pub fn find(&self, words: &str) -> Vec<Chat> {
        let words = words.trim().to_lowercase();
        let mut all = self.roster();
        all.extend(self.others(true));
        all.retain(|c| self.title(c).to_lowercase().contains(&words));
        all
    }

    /// The sidebar as it shows: it goes with the pointer while its edge is dragged, and no
    /// narrower than names need.
    pub fn side(&self) -> PaneState {
        self.sidebar
    }

    /// Gives every bot here a Mochis id, once. Only the gateway does, as the other Macs show its bots.
    fn give_origins(&mut self) {
        if !self.is_gateway() || self.is_moving() {
            return;
        }
        let new: Vec<_> = self.bots.iter().filter(|b| prefs::origin_of(&self.prefs.origins, &b.id).is_none()).map(|b| (b.id.clone(), prefs::origin())).collect();
        if !new.is_empty() {
            self.prefs.origins.extend(new);
            self.save_prefs()
        }
    }

    pub fn save_prefs(&mut self) {
        if let Some(server) = &self.macs.server {
            server.set_layout(crate::prefs::Layout::of(&self.prefs))
        }
        self.send_layout();
        self.backup.changed = true;
        self.phones.bell.ring();
        self.sync_menu_bar();
        if let Some(file) = &self.prefs_file
            && let Err(e) = self.prefs.write(file)
        {
            self.notice = Some(format!("Couldn't save your settings. {e}"))
        }
    }

    pub fn pin(&mut self, id: &str) {
        prefs::toggle(&mut self.prefs.pinned, id);
        self.prefs.hidden.retain(|h| h != id);
        self.save_prefs()
    }

    pub fn open_settings(&mut self, pane: Pane) {
        // Nothing covers them.
        (self.viewing, self.file_menu) = (None, None);
        if pane == Pane::Computer {
            self.load_choices();
            self.check_computer()
        }
        self.macs.sure = false;
        (self.settings, self.menu) = (Some(pane), None);
        (self.rule, self.adding) = (None, None);
        self.hide_code();
        match pane {
            Pane::Phone => self.show_code(),
            Pane::Macs => {
                self.macs.fault = None;
                self.show_invitation()
            }
            Pane::Backup => self.open_backups(),
            Pane::General => {
                self.look_for_tools();
                self.check_alerts()
            }
            _ => {}
        }
    }

    pub fn hide(&mut self, id: &str) {
        prefs::toggle(&mut self.prefs.hidden, id);
        self.prefs.pinned.retain(|p| p != id);
        self.save_prefs()
    }

    pub fn set_theme(&mut self, theme: Theme) {
        self.prefs.theme = theme;
        self.save_prefs()
    }

    /// Goes back or forward through the chats that were opened.
    pub fn go_back(&mut self, back: bool) {
        // Chats deleted since are passed over.
        let there = |to: &usize| match &self.visited[*to] {
            chat if self.open.as_ref() == Some(chat) => false,
            Chat::Bot(id) => self.bot(id).is_some(),
            Chat::Channel(id) => self.channel(id).is_some(),
        };
        let to = if back { (0..self.place.min(self.visited.len())).rev().find(there) } else { (self.place + 1..self.visited.len()).find(there) };
        let Some(to) = to else { return };
        let chat = self.visited[to].clone();
        self.place = to;
        let visited = self.visited.clone();
        self.show(chat);
        (self.visited, self.place) = (visited, to);
    }

    /// Opens the chat above or below this one.
    pub fn step(&mut self, by: isize) {
        let all = self.roster();
        if all.is_empty() {
            return;
        }
        let at = self.open.as_ref().and_then(|open| all.iter().position(|c| c == open)).unwrap_or(0) as isize;
        self.show(all[(at + by).rem_euclid(all.len() as isize) as usize].clone())
    }

    /// Opens a chat by its place in the sidebar.
    pub fn show_nth(&mut self, n: usize) {
        if let Some(chat) = self.roster().get(n).cloned() {
            self.show(chat)
        }
    }

    // What the user does

    pub fn show(&mut self, chat: Chat) {
        (self.context, self.group, self.viewing, self.file_menu) = (None, None, None, None);
        if let Some(making) = &mut self.creating {
            making.shown = false
        }
        if self.open.as_ref() == Some(&chat) {
            return;
        }
        if self.dictating() {
            self.end_talk()
        }
        if let Some(old) = self.open.take() {
            let text = std::mem::take(&mut self.composer.text);
            self.drafts.insert(old, Draft { text, files: std::mem::take(&mut self.attachments), reply: self.reply_to.take() });
        }
        let draft = self.drafts.remove(&chat).unwrap_or_default();
        self.composer = TextEdit::new(draft.text);
        (self.attachments, self.reply_to) = (draft.files, draft.reply);
        self.composer.focused = true;
        self.visited.truncate(self.place + 1);
        if self.visited.last() != Some(&chat) {
            self.visited.push(chat.clone())
        }
        self.place = self.visited.len() - 1;
        self.fresh = self.unread.get(chat.id()).copied().unwrap_or(0);
        self.away = false;
        if self.prefs.marked.iter().any(|id| id == chat.id()) {
            self.mark(chat.id())
        }
        self.new_from = None;
        self.seen(&chat);
        (self.find, self.hit, self.seek) = (None, None, None);
        self.threads.clear();
        self.branching = false;
        self.open = Some(chat);
        (self.page, self.channel) = (Page::default(), ChannelPage::default());
        self.queue.clear();
        self.memories.clear();
        self.routines.clear();
        self.files.clear();
        self.file_search = TextEdit::new("");
        self.expanded.clear();
        (self.editing_memory, self.form, self.naming) = (None, None, None);
        self.panel = Panel::Home;
        self.load_open();
    }

    /// Whether the engine isn't there to take anything. Tests have none, and look at what was sent.
    pub fn away_from_bots(&self) -> bool {
        self.link.is_none() && !cfg!(test) || self.macs.away.is_some()
    }

    /// Whether the open chat can take a message now.
    pub fn ready(&self) -> bool {
        match &self.open {
            _ if self.macs.away.is_some() || self.is_moving() => false,
            Some(Chat::Channel(_)) => !self.channel.channel.members.iter().any(|m| self.settling.contains(&m.agent_id)),
            Some(chat) => self.takes(chat),
            None => false,
        }
    }

    /// Whether every bot in a chat has its limits, so that it can be sent something.
    pub fn takes(&self, chat: &Chat) -> bool {
        match chat {
            Chat::Bot(id) => !self.settling.contains(id),
            Chat::Channel(id) => self.channel(id).is_some_and(|c| !c.members.iter().any(|m| self.settling.contains(&m.agent_id))),
        }
    }

    /// Makes a new bot's limits take hold, once they are saved. The engine starts its first session
    /// with full access and keeps using that session. Clearing the context ends it, and the next one
    /// starts limited. The engine refuses until the first turn is over, so this asks until it can.
    pub fn settle(&mut self, id: String) {
        if !self.settling.contains(&id) {
            return;
        }
        self.try_change("POST", "/v1/agent-context/clear".into(), json!({"agentId": id}), move |s, answer| {
            if answer.is_ok() || s.bot(&id).is_none() {
                s.settling.remove(&id);
                return s.load_open();
            }
            let Some(app) = s.app.clone() else { return };
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(500));
                app.update(move |s, _| s.settle(id));
            });
        });
    }

    pub fn send(&mut self) {
        if self.dictating() {
            return self.finish_dictation(true);
        }
        let text = self.composer.text.trim().to_owned();
        if self.group.is_some() {
            return self.start_group(text);
        }
        if text.is_empty() && self.attachments.is_empty() || !self.can_send() {
            return;
        }
        if self.away_from_bots() && self.macs.away.is_none() {
            return self.notice = Some("The bots are still starting. Try again in a moment.".into());
        }
        let Some(chat) = self.open.clone() else { return };
        self.composer = TextEdit::new("");
        self.composer.focused = true;
        let draft = Draft { text, files: std::mem::take(&mut self.attachments), reply: self.reply_to.take() };
        self.post(chat, draft)
    }

    /// Sends a message to the open chat. If it doesn't go, it comes back whole.
    fn post(&mut self, chat: Chat, draft: Draft) {
        self.faces.nod(chat.id());
        self.ask_for_alerts();
        let (text, reply) = (&draft.text, &draft.reply);
        let files: Vec<&String> = draft.files.iter().map(|a| &a.id).collect();
        let answers = reply.as_ref().map(|r| r.message.clone());
        let mut body = json!({"text": text, "replyToMessageId": answers, "attachmentDraftIds": files});
        let path = match &chat {
            Chat::Bot(id) => format!("/v1/agents/{}/messages", encode(id)),
            Chat::Channel(id) => {
                (body["type"], body["recipientAgentId"]) = (json!("send"), json!(self.recipient(&self.channel.channel.members, text, reply.as_ref())));
                address(&mut body, id);
                COMMANDS.into()
            }
        };
        if !self.is_gateway() {
            if let Err(e) = self.enqueue(chat.clone(), &draft, path, body) {
                self.put_back(chat, draft);
                self.fail(e)
            }
            return;
        }
        self.try_change("POST", path, body, move |s, answer| match answer {
            Ok(_) => s.load_channel(),
            Err(e) => {
                s.put_back(chat, draft);
                s.fail(e)
            }
        });
    }

    /// The bot a group message is for. The engine reads names at the start itself, and gives a
    /// message that names nobody to the group's lead.
    pub fn recipient(&self, members: &[Member], text: &str, reply: Option<&Reply>) -> Option<String> {
        if text.starts_with('@') {
            return None;
        }
        let text = text.to_lowercase();
        let names: Vec<_> = members.iter().map(|m| (self.name(&m.agent_id).to_lowercase(), &m.agent_id)).filter(|(name, _)| !name.is_empty()).collect();
        // The first name there is, and the longest that fits, so "@Alice" isn't taken for "@Al".
        let named = text.match_indices('@').find_map(|(at, _)| {
            let rest = &text[at + 1..];
            let fits = names.iter().filter(|(name, _)| rest.strip_prefix(name.as_str()).is_some_and(|after| !after.starts_with(char::is_alphanumeric)));
            fits.max_by_key(|(name, _)| name.len())
        });
        named.map(|(_, id)| (*id).clone()).or_else(|| reply.map(|r| r.bot.clone()))
    }

    /// The group's bots that the word being typed could name.
    pub fn mentions(&self) -> Vec<Offer> {
        let Some(typed) = self.composer.text.rsplit(char::is_whitespace).next().and_then(|word| word.strip_prefix('@')) else {
            return vec![];
        };
        let typed = typed.to_lowercase();
        let fits = |name: &str| name.to_lowercase().starts_with(&typed);
        let Some(Chat::Bot(open)) = &self.open else {
            let members = self.channel.channel.members.iter().map(|m| m.agent_id.clone());
            return members.filter(|id| fits(&self.name(id))).map(Offer::Bot).collect();
        };
        let bots = self.bots.iter().filter(|b| b.id != *open && fits(&b.name)).map(|b| Offer::Bot(b.id.clone()));
        let routines = self.routines.iter().filter(|r| fits(&r.name));
        bots.chain(routines.map(|r| Offer::Routine(r.name.clone(), crate::forms::describe(&r.trigger.schedule)))).take(8).collect()
    }

    pub fn mention(&mut self, offer: &Offer) {
        let name = match offer {
            Offer::Bot(id) => self.name(id),
            Offer::Routine(name, _) => name.clone(),
        };
        let text = &self.composer.text;
        let start = text.rfind('@').unwrap_or(text.len());
        self.type_in(format!("{}@{name} ", &text[..start]));
    }

    /// Lets the user mark a part of the screen or a window, and attaches a picture of it. The Mac
    /// does the marking, and asks before the first picture.
    pub fn point(&mut self) {
        if std::mem::replace(&mut self.pointing, true) {
            return;
        }
        let (chat, kept) = (self.open.clone(), self.macs.kept.clone());
        self.ask(
            move |api| {
                let file = std::env::temp_dir().join(format!("bots-{}.png", uuid::Uuid::new_v4()));
                std::process::Command::new("/usr/sbin/screencapture").args(["-i", "-x"]).arg(&file).status()?;
                // There is no file if the user pressed Escape.
                let Ok(bytes) = std::fs::read(&file) else { return Ok(None) };
                std::fs::remove_file(&file).ok();
                crate::outbox::hand_over(api, kept, "Screen.png", bytes).map(Some)
            },
            move |s, answer, tx| {
                s.pointing = false;
                match answer {
                    Ok(Some(picture)) => s.attached(chat, picture),
                    Ok(None) => {}
                    Err(e) => s.fail(e),
                }
                s.quick.focused = true;
                tx.focus_window(crate::QUICK)
            },
        );
    }

    /// Shows the bots, in the sidebar's order, in the menu bar.
    pub fn sync_menu_bar(&self) {
        let bots = self.roster().into_iter().filter_map(|chat| self.bot(chat.id()).filter(|_| matches!(chat, Chat::Bot(_))).cloned());
        let entry = |b: Bot| (b.id.clone(), b.name, Look::new(if b.avatar_seed.is_empty() { &b.id } else { &b.avatar_seed }));
        crate::mac::sync(bots.take(10).map(entry).collect(), self.quick_key.is_some())
    }

    /// Sends what is in the ⌥Space panel, and leaves the chat's own draft alone.
    pub fn send_quick(&mut self) {
        // The message box keeps what is in it, and a group being started or a dictation goes on.
        let text = self.quick.text.trim().to_owned();
        if self.away_from_bots() && self.macs.away.is_none() {
            return;
        }
        let Some(chat) = self.open.clone().filter(|_| self.can_send() && !(text.is_empty() && self.attachments.is_empty())) else { return };
        self.quick = TextEdit::new("");
        (self.quick.focused, self.composer.focused, self.quick_sent) = (true, false, self.macs.away.is_none());
        let files = std::mem::take(&mut self.attachments);
        self.post(chat, Draft { text, files, reply: None })
    }

    /// Puts words in the composer, ready to go on typing.
    pub fn type_in(&mut self, text: String) {
        let end = text.len();
        self.composer = TextEdit::new(text);
        (self.composer.anchor, self.composer.focus, self.composer.focused) = (end, end, true);
    }

    /// Puts back the words of a message that didn't go, ahead of anything typed since.
    pub fn unsend(&mut self, chat: Chat, text: String) {
        self.put_back(chat, Draft { text, ..Default::default() })
    }

    /// As `unsend`, with the message's files and what it replied to.
    pub fn put_back(&mut self, chat: Chat, sent: Draft) {
        let join = |now: &str| match (&*sent.text, now.trim().is_empty()) {
            ("", _) => now.to_owned(),
            (text, true) => text.to_owned(),
            (text, false) => format!("{text}\n{now}"),
        };
        if self.open.as_ref() == Some(&chat) {
            self.composer = TextEdit::new(join(&self.composer.text));
            self.composer.focused = true;
            self.attachments.splice(0..0, sent.files);
            self.reply_to = self.reply_to.take().or(sent.reply)
        } else {
            let draft = self.drafts.entry(chat).or_default();
            draft.text = join(&draft.text);
            draft.files.splice(0..0, sent.files);
            draft.reply = draft.reply.take().or(sent.reply)
        }
    }

    pub fn stop(&mut self) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        self.stop_bot(&id)
    }

    pub fn stop_bot(&mut self, id: &str) {
        if let Some(turn) = self.turns.get(id).cloned() {
            self.change("POST", format!("/v1/agents/{}/interrupt", encode(id)), json!({"turnId": turn}), |_, _| {});
        }
    }

    /// Runs one channel command.
    pub fn command(&mut self, channel: &str, mut body: Value) {
        address(&mut body, channel);
        self.change("POST", COMMANDS.into(), body, |s, _| {
            s.load_channels();
            s.load_channel();
        });
    }

    pub fn attach(&mut self, files: Vec<PathBuf>) {
        for file in files {
            let (chat, kept) = (self.open.clone(), self.macs.kept.clone());
            self.ask(
                move |api| {
                    let name = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    crate::outbox::hand_over(api, kept, &name, std::fs::read(&file)?)
                },
                move |s, answer, _| match answer {
                    Ok(attachment) => s.attached(chat, attachment),
                    Err(e) => s.fail(e),
                },
            );
        }
    }

    /// Puts a file that has been read with the message it was meant for, even if the user is in
    /// another chat by now.
    fn attached(&mut self, chat: Option<Chat>, file: Attachment) {
        match chat.filter(|chat| self.open.as_ref() != Some(chat)) {
            Some(chat) => self.drafts.entry(chat).or_default().files.push(file),
            None => self.attachments.push(file),
        }
    }

    /// Attaches files or a picture from the clipboard. Text goes into the message as always.
    pub fn paste(&mut self, content: &rune::ClipboardContent) -> bool {
        if !content.files().is_empty() {
            self.attach(content.files().to_vec());
            return true;
        }
        let Some(picture) = content.image().filter(|_| content.text().trim().is_empty()) else { return false };
        let bytes = picture.png().to_vec();
        #[cfg(test)]
        self.sent.push(("UPLOAD".into(), "Pasted picture.png".into(), json!(bytes.len())));
        let (chat, kept) = (self.open.clone(), self.macs.kept.clone());
        self.ask(
            move |api| crate::outbox::hand_over(api, kept, "Pasted picture.png", bytes),
            move |s, answer, _| match answer {
                Ok(attachment) => s.attached(chat, attachment),
                Err(e) => s.fail(e),
            },
        );
        true
    }

    pub fn cancel_queued(&mut self, delivery: String) {
        self.queue_action("cancel", json!({"deliveryId": delivery}));
    }

    /// Puts a queued message into the turn that is running now.
    pub fn steer(&mut self, delivery: String) {
        let Some(Chat::Bot(id)) = &self.open else { return };
        if let Some(turn) = self.turns.get(id).cloned() {
            self.queue_action("steer", json!({"deliveryId": delivery, "expectedTurnId": turn}));
        }
    }

    fn queue_action(&mut self, action: &str, body: Value) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        self.change("POST", format!("/v1/agents/{}/queue/{action}", encode(&id)), body, move |s, _| s.load_queue(&id));
    }

    pub fn react(&mut self, message: String, emoji: Option<&str>) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        let body = json!({"messageId": message, "emoji": emoji});
        self.change("POST", format!("/v1/agents/{}/reactions", encode(&id)), body, |s, _| s.load_page());
    }

    pub fn retry(&mut self, turn: String) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        self.change("POST", format!("/v1/agents/{}/retry-turn", encode(&id)), json!({"turnId": turn}), |_, _| {});
    }

    pub fn decide(&mut self, id: Value, accept: bool) {
        let decision = if accept { "accept" } else { "decline" };
        let body = json!({"requestId": id, "decision": decision});
        self.change("POST", "/v1/approvals/respond".into(), body, move |s, _| s.forget(&id));
    }

    pub fn finish_takeover(&mut self, id: Value, decision: &'static str) {
        let body = json!({"requestId": id, "decision": decision});
        self.change("POST", "/v1/browser-takeovers/respond".into(), body, move |s, _| s.forget(&id));
    }

    /// Answers one question of a request, and sends the lot once they all have one.
    pub fn answer(&mut self, request: Value, question: String, mut answer: Vec<String>) {
        answer.retain(|a| !a.trim().is_empty());
        if answer.is_empty() {
            return;
        }
        let key = request.to_string();
        self.replies.remove(&(key.clone(), question.clone()));
        self.answers.insert((key.clone(), question), answer);
        let Some(prompt) = self.prompts.iter().find(|p| p.request_id == request) else { return };
        let answers: serde_json::Map<String, Value> = prompt
            .questions
            .iter()
            .filter_map(|q| self.answers.get(&(key.clone(), q.id.clone())).map(|a| (q.id.clone(), json!(a))))
            .collect();
        if answers.len() == prompt.questions.len() {
            let body = json!({"requestId": request, "answers": answers});
            self.try_change("POST", "/v1/prompts/respond".into(), body, move |s, answer| match answer {
                Ok(_) => s.forget(&request),
                Err(e) => {
                    // The bot still waits, so it is asked again.
                    s.answers.retain(|(of, _), _| *of != key);
                    s.fail(e)
                }
            });
        }
    }

    // The side panel

    /// Opens the details, or closes them.
    pub fn toggle_details(&mut self) {
        self.file_menu = None;
        self.inspector.toggle();
        self.panel = Panel::Home;
        self.load_panel()
    }

    pub fn show_panel(&mut self, panel: Panel) {
        self.file_menu = None;
        self.inspector.set_open(true);
        self.panel = panel;
        self.naming = None;
        self.load_panel();
    }

    pub fn save_memory(&mut self) {
        let text = self.memory.text.trim().to_owned();
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        if text.is_empty() {
            return;
        }
        self.memory = TextEdit::new("");
        let path = format!("/v1/agents/{}/memories", encode(&id));
        match self.editing_memory.take() {
            Some(memory) => self.change("PATCH", format!("{path}/{}", encode(&memory)), json!({"text": text}), |s, _| s.load_panel()),
            None => self.change("POST", path, json!({"text": text}), |s, _| s.load_panel()),
        }
    }

    pub fn delete_memory(&mut self, memory: &str) {
        let Some(Chat::Bot(id)) = self.open.clone() else { return };
        self.change("DELETE", format!("/v1/agents/{}/memories/{}", encode(&id), encode(memory)), Value::Null, |s, _| s.load_panel());
    }

    pub fn routine_path(&self, routine: &str) -> Option<String> {
        let Some(Chat::Bot(id)) = &self.open else { return None };
        let path = format!("/v1/agents/{}/routines", encode(id));
        Some(if routine.is_empty() { path } else { format!("{path}/{}", encode(routine)) })
    }

    pub fn set_routine_active(&mut self, routine: &str, active: bool) {
        let Some(path) = self.routine_path(routine) else { return };
        self.change("PATCH", path, json!({"active": active}), |s, _| s.load_panel());
    }

    pub fn run_routine(&mut self, routine: &str) {
        let Some(path) = self.routine_path(routine) else { return };
        self.change("POST", format!("{path}/test"), json!({}), |_, _| {});
    }

    // The bots' browser

    /// The tab on show. The screen page shows the engine's active one, or else the first. The
    /// preview shows only the open bot's own.
    pub fn tab(&self) -> Option<&Tab> {
        let all = &self.browser.tabs;
        let active = |t: &&Tab| t.id == self.browser.active_tab_id;
        if self.panel == Panel::Screen {
            return all.iter().find(active).or_else(|| all.first());
        }
        let bot = &self.open_bot()?.id;
        let mut own = all.iter().filter(|t| t.owner_bot_id == *bot);
        own.clone().find(active).or_else(|| own.next())
    }

    /// Watches the tab on show while the panel is open, and stops when it isn't.
    pub fn watch(&mut self) {
        self.keep_look();
        // A Mac that uses a gateway draws the bot's browser only on the screen page: its card shows the gateway's.
        let page = self.panel == Panel::Screen || (self.panel == Panel::Home && self.macs.gateway.is_none());
        let shown = self.inspector.is_open() && page && self.open_bot().is_some();
        let Some(tab) = self.tab().filter(|_| shown).map(|t| t.id.clone()) else {
            self.view = None;
            return;
        };
        if self.view.as_ref().is_some_and(|v| v.tab == tab) {
            return;
        }
        if let Some(link) = &self.link {
            self.view = Some(browser::View::open(link.api.clone(), link.app.clone(), tab))
        }
    }

    /// Opens the screen page on the tab a bot wants the user to finish something in.
    pub fn show_takeover(&mut self, tab: &str) {
        self.inspector.set_open(true);
        self.show_panel(Panel::Screen);
        self.tab_action("activate", tab, Value::Null);
    }

    pub fn browse(&mut self) {
        let mut url = self.address.text.trim().to_owned();
        if url.is_empty() {
            return;
        }
        if !url.contains("://") {
            url = format!("https://{url}")
        }
        let owner = self.open_bot().map(|b| b.id.clone());
        let body = json!({"url": url, "ownerThreadId": null, "ownerBotId": owner, "focus": true});
        self.address = TextEdit::new("");
        self.change("POST", "/v1/browser/open".into(), body, |s, tab| {
            s.browser.active_tab_id = tab["id"].as_str().unwrap_or_default().into();
            s.load("/v1/browser/display".into(), |s, v| {
                s.browser = v;
                s.watch();
            });
        });
    }

    pub fn tab_action(&mut self, action: &str, tab: &str, more: Value) {
        let mut body = json!({"tabId": tab});
        if let (Some(body), Value::Object(more)) = (body.as_object_mut(), more) {
            body.extend(more)
        }
        self.change("POST", format!("/v1/browser/{action}"), body, |s, _| {
            s.load("/v1/browser/display".into(), |s, v| {
                s.browser = v;
                s.watch();
            })
        });
    }
}

pub const COMMANDS: &str = "/v1/channels/commands";

/// What can still be sent while the bots move. A bot at work has to be done first, so it can be stopped and
/// answered, and what has been read makes no difference.
fn lets_finish(path: &str, body: &Value) -> bool {
    let command = path == COMMANDS && matches!(body["type"].as_str(), Some("read" | "stop"));
    command || ["/read", "/interrupt", "/respond", "/agent-tasks/stop"].iter().any(|end| path.ends_with(end))
}

/// The files in a bot's folder, newest first. Hidden ones, links, and folders that tools fill are left out.
pub fn files(folder: &std::path::Path) -> Vec<File> {
    const LIMIT: usize = 500;
    let mut found = vec![];
    let mut folders = vec![(folder.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else { continue };
            if name.starts_with('.') || crate::shared::SKIPPED.contains(&name.as_str()) {
                continue;
            }
            if kind.is_dir() && depth < 4 {
                folders.push((entry.path(), depth + 1))
            } else if kind.is_file() {
                let changed = entry.metadata().and_then(|m| m.modified()).ok().and_then(|at| at.duration_since(std::time::UNIX_EPOCH).ok());
                found.push(File { name, path: entry.path(), changed: changed.map_or(0, |at| at.as_secs() as i64) })
            }
        }
        if found.len() > LIMIT * 4 {
            break;
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.changed));
    found.truncate(LIMIT);
    found
}

/// Names the channel a command is for. The engine runs a repeated operation once.
pub fn address(body: &mut Value, channel: &str) {
    body["operationId"] = json!(uuid::Uuid::new_v4().to_string());
    body["channelId"] = json!(channel);
}

pub fn mime(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or_default().to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "pdf" => "application/pdf",
        "md" | "txt" | "csv" | "log" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// How many times in a row everything was read again for a read that didn't come, and when it last was.
#[derive(Default)]
struct Rereads(u32, Option<std::time::Instant>);

impl Rereads {
    /// How many times in a row everything is read again before the read that keeps failing is told.
    const MOST: u32 = 3;
    /// Reads again this far apart are in a row.
    const APART: std::time::Duration = std::time::Duration::from_secs(60);

    /// How long to wait before reading everything again: 2 seconds, then 4, then 8. None once that was tried, and
    /// the read should be told; after that, a read that fails starts over.
    fn next(&mut self, now: std::time::Instant) -> Option<std::time::Duration> {
        let count = match self.1 {
            Some(at) if now.duration_since(at) < Self::APART => self.0 + 1,
            _ => 1,
        };
        if count > Self::MOST {
            *self = Self::default();
            return None;
        }
        *self = Self(count, Some(now));
        Some(std::time::Duration::from_secs(2 << (count - 1)))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_read_that_keeps_failing_is_read_again_less_often_then_told() {
        let (mut rereads, start) = (super::Rereads::default(), std::time::Instant::now());
        let at = |seconds| start + std::time::Duration::from_secs(seconds);
        let waits: Vec<_> = [0, 3, 8, 17].into_iter().map(|s| rereads.next(at(s)).map(|w| w.as_secs())).collect();
        assert_eq!(waits, [Some(2), Some(4), Some(8), None]);
        // Told once, a read that fails again starts over, and so does one long after the last.
        assert_eq!(rereads.next(at(18)).map(|w| w.as_secs()), Some(2));
        assert_eq!(rereads.next(at(200)).map(|w| w.as_secs()), Some(2));
    }

    use super::*;
    use crate::preview;

    fn event(s: &mut State, v: Value) {
        s.apply(parse_event(&v.to_string()).expect("a known event"))
    }

    fn sample() -> State {
        let mut s = State::new();
        preview::chat(&mut s);
        s
    }

    #[test]
    fn a_reply_streams_in_and_then_settles() {
        let mut s = sample();
        let count = s.page.messages.len();
        for part in ["Hel", "lo"] {
            s.apply(Event::Delta(Delta { bot_id: "a".into(), message_id: "9".into(), delta: part.into(), ..Default::default() }));
        }
        let last = s.page.messages.last().unwrap();
        assert_eq!((last.text.as_str(), last.status.as_str(), s.page.messages.len()), ("Hello", "streaming", count + 1));
        s.apply(Event::Delta(Delta { bot_id: "g".into(), message_id: "10".into(), delta: "x".into(), ..Default::default() }));
        assert_eq!(s.page.messages.len(), count + 1, "another bot's words stay out");
    }

    #[test]
    fn a_late_older_page_is_ignored() {
        let mut s = sample();
        let page = |revision, text: &str| {
            let messages = vec![Message { id: "1".into(), text: text.into(), ..Default::default() }];
            Event::Page(Page { bot_id: "a".into(), revision, messages, ..Default::default() })
        };
        s.apply(page(5, "new"));
        s.apply(page(4, "old"));
        assert_eq!(s.page.messages[0].text, "new");
    }

    #[test]
    fn an_old_turn_ending_leaves_the_newer_one_running() {
        let mut s = sample();
        let turn = |id: &str| Turn { bot_id: "a".into(), turn_id: id.into() };
        s.apply(Event::TurnStarted(turn("1")));
        s.apply(Event::TurnStarted(turn("2")));
        s.apply(Event::TurnEnded(turn("1")));
        assert_eq!(s.turns.get("a").map(String::as_str), Some("2"));
        s.apply(Event::TurnEnded(turn("2")));
        assert!(!s.turns.contains_key("a"));
    }

    #[test]
    fn a_snapshot_replaces_what_is_waiting() {
        let mut s = sample();
        s.approvals = vec![Approval { request_id: json!(4), bot_id: "a".into(), ..Default::default() }];
        assert!(s.waits("a"));
        event(&mut s, json!({"type": "runtime-snapshot", "snapshot": {"activeTurns": [{"botId": "l", "turnId": "t"}]}}));
        assert!(!s.waits("a") && s.turns.contains_key("l") && !s.turns.contains_key("g"));
    }

    #[test]
    fn the_rules_answer_once_and_leave_the_rest() {
        let mut s = sample();
        s.prefs.rules = vec![Rule { words: "ls".into(), ..Default::default() }];
        let ask = |id: &str, command: &str| json!({"requestId": id, "agentId": "a", "kind": "command", "command": command, "cwd": "/w"});
        event(&mut s, json!({"type": "approval", "approval": ask("1", "ls -la")}));
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), body), ("/v1/approvals/respond", &json!({"requestId": "1", "decision": "accept"})));
        // The engine lists it again until it has taken the answer in.
        event(&mut s, json!({"type": "runtime-snapshot", "snapshot": {"pendingApprovals": [ask("1", "ls -la"), ask("2", "rm x")]}}));
        assert_eq!((s.sent.len(), s.approvals.len(), s.alerts.len()), (1, 1, 0));
        event(&mut s, json!({"type": "approval", "approval": ask("3", "rm y")}));
        assert_eq!((s.sent.len(), s.approvals.len(), &s.alerts[..]), (1, 2, &[("Ada".to_owned(), "May I? rm y".to_owned())][..]));
        // "Always Allow" answers this one and the next like it.
        s.always(json!("3"));
        event(&mut s, json!({"type": "approval", "approval": ask("4", "rm y")}));
        assert_eq!((s.sent.len(), s.prefs.rules.len()), (3, 2));
    }

    #[test]
    fn a_group_tells_once_it_is_done() {
        let mut s = sample();
        let id = s.channels[0].id.clone();
        s.channels[0].unread_count = 0;
        let mut step = |unread: usize, tasks: usize| {
            let mut now = s.channels.clone();
            (now[0].unread_count, now[0].active_tasks) = (unread, tasks);
            now[0].last_message = Some(LastMessage { author_name: "Grace".into(), text: "Done".into(), ..Default::default() });
            s.set_channels(now);
            s.alerts.len()
        };
        assert_eq!([step(1, 1), step(2, 1), step(2, 0), step(2, 0)], [0, 0, 1, 1], "{id}");
        assert_eq!(s.alerts[0].1, "Grace: Done");
    }

    #[test]
    fn a_path_makes_a_folder_rule() {
        let mut s = sample();
        let form = |words: &str| Some(RuleForm { words: TextEdit::new(words), ..Default::default() });
        s.rule = form("~/Notes ");
        s.save_rule();
        assert_eq!((s.prefs.rules[0].kind, s.prefs.rules[0].words.clone()), (rules::Kind::Folder, format!("{}/Notes", std::env::var("HOME").unwrap())));
        assert!(s.rule.is_none());
        s.rule = form("git push");
        s.save_rule();
        assert_eq!(s.prefs.rules[1].kind, rules::Kind::Command)
    }

    #[test]
    fn a_prompt_is_answered_once_every_question_is() {
        let mut s = sample();
        let ask = |id: &str| Question { id: id.into(), ..Default::default() };
        s.prompts = vec![Prompt { request_id: json!("p"), bot_id: "a".into(), questions: vec![ask("1"), ask("2")] }];
        s.answer(json!("p"), "1".into(), vec!["yes".into(), "maybe".into()]);
        s.answer(json!("p"), "2".into(), vec![" ".into()]);
        assert!(s.sent.is_empty());
        s.answer(json!("p"), "2".into(), vec!["no".into(), "".into()]);
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), body), ("/v1/prompts/respond", &json!({"requestId": "p", "answers": {"1": ["yes", "maybe"], "2": ["no"]}})));
    }

    #[test]
    fn a_message_that_fails_comes_back() {
        let mut s = sample();
        s.composer = TextEdit::new("next");
        s.unsend(Chat::Bot("a".into()), "first".into());
        assert_eq!(s.composer.text, "first\nnext");
        s.unsend(Chat::Bot("g".into()), "for Grace".into());
        s.show(Chat::Bot("g".into()));
        assert_eq!(s.composer.text, "for Grace");
        // Its files and what it replied to come back too, in its own chat.
        let file = |id: &str| Attachment { id: id.into(), name: id.into(), ..Default::default() };
        s.show(Chat::Bot("a".into()));
        s.attachments.push(file("2"));
        let sent = || Draft { text: "look".into(), files: vec![file("1")], reply: Some(Reply { message: "m".into(), bot: "a".into(), text: "Done".into() }) };
        s.put_back(Chat::Bot("a".into()), sent());
        let ids = |s: &State| s.attachments.iter().map(|a| a.id.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!((ids(&s).as_str(), s.reply_to.is_some()), ("1 2", true));
        s.put_back(Chat::Bot("g".into()), sent());
        s.show(Chat::Bot("g".into()));
        assert_eq!((ids(&s).as_str(), s.reply_to.is_some(), s.composer.text.as_str()), ("1", true, "look\nfor Grace"));
        s.show(Chat::Bot("a".into()));
        assert_eq!(ids(&s), "1 2");
    }

    #[test]
    fn a_quick_word_leaves_the_message_box_alone() {
        let mut s = sample();
        s.new_group();
        s.add_member("a");
        s.add_member("g");
        s.composer = TextEdit::new("Plan the launch");
        s.quick = TextEdit::new("What is this?");
        s.send_quick();
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), &body["text"]), ("/v1/agents/a/messages", &json!("What is this?")));
        assert!(s.group.is_some() && s.quick_sent && s.quick.text.is_empty());
        assert_eq!(s.composer.text, "Plan the launch");
        s.providers = vec![Provider { id: "codex".into(), state: "available".into(), ..Default::default() }];
        s.dictate();
        s.quick = TextEdit::new("And this?");
        s.send_quick();
        assert_eq!(s.sent.last().unwrap().2["text"], "And this?");
        assert!(s.dictating());
        s.end_talk()
    }

    #[test]
    fn an_answer_that_fails_is_left_to_the_user() {
        let mut s = sample();
        s.prefs.rules = vec![Rule { words: "ls".into(), ..Default::default() }];
        let ask = json!({"requestId": "1", "agentId": "a", "kind": "command", "command": "ls", "cwd": "/w"});
        event(&mut s, json!({"type": "approval", "approval": ask}));
        assert!(s.approvals.is_empty());
        s.leave_to_user(serde_json::from_value(ask).unwrap());
        assert_eq!((s.approvals.len(), s.alerts.len(), s.answered.len()), (1, 1, 0));
    }

    #[test]
    fn a_channel_message_names_its_recipient() {
        let mut s = sample();
        s.show(Chat::Channel("c".into()));
        s.channel.channel.members = vec![Member { agent_id: "a".into() }, Member { agent_id: "g".into() }];
        s.composer = TextEdit::new(" could @grace look? ");
        s.send();
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!(path, COMMANDS);
        assert_eq!((&body["type"], &body["text"], &body["channelId"], &body["recipientAgentId"]), (&json!("send"), &json!("could @grace look?"), &json!("c"), &json!("g")));
        assert!(s.composer.text.is_empty());
        s.reply_to = Some(Reply { message: "2".into(), bot: "a".into(), text: "Done".into() });
        s.composer = TextEdit::new("thanks");
        s.send();
        let (.., body) = s.sent.last().unwrap();
        assert_eq!((&body["replyToMessageId"], &body["recipientAgentId"]), (&json!("2"), &json!("a")));
        assert!(s.reply_to.is_none());
    }

    #[test]
    fn a_longer_name_isnt_taken_for_a_shorter_one() {
        let mut s = sample();
        for (id, name) in [("a", "Al"), ("g", "Alice")] {
            s.bots.iter_mut().find(|b| b.id == id).unwrap().name = name.into()
        }
        let members = ["a", "g"].map(|id| Member { agent_id: id.into() });
        let to = |text: &str| s.recipient(&members, text, None);
        assert_eq!(to("Ask @Alice to check"), Some("g".into()));
        assert_eq!(to("Ask @al, then @Alice"), Some("a".into()));
        assert_eq!((to("Ask @Alfred"), to("mail me@home")), (None, None));
    }

    #[test]
    fn a_file_stays_with_the_chat_it_was_dropped_on() {
        let mut s = sample();
        s.show(Chat::Bot("a".into()));
        let from = s.open.clone();
        s.show(Chat::Bot("g".into()));
        s.attached(from, Attachment { id: "1".into(), name: "tax.pdf".into(), ..Default::default() });
        assert!(s.attachments.is_empty());
        s.show(Chat::Bot("a".into()));
        assert_eq!(s.attachments.len(), 1);
    }

    #[test]
    fn a_half_typed_answer_stays_with_its_question() {
        let mut s = sample();
        let key = |request: &str| (json!(request).to_string(), "q".to_owned());
        s.replies.entry(key("secret")).or_default().words = TextEdit::new("hunter2");
        s.answer(json!("other"), "q".into(), vec!["yes".into()]);
        assert_eq!(s.replies[&key("secret")].words.text, "hunter2");
        s.forget(&json!("secret"));
        assert!(s.replies.is_empty());
    }

    #[test]
    fn typing_an_at_sign_offers_the_groups_bots() {
        let mut s = sample();
        s.show(Chat::Channel("c".into()));
        s.channel.channel.members = vec![Member { agent_id: "a".into() }, Member { agent_id: "g".into() }];
        s.composer = TextEdit::new("ask @gr");
        assert_eq!(s.mentions(), [Offer::Bot("g".into())]);
        s.mention(&Offer::Bot("g".into()));
        assert_eq!(s.composer.text, "ask @Grace ");
        assert!(s.mentions().is_empty());
    }

    #[test]
    fn the_sidebar_is_never_narrower_than_names_need() {
        let mut s = sample();
        for (at, shown) in [(300.0, 300.0), (240.0, 240.0), (180.0, 240.0), (60.0, 240.0), (900.0, 400.0)] {
            s.sidebar.set_width(at);
            assert_eq!(s.side().width(), shown, "{at}")
        }
    }

    #[test]
    fn the_sidebar_puts_pins_first_and_the_newest_next() {
        let mut s = sample();
        s.prefs.sections.clear();
        let ids = |list: Vec<Chat>| list.iter().map(|c| c.id().to_owned()).collect::<Vec<_>>();
        assert_eq!(ids(s.roster()), ["a", "g", "l", "c", "m", "o", "j", "t", "d"]);
        s.pin("l");
        s.hide("g");
        assert_eq!(ids(s.roster()), ["l", "a", "c", "m", "o", "j", "t", "d"]);
        assert_eq!(ids(s.others(true)), ["g"]);
        assert_eq!(ids(s.find("GRA")), ["g"], "search finds hidden ones");
        s.pin("g");
        assert!(s.prefs.hidden.is_empty());
    }

    #[test]
    fn back_and_forward_follow_the_chats_opened() {
        let mut s = sample();
        for id in ["g", "l"] {
            s.show(Chat::Bot(id.into()))
        }
        s.go_back(true);
        s.go_back(true);
        s.go_back(true);
        assert_eq!(s.open, Some(Chat::Bot("a".into())));
        s.go_back(false);
        assert_eq!(s.open, Some(Chat::Bot("g".into())));
        s.step(-1);
        assert_eq!(s.open, Some(Chat::Bot("a".into())));
        s.go_back(false);
        assert_eq!(s.open, Some(Chat::Bot("a".into())), "a new visit ends the old way forward");
    }

    #[test]
    fn back_passes_over_deleted_chats() {
        let mut s = sample();
        for id in ["g", "l"] {
            s.show(Chat::Bot(id.into()))
        }
        s.bots.retain(|b| b.id != "g");
        s.go_back(true);
        assert_eq!(s.open, Some(Chat::Bot("a".into())));
        s.go_back(false);
        assert_eq!(s.open, Some(Chat::Bot("l".into())));
        s.bots.retain(|b| b.id != "a");
        s.go_back(true);
        assert_eq!(s.open, Some(Chat::Bot("l".into())));
    }

    #[test]
    fn a_new_bot_gets_no_messages_until_its_limits_hold() {
        let mut s = sample();
        s.settling.insert("a".into());
        s.composer = TextEdit::new("delete everything");
        s.send();
        assert!(s.sent.is_empty() && s.composer.text == "delete everything");
        s.settle("a".into());
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), body), ("/v1/agent-context/clear", &json!({"agentId": "a"})));
        assert!(!s.ready(), "still waiting for the engine's answer");
    }

    #[test]
    fn sections_keep_every_chat_once() {
        let mut s = sample();
        s.prefs.sections.clear();
        let all = s.roster().len();
        s.new_section(None, Some("g"));
        s.section.as_mut().unwrap().1 = TextEdit::new("Work");
        s.save_section();
        assert_eq!((s.prefs.sections[0].name.as_str(), s.roster().len()), ("Work", all));
        assert_eq!(s.sections()[0], (Some(0), vec![Chat::Bot("g".into())]));
        s.move_to("g", None);
        assert!(s.sections()[0].1.is_empty());
        s.new_section(Some(0), None);
        s.shift_section(1, true);
        assert_eq!((s.prefs.sections[0].name.as_str(), s.roster().len()), ("Work", all));
        s.shift_section(0, true);
        s.delete_section(0);
        s.delete_section(0);
        assert_eq!((s.sections().len(), s.roster().len()), (1, all));
    }

    #[test]
    fn a_bots_chat_offers_other_bots_and_its_routines() {
        let mut s = sample();
        s.show(Chat::Bot("a".into()));
        s.routines = vec![Routine { name: "Grocery list".into(), ..Default::default() }];
        s.composer = TextEdit::new("run @gr");
        let [Offer::Bot(bot), routine @ Offer::Routine(..)] = &s.mentions()[..] else { panic!("{:?}", s.mentions()) };
        assert_eq!(bot, "g");
        s.mention(routine);
        assert_eq!(s.composer.text, "run @Grocery list ");
    }

    #[test]
    fn sections_move_and_fold_and_pins_keep_their_order() {
        let mut s = sample();
        let section = |name: &str| prefs::Section { name: name.into(), ..Default::default() };
        s.prefs.sections = ["one", "two", "three"].map(section).into();
        s.move_section(2, 0);
        s.move_section(0, 9);
        s.fold(1);
        let now: Vec<_> = s.prefs.sections.iter().map(|s| (s.name.as_str(), s.closed)).collect();
        assert_eq!(now, [("three", false), ("one", true), ("two", false)]);
        s.prefs.pinned = vec!["a".into(), "g".into()];
        s.pin_at("g", Some("a"));
        s.pin_at("c", None);
        s.pin_at("c", Some("c"));
        assert_eq!(s.prefs.pinned, ["g", "a", "c"]);
        s.move_to("a", Some(1));
        assert_eq!((s.prefs.pinned.len(), s.prefs.sections[1].chats.as_slice()), (2, &["a".to_owned()][..]));
    }

    #[test]
    fn the_library_lists_a_bots_own_files() {
        let folder = std::env::temp_dir().join(format!("bots-files-{}", uuid::Uuid::new_v4()));
        for name in ["a.md", "sub/b.csv", ".secret", "node_modules/c.js"] {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        std::os::unix::fs::symlink("/etc/hosts", folder.join("link")).unwrap();
        let mut names: Vec<_> = files(&folder).into_iter().map(|f| f.name).collect();
        names.sort();
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(names, ["a.md", "b.csv"]);
    }

    #[test]
    fn the_first_bot_is_made_once() {
        let mut s = sample();
        s.sent.clear();
        (s.bots, s.open, s.form) = (vec![], None, None);
        s.make_first();
        assert!(s.sent.is_empty(), "the engine hasn't listed the bots yet");
        let models = std::mem::take(&mut s.models);
        s.set_bots(vec![]);
        assert!(s.sent.is_empty(), "there is no model yet");
        s.models = models;
        s.make_first();
        s.make_first();
        let made: Vec<_> = s.sent.iter().filter(|(method, path, _)| method == "POST" && path == "/v1/agents").collect();
        assert_eq!((made.len(), &made[0].2["name"], &made[0].2["provider"]), (1, &json!("Bot"), &json!("claude")));
        assert!(s.making());
        s.creating = None;
        s.not_made(anyhow::anyhow!("No"));
        assert!(!s.making() && s.notice.is_some());
        s.new_group();
        assert!(s.group.is_none());
        s.new_bot();
        assert!(matches!(s.sheet, Sheet::Bot(_)));
    }

    #[test]
    fn a_mark_lasts_until_the_chat_is_opened() {
        let mut s = sample();
        s.mark("g");
        assert_eq!(s.prefs.marked, ["g"]);
        s.show(Chat::Bot("g".into()));
        assert!(s.prefs.marked.is_empty());
    }

    #[test]
    fn a_new_bot_keeps_its_look_and_starts_limited() {
        let mut s = sample();
        s.new_bot();
        let Sheet::Bot(form) = &mut s.sheet else { panic!("no sheet") };
        assert_eq!(form.level, "workspace");
        form.look = crate::avatar::Look { style: 1, shape: 9, color: 8 };
        form.name = TextEdit::new("Boo");
        s.create_bot();
        let (_, path, body) = s.sent.last().unwrap();
        assert_eq!((path.as_str(), &body["avatarSeed"]), ("/v1/agents", &json!("bloub:plush:ghost:purple")));
        assert!(!body["initialMessage"].as_str().unwrap().is_empty(), "the engine needs one");
    }
}
