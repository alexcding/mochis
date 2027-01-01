//! Made-up states for snapshots and tests: `cargo run -- --snap out.png --scene chat`.
use crate::avatar::Look;
use crate::engine::Phase;
use crate::forms::{RoutineForm, Sheet};
use crate::prefs::Section;
use crate::state::{Chat, File, Making, Pane, Panel, State};
use serde_json::{Value, json};

type Scene = (&'static str, fn(&mut State));

pub const SCENES: &[Scene] = &[
    ("chat", chat),
    ("pictures", pictures),
    ("picture-large", |s| {
        pictures(s);
        let item = |id: &str, name: &str| crate::pictures::Item { name: name.into(), source: crate::pictures::Source::Attachment { id: id.into(), size: 0 }, size: [0, 0] };
        s.viewing = Some(crate::pictures::Viewing { items: vec![item("tall", "poster.png"), item("wide", "view.jpg"), item("coming", "map.png")], at: 1, whole: None, chat: Default::default() })
    }),
    ("waiting", waiting),
    ("question", |s| {
        chat(s);
        s.turns.insert("a".into(), "t1".into());
        s.prompts = read(json!([{"requestId": "p", "botId": "a", "questions": [branch()]}]))
    }),
    ("pick-any", |s| {
        chat(s);
        s.turns.insert("a".into(), "t1".into());
        s.prompts = read(json!([{"requestId": "p", "botId": "a", "questions": [
            {"id": "w", "question": "What should I keep an eye on?", "multiSelect": true, "options": [
                {"label": "New issues"}, {"label": "Failed builds"}, {"label": "Security notices"}, {"label": "What people say online"}]},
            branch(),
        ]}]));
        s.replies.entry(("\"p\"".into(), "w".into())).or_default().ticked = ["New issues", "Security notices"].map(str::to_owned).into()
    }),
    ("answered", |s| {
        chat(s);
        s.turns.insert("a".into(), "t1".into());
        s.doing.insert("a".into(), "Putting the plan together".into());
        s.page.messages.extend(read::<Vec<_>>(json!([
            {"id": "8", "author": "assistant", "itemType": "question_prompt", "text": "", "createdAt": ago(2), "questionPrompt": {
                "requestId": "p", "questions": [branch()], "resolution": {"status": "answered", "responses": {"q": {"status": "answered", "answers": ["release"]}}}}},
            {"id": "9", "author": "user", "text": "Check with @Grace before you push.", "createdAt": ago(1)},
        ])))
    }),
    ("not-answered", |s| {
        chat(s);
        s.page.messages.truncate(1);
        s.page.messages.extend(read::<Vec<_>>(json!([
            {"id": "8", "author": "assistant", "text": "I'll set that up. Your message stops just before the topic.", "createdAt": ago(4)},
            {"id": "9", "author": "assistant", "itemType": "question_prompt", "text": "Asked a question", "createdAt": ago(4), "questionPrompt": {
                "requestId": "p", "questions": [{"id": "q", "question": "Which topic should I follow for the summary I send you every weekday at 9:00 in the morning?", "options": []}],
                "resolution": {"status": "cancelled", "responses": {}}}},
            {"id": "10", "author": "assistant", "text": "The summary is ready to go. Tell me the topic and it starts tomorrow.", "createdAt": ago(3)}
        ])))
    }),
    ("styles", |s| {
        // Every style, each at something else.
        chat(s);
        let looks = ["plush:ghost:purple", "sticker:hexagon:amber", "matrix:pebble:green", "plush:squircle:ink", "sticker:circle:blue", "matrix:droplet:pink"];
        for (n, (bot, look)) in s.bots.iter_mut().zip(looks).enumerate() {
            bot.avatar_seed = format!("bloub:{look}");
            if n % 2 == 1 {
                s.turns.insert(bot.id.clone(), Default::default());
            }
        }
    }),
    ("group-members", |s| {
        group(s);
        s.inspector.set_open(true);
        s.panel = Panel::Members
    }),
    ("creating", |s| {
        chat(s);
        s.creating = Some(Making { name: "Scout".into(), look: Look { style: crate::avatar::MOCHI, shape: 0, color: 10 }, shown: true })
    }),
    ("mention", |s| {
        panel(s, Panel::Home);
        s.inspector.set_open(false);
        s.type_in("Ask @".into())
    }),
    ("group", group),
    ("unread", |s| {
        chat(s);
        s.new_from = Some("5".into())
    }),
    ("exchange", |s| {
        chat(s);
        s.expanded.insert("3".into());
    }),
    ("new-chat", |s| {
        chat(s);
        s.page.messages.clear()
    }),
    ("details", |s| panel(s, Panel::Home)),
    ("group-details", |s| {
        group(s);
        s.inspector.set_open(true)
    }),
    ("bot-settings", |s| {
        panel(s, Panel::Home);
        s.panel = Panel::Settings;
        if let Some(form) = &mut s.form {
            form.level = "workspace".into()
        }
    }),
    ("memory", |s| panel(s, Panel::Memory)),
    ("file-menu", |s| {
        panel(s, Panel::Memory);
        s.file_menu = Some(("/Users/me/Ada/costs.csv".into(), 900.0, 560.0))
    }),
    ("routine", |s| panel(s, Panel::Routine("r1".into()))),
    ("screen", |s| panel(s, Panel::Screen)),
    ("pinned", |s| {
        chat(s);
        s.prefs.pinned = ["a", "g", "c"].map(str::to_owned).into()
    }),
    ("menu", |s| {
        chat(s);
        (s.context, s.moving) = (Some((Chat::Bot("g".into()), 120.0, 190.0)), true)
    }),
    ("section-menu", |s| {
        chat(s);
        s.prefs.sections.push(Section { name: "Family".into(), ..Default::default() });
        s.section_menu = Some((Some(1), 90.0, 365.0))
    }),
    ("jump", |s| {
        chat(s);
        s.jump = Some(Default::default())
    }),
    ("jump-messages", |s| {
        chat(s);
        let hit = |bot: &str, id: &str, author: &str, text: &str, task: &str| json!({"agentId": bot, "taskId": task, "message": {"id": id, "author": author, "text": text, "createdAt": ago(90)}});
        s.jump = Some(crate::state::Jump {
            query: rune::TextEdit::new("release"),
            hits: read(json!([
                hit("a", "2", "assistant", "The release notes are ready, and I left out the two changes that were rolled back.", ""),
                hit("g", "x", "user", "Can you check what changed since the last release before Friday?", ""),
                hit("a", "y", "assistant", "Yes. The date in the release matches the page from this morning.", "t1"),
            ])),
            at: 1,
        })
    }),
    ("find", |s| {
        chat(s);
        s.find = Some(crate::find::Find { query: rune::TextEdit::new("the"), hits: vec!["5".into(), "2".into(), "1".into()], ..Default::default() });
        s.hit = Some("5".into())
    }),
    ("thread", thread),
    ("rules", |s| {
        chat(s);
        s.prefs.rules = read(json!([
            {"ask": true, "words": "git push"},
            {"ask": true, "kind": "folder", "words": "/Users/you/Taxes"},
            {"words": "cargo test", "bot": "a"},
            {"words": "npm run build && npm run check", "bot": "g", "only_in": "/Users/you/site"},
        ]));
        s.settings = Some(Pane::Permissions)
    }),
    ("new-rule", |s| {
        chat(s);
        s.settings = Some(Pane::Permissions);
        s.rule = Some(Default::default())
    }),
    ("call", |s| {
        chat(s);
        talk(s, Some("a".into()))
    }),
    ("dictation", |s| {
        chat(s);
        s.composer = rune::TextEdit::new("Ask Grace to move the review to Friday, and");
        talk(s, None)
    }),
    ("phone", |s| {
        chat(s);
        s.phones = crate::phone::sample();
        s.settings = Some(Pane::Phone)
    }),
    ("computer", |s| {
        chat(s);
        s.prefs.computer_use = true;
        s.computer.allowed = Some(crate::computer::Allowed { accessibility: true, screen: false });
        let app = |bundle: &str, uses, approved: bool| crate::computer::AppChoice { bundle: bundle.into(), uses, approved_at: approved.then(|| "2026-12-30T10:00:00Z".into()), ..Default::default() };
        s.computer.choices = crate::computer::Choices { strict: true, log: true, apps: vec![app("com.apple.Notes", 12, true), app("com.apple.finder", 3, true), app("com.apple.mail", 0, false)], ..Default::default() };
        s.settings = Some(Pane::Computer)
    }),
    ("macs", |s| {
        chat(s);
        s.macs = crate::macs::sample();
        s.settings = Some(Pane::Macs)
    }),
    ("macs-off", |s| {
        chat(s);
        s.settings = Some(Pane::Macs)
    }),
    ("macs-away", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.settings = Some(Pane::Macs)
    }),
    ("macs-moving", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.macs.moving = Some(crate::moving::sample());
        s.settings = Some(Pane::Macs)
    }),
    ("macs-offer", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.macs.migrating = Some(crate::migrate::sample());
        s.settings = Some(Pane::Macs)
    }),
    ("market-agents", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        s.market.open = Some(crate::market::Kind::Agents)
    }),
    ("market-agent", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        (s.market.open, s.market.picked) = (Some(crate::market::Kind::Agents), Some("research".into()))
    }),
    ("market-skill", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        (s.market.open, s.market.picked) = (Some(crate::market::Kind::Skills), Some("meeting-actions".into()));
        let first = s.bots[0].id.clone();
        (s.market.has, s.market.ticked) = (Some(vec![]), vec![first])
    }),
    ("market-app", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        (s.market.open, s.market.picked) = (Some(crate::market::Kind::Apps), Some("posthog".into()));
        s.market.keys = vec![("token".into(), rune::TextEdit::new(""))]
    }),
    ("market-own-app", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        s.market.open = Some(crate::market::Kind::Apps);
        let text = |t: &str| rune::TextEdit::new(t);
        s.market.custom = crate::market::Custom::App(crate::market::AppForm { local: true, name: text("Acme"), command: text("npx"), args: text("-y @acme/mcp"), pairs: vec![(text("ACME_KEY"), text("k1"))], ..Default::default() })
    }),
    ("market-own-skill", |s| {
        chat(s);
        s.market.catalog = Some(std::sync::Arc::new(crate::market::sample()));
        s.market.open = Some(crate::market::Kind::Skills);
        let first = s.bots[0].id.clone();
        s.market.custom = crate::market::Custom::Skill(crate::market::SkillForm { written: true, name: rune::TextEdit::new("Weekly notes"), ticked: vec![first], ..Default::default() })
    }),
    ("chat-away", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.macs.away = crate::ui::time::read("2026-12-29T10:42:00Z")
    }),
    ("chat-unsent", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.macs.away = crate::ui::time::read("2026-12-29T10:42:00Z");
        s.macs.outbox = crate::outbox::sample(s.open.clone().unwrap())
    }),
    ("general-away", |s| {
        chat(s);
        s.macs = crate::macs::sample_away();
        s.settings = Some(Pane::General)
    }),
    ("backup", |s| {
        chat(s);
        s.backup = crate::backup::sample();
        s.settings = Some(Pane::Backup)
    }),
    ("backup-off", |s| {
        chat(s);
        s.backup = crate::backup::sample();
        (s.backup.saved, s.backup.copies) = (Default::default(), s.backup.copies.split_off(2));
        s.backup.server = Some(crate::backup::Server { mac: "b".into(), name: "MacBook Air".into() });
        s.pick_backup(Some(s.backup.copies[0].file.clone()));
        s.settings = Some(Pane::Backup)
    }),
    ("new-bot", |s| {
        chat(s);
        s.new_bot();
        set_look(s)
    }),
    ("new-group", |s| {
        chat(s);
        s.new_group();
        s.add_member("a");
        s.add_member("g")
    }),
    ("group-settings", |s| {
        group(s);
        s.edit_channel("c")
    }),
    ("new-routine", |s| {
        panel(s, Panel::Home);
        s.sheet = Sheet::Routine(RoutineForm::new(None))
    }),
    ("settings", |s| {
        chat(s);
        s.settings = Some(Pane::General)
    }),
    ("tools", |s| {
        chat(s);
        s.tools = read(json!([{"id": "gemini-cli", "name": "Gemini", "command": "gemini", "args": ["--acp"]}]));
        s.found = read(json!([{"id": "goose", "name": "Goose", "command": "/opt/homebrew/bin/goose", "args": ["acp"]}]));
        s.models.extend(read::<Vec<crate::types::Model>>(json!([
            {"provider": "acp", "id": "gemini-cli/pro", "name": "Gemini/Gemini 3.5 Pro", "supportedReasoningEfforts": ["low", "high"]},
            {"provider": "acp", "id": "gemini-cli/flash", "name": "Gemini/Gemini 3.5 Flash"},
        ])));
        s.settings = Some(Pane::General);
        s.adding = Some(Default::default())
    }),
    ("settings-amiss", |s| {
        chat(s);
        s.permission = Some(rune_notify::Permission::Denied);
        if let Some(p) = s.providers.iter_mut().find(|p| p.id == "codex") {
            p.state = "missing".into()
        }
        s.settings = Some(Pane::General)
    }),
    ("theme-list", |s| {
        chat(s);
        s.settings = Some(Pane::General);
        s.menu = Some("theme".into())
    }),
    ("user-menu", |s| {
        chat(s);
        s.menu = Some("user-menu".into())
    }),
    ("folded", |s| {
        chat(s);
        s.prefs.sections[0].closed = true;
        s.prefs.hidden = vec!["t".into(), "d".into()];
        s.new_section(Some(1), None)
    }),
    ("quick", |s| {
        chat(s);
        s.attachments = read(json!([{"id": "f", "name": "Screen.png"}]));
        s.quick = rune::TextEdit::new("Why does this chart dip in March?");
        rune::scene_window(crate::quick_window())
    }),
    ("shortcuts", |s| {
        chat(s);
        s.settings = Some(Pane::Shortcuts)
    }),
    ("about", |s| {
        chat(s);
        s.settings = Some(Pane::About)
    }),
    ("no-bots", |s| {
        chat(s);
        (s.bots, s.channels, s.open) = (vec![], vec![], None)
    }),
    ("sign-in", |s| {
        chat(s);
        (s.bots, s.channels, s.open) = (vec![], vec![], None);
        s.providers.iter_mut().for_each(|p| p.state = "missing".into())
    }),
    ("starting", |s| s.phase = Phase::Starting),
    ("download", |s| s.phase = Phase::Downloading(122_000_000, 304_953_039)),
    ("away", |s| {
        s.macs = crate::macs::sample_away();
        s.phase = Phase::Away("It can't be reached. It has to be awake, with Mochis open, on the same network or on Tailscale".into())
    }),
    ("failed", |s| s.phase = Phase::Failed("The engine can't open its database.".into())),
];

/// A call with a bot, or a dictation, that has been on for a while.
fn talk(s: &mut State, bot: Option<String>) {
    let mut talk = crate::voice::Talk::new(0, bot, s.composer.text.clone());
    talk.now = crate::voice::Now::Speaking;
    talk.since = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(14));
    talk.levels = [2, 4, 3, 8, 15, 30, 42, 24, 50, 36, 17, 30, 11, 22, 6, 11, 4, 3, 6, 2, 1, 1].iter().map(|n| *n as f32 / 200.0).collect();
    s.talk = Some(talk);
    let line = |role: &str, text: &str| crate::types::VoiceLine { kind: "transcript".into(), role: role.into(), text: text.into(), last: true, ..Default::default() };
    s.voice_line(line("assistant", "The site is ready. Want me to read you the changelog?"))
}

fn branch() -> Value {
    json!({"id": "q", "question": "Which branch should this go to?", "options": [
        {"label": "main"}, {"label": "release", "description": "Ships today"}, {"label": "A branch of its own"}]})
}

/// The same face each time, so snapshots can be compared.
fn set_look(s: &mut State) {
    if let Some(form) = s.bot_form() {
        form.look = Look { style: crate::avatar::MOCHI, shape: 0, color: 10 }
    }
}

fn read<T: serde::de::DeserializeOwned>(v: Value) -> T {
    serde_json::from_value(v).expect("a valid sample")
}

/// A time some minutes ago.
fn ago(minutes: i64) -> String {
    (chrono::Utc::now() - chrono::Duration::minutes(minutes)).to_rfc3339()
}

/// A bot nobody is talking to: its id, name, look, last words, and how long ago they were.
fn other((id, name, look, preview, minutes): (&str, &str, &str, &str, i64)) -> Value {
    json!({"id": id, "name": name, "avatarSeed": format!("mochi:{look}"), "preview": preview, "updatedAt": ago(minutes),
        "provider": "claude", "model": "claude-haiku-5-5", "reasoningEffort": "low"})
}

pub fn chat(s: &mut State) {
    s.phase = Phase::Ready;
    s.user = "Alex Kim".into();
    s.prefs.sections = vec![
        Section { name: "Work".into(), chats: ["a", "g", "c", "l"].map(str::to_owned).into(), closed: false },
        Section { name: "Home".into(), chats: ["m", "o", "j"].map(str::to_owned).into(), closed: false },
    ];
    s.bots = read(json!([
        {"id": "a", "avatarSeed": "mochi:ichigo:purple", "name": "Ada", "provider": "claude", "model": "claude-opus-5-6", "reasoningEffort": "high",
         "description": "Plans the work and reviews what comes back", "title": "Planner", "updatedAt": ago(4), "preview": "Thursday still holds."},
        {"id": "g", "avatarSeed": "mochi:kinako:amber", "name": "Grace", "provider": "codex", "model": "gpt-6.3-astra", "reasoningEffort": "medium",
         "description": "Writes and tests the code", "updatedAt": ago(5), "preview": "All 42 tests pass"},
        {"id": "l", "avatarSeed": "mochi:yomogi:green", "name": "Linus", "provider": "claude", "model": "claude-haiku-5-5", "reasoningEffort": "low",
         "description": "Watches the build", "updatedAt": ago(95), "preview": "The build is green again."},
        other(("m", "Mira", "mitarashi:orange", "Two hotels fit the budget.", 1500)),
        other(("o", "Otto", "ramune:blue", "14 receipts in, one missing.", 1700)),
        other(("j", "June", "onigiri:pink", "Drafted a reply to the landlord.", 3100)),
        other(("t", "Theo", "dango:turquoise", "Three people fit the role.", 4600)),
    ]));
    s.channels = read(json!([
        {"id": "c", "name": "Website launch", "members": [{"agentId": "g"}, {"agentId": "o"}], "leadAgentId": "g", "unreadCount": 1,
         "instructions": "Ship the new site by Thursday.",
         "lastMessage": {"authorName": "Grace", "text": "The changelog is nearly done.", "at": ago(130)}},
        {"id": "d", "name": "Standup", "members": [{"agentId": "l"}], "leadAgentId": "l", "createdAt": ago(20000)},
    ]));
    s.models = read(json!([
        {"provider": "claude", "id": "claude-opus-5-6", "name": "Opus 5.6", "defaultReasoningEffort": "high",
         "supportedReasoningEfforts": ["low", "medium", "high", "max"]},
        {"provider": "claude", "id": "claude-haiku-5-5", "name": "Haiku 5.5", "defaultReasoningEffort": "low", "supportedReasoningEfforts": ["low"]},
        {"provider": "codex", "id": "gpt-6.3-astra", "name": "GPT-6.3-Astra", "defaultReasoningEffort": "low",
         "supportedReasoningEfforts": ["low", "medium", "high"]},
    ]));
    s.providers = read(json!([
        {"id": "claude", "state": "available", "displayName": "Claude"}, {"id": "codex", "state": "available", "displayName": "ChatGPT"},
    ]));
    s.usage = read(json!({"limits": [
        {"id": "claude", "primary": {"usedPercent": 16, "windowDurationMins": 300}, "secondary": {"usedPercent": 64, "windowDurationMins": 10080}},
        {"id": "codex", "primary": {"usedPercent": 18, "windowDurationMins": 10080}},
    ]}));
    s.unread.insert("l".into(), 2);
    s.turns.insert("g".into(), "t2".into());
    s.doing.insert("g".into(), "Running the test suite".into());
    s.show(Chat::Bot("a".into()));
    s.page = read(json!({"botId": "a", "messages": [
        {"id": "1", "author": "user", "text": "What came out of the design review?", "createdAt": ago(12)},
        {"id": "2", "author": "assistant", "itemType": "commentary", "text": "Everyone liked the new welcome screen."},
        {"id": "6", "author": "assistant", "itemType": "agentMessage",
         "text": "Most of the talk was about empty lists. Grace thinks the pictures don't match the rest of the app, and the others agreed. She'll try a plain version this week."},
        {"id": "7", "author": "user", "text": "Did the launch date come up?", "createdAt": ago(9)},
        {"id": "3", "author": "system", "itemType": "agent-exchange", "createdAt": ago(8),
         "text": "Is anything left to do before Thursday's launch?",
         "exchange": {"direction": "outgoing", "senderBotId": "a", "recipientBotIds": ["g"]}},
        {"id": "4", "author": "agent", "itemType": "agent-exchange", "createdAt": ago(5),
         "text": "Only the **changelog**. I'll finish it today.", "exchange": {"direction": "incoming", "senderBotId": "g", "recipientBotIds": ["a"]}},
        {"id": "5", "author": "assistant", "itemType": "agentMessage", "status": "completed", "createdAt": ago(4),
         "text": "It did, and I checked with Grace. Thursday still holds:\n\n- The site is **ready**\n- The changelog is due today",
         "reactions": [{"emoji": "👍"}]},
    ]}));
}

/// Pictures that came with messages, and a file that isn't one.
fn pictures(s: &mut State) {
    chat(s);
    s.page.messages.extend(read::<Vec<_>>(json!([
        {"id": "p1", "author": "user", "text": "Here is the view from the hotel.", "createdAt": ago(3),
         "attachments": [{"id": "wide", "name": "view.jpg", "mimeType": "image/jpeg", "previewKind": "image"}]},
        {"id": "p2", "author": "assistant", "itemType": "agentMessage", "status": "completed", "createdAt": ago(2),
         "text": "Lovely. I made a poster from it, and put the booking in a PDF.",
         "attachments": [
            {"id": "tall", "name": "poster.png", "mimeType": "image/png", "previewKind": "image", "width": 1000, "height": 1500},
            {"id": "pdf", "name": "booking.pdf", "mimeType": "application/pdf", "previewKind": "pdf"},
            {"id": "coming", "name": "map.png", "mimeType": "image/png", "previewKind": "image", "width": 800, "height": 400}]},
    ])));
    s.pictures.put("wide", sky(1600, 1000));
    // Its preview is smaller than the picture, as the engine's are.
    s.pictures.put("tall", sky(400, 600));
}

/// A made-up picture: a sky going from blue to orange, with a dark hill.
pub fn sky(width: u32, height: u32) -> rune::Pixels {
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let t = y as f32 / height as f32;
        for x in 0..width {
            let hill = height as f32 * (0.75 - 0.08 * (x as f32 / width as f32 * 6.0).sin());
            let [r, g, b] = if (y as f32) > hill { [40.0, 60.0, 50.0] } else { [70.0 + 185.0 * t, 120.0 + 60.0 * t, 220.0 - 150.0 * t] };
            rgba.extend([r as u8, g as u8, b as u8, 255])
        }
    }
    rune::Pixels::from_rgba(width, height, rgba)
}

/// A thread open beside the chat.
fn thread(s: &mut State) {
    chat(s);
    let source = s.page.messages.iter().rev().find(|m| m.author == "assistant" && m.exchange.is_none() && !m.text.is_empty()).map(|m| m.id.clone()).unwrap_or_default();
    s.threads = vec![crate::threads::Thread {
        id: "t1".into(),
        source,
        messages: read(json!([
            {"id": "t-1", "author": "user", "text": "Is the date still right?"},
            {"id": "t-2", "author": "assistant", "text": "Yes. It matches the page from this morning.", "itemType": "agentMessage"},
        ])),
        ..Default::default()
    }];
    s.open_thread("t1")
}

fn waiting(s: &mut State) {
    chat(s);
    s.turns.insert("a".into(), "t1".into());
    s.approvals = read(json!([{"requestId": 1, "botId": "a", "kind": "command", "command": "git push origin parser-fix", "cwd": "/Users/me/project"}]));
    s.prompts = read(json!([{"requestId": "p", "botId": "a", "questions": [
        {"id": "q", "question": "Which branch should this go to?", "options": [{"label": "main"}, {"label": "release", "description": "Ships today"}]}
    ]}]));
    s.takeovers = read(json!([{"requestId": "t", "botId": "a", "tabId": "x"}]));
    s.queue = read(json!([{"id": "q1", "text": "Then write the changelog", "status": "queued"}]));
    s.composer = rune::TextEdit::new("Hold off on the push for now");
}

fn group(s: &mut State) {
    chat(s);
    s.show(Chat::Channel("c".into()));
    s.channel = read(json!({
        "channel": {"id": "c", "name": "Website launch", "members": [{"agentId": "g"}, {"agentId": "o"}], "leadAgentId": "g"},
        "messages": [
            {"id": "1", "sequence": 1, "author": {"kind": "member", "id": "me", "name": "You"},
             "message": {"id": "1", "author": "user", "text": "What's left before we ship?", "createdAt": ago(130)}},
            {"id": "2", "sequence": 2, "author": {"kind": "agent", "id": "g", "name": "Grace"},
             "message": {"id": "2", "turnId": "t", "author": "assistant", "itemType": "commentary", "text": "Only the changelog. It's nearly done.", "createdAt": ago(130)}},
            {"id": "3", "sequence": 3, "author": {"kind": "agent", "id": "g", "name": "Grace"},
             "message": {"id": "3", "turnId": "t", "author": "assistant", "text": "Only the changelog. It's nearly done.", "createdAt": ago(130)}},
        ],
        "tasks": [{"id": "k", "ownerAgentId": "o", "state": "running"}],
    }));
}

fn panel(s: &mut State, panel: Panel) {
    chat(s);
    s.inspector.set_open(true);
    s.panel = panel;
    s.edit_bot("a");
    s.memories = read(json!([
        {"id": "m1", "text": "The team ships on Thursdays.", "origin": "manual"},
        {"id": "m2", "text": "Run `cargo test` before asking for a review.", "origin": "agent"},
    ]));
    s.routines = read(json!([
        {"id": "r1", "name": "Morning summary", "instruction": "Summarise what changed since yesterday.", "active": true,
         "trigger": {"schedule": {"kind": "weekdays", "time": "09:00"}}},
        {"id": "r2", "name": "Dependency check", "instruction": "Look for security updates.", "active": false,
         "trigger": {"schedule": {"kind": "weekly", "weekday": 1, "time": "08:30"}}},
    ]));
    let file = |name: &str, minutes: i64| File {
        name: name.into(),
        path: format!("/Users/me/Ada/{name}").into(),
        changed: chrono::Utc::now().timestamp() - minutes * 60,
    };
    s.files = vec![file("launch-plan.md", 25), file("costs.csv", 300), file("welcome.png", 1500), file("review.pdf", 9000), file("checklist.html", 20200)];
    s.prefs.starred = vec!["/Users/me/Ada/review.pdf".into()];
    s.browser = read(json!({"tabs": [
        {"id": "x", "title": "Release notes", "url": "https://example.com/notes", "ownerBotId": "a"},
        {"id": "y", "title": "CI dashboard", "url": "https://example.com/ci", "ownerBotId": "l"},
    ], "activeTabId": "x"}));
}
