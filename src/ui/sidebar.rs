//! The roster of bots and groups, and the box that jumps to one.
use super::theme::tiny;
use super::{BAR, BELL, DOWN, SIDE, FOLDER, FOLDER_ADD, GEAR, STORE, UPDATE, HIDE, MUTE, PENCIL, PIN, TRASH, UP, avatar, face, face_on, first_line, label, plain, round, wash};
use crate::forms::{Sheet, Target};
use crate::avatar::Mood;
use crate::state::{Chat, Jump, Naming, Pane, Spot, State};
use crate::types::Hit;
use rune::{Anim, Cursor, Curve, Easing, El, Key, PayloadHoverPhase, ScrollSpec, Transition, col, el, row};
use rune_kit::{Dialog, Kit, Menu, MenuEntry, MenuItem, Placement, TextInput, glyphs};

/// A section being dragged, by its place.
#[derive(Clone)]
struct Carried(usize);

/// Marks a part of the sidebar as somewhere a chat can land.
fn lands(zone: El, spot: Spot) -> El {
    zone.on_payload_hover(move |s: &mut State, hover, _| match hover.phase() {
        PayloadHoverPhase::Leave => s.over = s.over.filter(|over| *over != spot),
        _ => s.over = Some(spot),
    })
}

/// The line for something that opens and closes: its name, and more at the right.
fn header(k: &Kit, key: String, title: &str) -> El {
    row().key(key).w_full().h(28.0).px(8.0).gap(6.0).center_y().radius(10.0).hover_fill(k.c.hover).hover_group().role("button").label(title).focusable(true)
}

/// An update has downloaded: one press installs it and opens the new Mochis.
fn update_button(s: &State, k: &Kit, compact: bool) -> Option<El> {
    let version = s.update_ready.as_deref()?;
    let words = if version.is_empty() { "Restart to Update".to_owned() } else { format!("Restart to update to {version}") };
    let accent = k.c.text_accent;
    let button = row()
        .key("update-ready")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .hover_fill(k.c.hover)
        .role("button")
        .label(&words)
        .focusable(true)
        .on_press(State::restart_to_update)
        .child(rune::icon(&UPDATE, 19.0).color(accent));
    Some(if compact { row().w_full().justify_center().child(button) } else { button })
}

pub fn view(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    context(s, k, layer);
    section_menu(s, k, layer);
    let find = |s: &mut State, tx: &mut rune::Tx| {
        s.jump = Some(Default::default());
        tx.focus_when_shown("jump-text", false)
    };
    let named = !s.user.is_empty();
    let initials = row().size(36.0, 36.0).center().radius(18.0).fill(wash(k)).border(0.5, k.c.border_muted).child(label(super::initials(s), k.ty.ui, k.c.text_muted));
    if s.is_compact() {
        let who = named.then(|| user_menu(s, k, initials.role("button").label("Usage and settings").focusable(true), layer));
        let foot = col()
            .w_full()
            .pt(2.0)
            .pb(16.0)
            .gap(4.0)
            .items_center()
            .child(plain(&SIDE, "Show names", State::toggle_compact, k).key("toggle-sidebar"))
            .child(plain(&glyphs::PLUS, "New Bot", State::new_bot, k).key("add"))
            .child(plain(&super::FIND, "Search", find, k).key("find"))
            .children(update_button(s, k, true))
            .child(plain(&STORE, "Marketplace", State::open_market, k).key("market"))
            .children(who.map(|who| row().mt(8.0).child(who)));
        // The faces come once the names are gone.
        let come = Transition::asymmetric(Transition::opacity(), Transition::none());
        let faces = shell(row().w_full().h(48.0).window_drag(), faces(s, k), foot).key("side-faces");
        return el().key("sidebar").child(faces.transition(come).transition_motion(FACES_IN, Anim::INSTANT).enter_delay(0.075));
    }
    let top = row()
        .w_full()
        .h(BAR)
        .px(12.5)
        .gap(10.0)
        .center_y()
        .justify_end()
        .window_drag()
        .child(super::icon_button(&SIDE, "Show only faces", State::toggle_compact, k).key("toggle-sidebar"))
        .child(round(&super::FIND, "Search", find, k).key("find"))
        .child(round(&glyphs::PLUS, "New Bot", State::new_bot, k).key("add"));
    let who = row().h(44.0).px(4.0).pr(8.0).gap(8.0).center_y().radius(22.0).hover_fill(k.c.hover).role("button").label("Usage and settings").focusable(true);
    let who = who.child(initials).child(label(&s.user, k.ty.ui_medium, k.c.text_base).truncate().min_w(0.0));
    let who = row().grow(1.0).min_w(0.0).children(named.then(|| user_menu(s, k, who, layer)));
    let store = round(&STORE, "Marketplace", State::open_market, k).key("market");
    let update = update_button(s, k, false);
    let foot = row().w_full().pl(16.0).pr(20.0).pt(10.0).pb(12.0).gap(9.0).center_y().child(who).children(near_limit(s, k)).children(update).child(store);
    let mut list = roster().px(12.0).pt(8.0).pb(18.0);
    let pinned = s.pinned();
    if !pinned.is_empty() || s.dragging.is_some() {
        let mut pins = row().key("pinned").w_full().flex_wrap().gap(4.0).mt(2.0).mb(-6.0).radius(14.0).on_payload_drop_as(|s: &mut State, id: &String, _, _| {
            (s.dragging, s.over) = (None, None);
            s.pin_at(id, None)
        });
        if s.over == Some(Spot::Pins) {
            pins = pins.fill(k.c.hover)
        }
        if pinned.is_empty() {
            pins = pins.h(44.0).center().child(label("Drop here to pin", k.ty.small, k.c.text_faint))
        }
        let (width, aside) = pins_fit(s.side().width() - 25.0, pinned.len());
        list = list.child(lands(pins.px(aside).children(pinned.iter().map(|chat| pin(s, k, chat, width))), Spot::Pins))
    }
    list = list.children(creating(s, k, false));
    let named = !s.prefs.sections.is_empty();
    let mut first = pinned.is_empty() && s.creating.is_none();
    for (at, chats) in s.sections() {
        let rows = chats.iter().map(|chat| entry(s, k, chat));
        if !named {
            list = list.children(rows);
            continue;
        }
        // Somewhere to drop a chat that should leave its section.
        if at.is_none() && chats.is_empty() && s.dragging.is_none() {
            continue;
        }
        let mut zone = col()
            .key(at.map_or("zone-none".into(), |at| format!("zone-{at}")))
            .w_full()
            .gap(4.0)
            .radius(14.0)
            .mt(if first { 0.0 } else { 14.0 })
            .child(section(s, k, at))
            .on_payload_drop_as(move |s: &mut State, id: &String, _, _| {
                (s.dragging, s.over) = (None, None);
                s.move_to(id, at)
            });
        if let Some(to) = at {
            zone = zone.on_payload_drop_as(move |s: &mut State, from: &Carried, _, _| {
                s.over = None;
                s.move_section(from.0, to)
            })
        }
        zone = lands(zone, Spot::Section(at));
        if s.over == Some(Spot::Section(at)) {
            zone = zone.fill(k.c.hover)
        }
        first = false;
        if at.is_some_and(|at| s.prefs.sections[at].closed) {
            list = list.child(zone);
            continue;
        }
        if chats.is_empty() {
            zone = zone.child(row().h(28.0).px(8.0).center_y().child(label("Drag Bots here", tiny(k), k.c.text_faint)))
        }
        list = list.child(zone.children(rows))
    }
    let hidden = s.others(true);
    if !hidden.is_empty() {
        list = list.child(
            header(k, "hidden".into(), "Hidden Bots")
                .mt(14.0)
                .on_press(|s: &mut State| s.show_hidden = !s.show_hidden)
                .child(label("Hidden Bots", k.ty.small, k.c.text_muted).grow(1.0))
                .child(label(hidden.len().to_string(), k.ty.small, k.c.text_muted)),
        );
        if s.show_hidden {
            list = list.children(hidden.iter().map(|chat| entry(s, k, chat).opacity(0.6)))
        }
    }
    // The names are there at once, and the chat slides off them.
    let go = Transition::opacity();
    el().key("sidebar").child(shell(top, list, foot).key("side-names").transition(go).transition_motion(NAMES_IN, NAMES_OUT))
}

/// How the names leave a sidebar that closes, and the faces come.
/// A moment is enough to bring all the names at once, not each on its own.
const NAMES_IN: Curve = Curve::linear(0.016);
const NAMES_OUT: Curve = Curve::tween(0.075, Easing::EASE_OUT);
const FACES_IN: Curve = Curve::tween(0.125, Easing::cubic(0.22, 1.0, 0.36, 1.0));

fn shell(top: El, list: El, foot: El) -> El {
    col().role("navigation").label("Bots and groups").w_full().h_full().child(top).child(list).child(foot)
}

/// The part of the sidebar that scrolls.
fn roster() -> El {
    col().key("roster").w_full().grow(1.0).min_h(0.0).gap(4.0).scroll(ScrollSpec::default()).clip_fade(0.0, 6.0, 0.0, 18.0)
        .on_secondary_press(|s: &mut State, at, _| s.section_menu = Some((None, at.x, at.y)))
}

/// The sidebar with only faces, which has lines where the sections meet. A closed section stays
/// away, unless its chat is open or has something new.
fn faces(s: &State, k: &Kit) -> El {
    let pinned = s.pinned();
    let shows = |at: Option<usize>, chat: &Chat| at.is_none_or(|at| !s.prefs.sections[at].closed) || is_on(s, chat) || is_unread(s, chat);
    let parts = s.sections().into_iter().map(|(at, chats)| chats.into_iter().filter(|chat| shows(at, chat)).collect::<Vec<_>>());
    let mut list = roster().px(17.0).pb(18.0);
    let mut above = None;
    for (at, chats) in std::iter::once(pinned).chain(parts).enumerate().filter(|(_, chats)| !chats.is_empty()) {
        if let Some(above) = above {
            list = list.child(row().w_full().my(if above == 0 { 12.0 } else { 8.0 }).child(super::theme::hairline(k)))
        }
        above = Some(at);
        list = list.children(chats.iter().map(|chat| tile(s, k, chat)))
    }
    list.children(creating(s, k, true))
}

/// A chat with only its face.
fn tile(s: &State, k: &Kit, chat: &Chat) -> El {
    let body = row().size(54.0, 54.0).center().radius(14.0).child(face_on(s, k, chat, 36.0, ground(s, k, chat)));
    let body = if is_unread(s, chat) { body.child(dot(s, k, chat).pin(None, Some(6.0), Some(6.0), None)) } else { body };
    opens(s, k, chat, body).help(s.title(chat))
}

/// The bot being made, until the engine has it.
fn creating(s: &State, k: &Kit, compact: bool) -> Option<El> {
    let bot = s.creating.as_ref()?;
    let line = row().key("creating").w_full().h(54.0).px(8.0).gap(9.0).center_y().radius(14.0).opacity(0.6);
    let line = if bot.shown { line.fill(wash(k)) } else { line };
    let face = s.faces.draw("new", bot.look, 38.0, Mood::Think, k.dark).ml(-1.0);
    if compact {
        return Some(line.justify_center().child(face));
    }
    let words = col().grow(1.0).min_w(0.0).child(label(&bot.name, k.ty.ui_medium, k.c.text_base).truncate()).child(label("Creating…", k.ty.small, k.c.text_muted));
    Some(line.child(face).child(words))
}

/// The menu behind the user's name: how much of each plan is used, and the settings.
fn user_menu(s: &State, k: &Kit, who: El, layer: &mut Vec<El>) -> El {
    let go = |title: &str, icon, pane: Pane| {
        MenuItem::new(title).lead(glyph(icon, k).ml(-5.0)).on_select(move |s: &mut State| {
            s.menu = None;
            s.open_settings(pane)
        })
    };
    let mut menu = Menu::new("user-menu")
        .trigger(who)
        .open(s.menu.as_deref() == Some("user-menu"))
        .placement(Placement::TopStart)
        .min_width(228.0)
        .on_toggle(|s: &mut State| s.menu = if s.menu.is_none() { Some("user-menu".into()) } else { None })
        .on_close(|s: &mut State| s.menu = None);
    for limit in &s.usage.limits {
        // The window that is closest to its end.
        let used = [&limit.primary, &limit.secondary].into_iter().flatten().map(|w| w.used_percent).fold(0.0, f64::max);
        let name = s.providers.iter().find(|p| p.id == limit.id).map_or(limit.id.as_str(), |p| p.name());
        menu = menu.item(go(name, &super::CHART, Pane::General).shortcut(format!("{used:.0}% used")))
    }
    if !s.usage.limits.is_empty() {
        menu = menu.custom(rule(k))
    }
    menu.item(go("Settings", &GEAR, Pane::General))
        .custom(rule(k))
        .item(go("Keyboard shortcuts", &super::KEYS, Pane::Shortcuts))
        .item(go("About Mochis", &super::INFO, Pane::About))
        .build(&super::theme::menu(k), layer)
}

/// A section's name. It opens and closes the section, and can be dragged to another place.
fn section(s: &State, k: &Kit, at: Option<usize>) -> El {
    let Some(at) = at else { return row().w_full().h(28.0).px(8.0).center_y().child(label("Ungrouped", k.ty.small, k.c.text_muted)) };
    if let Some((_, edit)) = s.section.as_ref().filter(|(now, _)| *now == at) {
        let line = row().w_full().h(28.0).px(8.0).center_y();
        let field = TextInput::new(edit)
            .plain()
            .label("Section name")
            .width(None)
            .on_edit_opt(|s: &mut State| s.section.as_mut().map(|(_, edit)| edit))
            .on_submit(|s: &mut State, _| s.save_section())
            .on_key_preview(|s: &mut State, event, _| {
                let leaves = event.key == Key::Escape;
                if leaves {
                    s.section = None
                }
                leaves
            });
        return line.key(format!("section-{at}")).child(field.build(&super::bare(k, k.ty.small)).key("section-name").grow(1.0).ml(-6.0));
    }
    let (name, closed) = (s.prefs.sections[at].name.clone(), s.prefs.sections[at].closed);
    // A closed section says how many chats are in it.
    let count = s.sections().into_iter().find(|(place, _)| *place == Some(at)).map_or(0, |(_, chats)| chats.len());
    let count = (closed && count > 0).then(|| label(count.to_string(), k.ty.small, k.c.text_muted));
    let (carried, dark, width) = (name.clone(), k.dark, s.side().width() - 24.0);
    let ghost = move |_: &State| {
        let k = &super::theme::kit(dark);
        ghost(k).w(width).h(28.0).px(8.0).center_y().radius(10.0).child(label(&carried, k.ty.small, k.c.text_muted))
    };
    header(k, format!("section-{at}"), &name)
        .cursor(Cursor::Grab)
        .on_press(move |s: &mut State| s.fold(at))
        .drag_payload(Carried(at))
        .drag_preview(ghost)
        .on_payload_drag_end(|s: &mut State, _, _| s.over = None)
        .on_secondary_press(move |s: &mut State, at_point, _| s.section_menu = Some((Some(at), at_point.x, at_point.y)))
        .child(label(&name, k.ty.small, k.c.text_muted).truncate().grow(1.0).min_w(0.0))
        .child(rune::icon(if closed { &glyphs::CHEVRON_RIGHT } else { &glyphs::CHEVRON_DOWN }, 12.0).color(k.c.icon_muted).group_opacity(0.0, 1.0))
        .children(count)
}

/// What follows the pointer while something is dragged.
fn ghost(k: &Kit) -> El {
    row().fill(k.c.surface_raised).border(0.5, k.c.border_muted).shadow(6.0, 20.0, rune::Color::BLACK.alpha(0.16))
}

/// A warning beside Settings when a plan is almost used up.
fn near_limit(s: &State, k: &Kit) -> Option<El> {
    let used = s.usage.limits.iter().flat_map(|l| [&l.primary, &l.secondary]).flatten().map(|w| w.used_percent).fold(0.0, f64::max);
    (used >= 90.0).then(|| label(format!("{used:.0}% used"), k.ty.small, k.c.danger.fg))
}

fn is_on(s: &State, chat: &Chat) -> bool {
    s.group.is_none() && s.open.as_ref() == Some(chat) && !s.creating.as_ref().is_some_and(|c| c.shown)
}

/// The color a chat's face is over.
fn ground(s: &State, k: &Kit, chat: &Chat) -> rune::Color {
    if is_on(s, chat) { wash(k) } else { super::theme::side(k) }
}

/// What every way of drawing a chat in the sidebar shares.
fn opens(s: &State, k: &Kit, chat: &Chat, body: El) -> El {
    let on = is_on(s, chat);
    let (show, menu, name) = (chat.clone(), chat.clone(), chat.clone());
    let body = if on { body.fill(wash(k)) } else { body.hover_fill(k.c.hover) };
    let (moved, dark, held, under) = (chat.clone(), k.dark, chat.id().to_owned(), chat.id().to_owned());
    let ghost = move |s: &State| {
        let k = &super::theme::kit(dark);
        ghost(k).radius(16.0).child(
            col().w(84.0).h(94.0).px(6.0).gap(6.0).center().child(face(s, k, &moved, 52.0)).child(label(s.title(&moved), k.ty.small, k.c.text_base).truncate()),
        )
    };
    let body = if s.dragging.as_deref() == Some(chat.id()) { body.opacity(0.4) } else { body };
    let body = body
        .drag_payload(chat.id().to_owned())
        .drag_preview(ghost)
        .on_payload_drag_start(move |s: &mut State, _, _| s.dragging = Some(held.clone()))
        .on_payload_drag_end(|s: &mut State, _, _| (s.dragging, s.over) = (None, None));
    body.key(format!("chat-{}", chat.id()))
        .role("button")
        .label(s.title(chat))
        .focusable(true)
        .on_hover_change(move |s: &mut State, on, tx| {
            s.faces.hover(&under, on);
            tx.live_only()
        })
        .on_press(move |s: &mut State| s.show(show.clone()))
        .on_double_press(move |s: &mut State| {
            if matches!(name, Chat::Bot(_)) {
                s.start_naming(Naming::Name)
            }
        })
        .on_secondary_press(move |s: &mut State, at, _| (s.context, s.moving) = (Some((menu.clone(), at.x, at.y)), false))
}

fn is_unread(s: &State, chat: &Chat) -> bool {
    if s.prefs.marked.iter().any(|id| id == chat.id()) {
        return true;
    }
    match chat {
        Chat::Bot(id) => s.unread.contains_key(id),
        Chat::Channel(id) => s.channel(id).is_some_and(|c| c.unread_count > 0),
    }
}

/// The dot of an unread chat, which is gray when the chat is muted.
fn dot(s: &State, k: &Kit, chat: &Chat) -> El {
    let muted = s.prefs.muted.iter().any(|id| id == chat.id());
    el().size(8.0, 8.0).radius(4.0).fill(if muted { k.c.icon_faint } else { k.c.info.icon }).label("Unread")
}

/// A pinned chat: a large face over its name.
/// How wide each pin is, and the room left beside them. There are as many in a line as fit, and
/// a line that isn't full stands in the middle.
fn pins_fit(room: f32, pins: usize) -> (f32, f32) {
    const GAP: f32 = 4.0;
    let line = ((room + GAP) / 84.0).floor().clamp(1.0, pins.max(1) as f32);
    let all = (line * 99.0 - GAP).min(room);
    ((all + GAP) / line - GAP, (room - all) / 2.0)
}

fn pin(s: &State, k: &Kit, chat: &Chat, width: f32) -> El {
    let mut name = row().w_full().gap(4.0).center_y().justify_center();
    if is_unread(s, chat) {
        name = name.child(dot(s, k, chat))
    }
    let body = col()
        .w(width)
        .h(92.0)
        .mb(8.0)
        .px(4.0)
        .pt(6.0)
        .gap(6.0)
        .items_center()
        .radius(14.0)
        .child(face_on(s, k, chat, 60.0, ground(s, k, chat)))
        .child(name.child(label(s.title(chat), tiny(k), k.c.text_base).truncate().min_w(0.0)));
    // Dropped on a pin, another takes its place.
    let before = chat.id().to_owned();
    lands(opens(s, k, chat, body), Spot::Pins).on_payload_drop_as(move |s: &mut State, id: &String, _, _| {
        (s.dragging, s.over) = (None, None);
        s.pin_at(id, Some(&before))
    })
}

fn entry(s: &State, k: &Kit, chat: &Chat) -> El {
    let (preview, asks) = match chat {
        Chat::Bot(id) if s.waits(id) => {
            let asked = s.prompts.iter().find(|p| p.bot_id == *id).and_then(|p| p.questions.first());
            (asked.map_or_else(|| "Needs your answer".into(), |q| q.question.clone()), asked.is_none())
        }
        Chat::Bot(id) if s.turns.contains_key(id) => (s.doing.get(id).cloned().unwrap_or_else(|| "Thinking".into()), false),
        Chat::Bot(id) => (s.bot(id).map_or_else(String::new, |b| if b.preview.is_empty() { b.title.clone() } else { b.preview.clone() }), false),
        Chat::Channel(id) => {
            let c = s.channel(id);
            let asks = c.is_some_and(|c| c.members.iter().any(|m| c.active_tasks > 0 && s.waits(&m.agent_id)));
            let last = c.and_then(|c| c.last_message.as_ref()).map(|m| format!("{}: {}", m.author_name, first_line(&m.text)));
            (if asks { "Needs your answer".into() } else { last.unwrap_or_default() }, asks)
        }
    };
    let unread = is_unread(s, chat);
    let ink = if asks { k.c.warning.fg } else { k.c.text_muted };
    let name = label(s.title(chat), k.ty.ui_medium, k.c.text_base).truncate().min_w(0.0);
    let body = row().w_full().h(54.0).px(8.0).gap(9.0).center_y().radius(14.0).child(face_on(s, k, chat, 38.0, ground(s, k, chat)).ml(-1.0)).child(
        col()
            .gap(1.0)
            .grow(1.0)
            .min_w(0.0)
            .child(name)
            .child(
                row()
                    .w_full()
                    .gap(6.0)
                    .center_y()
                    .child(label(first_line(&preview), k.ty.small, ink).truncate().grow(1.0).min_w(0.0))
                    .children(unread.then(|| dot(s, k, chat))),
            ),
    );
    opens(s, k, chat, body)
}

/// The menu for the chat that was right-clicked.
/// A menu item's picture.
fn glyph(icon: &'static rune::Icon, k: &Kit) -> El {
    rune::icon(icon, 17.0).color(if std::ptr::eq(icon, &TRASH) { k.c.danger.fg } else { k.c.icon_muted })
}

/// The line between two parts of a menu.
fn rule(k: &Kit) -> El {
    row().w_full().px(8.0).py(5.0).role("separator").child(super::theme::hairline(k))
}

/// The menu of a chat in the list.
fn context(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some((chat, x, y)) = &s.context else { return };
    let id = chat.id().to_owned();
    let item = |title: &str, icon, act: Box<dyn Fn(&mut State)>| {
        MenuItem::new(title).lead(glyph(icon, k)).on_select(move |s: &mut State| {
            (s.context, s.moving) = (None, false);
            act(s)
        })
    };
    let own = || id.clone();
    let has = |list: &[String]| list.contains(&id);
    let inside = s.prefs.sections.iter().position(|section| has(&section.chats));
    let place = |title: &str, to: Option<usize>| {
        let id = own();
        MenuEntry::item(item(title, if inside == to { &glyphs::CHECK } else { &FOLDER }, Box::new(move |s| s.move_to(&id, to))))
    };
    let mut places: Vec<MenuEntry> = s.prefs.sections.iter().enumerate().map(|(at, section)| place(&section.name, Some(at))).collect();
    places.push(place("Ungrouped", None));
    places.push(MenuEntry::Custom(rule(k)));
    let new = own();
    places.push(MenuEntry::item(item("Create section", &FOLDER_ADD, Box::new(move |s| s.new_section(None, Some(&new))))));
    let (marked, muted) = (has(&s.prefs.marked), has(&s.prefs.muted));
    let (pin, mark, mute, copy, hide, gone) = (own(), own(), own(), own(), own(), own());
    let target = if matches!(chat, Chat::Bot(_)) { Target::Bot(gone) } else { Target::Channel(gone) };
    Menu::new("chat-menu")
        .at(*x, *y)
        .open(true)
        .min_width(200.0)
        .on_close(|s: &mut State| (s.context, s.moving) = (None, false))
        .item(item(if has(&s.prefs.pinned) { "Unpin" } else { "Pin" }, &PIN, Box::new(move |s| s.pin(&pin))))
        .item(MenuItem::new("Move to").lead(glyph(&FOLDER, k)).submenu(places, s.moving).submenu_min_width(180.0).on_submenu(|s: &mut State, open| s.moving = open))
        .item(
            item(if marked { "Mark as read" } else { "Mark as unread" }, &BELL, Box::new(move |s| s.mark(&mark)))
                .aria_disabled(!marked && is_unread(s, chat)),
        )
        .item(item(if muted { "Unmute" } else { "Mute" }, if muted { &BELL } else { &MUTE }, Box::new(move |s| s.mute(&mute))))
        .custom(rule(k))
        .item(MenuItem::new("Copy conversation ID").lead(glyph(&glyphs::COPY, k)).on_select_tx(move |s: &mut State, tx: &mut rune::Tx| {
            s.context = None;
            tx.copy(copy.clone())
        }))
        .custom(rule(k))
        .item(item(if has(&s.prefs.hidden) { "Show in sidebar" } else { "Hide from sidebar" }, &HIDE, Box::new(move |s| s.hide(&hide))))
        .item(item("Delete", &TRASH, Box::new(move |s| s.sheet = Sheet::Delete(target.clone()))).danger(true))
        .build_overlay(&super::theme::menu(k), layer)
}

/// The menu of a section, or of the empty part of the list.
fn section_menu(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some((at, x, y)) = s.section_menu else { return };
    let item = |title: &str, icon, act: Box<dyn Fn(&mut State)>| {
        MenuItem::new(title).lead(glyph(icon, k)).on_select(move |s: &mut State| {
            s.section_menu = None;
            act(s)
        })
    };
    let mut menu = Menu::new("section-menu").at(x, y).open(true).min_width(180.0).on_close(|s: &mut State| s.section_menu = None);
    if let Some(at) = at {
        menu = menu
            .item(item("Rename", &PENCIL, Box::new(move |s| s.name_section(at))))
            .item(item("Move up", &UP, Box::new(move |s| s.shift_section(at, true))).aria_disabled(at == 0))
            .item(item("Move down", &DOWN, Box::new(move |s| s.shift_section(at, false))).aria_disabled(at + 1 >= s.prefs.sections.len()))
            .custom(rule(k))
            .item(item("Delete", &TRASH, Box::new(move |s| s.delete_section(at))).danger(true))
            .custom(rule(k))
    }
    menu.item(item("Create section", &FOLDER_ADD, Box::new(move |s| s.new_section(at, None)))).build_overlay(&super::theme::menu(k), layer)
}

type Act = fn(&mut State);
const ACTIONS: [(&str, &str, Act); 4] = [
    ("New Bot", "⌘N", State::new_bot),
    ("New Group Chat", "⇧⌘N", State::new_group),
    ("Settings", "⌘,", |s| s.open_settings(Pane::General)),
    ("Keyboard Shortcuts", "⌘/", |s| s.open_settings(Pane::Shortcuts)),
];

enum Found {
    Message(Hit),
    Chat(Chat),
    Action(&'static str, &'static str, Act),
}

fn results(s: &State, jump: &Jump) -> Vec<Found> {
    let words = jump.query.text.trim().to_lowercase();
    let actions = ACTIONS.iter().filter(|(title, ..)| title.to_lowercase().contains(&words)).map(|(t, keys, act)| Found::Action(t, keys, *act));
    let most = if jump.hits.is_empty() { 9 } else { 5 };
    let hits = jump.hits.iter().cloned().map(Found::Message);
    s.find(&words).into_iter().map(Found::Chat).chain(actions).take(most).chain(hits).collect()
}

fn choose(s: &mut State, at: usize, tx: &mut rune::Tx) {
    let Some(jump) = s.jump.take() else { return };
    match results(s, &jump).into_iter().nth(at) {
        Some(Found::Message(hit)) => s.go_to(hit, tx),
        Some(Found::Chat(chat)) => s.show(chat),
        Some(Found::Action(.., act)) => act(s),
        None => {}
    }
}

/// The jump box: type part of a name or of a message, and press Return.
pub fn jump(s: &State, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    let Some(jump) = &s.jump else { return };
    let k = &mut k.clone();
    if let Some(dialog) = k.metrics.dialog.as_mut().filter(|_| !k.dark) {
        dialog.fill = Some(k.c.surface_raised)
    }
    let k = &*k;
    let found = results(s, jump);
    let count = found.len().max(1);
    let field = TextInput::new(&jump.query)
        .label("Jump to")
        .plain()
        .placeholder("Search bots, chats, messages…")
        .width(None)
        .on_edit_opt(|s: &mut State| s.jump.as_mut().map(|j| &mut j.query))
        .on_change(|s: &mut State, _| s.search_all())
        .on_key_preview(move |s: &mut State, event, tx| {
            let Some(jump) = &mut s.jump else { return false };
            match event.key {
                Key::Down => jump.at = (jump.at + 1) % count,
                Key::Up => jump.at = (jump.at + count - 1) % count,
                _ => {
                    jump.at = if event.key == Key::Enter { jump.at } else { 0 };
                    return false;
                }
            }
            tx.scroll_into_view(format!("jump-{}", jump.at));
            true
        })
        .on_submit(|s: &mut State, tx| {
            let at = s.jump.as_ref().map_or(0, |j| j.at);
            choose(s, at, tx)
        });
    let kind = |f: &Found| match f {
        Found::Chat(_) => "Bots",
        Found::Action(..) => "Actions",
        Found::Message(_) => "Messages",
    };
    let heads: Vec<Option<&str>> = found.iter().enumerate().map(|(i, f)| (i == 0 || kind(&found[i - 1]) != kind(f)).then(|| kind(f))).collect();
    let rows = found.into_iter().enumerate().flat_map(|(i, item)| {
        let head = heads[i].map(|name| row().key(format!("jump-{name}")).h(28.0).px(8.0).pt(4.0).center_y().child(label(name, tiny(k), k.c.text_faint)));
        if let Found::Message(hit) = &item {
            return [head, Some(message(s, k, hit, &jump.query.text, i, i == jump.at.min(count - 1)))];
        }
        let (lead, title, keys) = match &item {
            Found::Chat(chat) => (face(s, k, chat, 34.0).ml(-2.0).mr(-2.0), s.title(chat), ""),
            Found::Action(title, keys, _) => (row().size(30.0, 30.0).center().child(rune::icon(&glyphs::ARROW_RIGHT, 16.0).color(k.c.icon_muted)), title.to_string(), *keys),
            Found::Message(_) => unreachable!("drawn above"),
        };
        let body = row().key(format!("jump-{i}")).w_full().h(48.0).px(8.0).gap(10.0).center_y().radius(12.0).hover_fill(k.c.hover);
        let body = if i == jump.at.min(count - 1) { body.fill(k.c.text_base.alpha(0.08)) } else { body };
        let body = body
            .role("option")
            .label(title.clone())
            .on_press(move |s: &mut State, tx: &mut rune::Tx| choose(s, i, tx))
            .child(lead)
            .child(label(title, k.ty.small_medium, k.c.text_base).truncate().grow(1.0).min_w(0.0))
            .child(label(keys, k.ty.small, k.c.text_faint));
        [head, Some(body)]
    });
    Dialog::new("jump", "Jump to")
        .header(false)
        .width(560.0)
        .fit()
        .body_padded(false)
        .open(true)
        .on_close(|s: &mut State| s.jump = None)
        .child(
            col()
                .w_full()
                .child(
                    row()
                        .w_full()
                        .h(52.0)
                        .px(20.0)
                        .gap(8.0)
                        .center_y()
                        .child(rune::icon(&super::FIND, 18.0).color(k.c.icon_muted))
                        .child(col().grow(1.0).min_w(0.0).child(field.build(&super::clear(k, k.ty.ui)).key("jump-text"))),
                )
                .child(col().key("jump-list").w_full().max_h((window.1 - 84.0).min(586.0)).px(8.0).pb(8.0).gap(2.0).scroll(ScrollSpec::default()).children(rows.flatten())),
        )
        .build(k, layer)
}

/// A message that was found: who wrote it, and the part with the words.
fn message(s: &State, k: &Kit, hit: &Hit, words: &str, at: usize, on: bool) -> El {
    let who = if hit.message.author == "user" { format!("You to {}", s.name(&hit.bot_id)) } else { s.name(&hit.bot_id) };
    let who = if hit.task_id.is_empty() { who } else { format!("{who}, in a thread") };
    let part = crate::find::around(&hit.message.text, words);
    let when = super::time::read(&hit.message.created_at).map(super::time::brief).unwrap_or_default();
    let line = row().key(format!("jump-{at}")).w_full().h(50.0).px(8.0).gap(10.0).center_y().radius(12.0).hover_fill(k.c.hover);
    let line = if on { line.fill(k.c.text_base.alpha(0.08)) } else { line };
    line.role("option")
        .label(format!("{who}: {part}"))
        .on_press(move |s: &mut State, tx: &mut rune::Tx| choose(s, at, tx))
        .child(avatar(s, k, &hit.bot_id, 34.0).ml(-2.0).mr(-2.0))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .child(label(who, k.ty.small, k.c.text_muted).truncate().grow(1.0).min_w(0.0))
                        .child(label(when, k.ty.small, k.c.text_faint)),
                )
                .child(label(part, k.ty.ui, k.c.text_base).truncate().min_w(0.0)),
        )
}

/// A bot in a list: its face, its name, and a line about it.
pub fn person(s: &State, k: &Kit, id: &str) -> El {
    let bot = s.bot(id);
    let about = bot.map(|b| if b.title.is_empty() { first_line(&b.description) } else { b.title.clone() }).unwrap_or_default();
    row().w_full().h(44.0).px(8.0).gap(10.0).center_y().radius(8.0).child(avatar(s, k, id, 28.0)).child(
        col()
            .grow(1.0)
            .min_w(0.0)
            .child(label(s.name(id), k.ty.ui, k.c.text_base).truncate())
            .children((!about.is_empty()).then(|| label(about, k.ty.small, k.c.text_muted).truncate())),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn pins_stand_in_the_middle_of_their_line() {
        let fit = |side: f32, pins: usize| {
            let (width, aside) = super::pins_fit(side - 25.0, pins);
            (width.round(), aside.round())
        };
        assert_eq!(fit(280.0, 4), (82.0, 0.0));
        assert_eq!(fit(280.0, 2), (95.0, 31.0));
        assert_eq!(fit(280.0, 1), (95.0, 80.0));
        assert_eq!(fit(260.0, 4), (95.0, 21.0));
        assert_eq!(fit(400.0, 6), (91.0, 0.0));
    }
}
