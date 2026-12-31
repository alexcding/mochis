//! The dialogs: a new bot, a group's settings, a routine, and "are you sure".
use super::{avatar, label, open_link};
use crate::avatar::{self, BLOUB, COLORS, Look, MOCHI, SHAPES, STYLES};
use crate::motion::{Still, still};
use crate::forms::{BotForm, ChannelForm, KINDS, RoutineForm, Setting, Sheet, Target, WEEKDAYS};
use crate::state::State;
use rune::{Color, El, ScrollSpec, TextEdit, TextStyle, col, el, row};
use rune_kit::{
    Button, ButtonVariant, Checkbox, ControlSize, Dialog, Kit, Select, SelectOption, TextArea, TextInput, glyphs,
};

macro_rules! edit {
    ($sheet:ident, $field:ident) => {
        |s: &mut State| match &mut s.sheet {
            Sheet::$sheet(form) => Some(&mut form.$field),
            _ => None,
        }
    };
}

pub fn view(s: &State, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    // A select opens over the sheet, so its popup goes in the layer after it.
    let mut popups = vec![];
    let dialog = match &s.sheet {
        Sheet::None => return,
        Sheet::Bot(form) => bot(k, form, window.1),
        Sheet::Channel(form) => channel(s, k, form, window.1, &mut popups),
        Sheet::Routine(form) => routine(s, k, form, window.1, &mut popups),
        Sheet::Delete(target) => delete(s, k, target),
    };
    dialog
        .fit()
        .open(true)
        .on_close(|s: &mut State| {
            s.sheet = Sheet::None;
            s.menu = None
        })
        .build(k, layer);
    layer.extend(popups)
}

/// A dialog with its title in the middle, a close button, and its buttons in a row at the end.
fn sheet(k: &Kit, dialog: Dialog, title: &str, body: El, buttons: El) -> Dialog {
    let close = row()
        .key("close-sheet")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .hover_fill(k.c.hover)
        .role("button")
        .label("Close")
        .on_press(close)
        .child(rune::icon(&glyphs::CLOSE, 20.0).color(k.c.icon_muted));
    let title = label(title, TextStyle { weight: 400.0, ..super::theme::title() }, k.c.text_base);
    let head = row().w_full().h(32.0).center().child(title).child(close.pin(None, Some(0.0), Some(0.0), None));
    dialog.header(false).body_padded(false).child(col().w_full().padding(16.0).child(head).child(body).child(buttons))
}

/// Lets a tall page scroll in a low window, so the buttons under it stay in the dialog.
fn within(body: El, tall: f32, window: f32) -> El {
    let room = window - 148.0;
    if room > tall { body } else { body.key("sheet-body").max_h(room).scroll(ScrollSpec::default()) }
}

fn close(s: &mut State) {
    s.sheet = Sheet::None
}

/// One of the two wide buttons at the end of a dialog.
fn wide(k: &Kit, key: &'static str, title: &str, fill: Color, ink: Color, on: bool, press: fn(&mut State)) -> El {
    let button = row().key(key).h(32.0).grow(1.0).min_w(0.0).center().radius(16.0).fill(fill).role("button").label(title);
    let button = if on { button.focusable(true).on_press(press) } else { button.disabled(true) };
    button.child(label(title, k.ty.ui, ink))
}

fn buttons(k: &Kit, title: &str, ready: bool, save: fn(&mut State)) -> El {
    let quiet = if k.dark { k.c.layer_04 } else { k.c.layer_04 };
    let (fill, ink) = if ready { (k.c.text_base, k.c.bg_base) } else { (quiet, if k.dark { k.c.text_faint } else { Color::WHITE }) };
    row()
        .w_full()
        .pt(20.0)
        .gap(8.0)
        .child(wide(k, "cancel", "Cancel", k.c.text_base.alpha(if k.dark { 0.12 } else { 0.08 }), k.c.text_base, true, close))
        .child(wide(k, "save", title, fill, ink, ready, save))
}

/// A field with its name above it.
fn field(k: &Kit, title: &str, control: El) -> El {
    col().w_full().gap(6.0).child(name_of(k, title)).child(control)
}

fn name_of(k: &Kit, title: &str) -> El {
    row().px(16.0).child(label(title, super::theme::tiny(k), k.c.text_muted))
}

fn boxed(k: &Kit) -> El {
    col().w_full().min_h(38.0).justify_center().radius(12.0).fill(k.c.surface_raised).border(0.5, k.c.border_base)
}

fn line(
    edit: &TextEdit,
    title: &str,
    hint: &str,
    lens: impl for<'a> Fn(&'a mut State) -> Option<&'a mut TextEdit> + 'static,
    save: fn(&mut State),
    key: &'static str,
    k: &Kit,
) -> El {
    let input = TextInput::new(edit).plain().label(title).placeholder(hint).width(None).on_edit_opt(lens).on_submit(move |s: &mut State, _| save(s));
    boxed(k).px(10.0).child(input.build(&super::clear(k, k.ty.ui)).key(key))
}

fn area(
    edit: &TextEdit,
    title: &str,
    hint: &str,
    lens: impl for<'a> Fn(&'a mut State) -> Option<&'a mut TextEdit> + 'static,
    k: &Kit,
) -> El {
    let input = TextArea::new(edit).plain().label(title).placeholder(hint).width(None).auto_grow(3, 8).return_inserts_newline(true).on_edit_opt(lens);
    boxed(k).px(16.0).py(9.0).child(input.build(&super::clear(k, k.ty.ui)))
}

/// A select kept open by `State::menu`.
pub fn pick(
    s: &State,
    key: &str,
    title: &str,
    options: Vec<SelectOption>,
    current: &str,
    choose: impl Fn(&mut State, &str) + Clone + 'static,
    k: &Kit,
    layer: &mut Vec<El>,
) -> El {
    pick_tx(s, key, title, options, current, move |s, value, _| choose(s, value), k, layer)
}

/// The same, for a choice that also changes the window.
pub fn pick_tx(
    s: &State,
    key: &str,
    title: &str,
    options: Vec<SelectOption>,
    current: &str,
    choose: impl Fn(&mut State, &str, &mut rune::Tx) + Clone + 'static,
    k: &Kit,
    layer: &mut Vec<El>,
) -> El {
    let toggled = key.to_owned();
    Select::options(key, options)
        .label(title)
        .fill()
        .current(Some(current))
        .open(s.menu.as_deref() == Some(key))
        .on_toggle(move |s: &mut State| s.menu = if s.menu.is_none() { Some(toggled.clone()) } else { None })
        .on_close(|s: &mut State| s.menu = None)
        .on_choose(move |s: &mut State, value: &str, tx| {
            s.menu = None;
            choose(s, value, tx)
        })
        .build(&super::theme::picker(k), layer)
}

fn bot(k: &Kit, form: &BotForm, window: f32) -> Dialog {
    let ready = !form.name.text.trim().is_empty();
    let name = line(&form.name, "Name", "Name your Bot", edit!(Bot, name), State::create_bot, "bot-name", k);
    let body = col()
        .w_full()
        .pt(26.0)
        .gap(12.5)
        .child(row().w_full().justify_center().child(still(form.look, 90.0, k.dark, Still::Front)))
        .child(field(k, "Name", name))
        .child(
            col()
                .w_full()
                .mt(-3.0)
                .gap(3.5)
                .child(row().w_full().center_y().justify_between().child(name_of(k, "Avatar")).child(styles(k, form.look)))
                .child(choices(k, form.look, false)),
        );
    sheet(k, Dialog::new("bot-sheet", "Create new Bot").width(440.0), "Create new Bot", within(body, 520.0, window), buttons(k, "Create", ready, State::create_bot))
}

/// Changes the look in the open form. A bot that exists is saved at once.
fn set_look(s: &mut State, look: Look) {
    if let Some(form) = s.bot_form() {
        form.look = look
    }
    s.update_bot(Setting::Look)
}

/// The kinds of faces: the mochis, and then the ways Bloub draws its own.
pub fn styles(k: &Kit, look: Look) -> El {
    let pills = [MOCHI].into_iter().chain(0..MOCHI).map(|style| {
        let name = STYLES[style];
        let on = look.style == style;
        let pill = row().key(format!("style-{name}")).h(22.0).px(8.0).center_y().radius(11.0).role("radio").checked(on).label(capital(name)).focusable(true);
        let pill = if on { pill.fill(k.c.layer_03) } else { pill.hover_fill(k.c.hover) };
        pill.on_press(move |s: &mut State| set_look(s, Look { style, ..look }))
            .child(label(capital(name), k.ty.small, if on { k.c.text_base } else { k.c.text_muted }))
    });
    row().gap(2.0).role("radiogroup").label("Style").children(pills)
}

/// The shapes and colors a bot's face can have. `small` fits the side panel.
pub fn choices(k: &Kit, look: Look, small: bool) -> El {
    let (face, line, dot, ring) = if small { (28.0, 42.0, 17.0, 23.0) } else { (35.0, 57.0, 22.0, 28.0) };
    let choice = |key: String, name: &str, on: bool, height: f32, new: Look| {
        row()
            .key(key)
            .h(height)
            .grow(1.0)
            .min_w(0.0)
            .center()
            .role("radio")
            .checked(on)
            .label(capital(name))
            .help(capital(name))
            .focusable(true)
            .on_press(move |s: &mut State| set_look(s, new))
    };
    let shapes: Vec<El> = avatar::shapes(look.style)
        .iter()
        .enumerate()
        .map(|(shape, (name, _))| {
            let (new, on) = (Look { shape, ..look }, look.shape == shape);
            let mut picture = el().size(face, face);
            if on && look.is_mochi() {
                let size = face * 1.32;
                picture = picture.child(el().size(size, size).radius(size * 0.3).fill(k.c.layer_03).absolute((face - size) / 2.0, (face - size) / 2.0))
            } else if on {
                // The picked shape has a pale outline: the same shape twice, larger, behind it.
                let behind = |color, size: f32, dark| {
                    let edge = (face - size) / 2.0;
                    still(Look { style: 0, shape, color }, size, dark, Still::Home).absolute(edge, edge)
                };
                picture = picture.child(behind(COLORS.len() - 1, face * 1.26, k.dark).layer_opacity(0.5)).child(behind(0, face * 1.2, !k.dark).layer_opacity(if k.dark { 0.55 } else { 1.0 }))
            }
            picture = picture.child(still(new, face, k.dark, Still::Home).absolute(0.0, 0.0));
            choice(format!("shape-{name}"), name, on, line, new).child(picture)
        })
        .collect();
    let mut shapes = shapes.into_iter();
    let first = row().w_full().children(shapes.by_ref().take(SHAPES.len() / 2));
    let colors = COLORS.iter().enumerate().map(|(color, name)| {
        let (new, on) = (Look { color, ..look }, look.color == color);
        let ink = new.color(k.dark).unwrap_or(if k.dark { Color::WHITE } else { Color::BLACK });
        let circle = row().size(ring, ring).center().radius(ring / 2.0).child(el().size(dot, dot).radius(dot / 2.0).fill(ink));
        let circle = if on { circle.border(1.0, k.c.layer_04) } else { circle };
        choice(format!("color-{name}"), name, on, if small { 40.0 } else { 56.0 }, new).child(circle)
    });
    let side = if small { 6.0 } else { 12.5 };
    super::card(k)
        .child(col().w_full().px(side).py(if small { 5.0 } else { 9.0 }).role("radiogroup").label("Shape").child(first).child(row().w_full().children(shapes)))
        .child(row().w_full().px(16.0).child(super::theme::hairline(k)))
        .child(row().w_full().px(side).role("radiogroup").label("Color").children(colors))
}

/// The page of looks in a bot's settings.
pub fn looks(k: &Kit, look: Look) -> El {
    col()
        .key("looks")
        .w_full()
        .gap(10.0)
        .items_center()
        // A mochi can be taller than its place. The others have the room too, so nothing moves when the
        // style changes.
        .child(row().pt(14.0).child(still(look, 84.0, k.dark, Still::Front)))
        .child(styles(k, look))
        .child(choices(k, look, true))
}

/// Who drew the looks that aren't ours. It is the last thing on the page, where it moves nothing.
pub fn credit(k: &Kit, look: Look) -> Option<El> {
    let credit = Button::new("Avatars by Bloub")
        .variant(ButtonVariant::GhostFaint)
        .control_size(ControlSize::Mini)
        .on_press(|s: &mut State, tx: &mut rune::Tx| open_link(s, BLOUB, tx));
    (!look.is_mochi()).then(|| row().w_full().justify_center().child(credit.build(k).key("credit")))
}

fn channel(s: &State, k: &Kit, form: &ChannelForm, window: f32, layer: &mut Vec<El>) -> Dialog {
    let members = s.bots.iter().map(|bot| {
        let id = bot.id.clone();
        row().w_full().gap(8.0).center_y().child(avatar(s, k, &bot.id, 20.0)).child(
            Checkbox::new(form.members.contains(&bot.id))
                .label(&*bot.name)
                .on_toggle(move |s: &mut State| {
                    let Sheet::Channel(form) = &mut s.sheet else { return };
                    match form.members.iter().position(|m| *m == id) {
                        Some(at) => _ = form.members.remove(at),
                        None => form.members.push(id.clone()),
                    }
                    if !form.members.contains(&form.lead) {
                        form.lead = form.members.first().cloned().unwrap_or_default()
                    }
                })
                .build(k),
        )
    });
    let lead = pick(
        s,
        "lead",
        "Lead",
        form.members.iter().map(|id| SelectOption::new(id.clone(), s.name(id))).collect(),
        &form.lead,
        |s, value| {
            if let Sheet::Channel(form) = &mut s.sheet {
                form.lead = value.to_owned()
            }
        },
        k,
        layer,
    );
    let ready = !form.name.text.trim().is_empty() && !form.members.is_empty();
    let body = col()
                .w_full()
                .pt(12.0)
                .gap(12.5)
                .child(field(k, "Name", line(&form.name, "Name", "Website launch", edit!(Channel, name), State::save_channel, "channel-name", k)))
                .child(field(
                    k,
                    "Instructions",
                    area(&form.instructions, "Instructions", "What this group is for", edit!(Channel, instructions), k),
                ))
                .child(field(k, "Bots", boxed(k).px(16.0).py(10.0).gap(8.0).children(members)))
                .child(field(k, "Lead", boxed(k).px(7.5).child(lead)))
                .child(col().px(16.0).items_center().child(label("The lead takes messages that aren't for a particular bot.", k.ty.small, k.c.text_faint).wrap().w_full().min_w(0.0)));
    sheet(k, Dialog::new("channel-sheet", "Group Settings").width(440.0), "Group Settings", within(body, 460.0 + 30.0 * s.bots.len() as f32, window), buttons(k, "Save", ready, State::save_channel))
}

fn routine(s: &State, k: &Kit, form: &RoutineForm, window: f32, layer: &mut Vec<El>) -> Dialog {
    let mut kinds: Vec<SelectOption> = KINDS.iter().map(|(kind, title)| SelectOption::new(*kind, *title)).collect();
    if form.other.is_some() {
        kinds.push(SelectOption::new("other", "Custom"))
    }
    let kind = pick(
        s,
        "kind",
        "Repeats",
        kinds,
        &form.kind,
        |s, value| {
            let Sheet::Routine(form) = &mut s.sheet else { return };
            if (value == "hourly") != (form.kind == "hourly") {
                form.time = TextEdit::new(if value == "hourly" { "0" } else { "09:00" })
            }
            form.kind = value.to_owned()
        },
        k,
        layer,
    );
    let mut when = row().w_full().gap(12.0).items_end().child(col().grow(1.0).min_w(0.0).child(field(k, "Repeats", boxed(k).px(7.5).child(kind))));
    let days: Option<Vec<SelectOption>> = match form.kind.as_str() {
        "weekly" => Some(WEEKDAYS.iter().enumerate().map(|(i, day)| SelectOption::new(i.to_string(), *day)).collect()),
        "monthly" => Some((1..=31).map(|day| SelectOption::new(day.to_string(), day.to_string())).collect()),
        _ => None,
    };
    if let Some(days) = days {
        let current = if form.kind == "weekly" { form.day.min(6) } else { form.day.max(1) }.to_string();
        let day = pick(
            s,
            "day",
            "Day",
            days,
            &current,
            |s, value| {
                if let Sheet::Routine(form) = &mut s.sheet {
                    form.day = value.parse().unwrap_or(1)
                }
            },
            k,
            layer,
        );
        when = when.child(col().grow(1.0).min_w(0.0).child(field(k, "Day", boxed(k).px(7.5).child(day))))
    }
    if form.kind != "other" {
        let title = if form.kind == "hourly" { "Minute" } else { "Time" };
        when = when.child(col().w(90.0).child(field(k, title, line(&form.time, title, "09:00", edit!(Routine, time), State::save_routine, "routine-time", k))))
    }
    let ready = !form.name.text.trim().is_empty() && !form.instruction.text.trim().is_empty();
    let title = if form.id.is_some() { "Edit Routine" } else { "New Routine" };
    let body = col()
                .w_full()
                .pt(12.0)
                .gap(12.5)
                .child(field(k, "Name", line(&form.name, "Name", "Morning summary", edit!(Routine, name), State::save_routine, "routine-name", k)))
                .child(field(
                    k,
                    "What to do",
                    area(&form.instruction, "What to do", "Summarise what changed since yesterday", edit!(Routine, instruction), k),
                ))
                .child(when);
    let save = buttons(k, if form.id.is_some() { "Save" } else { "Create" }, ready, State::save_routine);
    sheet(k, Dialog::new("routine-sheet", title).width(480.0), title, within(body, 440.0, window), save)
}

fn delete(s: &State, k: &Kit, target: &Target) -> Dialog {
    let (title, body) = match target {
        Target::Bot(id) => (format!("Delete {}?", s.name(id)), "Its chat, memory and routines go too. You can't undo this."),
        Target::Channel(id) => {
            let name = s.channels.iter().find(|c| c.id == *id).map_or("this group", |c| &c.name);
            (format!("Delete {name}?"), "Its messages go too. The bots stay. You can't undo this.")
        }
        Target::Thread(_) => ("Delete this thread?".into(), "The chat stays as it is. You can't undo this."),
        Target::Routine(id) => {
            let name = s.routines.iter().find(|r| r.id == *id).map_or("this routine", |r| &r.name);
            (format!("Delete {name}?"), "It stops running. You can't undo this.")
        }
    };
    // As the Mac asks: the question and what it means on the left, and the two answers under them. Escape or
    // Cancel closes it.
    let ends = row()
        .w_full()
        .pt(22.0)
        .gap(10.0)
        .child(wide(k, "cancel", "Cancel", k.c.text_base.alpha(if k.dark { 0.12 } else { 0.07 }), k.c.text_base, true, close).h(36.0).radius(18.0))
        .child(wide(k, "delete", "Delete", delete_red(k), Color::WHITE, true, State::delete).h(36.0).radius(18.0));
    let heading = label(&title, TextStyle::new(17.0, 500.0), k.c.text_base).wrap().w_full().min_w(0.0).key("delete-title");
    let words = label(body, TextStyle::new(14.5, 400.0), k.c.text_muted).wrap().w_full().min_w(0.0).key("delete-words");
    let all = col().w_full().px(22.0).pt(22.0).pb(18.0).gap(10.0).child(heading).child(words).child(ends);
    Dialog::alert("delete-sheet", title).width(340.0).header(false).body_padded(false).child(all)
}

/// A clear red for a button that deletes, as the Mac's own. The theme's danger color is too dark for a fill.
fn delete_red(k: &Kit) -> Color {
    rune::hex(if k.dark { "#e5484d" } else { "#dc4446" }).unwrap_or(k.c.danger.fg)
}

pub fn capital(word: &str) -> String {
    let mut chars = word.chars();
    chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}
