//! One conversation: a bot's own chat, or a group several bots share.
use super::theme::{self, title};
use super::{BAR, DOWN, REPLY, SCREEN, SEND, STOP, avatar, bar, icon_button, bare, inside, label, look, notice, round, time};
use crate::forms::INTRODUCTION;
use crate::state::{Chat, Offer, Panel, Reply, State, Typed};
use crate::types::*;
use rune::{Color, El, ScrollSpec, col, el, row};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Markdown, MarkdownStyle, Menu, MenuItem, Placement, TextArea, TextInput, glyphs};

/// The widest the chat gets, and a bubble in it.
const COLUMN: f32 = 800.0;
const BUBBLE: f32 = theme::WIDEST;
const ROUND: f32 = super::theme::BUBBLE;
/// The room for a face beside the bubbles of a group.
const FACE: f32 = 30.0;
/// A quiet spell this long, in minutes, gets the time above what follows.
const PAUSE: i64 = 60;

/// Things to ask a new bot for: a name, and the words it puts in the composer.
const STARTERS: [(&str, &str); 3] = [
    ("Morning briefing", "Every weekday at 9:00, tell me what changed in the news about "),
    ("Research a topic", "Research this for me and give me a short summary with links: "),
    ("Review a project", "Read the project in this folder and tell me what it does and what you would fix first: "),
];

/// Who a line of the chat belongs to. Lines from the same side sit close together.
#[derive(PartialEq)]
enum Side {
    User,
    Bot(String),
    /// A question, which stands apart from the bubbles around it.
    Card,
    Event,
}

/// Lines of chat, spaced by who wrote them and with the time after each pause.
#[derive(Default)]
struct Lines {
    all: Vec<El>,
    side: Option<Side>,
    last: Option<chrono::DateTime<chrono::Local>>,
}

impl Lines {
    /// Whether this line starts a new run.
    fn starts(&mut self, side: Side, stamp: &str, k: &Kit) -> bool {
        if let Some(at) = time::read(stamp) {
            if self.last.is_none_or(|last| (at - last).num_minutes() >= PAUSE) {
                let words = label(time::full(at), theme::tiny(k), k.c.text_muted);
                self.all.push(row().key(format!("time-{stamp}")).w_full().pt(if self.all.is_empty() { 14.0 } else { 21.0 }).pb(14.0).justify_center().child(words));
                self.side = None;
            }
            self.last = Some(at)
        }
        let new = self.side.as_ref() != Some(&side);
        if new && self.side.is_some() {
            let close = side == Side::Card || self.side == Some(Side::Card);
            self.all.push(row().h(if close { 4.0 } else { 8.0 }))
        }
        self.side = Some(side);
        new
    }
}

pub fn bot(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(bot) = s.open_bot() else { return col() };
    let mut lines = Lines::default();
    if s.page.page_info.has_older {
        lines.all.push(
            row().w_full().py(8.0).center().child(
                Button::new("Show Earlier Messages").variant(ButtonVariant::GhostMuted).on_press(State::load_older).build(k).key("older"),
            ),
        )
    }
    // The engine's own first message, and the reset that makes a new bot's limits hold.
    let setup = |m: &&Message| m.item_type != "context-reset" && !(m.author == "user" && m.text == INTRODUCTION);
    let shown: Vec<&Message> = s.page.messages.iter().filter(setup).collect();
    let mut rest = shown.as_slice();
    while let Some(m) = rest.first() {
        // Talk between bots folds into one line.
        let run = rest.iter().take_while(|m| m.exchange.is_some()).count();
        if run > 0 {
            between_bots(s, k, &rest[..run], &mut lines);
        } else {
            if s.new_from.as_ref() == Some(&m.id) {
                lines.all.push(unread(k));
                lines.side = None
            }
            message(s, k, m, None, rest.get(1).is_some_and(|next| goes_on(m, next)), &mut lines, layer);
        }
        rest = &rest[run.max(1)..];
    }
    let running = s.turns.contains_key(&bot.id);
    if s.page.messages.is_empty() && s.page.bot_id.is_empty() && s.link.is_some() {
        lines = Lines::default()
    } else if !shown.iter().any(|m| m.author == "user") && !running && !s.waits(&bot.id) && s.open.as_ref().is_none_or(|c| s.macs.outbox.of(c).next().is_none()) {
        lines.all.push(starters(s, k, bot))
    }
    if running && !s.waits(&bot.id) {
        lines.all.push(working(s, k, &bot.id, None))
    }
    lines.all.extend(waiting(s, k, &bot.id));
    unsent(s, k, &mut lines);
    let hint = if s.is_moving() {
        "The bots are moving between your Macs".into()
    } else if s.macs.away.is_some() {
        later(s, &bot.name)
    } else if s.prompts.iter().any(|p| p.bot_id == bot.id) {
        "Type your answer, or talk about something else".into()
    } else if s.ready() {
        format!("Message {}", bot.name)
    } else { format!("Getting {} ready", bot.name) };
    frame(s, k, lines.all, composer(s, k, &hint))
}

/// The chat of a bot that is still being made.
pub fn creating(s: &State, k: &Kit) -> El {
    let Some(making) = &s.creating else { return col() };
    let who = pill(k).child(s.faces.draw("new", making.look, 22.0, crate::avatar::Mood::Think, k.dark)).child(label(&making.name, k.ty.ui_medium, k.c.text_base).truncate().min_w(0.0));
    let bar = bar().pin(Some(0.0), Some(0.0), Some(0.0), None).justify_center().child(who);
    let box_ = row().w_full().h(46.0).px(16.0).center_y().radius(22.0).fill(k.c.surface_raised).border(0.5, k.c.border_base);
    let box_ = box_.child(label(format!("Getting {} ready", making.name), k.ty.body, k.c.text_faint));
    let foot = row().w_full().justify_center().child(col().w_full().max_w(COLUMN).px(16.0).pb(16.0).child(box_));
    col().key("chat-creating").w_full().h_full().child(col().grow(1.0)).child(foot).child(bar)
}

/// The name that floats over the top of a chat.
fn pill(k: &Kit) -> El {
    row()
        .h(40.0)
        .max_w(260.0)
        .pl(9.0)
        .pr(14.5)
        .gap(9.0)
        .center_y()
        .radius(20.0)
        .continuous_corners()
        .fill(k.c.surface_raised)
        .border(0.5, k.c.border_muted)
        .shadow(2.0, 10.0, Color::BLACK.alpha(0.08))
}

pub fn channel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let page = &s.channel;
    let mut lines = Lines::default();
    // A bot's last remark is sent again as its result.
    let again = |i: usize, m: &ChannelMessage| {
        page.messages[i + 1..].iter().any(|later| {
            later.author.id == m.author.id && later.message.turn_id == m.message.turn_id && later.message.text == m.message.text
        })
    };
    let shown: Vec<_> = page.messages.iter().enumerate().filter(|(i, m)| !m.superseded && !again(*i, m)).map(|(_, m)| m).collect();
    for (i, m) in shown.iter().enumerate() {
        let more = shown.get(i + 1).is_some_and(|next| next.author.id == m.author.id && goes_on(&m.message, &next.message));
        message(s, k, &m.message, Some(&m.author), more, &mut lines, layer)
    }
    let id = page.channel.id.clone();
    for task in page.tasks.iter().filter(|t| !["completed", "cancelled", "failed", "stopped"].contains(&t.state.as_str())) {
        let (channel, task_id) = (id.clone(), task.id.clone());
        let stop = Button::new("Stop").variant(ButtonVariant::GhostMuted).control_size(rune_kit::ControlSize::Small).on_press(
            move |s: &mut State| s.command(&channel, serde_json::json!({"type": "stop", "taskId": task_id, "recipientAgentId": null})),
        );
        lines.all.push(working(s, k, &task.owner_agent_id, Some(stop.build(k))).key(format!("task-{}", task.id)))
    }
    for member in &page.channel.members {
        lines.all.extend(waiting(s, k, &member.agent_id))
    }
    unsent(s, k, &mut lines);
    let hint = if s.is_moving() {
        "The bots are moving between your Macs".into()
    } else if s.macs.away.is_some() {
        later(s, &page.channel.name)
    } else if s.ready() {
        format!("Message {}", page.channel.name)
    } else {
        "Getting your bots ready".into()
    };
    frame(s, k, lines.all, composer(s, k, &hint))
}

fn column() -> El {
    col().w_full().max_w(COLUMN).px(24.0)
}

/// What floats over the top of the chat: who this is, and a way to see its screen.
fn header(s: &State, k: &Kit) -> El {
    let bar = bar().pin(Some(0.0), Some(0.0), Some(0.0), None).justify_center().gradient(k.c.bg_base, k.c.bg_base.alpha(0.0));
    let Some(chat) = &s.open else { return bar };
    // A group's bots are named under it.
    let members = match chat {
        Chat::Channel(id) => s.channel(id).map(|c| c.members.as_slice()).unwrap_or_default(),
        Chat::Bot(_) => &[],
    };
    let chip = |words: String| row().px(5.0).h(18.5).center_y().radius(5.0).fill(k.c.layer_01).border(0.5, k.c.border_muted).child(label(words, theme::tiny(k), k.c.text_muted));
    let more = members.len().saturating_sub(3);
    let names = members.iter().take(3).map(|m| chip(s.name(&m.agent_id))).chain((more > 0).then(|| chip(format!("+{more}"))));
    let words = col().min_w(0.0).gap(2.0).child(label(s.title(chat), k.ty.ui_medium, k.c.text_base).truncate().min_w(0.0)).children((!members.is_empty()).then(|| row().gap(4.0).children(names)));
    let pill = if members.is_empty() { pill(k) } else { pill(k).h(55.5).max_w(340.0).radius(27.75).mt(14.0) };
    let who = pill
        .key("chat-title")
        .hover_fill(k.c.layer_02)
        .role("button")
        .label(format!("{}, details", s.title(chat)))
        .help("Details")
        .focusable(true)
        .on_press(State::toggle_details)
        .child(super::face_on(s, k, chat, if members.is_empty() { 22.0 } else { 24.0 }, k.c.surface_raised))
        .child(words);
    if s.find.is_some() {
        // The two don't fit side by side in a narrow chat.
        let bar = if s.inspector.is_open() { bar } else { bar.child(who) };
        return bar.children(find(s, k));
    }
    let bar = bar.child(who);
    let Chat::Bot(id) = chat else { return bar };
    if s.inspector.is_open() {
        return bar;
    }
    let busy = s.turns.contains_key(id) && s.browser.tabs.iter().any(|t| t.owner_bot_id == *id);
    if !busy {
        return bar;
    }
    let ink = look(s, id).color(k.dark).unwrap_or(k.c.text_base);
    let screen = round(&SCREEN, "Using its browser", |s: &mut State| s.show_panel(Panel::Home), k).key("screen");
    bar.child(screen.color(ink).pin(None, Some(12.0), Some(13.0), None))
}

/// The search in this chat.
fn find(s: &State, k: &Kit) -> Option<El> {
    let find = s.find.as_ref()?;
    let short = find.query.text.trim().chars().count() < 2;
    let count = match find.hits.len() {
        _ if short || find.busy => String::new(),
        0 => "None".into(),
        all => format!("{} of {all}", find.at + 1),
    };
    let none = find.hits.is_empty();
    let step = |icon, title: &str, older: bool| {
        IconButton::new(icon)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(rune_kit::ControlSize::Small)
            .label(title)
            .help(title)
            .disabled(none)
            .on_press(move |s: &mut State, tx: &mut rune::Tx| s.step_find(older, tx))
            .build(k)
    };
    let field = TextInput::new(&find.query)
        .plain()
        .label("Find in chat")
        .placeholder("Find in chat")
        .width(None)
        .on_edit_opt(|s: &mut State| s.find.as_mut().map(|f| &mut f.query))
        .on_change(|s: &mut State, tx| s.search_here(tx))
        .on_submit(|s: &mut State, tx| s.step_find(true, tx))
        .on_key_preview(|s: &mut State, event, _| {
            let leaves = event.key == rune::Key::Escape;
            if leaves {
                s.stop_find()
            }
            leaves
        })
        .build(&bare(k, k.ty.ui))
        .key("find-text");
    let close = IconButton::new(&glyphs::CLOSE).variant(IconButtonVariant::GhostMuted).control_size(rune_kit::ControlSize::Small).label("Close").on_press(State::stop_find);
    Some(
        row()
            .key("find")
            .pin(None, Some(12.0), Some(12.0), None)
            .w(300.0)
            .h(36.0)
            .pl(13.0)
            .pr(6.0)
            .gap(4.0)
            .center_y()
            .radius(18.0)
            .fill(k.c.surface_raised)
            .border(0.5, k.c.border_muted)
            .shadow(2.0, 10.0, Color::BLACK.alpha(0.08))
            .child(rune::icon(&glyphs::SEARCH, 15.0).color(k.c.icon_muted))
            .child(col().grow(1.0).min_w(0.0).child(field))
            .child(label(count, k.ty.small, k.c.text_faint))
            .child(step(&glyphs::CHEVRON_UP, "Older", true).key("find-older"))
            .child(step(&glyphs::CHEVRON_DOWN, "Newer", false).key("find-newer"))
            .child(close.build(k).key("find-close")),
    )
}

fn frame(s: &State, k: &Kit, lines: Vec<El>, composer: El) -> El {
    let key = format!("list-{}", s.open.as_ref().map_or("", Chat::id));
    // It follows its end, but not while a picture covers it: rune then takes it back to its end, wherever it was.
    let list = col().key(key.clone()).w_full().grow(1.0).min_h(0.0).items_center().scroll(ScrollSpec { stick_bottom: s.viewing.is_none() })
        .on_scroll_tail_gap(80.0, |s: &mut State, away| s.away = away);
    let down = move |_: &mut State, tx: &mut rune::Tx| tx.scroll_to(key.clone(), 0.0, f32::MAX);
    let latest = s.away.then(|| {
        let button = round(&DOWN, "Latest messages", down, k).key("latest").shadow(2.0, 10.0, Color::BLACK.alpha(0.08));
        row().pin(Some(0.0), Some(-48.0), Some(0.0), None).justify_center().child(button)
    });
    col()
        .key("chat")
        .w_full()
        .h_full()
        .on_drop_files(|s: &mut State, files, _| s.attach(files.to_vec()))
        .children(super::away(s, k).map(|n| n.mt(BAR)))
        .children(notice(s, k).map(|n| if s.macs.away.is_some() { n } else { n.mt(BAR) }))
        .child(list.child(column().pt(if s.notice.is_some() { 8.0 } else if matches!(s.open, Some(Chat::Channel(_))) { BAR + 20.0 } else { BAR + 8.0 }).pb(52.0).gap(4.0).children(lines)))
        .child(row().w_full().justify_center().child(col().w_full().max_w(COLUMN).px(16.0).pb(16.0).children(latest).child(composer)))
        .child(header(s, k))
}

/// Whether a message goes on from the one before it, so their bubbles join.
fn goes_on(a: &Message, b: &Message) -> bool {
    let talk = |m: &Message| m.exchange.is_none() && m.question_prompt.is_none() && m.author != "system" && !m.item_type.starts_with("routine-") && !m.text.is_empty();
    let near = match (time::read(&a.created_at), time::read(&b.created_at)) {
        (Some(a), Some(b)) => (b - a).num_minutes() < PAUSE,
        _ => true,
    };
    a.author == b.author && talk(a) && talk(b) && a.reactions.is_empty() && near
}

/// What a new bot's chat shows until the user has asked for something.
fn starters(s: &State, k: &Kit, bot: &Bot) -> El {
    let ideas = STARTERS.iter().enumerate().map(|(i, (title, words))| {
        Button::new(*title).on_press(move |s: &mut State| s.type_in((*words).into())).build(k).key(format!("starter-{i}"))
    });
    col()
        .key("starters")
        .w_full()
        .py(48.0)
        .gap(10.0)
        .items_center()
        .child(avatar(s, k, &bot.id, 76.0))
        .child(label(format!("What should {} do?", bot.name), title(), k.c.text_base))
        .child(
            label("Give it one job, and say how you like it done. It remembers.", k.ty.ui, k.c.text_muted)
                .wrap()
                .max_w(400.0)
                .align(rune::Align::Center),
        )
        .child(row().flex_wrap().justify_center().gap(8.0).pt(6.0).children(ideas))
}

/// A bot at work, and something to do about it.
fn working(s: &State, k: &Kit, id: &str, action: Option<El>) -> El {
    super::working(s, k, id, s.doing.get(id).map_or("Thinking it through", String::as_str)).children(action)
}

pub fn markdown(source: &str, key: String, k: &Kit) -> El {
    let quiet = if k.dark { 0.07 } else { 0.035 };
    let style = MarkdownStyle::from_kit(k).list(20.0, 8.0).paragraph_margin(0.0, 10.0).inline_code_font(0.94, 400.0).inline_code_bg(k.c.text_base.alpha(quiet)).inline_code_text(k.c.text_muted).inline_code_pad(4.0);
    Markdown::new(source)
        .key(key)
        .selectable(true)
        .on_link_tx(super::open_link)
        .style(style)
        .build(k)
}

/// The user's bubbles: the bot's own color, or black.
pub fn own_colors(s: &State, k: &Kit) -> (Color, Color) {
    match &s.open {
        Some(Chat::Bot(id)) => bot_colors(s, k, id),
        _ => plain(k),
    }
}

/// What the user's bubbles are without a color.
fn plain(k: &Kit) -> (Color, Color) {
    if k.dark { (rune::hex("#404040").unwrap_or(k.c.layer_04), k.c.text_base) } else { (k.c.text_base, k.c.bg_base) }
}

/// A bot's color, and white, which reads on it.
fn bot_colors(s: &State, k: &Kit, id: &str) -> (Color, Color) {
    match look(s, id).deep() {
        Some(tint) => (tint, Color::WHITE),
        None => plain(k),
    }
}

/// The line above what arrived since the user last looked.
fn unread(k: &Kit) -> El {
    let rule = || el().h(1.0).grow(1.0).fill(k.c.text_accent.alpha(0.25));
    row().key("unread").w_full().py(18.0).gap(9.0).center_y().child(rule()).child(label("Unread", k.ty.small, k.c.text_accent)).child(rule())
}

/// One message. In a group, `author` says who wrote it. `more` is whether the next one goes on from it.
fn message(s: &State, k: &Kit, m: &Message, author: Option<&Author>, more: bool, lines: &mut Lines, layer: &mut Vec<El>) {
    let key = format!("m-{}", m.id);
    let event = if let Some(event) = m.item_type.strip_prefix("routine-event:") {
        let what = event.split(':').next().unwrap_or("changed");
        Some(format!("{} routine: {}", capital(what), m.text))
    } else if m.item_type.starts_with("routine-run-event") {
        Some(format!("Ran routine: {}", m.text))
    } else {
        (m.author == "system").then(|| m.text.clone())
    };
    if let Some(prompt) = &m.question_prompt {
        let bot = author.map_or(s.page.bot_id.as_str(), |a| a.id.as_str());
        if let Some(card) = asked(s, k, key, bot, prompt) {
            lines.starts(Side::Card, &m.created_at, k);
            let card = theme::room().child(card);
            lines.all.push(if author.is_some() { row().w_full().pl(FACE).child(card) } else { card })
        }
        return;
    }
    if let Some(words) = event {
        lines.starts(Side::Event, &m.created_at, k);
        return lines.all.push(line(k, key, &words));
    }
    let quoted = (!m.reply_to_message_id.is_empty()).then(|| quote(s, k, &m.reply_to_message_id)).flatten();
    if m.author == "user" {
        let new = lines.starts(Side::User, &m.created_at, k);
        let (fill, ink) = own_colors(s, k);
        let mut out = col().key(key).w_full().items_end().gap(3.0).children(quoted);
        out = out.children(attachments(s, k, m, true));
        if !m.text.is_empty() {
            let words = found(s, k, m, theme::mine(k, fill)).corners([ROUND, joint(!new), joint(more), ROUND]).child(said(s, k, &m.text, ink));
            out = out.child(theme::room().justify_end().child(words))
        }
        return lines.all.push(out);
    }
    let id = author.map_or_else(|| s.page.bot_id.clone(), |a| a.id.clone());
    let new = lines.starts(Side::Bot(id.clone()), &m.created_at, k);
    let words = markdown(&m.text, format!("md-{}", m.id), k);
    let mut out = col().w_full().min_w(0.0).gap(3.0).children(quoted);
    if let Some(author) = author.filter(|_| new) {
        out = out.child(row().pl(12.0).child(label(&author.name, k.ty.small, k.c.text_muted)))
    }
    if !m.text.is_empty() {
        let mut line = theme::room().key("line").gap(6.0).items_end().hover_group().child(found(s, k, m, theme::theirs(k)).corners([joint(!new), ROUND, ROUND, joint(more)]).child(words));
        if m.status != "streaming" {
            let busy = s.menu.as_deref().is_some_and(|menu| menu == format!("more-{}", m.id) || menu == format!("react-{}", m.id));
            let all = actions(s, k, m, &id, author.is_none(), layer);
            line = line.child(if busy { all } else { all.group_opacity(0.0, 1.0) })
        }
        out = out.child(line)
    }
    out = out.children(attachments(s, k, m, false));
    if !m.reactions.is_empty() {
        let all: Vec<&str> = m.reactions.iter().map(|r| r.emoji.as_str()).collect();
        out = out.child(row().pl(8.0).child(label(all.join(" "), k.ty.small, k.c.text_base)))
    }
    if let Some(thread) = s.threads.iter().find(|t| t.source == m.id && author.is_none()) {
        let (open, words) = (thread.id.clone(), if thread.running { "Answering in the thread".into() } else { super::thread::count(thread.replies()) });
        out = out.child(
            row().key("replies-line").pl(6.0).child(
                row()
                    .key("replies")
                    .px(8.0)
                    .py(3.0)
                    .gap(6.0)
                    .center_y()
                    .radius(10.0)
                    .hover_fill(k.c.hover)
                    .role("button")
                    .label(format!("{words}, open the thread"))
                    .focusable(true)
                    .on_press(move |s: &mut State| s.open_thread(&open))
                    .child(rune::icon(&super::THREAD, 15.0).color(k.c.text_accent))
                    .child(label(words, k.ty.small, k.c.text_accent)),
            ),
        )
    }
    if m.status == "failed" {
        let turn = m.turn_id.clone();
        out = out.child(
            row()
                .pl(12.0)
                .gap(8.0)
                .center_y()
                .child(label("This reply stopped early.", k.ty.small, k.c.danger.fg))
                .child(Button::new("Try Again").on_press(move |s: &mut State| s.retry(turn.clone())).build(k)),
        )
    }
    // In a group, the face sits beside the last bubble of a run.
    lines.all.push(match author {
        Some(_) => {
            let face = if more { row() } else { avatar(s, k, &id, 20.0).mb(8.0) };
            row().key(key).w_full().items_end().child(row().w(FACE).child(face)).child(out.grow(1.0))
        }
        None => out.key(key),
    })
}

fn later(s: &State, name: &str) -> String {
    format!("Message {name} for when {} is back", s.their_mac())
}

/// The messages that are still on this Mac, and what the user can do about them.
fn unsent(s: &State, k: &Kit, lines: &mut Lines) {
    let Some(chat) = &s.open else { return };
    let (fill, ink) = own_colors(s, k);
    for one in s.macs.outbox.of(chat) {
        lines.starts(Side::User, &one.at.to_rfc3339(), k);
        let words = theme::mine(k, fill).corners([ROUND; 4]).opacity(0.6).child(said(s, k, &one.text, ink));
        let words = (!one.text.is_empty()).then(|| theme::room().justify_end().child(words));
        let files = (!one.files.is_empty()).then(|| row().flex_wrap().justify_end().gap(6.0).opacity(0.6).children(one.files.iter().map(|(_, name)| chip(k, name))));
        let button = |title: &str, act: fn(&mut State, &str)| {
            let id = one.id.clone();
            Button::new(title).variant(ButtonVariant::GhostMuted).control_size(rune_kit::ControlSize::Small).on_press(move |s: &mut State| act(s, &id)).build(k)
        };
        let mut foot = row().gap(4.0).center_y();
        if s.macs.outbox.is_sending(&one.id) {
            foot = foot.child(label("Sending", k.ty.small, k.c.text_muted))
        } else {
            let (why, color) = match &one.fault {
                Some(why) => (format!("Not sent. {why}."), k.c.danger.fg),
                None => (format!("Waiting for {}", s.their_mac()), k.c.text_muted),
            };
            foot = foot
                .child(label(why, k.ty.small, color).wrap().min_w(0.0))
                .children(one.fault.is_some().then(|| button("Send Again", State::send_again).key("again")))
                .child(button("Edit", State::edit_unsent).key("edit"))
                .child(button("Remove", |s, id| _ = s.remove_unsent(id)).key("remove"))
        }
        lines.all.push(col().key(format!("unsent-{}", one.id)).w_full().items_end().gap(4.0).children(files).children(words).child(foot))
    }
}

/// Marks the bubble that a search is on.
fn found(s: &State, k: &Kit, m: &Message, bubble: El) -> El {
    if s.hit.as_ref() == Some(&m.id) { bubble.border(2.0, k.c.text_accent) } else { bubble }
}

/// The user's words. A bot that is named with @ shows as its face and name.
pub fn said(s: &State, k: &Kit, text: &str, ink: Color) -> El {
    let (mut words, mut marks, mut faces) = (String::new(), vec![], vec![]);
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        words.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        // The longest name that fits, so "@Ada Two" isn't taken for "@Ada".
        let named = |b: &&Bot| !b.name.is_empty() && rest.starts_with(&b.name) && !rest[b.name.len()..].starts_with(char::is_alphanumeric);
        match s.bots.iter().filter(named).max_by_key(|b| b.name.len()) {
            Some(bot) => {
                faces.push((words.len(), bot.id.clone()));
                marks.push(rune::Span::new(words.len(), words.len() + bot.name.len()).bold());
                words.push_str(&bot.name);
                rest = &rest[bot.name.len()..]
            }
            None => words.push('@'),
        }
    }
    words.push_str(rest);
    let mut out = label(words, k.ty.body, ink).wrap().selectable(true).spans(marks);
    for (at, id) in faces {
        let slot = rune::InlineBox::new(22.0, 18.0).align(rune::InlineAlign::TextCenter).keep_with_next(true);
        out = out.inline(at, slot, avatar(s, k, &id, 18.0))
    }
    out
}

/// A bubble's corner on the side it shares with its neighbors.
fn joint(joined: bool) -> f32 {
    if joined { 6.0 } else { ROUND }
}

/// The start of the message this one answers.
fn quote(s: &State, k: &Kit, id: &str) -> Option<El> {
    let in_group = s.channel.messages.iter().find(|m| m.id == id || m.message.id == id).map(|m| &m.message.text);
    let text = s.page.messages.iter().find(|m| m.id == id).map(|m| &m.text).or(in_group)?;
    Some(row().max_w(BUBBLE).px(12.0).child(label(format!("↩ {}", super::first_line(text)), k.ty.small, k.c.text_faint).truncate()))
}

const REACTIONS: [&str; 6] = ["👍", "❤️", "😂", "🎉", "👀", "🙏"];

/// What a reply offers while the pointer is over it.
fn actions(s: &State, k: &Kit, m: &Message, author: &str, can_react: bool, layer: &mut Vec<El>) -> El {
    let small = |button: IconButton| button.variant(IconButtonVariant::GhostMuted).control_size(rune_kit::ControlSize::Small).build(k);
    let popup = |key: String, icon, title: &str| {
        let toggled = key.clone();
        Menu::new(key.clone())
            .trigger(small(IconButton::new(icon).label(title).help(title)).key(format!("{key}-open")))
            .open(s.menu.as_deref() == Some(&key))
            .placement(Placement::TopStart)
            .on_toggle(move |s: &mut State| s.menu = if s.menu.is_none() { Some(toggled.clone()) } else { None })
            .on_close(|s: &mut State| s.menu = None)
    };
    let mut all = row().pb(5.0).center_y();
    if can_react {
        let faces = REACTIONS.iter().map(|emoji| {
            let (id, on) = (m.id.clone(), m.reactions.iter().any(|r| r.emoji == *emoji));
            let face = row().key(format!("emoji-{emoji}")).size(34.0, 34.0).center().radius(17.0).hover_fill(k.c.hover).role("button").label(*emoji).focusable(true);
            let face = if on { face.fill(k.c.layer_03) } else { face };
            face.child(label(*emoji, rune::TextStyle::new(18.0, 400.0), k.c.text_base)).on_press(move |s: &mut State| {
                s.menu = None;
                s.react(id.clone(), (!on).then_some(*emoji))
            })
        });
        let faces = row().gap(2.0).children(faces);
        all = all.child(popup(format!("react-{}", m.id), &super::SMILE, "React").custom(faces).build(&super::theme::menu(k), layer))
    }
    let reply = Reply { message: m.id.clone(), bot: author.to_owned(), text: super::first_line(&m.text) };
    let answer = IconButton::new(&REPLY).label("Reply").help("Reply").on_press(move |s: &mut State| {
        s.reply_to = Some(reply.clone());
        s.composer.focused = true
    });
    let (text, chat) = (m.text.clone(), s.open.as_ref().map(|c| c.id().to_owned()).unwrap_or_default());
    let icon = |icon| rune::icon(icon, 17.0).color(k.c.icon_muted);
    let more = popup(format!("more-{}", m.id), &super::MORE, "More")
        .min_width(180.0)
        .item(MenuItem::new("Copy").lead(icon(&glyphs::COPY)).on_select_tx(move |s: &mut State, tx: &mut rune::Tx| {
            s.menu = None;
            tx.copy(text.clone())
        }))
        .item(MenuItem::new("Reply in thread").lead(icon(&super::THREAD)).disabled(!can_react || s.branching).on_select({
            let id = m.id.clone();
            move |s: &mut State| {
                s.menu = None;
                s.start_thread(&id)
            }
        }))
        .item(MenuItem::new("Mark as unread").lead(icon(&super::BELL)).on_select(move |s: &mut State| {
            s.menu = None;
            s.mark(&chat)
        }));
    all.child(small(answer).key("reply")).child(more.build(&super::theme::menu(k), layer))
}

fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

fn line(k: &Kit, key: String, words: &str) -> El {
    let words = label(words, k.ty.small, k.c.text_faint).wrap().align(rune::Align::Center);
    row().key(key).w_full().py(3.0).justify_center().child(words)
}

/// The pictures shown large, over the whole window: the name and what can be done with it at the top, the
/// picture in the middle, and the others that came with it under it. Escape closes it, and the arrows go
/// through them.
pub fn pictures(s: &State, k: &Kit, window: (f32, f32)) -> El {
    use crate::pictures::fit_in;
    let Some(viewing) = &s.viewing else { return el() };
    let (item, count, at) = (viewing.item(), viewing.items.len(), viewing.at);
    let button = |key: &'static str, glyph: &'static rune::Icon, words: &'static str, press: fn(&mut State, &mut rune::Tx)| {
        row().key(key).size(36.0, 36.0).center().radius(10.0).hover_fill(k.c.hover).role("button").label(words).help(words).focusable(true).on_press(press).child(rune::icon(glyph, 20.0).color(k.c.icon_muted))
    };
    // From the right of the window's own buttons.
    let top = row()
        .key("picture-top")
        .w_full()
        .h(60.0)
        .pl(84.0)
        .pr(14.0)
        .gap(10.0)
        .center_y()
        .window_drag()
        .child(rune::icon(&glyphs::FILE_IMAGE, 18.0).color(k.c.icon_muted))
        .child(label(&item.name, k.ty.ui_medium, k.c.text_base).truncate().grow(1.0).min_w(0.0))
        .child(button("picture-download", &super::DOWNLOAD, "Download", |s, _| s.download_picture()))
        .child(button("picture-close", &glyphs::CLOSE, "Close", |s, tx| s.close_pictures(tx)));
    // It fills the window but for a thin edge, the bar at the top, and its name and the others under it.
    let strip = if count > 1 { 68.0 } else { 0.0 };
    let (room_w, room_h) = ((window.0 - 48.0).max(200.0), (window.1 - 60.0 - 24.0 - 38.0 - strip - 24.0).max(160.0));
    // It has the size of the whole picture from the start, so that it only gets sharper when that comes.
    let small = item.small(s);
    let [w, h] = item.size(viewing.whole.as_ref().or(small.as_ref()));
    let (width, height) = fit_in(w as f32, h as f32, room_w, room_h);
    let picture = el().key("picture-large").size(width, height).radius(16.0);
    let picture = match &small {
        Some((pixels, _)) => picture.pixels_fit(pixels, rune::SurfaceFit::Fill),
        None => picture.fill(k.c.layer_02),
    };
    // The whole picture lies over the small one, which shows until it is drawn, so it never blinks.
    let whole = viewing.whole.as_ref().map(|(pixels, _)| el().key("picture-whole").absolute(0.0, 0.0).w_full().h_full().radius(16.0).pixels_fit(pixels, rune::SurfaceFit::Fill));
    let picture = outline(picture.children(whole), 16.0, 0.5, k.c.border_muted);
    let caption = if count > 1 { format!("{} · {} / {count}", item.name, at + 1) } else { item.name.clone() };
    let thumbs = viewing.items.iter().enumerate().map(|(i, other)| {
        let on = i == at;
        let thumb = el().key(format!("picture-thumb-{i}")).size(48.0, 48.0).radius(10.0).role("button").label(&other.name).focusable(true).on_press(move |s: &mut State| s.pick_picture(i));
        let thumb = match other.small(s) {
            Some((pixels, _)) => thumb.pixels_fit(&pixels, rune::SurfaceFit::Fill),
            None => thumb.fill(k.c.layer_02),
        };
        // The one shown has a ring, as Grok draws it.
        if on { outline(thumb, 10.0, 2.0, k.c.text_base) } else { outline(thumb, 10.0, 0.5, k.c.border_muted) }
    });
    let middle = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .center()
        .py(24.0)
        .gap(20.0)
        .child(picture)
        .child(label(caption, k.ty.small, k.c.text_muted))
        .children((count > 1).then(|| row().key("picture-strip").gap(10.0).children(thumbs)));
    col()
        .key("pictures")
        .w_full()
        .h_full()
        .fill(k.c.bg_base)
        // Nothing under it is pressed or scrolled through it.
        .on_press(|_: &mut State| {})
        .on_wheel(|_: &mut State, _, _| true)
        .focusable(true)
        // Tab goes round what is in it, and not to the chat it hides.
        .modal_trap()
        // Before the arrows move the focus, as they would otherwise.
        .on_key_preview(|s: &mut State, event, tx| {
            match event.key {
                rune::Key::Escape => s.close_pictures(tx),
                rune::Key::Left => s.step_picture(-1),
                rune::Key::Right => s.step_picture(1),
                _ => return false,
            }
            true
        })
        .child(top)
        .child(el().w_full().h(0.5).fill(k.c.border_muted))
        // A download that didn't work says so here, as it would over the chat.
        .children(notice(s, k))
        .child(middle)
}

/// A hairline around a picture, drawn over it, since the picture covers a border of its own.
pub fn outline(picture: El, radius: f32, width: f32, color: Color) -> El {
    picture.child(el().absolute(0.0, 0.0).w_full().h_full().radius(radius).border(width, color))
}

/// A message's pictures in a row, all as tall, and its other files as chips.
fn attachments(s: &State, k: &Kit, m: &Message, mine: bool) -> Vec<El> {
    use crate::pictures::{Item, Source, TALL, tile_width};
    // One whose picture can't be drawn is shown by its name, as any other file.
    let (pictures, others): (Vec<&Attachment>, Vec<&Attachment>) =
        m.attachments.iter().partition(|a| a.preview_kind == "image" && !s.pictures.attachment_failed(&a.id));
    let items: Vec<Item> = pictures.iter().map(|a| Item { name: a.name.clone(), source: Source::Attachment { id: a.id.clone(), size: a.size }, size: [a.width, a.height] }).collect();
    let tiles: Vec<El> = pictures
        .iter()
        .enumerate()
        .map(|(at, a)| {
            let shown = s.pictures.attachment(s, &a.id, a.size);
            let [w, h] = shown.as_ref().map_or([a.width, a.height], |(_, size)| *size);
            let items = items.clone();
            let tile = el()
                .key(format!("picture-{}", a.id))
                .size(tile_width(w as f32, h as f32), TALL)
                .radius(12.0)
                .role("button")
                .label(&a.name)
                .focusable(true)
                .on_press(move |s: &mut State, tx: &mut rune::Tx| {
                    s.view_pictures(items.clone(), at);
                    tx.focus_when_shown("pictures", false)
                });
            let tile = match shown {
                Some((pixels, _)) => tile.pixels_fit(&pixels, rune::SurfaceFit::Fill),
                None => tile.fill(k.c.layer_02),
            };
            outline(tile, 12.0, 0.5, k.c.border_muted)
        })
        .collect();
    let mut out = vec![];
    if !tiles.is_empty() {
        let line = row().key(format!("pictures-{}", m.id)).w_full().flex_wrap().gap(8.0).children(tiles);
        out.push(if mine { line.justify_end() } else { line })
    }
    // Each only as wide as its name.
    out.extend(others.into_iter().map(|a| if mine { chip(k, &a.name) } else { row().child(chip(k, &a.name)) }));
    out
}

fn chip(k: &Kit, name: &str) -> El {
    row().px(10.0).py(5.0).radius(10.0).border(0.5, k.c.border_muted).child(label(name, k.ty.small, k.c.text_muted))
}

/// A run of messages with other bots: one line, which opens to show them.
fn between_bots(s: &State, k: &Kit, run: &[&Message], lines: &mut Lines) {
    let mut others: Vec<String> = vec![];
    for exchange in run.iter().filter_map(|m| m.exchange.as_ref()) {
        let with = if exchange.direction == "outgoing" { exchange.recipient_bot_ids.clone() } else { vec![exchange.sender_bot_id.clone()] };
        for id in with {
            if !others.contains(&id) {
                others.push(id)
            }
        }
    }
    let names: Vec<String> = others.iter().map(|id| s.name(id)).collect();
    let count = if run.len() == 1 { "1 message".into() } else { format!("{} messages", run.len()) };
    let id = run[0].id.clone();
    let open = s.expanded.contains(&id);
    lines.starts(Side::Event, &run[0].created_at, k);
    let title = format!("{count} with {}", crate::forms::group_name(&names));
    let toggle = {
        let id = id.clone();
        move |s: &mut State| {
            if !s.expanded.remove(&id) {
                s.expanded.insert(id.clone());
            }
        }
    };
    lines.all.push(
        row().key(format!("bots-{id}")).w_full().justify_center().child(
            row()
                .key(format!("open-{id}"))
                .px(10.0)
                .py(4.0)
                .gap(6.0)
                .center_y()
                .radius(12.0)
                .hover_fill(k.c.hover)
                .role("button")
                .label(title.clone())
                .expanded(open)
                .focusable(true)
                .on_press(toggle)
                .child(label(format!("{count} with"), k.ty.small, k.c.text_muted))
                .children(others.iter().enumerate().flat_map(|(i, id)| {
                    let and = (i > 0 && i + 1 == others.len()).then(|| label("and", k.ty.small, k.c.text_muted));
                    [and, Some(avatar(s, k, id, 15.0)), Some(label(s.name(id), k.ty.small, k.c.text_muted))].into_iter().flatten()
                })),
        ),
    );
    if !open {
        return;
    }
    for m in run {
        let Some(exchange) = &m.exchange else { continue };
        let from = if exchange.direction == "outgoing" { &s.page.bot_id } else { &exchange.sender_bot_id };
        lines.all.push(
            row()
                .key(format!("m-{}", m.id))
                .w_full()
                .px(20.0)
                .py(3.0)
                .gap(8.0)
                .items_start()
                .child(avatar(s, k, from, 18.0))
                .child(
                    theme::bubble(Color::TRANSPARENT, 0.0)
                        .border(0.5, k.c.border_muted)
                        .child(label(s.name(from), k.ty.small_medium, k.c.text_muted))
                        .child(markdown(&m.text, format!("md-{}", m.id), k)),
                ),
        )
    }
}

/// The bot's open approvals, questions and requests to use its browser.
fn waiting(s: &State, k: &Kit, bot: &str) -> Vec<El> {
    let card = |key: String| {
        question_card(k).key(key).mt(8.0).padding(16.0).gap(10.0)
    };
    let name = s.name(bot);
    let mut cards = vec![];
    for a in s.approvals.iter().filter(|a| a.bot_id == bot) {
        let title = match a.kind.as_str() {
            "command" => format!("{name} wants to run a command"),
            "file-change" => format!("{name} wants to change files"),
            _ => format!("{name} asks for permission"),
        };
        let (yes, no, same) = (a.request_id.clone(), a.request_id.clone(), a.request_id.clone());
        let always = crate::rules::same_again(a).filter(|_| s.is_gateway()).map(|rule| {
            let what = if rule.kind == crate::rules::Kind::Folder { format!("{name} may change {} from now on", rule.words) } else { format!("{name} may run this same command here from now on") };
            Button::new("Always Allow").on_press(move |s: &mut State| s.always(same.clone())).build(k).key("always").help(what)
        });
        let mut c = card(format!("approval-{}", a.request_id)).child(label(title, k.ty.ui_medium, k.c.text_base).wrap());
        if !a.command.is_empty() {
            let mono = label(&a.command, k.ty.mono, k.c.text_base).wrap().selectable(true);
            c = c.child(row().w_full().padding(10.0).radius(10.0).fill(k.c.layer_01).child(mono.grow(1.0).min_w(0.0)))
        }
        for detail in [&a.reason, &a.grant_root, &a.cwd].into_iter().filter(|d| !d.is_empty()) {
            c = c.child(label(detail, k.ty.small, k.c.text_muted).wrap())
        }
        cards.push(
            c.child(
                row()
                    .gap(8.0)
                    .child(
                        Button::new("Allow Once")
                            .variant(ButtonVariant::Submit)
                            .on_press(move |s: &mut State| s.decide(yes.clone(), true))
                            .build(k)
                            .key("allow"),
                    )
                    .children(always)
                    .child(Button::new("Don't Allow").on_press(move |s: &mut State| s.decide(no.clone(), false)).build(k).key("decline")),
            ),
        )
    }
    for p in s.prompts.iter().filter(|p| p.bot_id == bot) {
        // One question at a time.
        let key = p.request_id.to_string();
        let left = |q: &&Question| !s.answers.contains_key(&(key.clone(), q.id.clone()));
        if let Some(q) = p.questions.iter().find(left) {
            let at = p.questions.iter().position(|other| other.id == q.id).unwrap_or(0) + 1;
            let place = (p.questions.len() > 1).then(|| format!("{at} of {}", p.questions.len()));
            cards.push(ask(s, k, bot, &p.request_id, q, place))
        }
    }
    for t in s.takeovers.iter().filter(|t| t.bot_id == bot) {
        let (tab, done, cancel) = (t.tab_id.clone(), t.request_id.clone(), t.request_id.clone());
        cards.push(
            card(format!("takeover-{}", t.request_id))
                .child(label(format!("{name} needs you in its browser"), k.ty.ui_medium, k.c.text_base))
                .child(label("Do what the page asks, such as signing in, then hand it back.", k.ty.ui, k.c.text_muted).wrap())
                .child(
                    row()
                        .gap(8.0)
                        .child(Button::new("Show Screen").on_press(move |s: &mut State| s.show_takeover(&tab)).build(k))
                        .child(
                            Button::new("Hand Back")
                                .variant(ButtonVariant::Submit)
                                .on_press(move |s: &mut State| s.finish_takeover(done.clone(), "complete"))
                                .build(k),
                        )
                        .child(
                            Button::new("Cancel")
                                .variant(ButtonVariant::Ghost)
                                .on_press(move |s: &mut State| s.finish_takeover(cancel.clone(), "cancel"))
                                .build(k),
                        ),
                ),
        )
    }
    cards.into_iter().map(|card| theme::room().child(card)).collect()
}

/// The card for a question, answered or not.
fn question_card(k: &Kit) -> El {
    col().w_full().max_w_frac(theme::WIDE).px(6.0).pt(6.0).pb(8.0).radius(20.0).continuous_corners().fill(k.c.surface_raised).border(0.5, k.c.border_base).shadow(1.0, 6.0, Color::BLACK.alpha(0.03))
}

/// The letter before a choice. A picked one has the bot's color.
fn letter(s: &State, k: &Kit, bot: &str, at: usize, picked: bool, pale: bool) -> El {
    let name = char::from(b'A' + (at % 26) as u8).to_string();
    let badge = row().size(24.0, 24.0).center().radius(7.5);
    let font = rune::TextStyle { size: 12.0, line_height: 16.0, ..k.ty.small_medium };
    if !picked {
        let ink = if pale { k.c.text_faint } else { k.c.text_muted };
        return badge.fill(if k.dark { k.c.layer_03 } else { rune::hex("#ededed").unwrap_or(k.c.layer_02) }).border(0.5, k.c.border_muted).child(label(name, font, ink));
    }
    let (fill, ink) = bot_colors(s, k, bot);
    badge.fill(fill).gradient(Color::WHITE.alpha(0.14), Color::WHITE.alpha(0.0)).child(label(name, font, ink))
}

/// A question the bot waits on: a row for each choice, and one for the user's own words.
fn ask(s: &State, k: &Kit, bot: &str, request: &serde_json::Value, q: &Question, place: Option<String>) -> El {
    let line = || row().w_full().min_h(39.0).px(9.0).py(6.0).gap(10.0).center_y().radius(13.0);
    let reply = {
        let (request, question) = (request.clone(), q.id.clone());
        move |s: &mut State, words: Vec<String>| s.answer(request.clone(), question.clone(), words)
    };
    let place_of = (request.to_string(), q.id.clone());
    let none = Typed::default();
    let typed = s.replies.get(&place_of).unwrap_or(&none);
    let mut head = row().w_full().px(10.0).pt(8.5).pb(11.5).gap(8.0).items_start().child(label(&q.question, k.ty.body_medium, k.c.text_base).wrap().grow(1.0).min_w(0.0));
    let several = q.multi_select && !q.options.is_empty();
    let note = [place, several.then(|| "pick any".to_owned())].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let note = capital(&note);
    if !note.is_empty() {
        head = head.child(row().pt(2.0).child(label(note, k.ty.small, k.c.text_faint)))
    }
    let mut card = question_card(k).mt(8.0).key(format!("prompt-{request}-{}", q.id)).child(head);
    if !q.detail.is_empty() {
        card = card.child(row().w_full().px(10.0).pb(6.0).child(label(&q.detail, k.ty.small, k.c.text_muted).wrap().grow(1.0).min_w(0.0)))
    }
    for (at, choice) in q.options.iter().enumerate() {
        let (send, words) = (reply.clone(), choice.label.clone());
        let (ticked, here) = (typed.ticked.contains(&choice.label), place_of.clone());
        let about = (!choice.description.is_empty()).then(|| label(&choice.description, k.ty.small, k.c.text_muted).wrap());
        let words_col = col().grow(1.0).min_w(0.0).child(label(&choice.label, k.ty.ui, k.c.text_base).wrap()).children(about);
        card = card.child(
            line()
                .key(format!("choice-{at}"))
                .hover_fill(k.c.hover)
                .role(if several { "checkbox" } else { "button" })
                .label(&*choice.label)
                .a11y_selected(ticked)
                .focusable(true)
                .on_press(move |s: &mut State| {
                    if several {
                        crate::prefs::toggle(&mut s.replies.entry(here.clone()).or_default().ticked, &words)
                    } else {
                        send(s, vec![words.clone()])
                    }
                })
                .child(letter(s, k, bot, at, ticked, false))
                .child(words_col)
                .children(ticked.then(|| rune::icon(&glyphs::CHECK, 16.0).color(k.c.icon_base))),
        )
    }
    let hint = if q.options.is_empty() { "Your answer" } else { "Something else" };
    let all = {
        let order: Vec<String> = q.options.iter().map(|o| o.label.clone()).collect();
        let here = place_of.clone();
        // The ticked choices in the card's order, and then the user's own words.
        move |s: &mut State| {
            let Some(typed) = s.replies.get(&here) else { return };
            let mut words: Vec<String> = order.iter().filter(|o| typed.ticked.contains(o)).cloned().collect();
            words.push(typed.words.text.trim().to_owned());
            reply(s, words)
        }
    };
    let ready = !typed.words.text.trim().is_empty() || !typed.ticked.is_empty();
    let send = all.clone();
    let mut own = TextInput::new(&typed.words)
        .plain()
        .label(hint)
        .placeholder(hint)
        .width(None)
        .on_edit(move |s: &mut State| &mut s.replies.entry(place_of.clone()).or_default().words)
        .on_submit(move |s: &mut State, _| send(s));
    if q.is_secret {
        own = own.secure()
    }
    // A field starts its text 6 points in.
    let own = col().grow(1.0).min_w(0.0).ml(-6.0).child(own.build(&bare(k, k.ty.body)).key("answer"));
    let badge = (!q.options.is_empty()).then(|| letter(s, k, bot, q.options.len(), false, false));
    card = card.child(line().h(40.0).px(10.0).py(0.0).children(badge).child(own));
    if several || !typed.words.text.trim().is_empty() {
        let send = Button::new("Continue").variant(ButtonVariant::Submit).disabled(!ready).on_press(move |s: &mut State| all(s));
        card = card.child(row().w_full().px(8.0).pt(4.0).pb(6.0).justify_end().child(send.build(k).key("continue")))
    }
    card
}

/// A question that has been dealt with: what was asked, and what the user picked.
fn asked(s: &State, k: &Kit, key: String, bot: &str, asked: &Asked) -> Option<El> {
    let end = asked.resolution.as_ref()?;
    let parts = asked.questions.iter().map(|q| {
        // A secret stays off the screen.
        let answers = end.responses.get(&q.id).filter(|_| !q.is_secret).map(|r| r.answers.as_slice()).unwrap_or_default();
        let picks = answers.iter().map(|answer| {
            let at = q.options.iter().position(|o| o.label == *answer).unwrap_or(q.options.len());
            let badge = (!q.options.is_empty()).then(|| letter(s, k, bot, at, true, false));
            row().w_full().px(9.0).gap(10.0).center_y().children(badge).child(label(answer, k.ty.ui, k.c.text_base).wrap().grow(1.0).min_w(0.0))
        });
        let none = if end.status == "answered" { "Answered" } else { "Not answered" };
        let none = (answers.is_empty() && q.options.is_empty()).then(|| row().px(10.0).child(label(none, k.ty.ui, k.c.text_faint)));
        // What it offered stays, but pale.
        let offered = q.options.iter().enumerate().filter(|_| answers.is_empty()).map(|(at, o)| {
            row().w_full().min_h(27.0).px(9.0).gap(10.0).center_y().child(letter(s, k, bot, at, false, true)).child(label(&o.label, k.ty.ui, k.c.text_faint).wrap().grow(1.0).min_w(0.0))
        });
        col().w_full().py(9.0).gap(12.0).child(row().w_full().px(10.0).child(label(&q.question, k.ty.body_medium, k.c.text_muted).wrap().grow(1.0).min_w(0.0).key("question"))).children(picks).children(offered).children(none)
    });
    Some(question_card(k).key(key).children(parts))
}

fn offer_key(offer: &Offer) -> String {
    match offer {
        Offer::Bot(id) => format!("mention-{id}"),
        Offer::Routine(name, _) => format!("mention-routine-{name}"),
    }
}

fn offer_name(s: &State, offer: &Offer) -> String {
    match offer {
        Offer::Bot(id) => s.name(id),
        Offer::Routine(name, _) => name.clone(),
    }
}

/// The color of the button that sends or calls: the bot's own, or black.
fn accent(s: &State, k: &Kit) -> (Color, Color) {
    match &s.open {
        Some(Chat::Bot(id)) => look(s, id).strong().map(|tint| (tint, Color::WHITE)),
        _ => None,
    }
    .unwrap_or((k.c.text_base, k.c.bg_base))
}

/// A quiet round button in the message box.
fn quiet_dot<M>(k: &Kit, icon: &'static rune::Icon, title: &str, press: impl rune::IntoPressHandler<M>) -> El {
    let (fill, ink) = if k.dark { (k.c.layer_03, k.c.text_muted) } else { (rune::hex("#ededed").unwrap_or(k.c.layer_02), rune::hex("#787878").unwrap_or(k.c.icon_muted)) };
    row()
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .fill(fill)
        .hover_fill(k.c.layer_03)
        .border(0.5, k.c.border_muted)
        .role("button")
        .label(title)
        .help(title)
        .focusable(true)
        .on_press(press)
        .child(rune::icon(icon, 16.0).color(ink))
}

/// The round button that sends or stops.
pub fn composer_dot(s: &State, k: &Kit, icon: &'static rune::Icon, title: &str, on: bool) -> El {
    let (fill, ink) = accent(s, k);
    row()
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .fill(if on { fill } else { k.c.layer_03 })
        .role("button")
        .label(title)
        .help(title)
        .disabled(!on)
        .child(rune::icon(icon, 16.0).color(if on { ink } else { k.c.text_faint }))
}

/// Where the user types: files with the plus, words in the middle, and send or stop.
pub fn composer(s: &State, k: &Kit, hint: &str) -> El {
    let running = s.open_bot().is_some_and(|b| s.turns.contains_key(&b.id)) && s.group.is_none();
    let empty = s.composer.text.trim().is_empty() && s.attachments.is_empty();
    let ready = match &s.group {
        Some(form) => form.members.len() > 1,
        None => s.can_send() && !empty,
    };
    let dot = |icon, title: &str, on: bool| composer_dot(s, k, icon, title, on);
    let dictating = s.dictating();
    // With nothing to send, the button calls the bot instead.
    let calls = empty && s.group.is_none() && s.open_bot().is_some() && s.talk.is_none() && s.hears() && !s.away_from_bots();
    // In a group there is nobody to call, so it listens.
    let speaks = empty && !running && !calls && s.group.is_none() && s.talk.is_none() && s.hears() && !s.away_from_bots();
    let send = if dictating {
        dot(&super::CHECK, "Done", true).focusable(true).on_press(|s: &mut State| s.finish_dictation(false)).key("dictated")
    } else if running && empty {
        dot(&STOP, "Stop", true).focusable(true).on_press(State::stop).key("stop")
    } else if calls {
        dot(&super::WAVES, "Voice chat", true).focusable(true).on_press(State::call).key("call")
    } else if speaks {
        dot(&super::MIC_FULL, "Dictate", true).focusable(true).on_press(State::dictate).key("dictate")
    } else {
        let button = dot(&SEND, if s.group.is_some() { "Create group" } else { "Send" }, ready).key("send");
        if ready { button.focusable(true).on_press(State::send) } else { button }
    };
    let speak = match &s.talk {
        Some(talk) if talk.bot.is_none() => {
            let cancel = icon_button(&glyphs::CLOSE, "Cancel dictation", State::cancel_dictation, k).key("undictate");
            Some(row().h(28.0).gap(8.0).center_y().child(super::voice::waves(talk, k.c.text_base)).child(cancel))
        }
        Some(_) => None,
        None => (empty && !running && !speaks).then(|| quiet_dot(k, &super::MIC_FULL, "Dictate", State::dictate).key("dictate")),
    };
    let attach = quiet_dot(
        k,
        &super::ADD,
        "Attach files",
        |_: &mut State, tx: &mut rune::Tx| {
            tx.open_files(rune::FileDialogOptions::default(), |s: &mut State, files, _| {
                if let Ok(Some(files)) = files {
                    s.attach(files)
                }
            })
        },
    );
    let remove = |title: &str, act: Box<dyn Fn(&mut State)>| {
        IconButton::new(&glyphs::CLOSE)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(rune_kit::ControlSize::Small)
            .label(title)
            .on_press(move |s: &mut State| act(s))
            .build(k)
    };
    let files = s.attachments.iter().map(|a| {
        let id = a.id.clone();
        let gone = remove("Remove", Box::new(move |s| s.attachments.retain(|a| a.id != id)));
        row().key(format!("file-{}", a.id)).gap(2.0).center_y().child(chip(k, &a.name)).child(gone)
    });
    let queued = s.queue.iter().map(|d| {
        let (now, cancel) = (d.id.clone(), d.id.clone());
        let mut line = row()
            .key(format!("queued-{}", d.id))
            .w_full()
            .px(12.0)
            .gap(4.0)
            .center_y()
            .child(label(format!("Up next: {}", super::first_line(&d.text)), k.ty.small, k.c.text_muted).truncate().grow(1.0).min_w(0.0));
        if running {
            line = line.child(
                Button::new("Send Now").variant(ButtonVariant::GhostMuted).on_press(move |s: &mut State| s.steer(now.clone())).build(k).key("now"),
            )
        }
        line.child(
            Button::new("Remove").variant(ButtonVariant::GhostMuted).on_press(move |s: &mut State| s.cancel_queued(cancel.clone())).build(k).key("remove"),
        )
    });
    let answers = s.reply_to.as_ref().map(|r| {
        row()
            .key("replying")
            .w_full()
            .px(12.0)
            .gap(6.0)
            .center_y()
            .child(label(format!("Replying to {}: {}", s.name(&r.bot), r.text), k.ty.small, k.c.text_muted).truncate().grow(1.0).min_w(0.0))
            .child(remove("Don't reply", Box::new(|s| s.reply_to = None)))
    });
    let names = if s.group.is_none() { s.mentions() } else { vec![] };
    let offers = names.iter().map(|offer| {
        let (what, key, title, kind) = (offer.clone(), offer_key(offer), offer_name(s, offer), if matches!(offer, Offer::Bot(_)) { "Bot" } else { "Routine" });
        let line = row().key(key).h(38.0).px(10.0).gap(10.0).center_y().radius(10.0).hover_fill(k.c.hover).role("option").label(&*title);
        let face = match offer {
            Offer::Bot(id) => avatar(s, k, id, 22.0),
            Offer::Routine(..) => row().size(22.0, 22.0).center().child(rune::icon(&glyphs::CLOCK, 17.0).color(k.c.icon_muted)),
        };
        let line = line.on_press(move |s: &mut State| s.mention(&what)).child(face).child(label(&title, k.ty.body, k.c.text_base).truncate().min_w(0.0));
        let when = if let Offer::Routine(_, when) = offer { Some(label(when, k.ty.small, k.c.text_faint).truncate().min_w(0.0)) } else { None };
        line.children(when).child(row().grow(1.0)).child(label(kind, k.ty.small, k.c.text_faint))
    });
    let offers = (!names.is_empty()).then(|| {
        let list = col().key("mentions").w_full().padding(6.0).radius(16.0).fill(k.c.surface_raised).border(0.5, k.c.border_base);
        list.shadow(4.0, 18.0, Color::BLACK.alpha(0.08)).children(offers)
    });
    let text = TextArea::new(&s.composer)
        .plain()
        .auto_grow(1, 10)
        .width(None)
        .label(hint)
        .placeholder(hint)
        .spellcheck(true)
        .on_edit(|s: &mut State| &mut s.composer)
        .on_input_paste(|s: &mut State, content, _| s.paste(content))
        .on_submit(|s: &mut State, _| match s.mentions().first().cloned().filter(|_| s.group.is_none()) {
            Some(offer) => s.mention(&offer),
            None => s.send(),
        })
        .build(&inside(k, k.ty.ui))
        .key("composer");
    col().w_full().gap(6.0).children(offers).children(queued).children(answers).child(
        col()
            .key("composer-box")
            .on_hover_change(|s: &mut State, on, tx| {
                if on {
                    s.faces.perk()
                }
                tx.live_only()
            })
            .w_full()
            .padding(8.0)
            .gap(4.0)
            .radius(22.0)
            .continuous_corners()
            .fill(k.c.surface_raised)
            .border(0.5, k.c.border_base)
            .shadow(2.0, 8.0, Color::BLACK.alpha(0.06))
            .children(super::voice::bar(s, k))
            .children((!s.attachments.is_empty()).then(|| row().flex_wrap().px(6.0).gap(6.0).children(files)))
            .child(
                row()
                    .w_full()
                    .gap(8.0)
                    .items_end()
                    .child(attach.key("attach"))
                    .child(col().key("text-box").grow(1.0).min_w(0.0).min_h(28.0).justify_center().child(text))
                    .children(speak)
                    .child(send),
            ),
    )
}
