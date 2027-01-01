//! The details of the open chat: who it is, its screen, routines and memory, and its settings.
use super::sheets::{credit, looks, pick};
use super::theme::{self, title};
use super::{ADD, COG, PAUSE, PENCIL, RELOAD, avatar, bar, card, bare, inside, label, round, sidebar, time};
use crate::browser;
use crate::forms::{LEVELS, RoutineForm, Setting, Sheet, Target, can_ask, describe};
use crate::motion::{Still, still};
use crate::state::{Chat, File, Naming, Pane, Panel, State};
use crate::types::{Bot, Routine};
use rune::{Color, Cursor, El, Phase, ScrollSpec, TextStyle, col, el, row};
use rune_kit::{Button, ButtonVariant, IconButton, IconButtonVariant, Kit, Menu, MenuItem, Placement, SelectOption, Switch, TextArea, TextInput, glyphs};
use serde_json::{Value, json};

pub fn view(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let is_bot = s.open_bot().is_some();
    let home = !is_bot || matches!(s.panel, Panel::Home | Panel::Members | Panel::Memory);
    let heading = match &s.panel {
        Panel::Home | Panel::Members | Panel::Memory => "",
        Panel::Settings => "Bot Settings",
        Panel::Screen => "Screen",
        Panel::Routine(_) => "Routine",
        Panel::Thread(_) => "Thread",
    };
    let mut top = bar();
    let edit = |s: &mut State| match &s.open {
        Some(Chat::Channel(id)) => {
            let id = id.clone();
            s.edit_channel(&id)
        }
        _ => s.show_panel(Panel::Settings),
    };
    top = top.child(if home {
        round(&COG, if is_bot { "Bot settings" } else { "Group settings" }, edit, k).key("panel-gear")
    } else {
        round(&glyphs::CHEVRON_LEFT, "Back", |s: &mut State| s.show_panel(Panel::Home), k).key("panel-back")
    });
    top = top.child(row().grow(1.0).min_w(0.0).justify_center().child(label(heading, k.ty.body_medium, k.c.text_base)));
    if let Panel::Thread(id) = &s.panel {
        let id = id.clone();
        top = top.child(round(&super::TRASH, "Delete thread", move |s: &mut State| s.sheet = Sheet::Delete(Target::Thread(id.clone())), k).key("thread-delete"))
    }
    top = top.child(round(&glyphs::CLOSE, "Close", State::toggle_details, k).key("panel-close"));
    let body = match &s.panel {
        _ if !is_bot => group(s, k),
        Panel::Home | Panel::Members => home_page(s, k, layer),
        Panel::Settings => settings(s, k, layer),
        Panel::Memory => memory(s, k, layer),
        Panel::Screen => browser(s, k),
        Panel::Thread(id) => super::thread::view(s, k, id),
        Panel::Routine(id) => match s.routines.iter().find(|r| r.id == *id) {
            Some(r) => routine(k, r),
            None => hint(k, "This routine has been deleted."),
        },
    };
    col().key("panel").w_full().h_full().child(top).child(col().w_full().grow(1.0).min_h(0.0).px(16.0).pb(16.0).child(body))
}

fn list(key: &str) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).gap(8.0).scroll(ScrollSpec::default())
}

fn hint(k: &Kit, words: &str) -> El {
    label(words, k.ty.ui, k.c.text_faint).wrap().w_full()
}

fn heading(k: &Kit, title: &str) -> El {
    row().key(format!("heading-{title}")).w_full().h(26.0).mt(16.5).px(12.0).center_y().child(label(title, k.ty.small, k.c.text_muted).grow(1.0))
}

/// Something in the details that opens when pressed.
fn opens<M>(k: &Kit, key: String, title: String, press: impl rune::IntoPressHandler<M>) -> El {
    row()
        .key(key)
        .w_full()
        .min_h(48.0)
        .px(12.0)
        .py(4.0)
        .gap(10.0)
        .center_y()
        .radius(14.0)
        .continuous_corners()
        .hover_fill(k.c.hover)
        .role("button")
        .label(title)
        .focusable(true)
        .on_press(press)
}

fn small(icon: &'static rune::Icon, title: &str, press: impl Fn(&mut State) + 'static, k: &Kit) -> El {
    IconButton::new(icon)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(rune_kit::ControlSize::Small)
        .label(title)
        .help(title)
        .on_press(press)
        .build(k)
}

/// The name or label, which turns into a field when pressed.
fn naming(s: &State, k: &Kit, what: Naming, shown: &str, empty: &str, font: TextStyle) -> El {
    if let Some((_, edit)) = s.naming.as_ref().filter(|(now, _)| *now == what) {
        return TextInput::new(edit)
            .label(empty)
            .placeholder(empty)
            .width(Some(220.0))
            .on_edit_opt(|s: &mut State| s.naming.as_mut().map(|(_, edit)| edit))
            .on_submit(|s: &mut State, _| s.save_naming())
            .on_key_preview(|s: &mut State, event, _| {
                let leaves = event.key == rune::Key::Escape;
                if leaves {
                    s.naming = None
                }
                leaves
            })
            .build(k)
            .key("naming");
    }
    let (words, ink) = match (shown.is_empty(), what) {
        (true, _) => (empty, k.c.text_faint),
        (_, Naming::Name) => (shown, k.c.text_base),
        _ => (shown, k.c.text_muted),
    };
    row()
        .key(if what == Naming::Name { "edit-name" } else { "edit-label" })
        .max_w(250.0)
        .px(8.0)
        .py(3.0)
        .radius(8.0)
        .hover_fill(k.c.hover)
        .role("button")
        .label(if what == Naming::Name { "Rename" } else { "Change label" })
        .focusable(true)
        .on_press(move |s: &mut State| s.start_naming(what))
        .child(label(words, font, ink).truncate().min_w(0.0))
}

/// The kit for a field in a card, whose hint is as dark as other quiet words.
fn pale(k: &Kit) -> Kit {
    let mut inner = inside(k, TextStyle { line_height: 20.0, ..k.ty.small });
    inner.c.text_faint = k.c.text_faint;
    inner
}

/// What the bot is for, saved with a button once it has changed.
fn about(s: &State, k: &Kit, bot: &Bot) -> Option<El> {
    let form = s.form.as_ref()?;
    let job = TextArea::new(&form.description)
        .plain()
        .label("About")
        .placeholder("Add a description")
        .width(None)
        .auto_grow(1, 8)
        .return_inserts_newline(true)
        .on_edit_opt(|s: &mut State| s.form.as_mut().map(|f| &mut f.description))
        .build(&pale(k))
        .key("bot-job");
    let save = (bot.description != form.description.text.trim())
        .then(|| row().w_full().justify_end().child(Button::new("Save").on_press(|s: &mut State| s.update_bot(Setting::Description)).build(k).key("save-job")));
    Some(card(k).key("about").px(12.0).py(8.75).gap(8.0).child(job).children(save))
}

fn home_page(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(bot) = s.open_bot() else { return col() };
    // Paused ones go last.
    let (on, paused): (Vec<_>, Vec<_>) = s.routines.iter().partition(|r| r.active);
    let rows = on.into_iter().chain(paused).map(|r| {
        let (id, flip, active) = (r.id.clone(), r.id.clone(), r.active);
        let on = Switch::new(active)
            .label(&*r.name)
            .hide_label()
            .track_on_color(rune::hex("#3c7eeb").unwrap_or(k.c.text_accent))
            .on_toggle(move |s: &mut State| s.set_routine_active(&flip, !active));
        // A run stopped the routine, so it wants a look.
        let alert = (!r.paused_by_run.is_null()).then(|| el().absolute(12.0, 0.0).size(7.0, 7.0).radius(3.5).fill(k.c.warning.icon).label("Needs attention"));
        opens(k, format!("routine-{id}"), r.name.clone(), move |s: &mut State| s.show_panel(Panel::Routine(id.clone())))
            .child(el().size(18.0, 18.0).child(rune::icon(if active { &glyphs::CLOCK } else { &PAUSE }, 18.0).color(k.c.icon_muted)).children(alert))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(label(&r.name, k.ty.ui, k.c.text_base).truncate())
                    .child(label(if active { describe(&r.trigger.schedule) } else { "Paused".into() }, k.ty.small, k.c.text_muted).truncate()),
            )
            .child(on.build(k).key(format!("switch-{}", r.id)))
    });
    let routines = card(k).py(3.0).children(rows);
    let routines = if s.routines.is_empty() {
        routines.px(12.0).py(9.0).child(hint(k, "Ask in chat to set a routine."))
    } else {
        routines
    };
    let new = small(&glyphs::PLUS, "New routine", |s| s.sheet = Sheet::Routine(RoutineForm::new(None)), k).key("new-routine");
    // On a Mac that uses a gateway, the bot's computer is the gateway, live.
    let far = s.macs.gateway.is_some();
    let gateway = s.look.as_ref().filter(|l| far && l.picture().is_some());
    gateway.inspect(|l| l.seen());
    let live = gateway.and_then(|l| l.frame.as_ref());
    let awake = (gateway.is_some() || s.browser.tabs.iter().any(|t| t.owner_bot_id == bot.id)) && !(far && (s.link.is_none() || s.macs.away.is_some()));
    let mut screen = el().w(64.0).h(40.0).radius(8.0).continuous_corners().border(0.5, k.c.border_muted).fill(k.c.layer_03);
    screen = match live.or(s.view.as_ref().and_then(|v| v.frame.as_ref()).filter(|_| !far)) {
        // The gateway's screen is blurred on the card, as it is only a sign of life there.
        _ if gateway.is_some_and(|l| l.video.is_some()) => {
            let look = gateway.unwrap();
            screen.native_surface(&look.surface, rune::SurfaceFit::Fill).clip_x().clip_y().child(el().w_full().h_full().radius(8.0).backdrop_blur(4.0))
        }
        Some(frame) if live.is_some() => screen.pixels(frame.image.pixels()).clip_x().clip_y().child(el().w_full().h_full().radius(8.0).backdrop_blur(4.0)),
        Some(frame) => screen.pixels(frame.image.pixels()),
        // While nothing is open, the bot sleeps in front of it.
        None => screen
            .gradient(k.c.surface_raised.alpha(0.7), k.c.surface_raised.alpha(0.0))
            .child(still(super::look(s, &bot.id), 26.0, k.dark, if awake { Still::Front } else { Still::Asleep }).absolute(19.0, 9.0))
            .children((!awake).then(|| label("z", theme::tiny(k), k.c.text_faint).absolute(46.0, 3.0))),
    };
    let title = format!("{}'s computer", bot.name);
    // While the gateway can't be reached, the card says so and tries again when pressed.
    let cut_off = far && (s.link.is_none() || s.macs.away.is_some());
    let words = match () {
        _ if cut_off => "Not connected",
        _ if far && s.look.as_ref().is_some_and(|l| l.fault.is_some()) => "Not shown",
        // Nothing streams until the card is clicked.
        _ if far && s.look.is_none() => "Click to watch",
        _ if awake => "Awake",
        _ => "Asleep",
    };
    let state = label(words, theme::tiny(k), if awake { k.c.success.fg } else { k.c.text_faint }).key("screen-state");
    // On a Mac that uses a gateway the card is only ever the gateway's screen, never the browser.
    let computer = match () {
        _ if cut_off => opens(k, "screen-preview".into(), title.clone(), |s: &mut State| s.macs.poke.store(true, std::sync::atomic::Ordering::SeqCst))
        .help(format!("Connect to {} again", s.their_mac())),
        _ if far => opens(k, "screen-preview".into(), title.clone(), |s: &mut State, tx: &mut rune::Tx| s.show_look(true, tx)).help("Show its screen"),
        _ => opens(k, "screen-preview".into(), title.clone(), |s: &mut State| s.show_panel(Panel::Screen)).help("Open its browser"),
    };
    let computer = computer
        .min_h(61.0)
        .child(col().grow(1.0).min_w(0.0).child(label(title, k.ty.small, k.c.text_base).truncate()).child(state))
        .child(screen);
    let why_not = match () {
        _ if cut_off => Some(format!("{} can't be reached. Mochis keeps trying; click the card to try now.", s.their_mac())),
        _ => s.look.as_ref().filter(|l| far && l.frame.is_none()).and_then(|l| l.fault.clone()),
    };
    let idea = suggested(s, k, bot);
    // While making one is suggested, there is nothing more to say about routines.
    let routines = idea.is_none().then(|| [heading(k, "Routines").child(new), routines.key("routines")]);
    list("details")
        .gap(4.0)
        .child(who(s, k, bot))
        .child(heading(k, "About"))
        .children(about(s, k, bot))
        .children(idea)
        .children(routines.into_iter().flatten())
        .child(heading(k, "Computer"))
        .child(card(k).key("computer").child(computer))
        // Why the gateway's screen isn't on the card, such as a setting to turn on there.
        .children(why_not.map(|why| col().w_full().px(14.0).pt(2.0).child(label(why, k.ty.small, k.c.text_muted).wrap().w_full().min_w(0.0)).key("screen-why")))
        .children(voice(s, k, layer).into_iter().flatten())
}

/// The voice of a call. Every bot has the same one.
fn voice(s: &State, k: &Kit, layer: &mut Vec<El>) -> Option<[El; 2]> {
    s.hears().then(|| {
        let mut small = k.clone();
        (small.ty.ui, small.ty.ui_medium, small.ty.ui_compact) = (k.ty.small, k.ty.small, k.ty.small);
        let choose = row().child(super::settings::voices(s, "panel-voice", &small, layer));
        let choose = row().h(24.0).center_y().radius(6.0).border(0.5, k.c.border_base).child(choose);
        let line = row().w_full().min_h(39.0).pl(12.0).pr(8.0).gap(8.0).center_y().child(label("Voice", k.ty.small, k.c.text_base).grow(1.0)).child(choose);
        [heading(k, "Voice chat"), card(k).key("voice").child(line)]
    })
}

/// Something worth setting up, until there is a routine or the user hides it.
fn suggested(s: &State, k: &Kit, bot: &Bot) -> Option<El> {
    if !s.routines.is_empty() || s.prefs.unsuggested.contains(&bot.id) {
        return None;
    }
    let id = bot.id.clone();
    let hide = move |s: &mut State| {
        s.prefs.unsuggested.push(id.clone());
        s.save_prefs()
    };
    let hide = row().key("hide-suggested").px(6.0).radius(8.0).hover_fill(k.c.hover).role("button").label("Hide").focusable(true).on_press(hide);
    let idea = opens(k, "suggest-routine".into(), "Create a routine".into(), |s: &mut State| s.sheet = Sheet::Routine(RoutineForm::new(None)))
        .help("Work it does on a schedule")
        .min_h(36.0)
        .px(15.0)
        .child(rune::icon(&glyphs::CLOCK, 18.0).color(k.c.icon_muted))
        .child(label("Create a routine", k.ty.small, k.c.text_base).grow(1.0));
    let head = heading(k, "Suggested").child(hide.child(label("Hide", k.ty.small, k.c.text_muted)));
    Some(col().key("suggested").w_full().gap(4.0).child(head).child(card(k).py(4.0).child(idea)))
}

/// The details of a group: its bots and what it is for.
fn group(s: &State, k: &Kit) -> El {
    let Some(Chat::Channel(id)) = &s.open else { return col() };
    let Some(c) = s.channel(id) else { return col() };
    let mut small = k.clone();
    small.ty.ui = k.ty.small;
    let people = c.members.iter().map(|m| {
        let id = m.agent_id.clone();
        let mut line = sidebar::person(s, &small, &id).h(40.0);
        if c.lead_agent_id == id {
            line = line.child(label("Lead", k.ty.small, k.c.text_faint))
        }
        line.key(format!("member-{id}"))
            .hover_fill(k.c.hover)
            .role("button")
            .label(s.name(&id))
            .focusable(true)
            .on_press(move |s: &mut State| s.show(Chat::Bot(id.clone())))
    });
    let tabs = row().pt(20.0).mb(-4.5).gap(2.0).role("tablist").child(tab(s, k, "Details", Panel::Home)).child(tab(s, k, "Members", Panel::Members));
    let all = list("details").gap(4.0).child(
        col()
            .w_full()
            .items_center()
            .pt(12.0)
            .child(super::face(s, k, &Chat::Channel(id.clone()), 68.0))
            .child(col().w_full().pt(11.5).items_center().child(label(&c.name, title(), k.c.text_base).wrap().w_full().min_w(0.0).align(rune::Align::Center)))
            .child(tabs),
    );
    if s.panel == Panel::Members {
        let edit = id.clone();
        let add = row()
            .key("add-member")
            .w_full()
            .h(40.0)
            .px(8.0)
            .gap(10.0)
            .center_y()
            .radius(10.0)
            .hover_fill(k.c.hover)
            .role("button")
            .label("Add member")
            .focusable(true)
            .on_press(move |s: &mut State| s.edit_channel(&edit))
            .child(row().w(28.0).justify_center().child(rune::icon(&ADD, 12.0).color(k.c.icon_muted)))
            .child(label("Add member", k.ty.small, k.c.text_muted));
        return all.child(col().w_full().pt(22.0).children(people).child(add));
    }
    let about = if c.instructions.is_empty() {
        hint(k, "Say what this group is for in its settings.")
    } else {
        label(&c.instructions, k.ty.ui, k.c.text_base).wrap().selectable(true)
    };
    all.child(heading(k, "About")).child(card(k).px(12.0).py(9.0).child(about))
}

/// One of the tabs under a name.
fn tab(s: &State, k: &Kit, title: &'static str, to: Panel) -> El {
    let on = s.panel == to;
    let ink = if on { k.c.text_base } else { k.c.text_muted };
    let body = row().key(format!("tab-{title}")).h(26.0).px(8.0).center_y().radius(13.0).role("tab").label(title).a11y_selected(on).focusable(true);
    let body = if on { body.fill(k.c.text_base.alpha(0.07)) } else { body.hover_fill(k.c.hover) };
    body.on_press(move |s: &mut State| s.show_panel(to.clone())).child(label(title, k.ty.small, ink))
}

/// The bot's face, name and label, which change when pressed, and the two tabs.
fn who(s: &State, k: &Kit, bot: &Bot) -> El {
    let picture = el()
        .key("edit-look")
        .mt(12.0)
        .mb(9.0)
        .radius(16.0)
        .role("button")
        .label("Change its look")
        .help("Change its look")
        .focusable(true)
        .on_press(|s: &mut State| s.show_panel(Panel::Settings))
        .child(avatar(s, k, &bot.id, 68.0).key(super::face_key(&bot.id, 68.0)));
    let tabs = row().pt(16.5).mb(-4.5).gap(2.0).role("tablist").child(tab(s, k, "Activity", Panel::Home)).child(tab(s, k, "Library", Panel::Memory));
    col()
        .w_full()
        .items_center()
        .child(picture)
        .child(naming(s, k, Naming::Name, &bot.name, "Name", title()))
        .children((!bot.title.is_empty()).then(|| naming(s, k, Naming::Label, &bot.title, "Add a label", k.ty.small)))
        .child(tabs)
}

/// Stands for no model, but for adding a tool that has more.
const MORE: &str = "+";

fn thinking(effort: &str) -> String {
    if effort == "xhigh" { "Extra high".into() } else { super::capital(effort) }
}

/// The page behind the gear and the bot's name. Everything but the description saves as it is chosen.
fn settings(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(form) = &s.form else { return hint(k, "Loading") };
    let provider = |id: &str| s.providers.iter().find(|p| p.id == id).map_or(id.to_owned(), |p| p.name().to_owned());
    let models = s.choices().map(|m| {
        // An added tool's models have its name in front of theirs.
        let (tool, name) = m.name.split_once('/').filter(|_| m.provider == "acp").map_or((provider(&m.provider), m.name.as_str()), |(tool, name)| (tool.to_owned(), name));
        SelectOption::new(format!("{}/{}", m.provider, m.id), name).group(tool)
    });
    let models = models.chain([SelectOption::new(MORE, "Add models from another CLI…").group("More")]);
    let model = pick(
        s,
        "model",
        "Model",
        models.collect(),
        &form.model,
        |s, value| {
            if value == MORE {
                s.open_settings(Pane::General);
                return s.start_adding();
            }
            let now = s.form.as_ref().map(|f| f.effort.clone()).unwrap_or_default();
            // It goes on thinking as much, if the new model can.
            let effort = s.model(value).map(|m| if m.supported_reasoning_efforts.contains(&now) { now } else { m.default_reasoning_effort.clone() }).unwrap_or_default();
            let Some(form) = &mut s.form else { return };
            (form.model, form.effort) = (value.to_owned(), effort);
            let tighten = form.level == "ask" && !can_ask(value);
            s.update_bot(Setting::Model);
            if tighten {
                s.choose_level("workspace")
            }
        },
        k,
        layer,
    );
    let efforts = s.model(&form.model).map(|m| m.supported_reasoning_efforts.clone()).unwrap_or_default();
    let effort = pick(
        s,
        "effort",
        "Thinking",
        efforts.iter().map(|e| SelectOption::new(e.clone(), thinking(e))).collect(),
        &form.effort,
        |s, value| {
            if let Some(form) = &mut s.form {
                form.effort = value.to_owned()
            }
            s.update_bot(Setting::Thinking)
        },
        k,
        layer,
    );
    let levels = LEVELS.iter().filter(|(level, ..)| *level != "ask" || can_ask(&form.model));
    let levels = levels.map(|(level, title, _)| SelectOption::new(*level, *title)).collect();
    let level = pick(s, "level", "What it can change", levels, &form.level, State::choose_level, k, layer);
    let meaning = LEVELS.iter().find(|(level, ..)| *level == form.level).map_or("", |(.., meaning)| meaning);
    let field = |title: &str, control: El| {
        row().w_full().min_h(44.0).pl(14.0).pr(4.0).gap(8.0).center_y().child(label(title, k.ty.ui, k.c.text_base).grow(1.0)).child(control)
    };
    let id = form.id.clone().unwrap_or_default();
    let (copy, delete) = (id.clone(), id);
    list("bot-settings")
        .gap(16.0)
        .child(looks(k, form.look))
        .child(card(k).child(field("Label", naming(s, k, Naming::Label, s.open_bot().map_or("", |b| &b.title), "Add a label", k.ty.ui))))
        .child(card(k).child(field("Model", model)).children((!efforts.is_empty()).then(|| field("Thinking", effort))).child(field("Can change", level)))
        .child(
            col()
                .w_full()
                .px(14.0)
                .gap(4.0)
                .child(label(meaning, k.ty.small, k.c.text_muted).wrap())
                .child(label("Choosing less starts a new session. The chat and memory stay.", k.ty.small, k.c.text_faint).wrap()),
        )
        .child(
            row()
                .w_full()
                .flex_wrap()
                .gap(8.0)
                .child(Button::new("Duplicate").on_press(move |s: &mut State| s.duplicate_bot(&copy)).build(k).key("duplicate"))
                .child(
                    Button::new("Delete Bot…")
                        .variant(ButtonVariant::Danger)
                        .on_press(move |s: &mut State| s.sheet = Sheet::Delete(Target::Bot(delete.clone())))
                        .build(k)
                        .key("delete-bot"),
                ),
        )
        .children(credit(k, form.look))
}

/// One routine: what it does, when, and what can be done with it.
fn routine(k: &Kit, r: &Routine) -> El {
    let (id, run, edit, delete, active) = (r.id.clone(), r.id.clone(), r.clone(), r.id.clone(), r.active);
    let next = time::read(&r.trigger.next_run_at).filter(|_| active).map(|at| format!("Next: {}", at.format("%A, %-d %b at %H:%M")));
    let button = |title: &str, key: &str, press: Box<dyn Fn(&mut State)>| Button::new(title).on_press(move |s: &mut State| press(s)).build(k).key(key);
    list("routine")
        .gap(4.0)
        .child(col().w_full().px(12.0).child(label(&r.name, title(), k.c.text_base).wrap()))
        .child(heading(k, "Instruction"))
        .child(col().w_full().px(12.0).child(label(&r.instruction, k.ty.ui, k.c.text_base).wrap().selectable(true)))
        .child(heading(k, "When to run"))
        .child(col().w_full().px(12.0).child(label(if active { describe(&r.trigger.schedule) } else { "Paused".into() }, k.ty.ui, k.c.text_base)))
        .children(next.map(|next| col().w_full().px(12.0).child(label(next, k.ty.small, k.c.text_muted))))
        .child(
            row()
                .w_full()
                .flex_wrap()
                .pt(14.0)
                .gap(8.0)
                .child(button("Test", "test-routine", Box::new(move |s| s.run_routine(&run))))
                .child(button("Edit", "edit-routine", Box::new(move |s| s.sheet = Sheet::Routine(RoutineForm::new(Some(&edit))))))
                .child(button(if active { "Pause" } else { "Resume" }, "pause-routine", Box::new(move |s| s.set_routine_active(&id, !active))))
                .child(
                    Button::new("Delete…")
                        .variant(ButtonVariant::Danger)
                        .on_press(move |s: &mut State| s.sheet = Sheet::Delete(Target::Routine(delete.clone())))
                        .build(k)
                        .key("delete-routine"),
                ),
        )
        .child(col().w_full().pt(10.0).px(12.0).child(hint(k, "Routines run while Mochis is open.")))
}

/// What the bot keeps: the facts it remembers, and its files.
fn memory(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let Some(bot) = s.open_bot() else { return col() };
    let facts = s.memories.iter().map(|m| {
        let (edit, delete) = (m.clone(), m.id.clone());
        let origin = if m.origin == "manual" { "Added by you" } else { "Learned" };
        let change = move |s: &mut State| {
            s.memory = rune::TextEdit::new(&edit.text);
            s.memory.focused = true;
            s.editing_memory = Some(edit.id.clone())
        };
        row()
            .key(format!("memory-{}", m.id))
            .w_full()
            .px(14.0)
            .py(9.0)
            .gap(4.0)
            .center_y()
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(label(m.text.replace('`', ""), k.ty.ui, k.c.text_base).wrap().selectable(true))
                    .child(label(origin, k.ty.small, k.c.text_muted)),
            )
            .child(small(&PENCIL, "Edit", change, k))
            .child(small(&glyphs::CLOSE, "Forget", move |s| s.delete_memory(&delete), k))
    });
    let facts = if s.memories.is_empty() {
        card(k).px(12.0).py(9.0).child(hint(k, "Facts this bot keeps between chats. It adds its own as it works."))
    } else {
        card(k).children(facts)
    };
    let title = if s.editing_memory.is_some() { "Save" } else { "Add" };
    let field = TextArea::new(&s.memory)
        .plain()
        .auto_grow(1, 6)
        .width(None)
        .label("Something to remember")
        .placeholder("Something to remember")
        .on_edit(|s: &mut State| &mut s.memory)
        .on_submit(|s: &mut State, _| s.save_memory())
        .build(&inside(k, k.ty.ui))
        .key("memory-text");
    let save = Button::new(title).on_press(State::save_memory).build(k).key("save-memory");
    let save = (!s.memory.text.trim().is_empty()).then(|| row().w_full().justify_end().child(save));
    let all = library(s, k, bot, layer);
    list("library")
        .gap(4.0)
        .child(who(s, k, bot))
        .child(all)
        .child(heading(k, "Memory"))
        .child(facts)
        .child(card(k).mt(4.0).px(12.0).py(9.0).gap(8.0).child(field).children(save))
}

/// Kinds of file that open in an app when pressed. Any other is only shown in Finder, because a bot
/// can also write files that run.
const OPENS: [&str; 26] = [
    "md", "txt", "pdf", "csv", "tsv", "json", "png", "jpg", "jpeg", "gif", "webp", "heic", "mp4", "mov", "mp3", "wav", "m4a", "docx", "xlsx",
    "pptx", "rtf", "pages", "numbers", "key", "yaml", "toml",
];

/// Whether a file is opened in its own app. Others, as a page that could run scripts, are shown in the Finder.
pub fn opens_itself(name: &str) -> bool {
    OPENS.contains(&extension(name).as_str())
}

fn extension(name: &str) -> String {
    name.rsplit_once('.').map(|(_, end)| end.to_lowercase()).unwrap_or_default()
}

/// The color of a file's picture, by its kind.
fn tint(name: &str, k: &Kit) -> Color {
    let code = match extension(name).as_str() {
        "pdf" | "key" | "pptx" => "#fb2c3f",
        "csv" | "tsv" | "xlsx" | "numbers" => "#13a35f",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "svg" | "mp4" | "mov" => "#905afa",
        "md" | "txt" | "docx" | "rtf" | "pages" => "#1e86fc",
        "html" | "css" | "js" | "ts" | "py" | "rs" | "swift" | "sh" | "json" => "#f98a10",
        _ => return k.c.icon_muted,
    };
    rune::hex(code).unwrap_or(k.c.icon_muted)
}

/// How long ago, as briefly as it can be said.
fn age(changed: i64) -> String {
    match (chrono::Utc::now().timestamp() - changed).max(0) {
        s if s < 60 => "now".into(),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h", s / 3600),
        s => format!("{}d", s / 86400),
    }
}

pub fn show_file(s: &mut State, tx: &mut rune::Tx, path: &std::path::Path, open: bool) {
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let here = s.shared(path);
    let path = here.as_deref().unwrap_or(path);
    // One that isn't kept the same here has to come first. What opens then is a copy.
    if here.is_none() && !s.is_gateway() && !path.starts_with(std::env::temp_dir()) {
        return s.fetch(path, open);
    }
    let done = if open && opens_itself(&name) { tx.open_path(path) } else { tx.reveal_path(path) };
    if let Err(e) = done {
        s.notice = Some(format!("Couldn't open {name}. {e}"))
    }
}

/// The files in the bot's folder, starred ones first.
fn library(s: &State, k: &Kit, bot: &Bot, layer: &mut Vec<El>) -> El {
    let words = s.file_search.text.trim().to_lowercase();
    // What is kept here names folders as they are now, and so does what is compared with it.
    let starred = |f: &File| s.prefs.starred.contains(&crate::relocate::now(&f.path.to_string_lossy()));
    let found = s.files.iter().filter(|f| f.name.to_lowercase().contains(&words));
    let (first, rest): (Vec<_>, Vec<_>) = found.partition(|f| starred(f));
    let rows: Vec<El> = first.into_iter().chain(rest).take(100).map(|f| file(s, k, f, starred(f), layer)).collect();
    file_menu(s, k, layer);
    let search = TextInput::new(&s.file_search).plain().label("Search files").placeholder("Search").width(None).on_edit(|s: &mut State| &mut s.file_search);
    let search = row()
        .w_full()
        .h(36.0)
        .px(12.0)
        .gap(8.0)
        .center_y()
        .radius(18.0)
        .fill(k.c.surface_raised)
        .border(0.5, k.c.border_muted)
        .child(rune::icon(&glyphs::SEARCH, 16.0).color(k.c.icon_muted))
        .child(col().grow(1.0).min_w(0.0).ml(-6.0).child(search.build(&bare(k, k.ty.ui)).key("file-search")));
    let empty = if words.is_empty() { "Pages, files, and apps this Bot makes show up here" } else { "No files with that name" };
    let body = if rows.is_empty() {
        col().w_full().py(26.0).items_center().child(label(empty, k.ty.ui, k.c.text_faint).wrap().w_full().min_w(0.0).max_w(230.0).align(rune::Align::Center))
    } else {
        card(k).padding(4.0).children(rows)
    };
    let folder = if s.is_gateway() { Some(bot.workspace_path.clone().into()) } else { s.macs.shared.folders.get(&bot.id).cloned() };
    let shown = folder.is_some();
    let finder = move |s: &mut State, tx: &mut rune::Tx| {
        if let Some(Err(e)) = folder.as_ref().map(|folder: &std::path::PathBuf| tx.open_path(folder)) {
            s.notice = Some(format!("Couldn't open the folder. {e}"))
        }
    };
    let finder = row().key("show-files").px(6.0).radius(8.0).hover_fill(k.c.hover).role("button").label("Show in Finder").focusable(true).on_press(finder);
    let finder = shown.then(|| finder.child(label("Show in Finder", k.ty.small, k.c.text_faint)));
    let head = heading(k, "Files").children(finder);
    col().w_full().gap(4.0).child(row().w_full().pt(10.0).child(search)).child(head).child(body)
}

/// What rune can show, of what a bot may make.
const PICTURES: [&str; 7] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"];

/// A file of the open bot on this Mac: on the gateway itself, or kept the same here.
fn file_here(s: &State, f: &File) -> Option<std::path::PathBuf> {
    if s.is_gateway() { Some(f.path.clone()) } else { s.shared(&f.path) }
}

/// A picture file that is on this Mac, to show in the window. It is known by when it changed here, as a copy
/// kept the same may not have its new version yet when the gateway says it changed.
fn picture_here(s: &State, f: &File) -> Option<crate::pictures::Item> {
    PICTURES.contains(&extension(&f.name).as_str()).then_some(())?;
    let here = file_here(s, f)?;
    let changed = std::fs::metadata(&here).and_then(|m| m.modified()).ok()?.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() as i64);
    Some(crate::pictures::Item { name: f.name.clone(), source: crate::pictures::Source::File(here, changed), size: [0, 0] })
}

/// Opens a file: a picture in the window, anything else in its own app.
fn open_file(s: &mut State, tx: &mut rune::Tx, f: &File) {
    match picture_here(s, f) {
        Some(item) => {
            s.view_pictures(vec![item], 0);
            tx.focus_when_shown("pictures", false)
        }
        None => show_file(s, tx, &f.path, true),
    }
}

/// What can be done with a file, in its menu and in the one a right click opens.
fn file_items(s: &State, k: &Kit, f: &File, menu: Menu) -> Menu {
    let icon = |icon| rune::icon(icon, 17.0).color(k.c.icon_muted);
    let here = file_here(s, f);
    let item = |title: &str, glyph, act: Box<dyn Fn(&mut State, &mut rune::Tx)>| {
        MenuItem::new(title).lead(icon(glyph)).on_select_tx(move |s: &mut State, tx: &mut rune::Tx| {
            (s.menu, s.file_menu) = (None, None);
            act(s, tx)
        })
    };
    let (open, download, find, copy) = (f.clone(), f.path.clone(), f.path.clone(), f.path.to_string_lossy().into_owned());
    let menu = menu
        .item(item("Open", &glyphs::ARROW_RIGHT, Box::new(move |s, tx| open_file(s, tx, &open))))
        .item(item("Download", &super::DOWNLOAD, Box::new(move |s, _| s.download_file(&download))))
        .item(item(if here.is_some() { "Show in Finder" } else { "Copy to this Mac" }, &super::FOLDER, Box::new(move |s, tx| show_file(s, tx, &find, false))))
        .item(item("Copy path", &glyphs::COPY, Box::new(move |_, tx| tx.copy(copy.clone()))));
    // Only one that is here can go to the Trash. A copy kept the same as the gateway's takes that one along.
    let Some(here) = here else { return menu };
    let gone = f.path.clone();
    menu.custom(row().w_full().px(8.0).py(5.0).role("separator").child(theme::hairline(k))).item(
        item("Move to Trash", &super::TRASH, Box::new(move |_, tx| {
            let gone = gone.clone();
            let trashed = tx.trash_paths([&here], move |s: &mut State, done, _| match done {
                Ok(()) => {
                    s.files.retain(|f| f.path != gone);
                    let path = crate::relocate::now(&gone.to_string_lossy());
                    if s.prefs.starred.contains(&path) {
                        crate::prefs::toggle(&mut s.prefs.starred, &path);
                        s.save_prefs()
                    }
                }
                Err(e) => s.notice = Some(format!("Couldn't move it to the Trash. {e}")),
            });
            if let Err(e) = trashed {
                eprintln!("trash: {e}")
            }
        }))
        .danger(true),
    )
}

/// The menu a right click on a file opens, where it was clicked.
fn file_menu(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some((path, x, y)) = &s.file_menu else { return };
    let Some(f) = s.files.iter().find(|f| f.path == *path) else { return };
    let menu = Menu::new("file-context").at(*x, *y).open(true).min_width(180.0).on_close(|s: &mut State| s.file_menu = None);
    file_items(s, k, f, menu).build_overlay(&theme::menu(k), layer)
}

/// One file. Its age, menu and star show while the pointer is over it.
fn file(s: &State, k: &Kit, f: &File, starred: bool, layer: &mut Vec<El>) -> El {
    let path = f.path.to_string_lossy().into_owned();
    let picture = picture_here(s, f);
    let lead = match picture.as_ref().map(|item| (item.small(s), matches!(&item.source, crate::pictures::Source::File(here, changed) if s.pictures.file_failed(here, *changed)))) {
        Some((Some((pixels, _)), _)) => super::chat::outline(el().size(24.0, 24.0).radius(6.0).pixels_fit(&pixels, rune::SurfaceFit::Fill), 6.0, 0.5, k.c.border_muted),
        Some((None, false)) => el().size(24.0, 24.0).radius(6.0).fill(k.c.layer_02),
        // One that can't be drawn is a file like any other.
        _ => rune::icon(&super::FILE, 18.0).color(tint(&f.name, k)),
    };
    let key = format!("file-menu-{path}");
    let (open, right, star, toggled) = (f.clone(), f.path.clone(), path.clone(), key.clone());
    let is_open = s.menu.as_deref() == Some(&key) || s.file_menu.as_ref().is_some_and(|(p, ..)| *p == f.path);
    let menu = Menu::new(key.clone())
        .trigger(small(&super::MORE, "More", |_| {}, k).key(format!("{key}-open")))
        .open(s.menu.as_deref() == Some(&key))
        .placement(Placement::BottomEnd)
        .min_width(180.0)
        .on_toggle(move |s: &mut State| s.menu = if s.menu.is_none() { Some(toggled.clone()) } else { None })
        .on_close(|s: &mut State| s.menu = None);
    let menu = file_items(s, k, f, menu).build(&super::theme::menu(k), layer);
    let shown = |el: El| if is_open { el } else { el.group_opacity(0.0, 1.0) };
    let mark = small(if starred { &super::STARRED } else { &super::STAR }, if starred { "Remove star" } else { "Star" }, move |s| {
        crate::prefs::toggle(&mut s.prefs.starred, &crate::relocate::now(&star));
        s.save_prefs()
    }, k);
    row()
        .key(format!("file-{path}"))
        .w_full()
        .h(38.0)
        .pl(9.0)
        .pr(5.0)
        .gap(9.0)
        .center_y()
        .radius(10.0)
        .hover_fill(k.c.hover)
        .hover_group()
        .role("button")
        .label(&*f.name)
        .focusable(true)
        // Lit while its menu is open, as a right-clicked row is in the Finder.
        .fill(if s.file_menu.as_ref().is_some_and(|(p, ..)| *p == f.path) { k.c.hover } else { Color::TRANSPARENT })
        .on_press(move |s: &mut State, tx: &mut rune::Tx| open_file(s, tx, &open))
        .on_secondary_press(move |s: &mut State, at, _| (s.menu, s.file_menu) = (None, Some((right.clone(), at.x, at.y))))
        .child(lead)
        .child(label(&f.name, k.ty.ui, k.c.text_base).truncate().grow(1.0).min_w(0.0))
        .child(shown(label(age(f.changed), k.ty.small, k.c.text_faint)))
        .child(shown(menu))
        .child(if starred { mark } else { shown(mark) })
}

fn browser(s: &State, k: &Kit) -> El {
    let tabs = s.browser.tabs.iter().map(|t| {
        let (show, close) = (t.id.clone(), t.id.clone());
        let title = if t.title.is_empty() { &t.url } else { &t.title };
        let on = s.tab().is_some_and(|shown| shown.id == t.id);
        let owner = if t.owner_bot_id.is_empty() { String::new() } else { format!(", {}", s.name(&t.owner_bot_id)) };
        row()
            .key(format!("tab-{}", t.id))
            .w_full()
            .gap(4.0)
            .center_y()
            .child(
                Button::new(format!("{title}{owner}"))
                    .variant(if on { ButtonVariant::Neutral } else { ButtonVariant::GhostMuted })
                    .on_press(move |s: &mut State| s.tab_action("activate", &show, Value::Null))
                    .build(k)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(small(&glyphs::CLOSE, "Close tab", move |s| s.tab_action("close", &close, Value::Null), k))
    });
    let mut out = col().w_full().grow(1.0).min_h(0.0).gap(8.0).children(tabs);
    let address = TextInput::new(&s.address)
        .label("Address")
        .placeholder(s.tab().map_or("Open a page", |t| &t.url))
        .width(None)
        .on_edit(|s: &mut State| &mut s.address)
        .on_submit(|s: &mut State, _| s.browse())
        .build(k)
        .key("address");
    let mut bar = row().w_full().gap(4.0).center_y();
    if let Some(tab) = s.tab() {
        let (back, forward, reload) = (tab.id.clone(), tab.id.clone(), tab.id.clone());
        bar = bar
            .child(small(&glyphs::CHEVRON_LEFT, "Back", move |s| s.tab_action("navigate", &back, json!({"direction": "back"})), k))
            .child(small(&glyphs::CHEVRON_RIGHT, "Forward", move |s| s.tab_action("navigate", &forward, json!({"direction": "forward"})), k))
            .child(small(&RELOAD, "Reload", move |s| s.tab_action("reload", &reload, Value::Null), k))
    }
    out = out.child(bar.child(el().grow(1.0).min_w(0.0).child(address)));
    let Some(frame) = s.view.as_ref().and_then(|v| v.frame.as_ref()) else {
        let words = if s.browser.tabs.is_empty() {
            "The browser your bots share. Its sign-ins are its own, apart from your other browsers."
        } else {
            "Loading the page"
        };
        return out.child(hint(k, words));
    };
    let width = (s.inspector.width() - 33.0).max(1.0);
    let height = width * frame.height / frame.width;
    let send = |s: &mut State, input| {
        if let Some(view) = &s.view {
            view.send(input)
        }
    };
    out.child(
        el().key("page")
            .size(width, height)
            .radius(8.0)
            .border(0.5, k.c.border_muted)
            .pixels(frame.image.pixels())
            .role("application")
            .label("The bot's browser page")
            .cursor(Cursor::Default)
            .focusable(true)
            .on_drag(move |s: &mut State, d, tx| {
                let action = match d.phase {
                    Phase::Down => "down",
                    Phase::Move => "move",
                    Phase::Up => "up",
                };
                send(s, vec![browser::pointer(action, d.x / d.w, d.y / d.h)]);
                tx.live_only()
            })
            .on_wheel(move |s: &mut State, w, tx| {
                send(s, vec![browser::wheel(w.x / width, w.y / height, w.dx, w.dy)]);
                tx.live_only();
                true
            })
            .on_key(move |s: &mut State, event, _| match browser::keys(event) {
                Some(input) => {
                    send(s, input);
                    true
                }
                None => false,
            }),
    )
}

/// The gateway's screen, filling the window, as a bot's computer: the user watches until they take
/// control, and then clicks, scrolls and keys go to the gateway until they stop or press Option twice. The button
/// at the top, Back to chat, or Option twice while watching, closes it and stops the stream.
pub fn look(_: &State, k: &Kit, look: &crate::look::Look, window: (f32, f32)) -> El {
    let white = |a: f32| Color::WHITE.alpha(a);
    let pill = |key: &'static str, words: &str, fill: Color, ink: Color, press: fn(&mut State, &mut rune::Tx)| {
        row().key(key).h(32.0).px(14.0).center().radius(16.0).fill(fill).role("button").label(words).focusable(true).on_press(press).child(label(words, k.ty.ui, ink))
    };
    let shrink = row()
        .key("look-close")
        .size(32.0, 32.0)
        .center()
        .radius(8.0)
        .hover_fill(white(0.08))
        .role("button")
        .label("Back to chat")
        .help("Back to chat")
        .on_press(|s: &mut State, tx: &mut rune::Tx| s.show_look(false, tx))
        .child(rune::icon(&super::SHRINK, 16.0).color(white(0.75)));
    let top = row().w_full().h(44.0).px(10.0).center_y().window_drag().child(el().grow(1.0)).child(shrink);
    let (room_w, room_h) = (window.0 - 48.0, window.1 - 44.0 - 84.0);
    let keycap = |cap: &str| row().h(20.0).px(5.0).center().radius(5.0).fill(white(0.1)).child(label(cap, TextStyle::new(11.5, 500.0), white(0.55)));
    let exit = row().gap(4.0).center_y().child(keycap("⌥")).child(keycap("⌥")).child(label("exit", k.ty.small, white(0.4)));
    let divider = el().w(0.5).h(18.0).fill(white(0.18));
    let bar = |lead: El, end: El| row().key("look-bar").h(46.0).pl(16.0).pr(7.0).gap(12.0).center_y().radius(23.0).fill(white(0.06)).border(0.5, white(0.12)).child(lead).child(divider.clone()).child(exit.clone()).child(end);
    let (screen, under) = match look.picture() {
        Some((wide, tall)) => {
            let scale = (room_w / wide).min(room_h / tall);
            let (width, height) = (wide * scale, tall * scale);
            let control = look.control;
            let screen = el().key("look-screen").size(width, height).radius(6.0).clip_x().clip_y();
            // The video, drawn from the decoder's own frames, or the last picture.
            let screen = match (&look.video, &look.frame) {
                (Some(_), _) => screen.native_surface(&look.surface, rune::SurfaceFit::Fit),
                (None, Some(frame)) => screen.pixels(frame.image.pixels()),
                (None, None) => screen,
            };
            let screen = screen
                .role("application")
                .label("The gateway's screen")
                .cursor(Cursor::Default)
                .focusable(control)
                .on_drag(move |s: &mut State, d, tx| {
                    let action = match d.phase {
                        Phase::Down => "down",
                        Phase::Move => "move",
                        Phase::Up => "up",
                    };
                    let (x, y) = ((d.x / d.w).clamp(0.0, 1.0), (d.y / d.h).clamp(0.0, 1.0));
                    // The helper counts quick presses at one place as a double or triple click.
                    if let Some(look) = &s.look {
                        look.send(json!({"type": "pointer", "action": action, "x": x, "y": y}))
                    }
                    tx.live_only()
                })
                .on_secondary_press_local(move |s: &mut State, p, _| {
                    let (x, y) = ((p.x / width).clamp(0.0, 1.0), (p.y / height).clamp(0.0, 1.0));
                    if let Some(look) = &s.look {
                        look.send(json!({"type": "pointer", "action": "right", "button": "right", "x": x, "y": y}))
                    }
                })
                .on_wheel(move |s: &mut State, w, tx| {
                    let (x, y) = ((w.x / width).clamp(0.0, 1.0), (w.y / height).clamp(0.0, 1.0));
                    if let Some(look) = &s.look {
                        look.send(json!({"type": "scroll", "x": x, "y": y, "dx": w.dx.round(), "dy": w.dy.round()}))
                    }
                    tx.live_only();
                    control
                });
            let under = match control {
                true => bar(
                    row().gap(8.0).center_y().child(rune::icon(&super::POINTER, 16.0).color(white(0.85))).child(label("You're in control", k.ty.ui, white(0.9))),
                    pill("look-stop", "Stop", white(0.1), white(0.9), |s, tx| s.take_control(false, tx)),
                ),
                false => bar(
                    row().gap(8.0).center_y().child(rune::icon(&super::EYE, 16.0).color(white(0.6))).child(label("Watching", k.ty.ui, white(0.65))),
                    pill("look-take", "Take control", Color::WHITE, Color::BLACK, |s, tx| s.take_control(true, tx)),
                ),
            };
            look.seen();
            // What went wrong shows over the bar, as the picture may be the last one.
            let under = col()
                .gap(8.0)
                .items_center()
                .children(look.recent_notice().or(look.fault.as_deref()).map(|f| label(f, k.ty.small, rune::hex("#ff8a80").unwrap_or(Color::WHITE)).wrap().max_w(560.0).min_w(0.0).align(rune::Align::Center).key("look-fault")))
                .child(under);
            (screen, Some(under))
        }
        None => {
            let words = look.fault.as_deref().unwrap_or("Connecting…");
            let waiting = col()
                .key("look-waiting")
                .w(room_w.min(420.0))
                .gap(14.0)
                .items_center()
                .child(label(words, k.ty.ui, white(0.55)).wrap().w_full().min_w(0.0).align(rune::Align::Center).key("look-words"))
                .child(pill("look-back", "Back to chat", white(0.08), white(0.9), |s, tx| s.show_look(false, tx)));
            (waiting, None)
        }
    };
    col()
        .key("look")
        .w_full()
        .h_full()
        .fill(rune::hex("#111111").unwrap_or(Color::BLACK))
        .focusable(true)
        .on_key(|s: &mut State, event, tx| {
            let control = s.look.as_ref().is_some_and(|l| l.control);
            if !control {
                // Only watching: Escape goes back to the chat, and nothing reaches the gateway.
                if event.key == rune::Key::Escape {
                    s.show_look(false, tx);
                    return true;
                }
                return false;
            }
            match crate::look::key(event) {
                Some(said) => {
                    if let Some(look) = &s.look {
                        look.send(said)
                    }
                    true
                }
                None => false,
            }
        })
        .child(top)
        .child(col().w_full().grow(1.0).min_h(0.0).center().child(screen))
        .child(row().w_full().min_h(84.0).pb(12.0).center().children(under))
}
