//! The app's settings. What can be found out isn't asked: which tools are signed in, how to take
//! dictation, and whether the Mac allows notifications.
use super::sheets::{pick, pick_tx};
use super::theme::hairline;
use super::{CLOUD, CURSOR, GEAR, INFO, KEYS, MACS, PHONE, SHIELD, card, label, open_link, time, wash};
use crate::avatar::BLOUB;
use crate::engine::VERSION;
use crate::prefs::Theme;
use crate::rules::{Kind, Rule};
use crate::state::{Pane, RuleForm, State};
use crate::tools::Adding;
use crate::types::Provider;
use rune::{El, ScrollSpec, TextStyle, col, el, row};
use rune_kit::{BySize, Button, ButtonVariant, Dialog, IconButton, IconButtonVariant, Kit, Progress, SegmentedControl, SelectOption, Switch, SwitchMetrics, TextInput, glyphs};

const PANES: [(Pane, &str, &rune::Icon); 8] = [
    (Pane::General, "General", &GEAR),
    (Pane::Permissions, "Permissions", &SHIELD),
    (Pane::Computer, "Computer Use", &CURSOR),
    (Pane::Phone, "Phone", &PHONE),
    (Pane::Macs, "Macs", &MACS),
    (Pane::Backup, "Backup", &CLOUD),
    (Pane::Shortcuts, "Shortcuts", &KEYS),
    (Pane::About, "About", &INFO),
];

pub const SHORTCUTS: [(&str, &str); 15] = [
    ("Point and Chat, from any app", "⌥Space"),
    ("Search bots, chats and messages", "⌘K"),
    ("Find in the open chat", "⌘F"),
    ("New bot", "⌘N"),
    ("New group chat", "⇧⌘N"),
    ("Go to the message box", "⌘I"),
    ("Details", "⇧⌘I"),
    ("Bot settings", "⇧⌘,"),
    ("Settings", "⌘,"),
    ("Marketplace", "⇧⌘M"),
    ("Back and forward", "⌘[ ⌘]"),
    ("Previous and next chat", "⌥⌘↑ ⌥⌘↓"),
    ("First to ninth chat", "⌘1 – ⌘9"),
    ("New line", "⇧↩"),
    ("These shortcuts", "⌘/"),
];

/// Whether a page is about the Mac that runs the bots. The others leave these to it.
fn is_gateways(pane: Pane) -> bool {
    matches!(pane, Pane::Permissions | Pane::Computer | Pane::Phone | Pane::Backup)
}

pub fn view(s: &State, k: &Kit, window: (f32, f32), layer: &mut Vec<El>) {
    let Some(open) = s.settings else { return };
    let tabs = PANES.into_iter().filter(|(pane, ..)| s.is_gateway() || !is_gateways(*pane)).map(|(pane, title, icon)| {
        let row = row().key(format!("pane-{title}")).w_full().h(36.0).px(10.0).gap(10.0).center_y().radius(10.0).hover_fill(k.c.hover);
        let row = if pane == open { row.fill(wash(k)) } else { row };
        row.role("tab")
            .label(title)
            .a11y_selected(pane == open)
            .focusable(true)
            .on_press(move |s: &mut State| s.open_settings(pane))
            .child(rune::icon(icon, 17.0).color(k.c.icon_base))
            .child(label(title, k.ty.ui, k.c.text_base))
    });
    // A select opens over the dialog, so its popup goes in the layer after it.
    let mut popups = vec![];
    let body = match open {
        Pane::General => general(s, k, &mut popups),
        Pane::Permissions => rules(s, k, &mut popups),
        Pane::Computer => computer(s, k),
        Pane::Phone => phone(s, k),
        Pane::Macs => macs(s, k),
        Pane::Backup => backup(s, k),
        Pane::Shortcuts => shortcuts(k),
        Pane::About => about(s, k),
    };
    let title = PANES.iter().find(|(pane, ..)| *pane == open).map_or("", |(_, title, _)| title);
    let close = row()
        .key("close-settings")
        .size(32.0, 32.0)
        .center()
        .radius(16.0)
        .hover_fill(k.c.hover)
        .role("button")
        .label("Close")
        .on_press(close_settings)
        .child(rune::icon(&glyphs::CLOSE, 20.0).color(k.c.icon_muted));
    let (width, height) = ((window.0 - 60.0).min(900.0), (window.1 - 60.0).min(700.0));
    let nav = col().w(if width < 760.0 { 160.0 } else { 215.0 }).h_full().padding(12.0).gap(2.0).role("tablist").scroll(ScrollSpec::default()).children(tabs);
    let line = el().w(0.5).h_full().fill(k.c.text_base.alpha(0.13));
    // A small window has less room around the page.
    let (side, high) = if width < 760.0 { (18.0, 64.0) } else { (32.0, 88.0) };
    let head = row().w_full().h(high).pl(side + 14.0).pt(4.0).center_y().child(label(title, TextStyle::new(22.4, 460.0), k.c.text_base));
    let main = col().grow(1.0).min_w(0.0).h_full().child(head).child(
        col().key(format!("pane-{open:?}")).w_full().grow(1.0).min_h(0.0).px(side).pb(32.0).scroll(ScrollSpec::default()).child(body),
    ).child(close.pin(None, Some(10.0), Some(10.0), None));
    Dialog::new("settings", "Settings")
        .width(width)
        .header(false)
        .body_padded(false)
        .fit()
        .open(true)
        .on_close(close_settings)
        .child(row().w_full().h(height).items_start().child(nav).child(line).child(main))
        .build(k, layer);
    layer.extend(popups)
}

fn close_settings(s: &mut State) {
    (s.settings, s.menu, s.rule, s.adding) = (None, None, None, None);
    s.hide_code()
}

fn page() -> El {
    col().w_full().gap(24.5)
}

/// Settings that belong together: a name over a card, with a line between them.
fn group(k: &Kit, title: &str, rows: impl IntoIterator<Item = El>) -> El {
    let mut all = card(k);
    for (at, line) in rows.into_iter().enumerate() {
        if at > 0 {
            all = all.child(row().w_full().px(14.0).child(hairline(k)))
        }
        all = all.child(line)
    }
    let title = (!title.is_empty()).then(|| col().w_full().px(14.0).child(label(title, k.ty.small, k.c.text_muted)));
    col().w_full().gap(8.0).children(title).child(all)
}

/// A setting's name and what it does, beside its control.
fn setting(k: &Kit, title: &str, about: &str, control: El) -> El {
    row()
        .w_full()
        .min_h(55.5)
        .px(14.0)
        .py(9.0)
        .gap(16.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .child(label(title, k.ty.ui, k.c.text_base))
                .children((!about.is_empty()).then(|| label(about, k.ty.small, k.c.text_muted).wrap())),
        )
        .child(control)
}

fn switch(k: &Kit, key: &'static str, title: &str, on: bool, flip: fn(&mut State)) -> El {
    let blue = rune::hex("#3c7eeb").unwrap_or(k.c.text_accent);
    Switch::new(on).label(title).hide_label().track_on_color(blue).on_toggle(flip).build(&large(k)).key(key)
}

/// The kit for the switches here, which are larger than those beside a chat.
fn large(k: &Kit) -> Kit {
    let mut k = k.clone();
    let knob = SwitchMetrics { track_width: 40.0, track_height: 24.0, knob_width: 20.0, knob_height: 20.0, inset: 2.0 };
    k.metrics.switch = Some(BySize { mini: knob, ..SwitchMetrics::NS_SWITCH });
    k
}

/// A choice in a box, which opens a list.
fn choice(s: &State, key: &str, title: &str, options: Vec<SelectOption>, now: &str, choose: impl Fn(&mut State, &str, &mut rune::Tx) + Clone + 'static, k: &Kit, popups: &mut Vec<El>) -> El {
    let mut plain = k.clone();
    (plain.ty.ui, plain.ty.ui_medium, plain.ty.ui_compact) = (k.ty.small, k.ty.small, k.ty.small);
    outlined(k, pick_tx(s, key, title, options, now, choose, &plain, popups))
}

fn outlined(k: &Kit, control: El) -> El {
    row().child(row().h(32.0).center_y().radius(9.0).border(1.0, k.c.text_base.alpha(0.13)).child(control.h(30.0).radius(8.0)))
}

/// The same for a few fixed values, told apart by their place.
fn one_of(s: &State, key: &str, title: &str, names: &[&str], now: usize, choose: impl Fn(&mut State, usize, &mut rune::Tx) + Clone + 'static, k: &Kit, popups: &mut Vec<El>) -> El {
    let options = names.iter().enumerate().map(|(i, name)| SelectOption::new(i.to_string(), *name)).collect();
    choice(s, key, title, options, &now.to_string(), move |s, value, tx| choose(s, value.parse().unwrap_or(0), tx), k, popups)
}

/// The one choice the app can't make by itself, what is in the way of something, and the tools it
/// found on this Mac.
fn general(s: &State, k: &Kit, popups: &mut Vec<El>) -> El {
    const THEMES: [Theme; 3] = [Theme::System, Theme::Light, Theme::Dark];
    let now = THEMES.iter().position(|t| *t == s.prefs.theme).unwrap_or(0);
    // The title bar and the menus follow too.
    let set = |s: &mut State, i: usize, tx: &mut rune::Tx| {
        s.set_theme(THEMES[i.min(2)]);
        tx.set_color_scheme(scheme(THEMES[i.min(2)]))
    };
    let theme = one_of(s, "theme", "Theme", &["Follow system", "Light", "Dark"], now, set, k, popups);
    let mut amiss = vec![];
    if s.permission == Some(rune_notify::Permission::Denied) {
        let open = Button::new("Open").on_press(State::allow_alerts).build(k).key("allow-alerts");
        amiss.push(setting(k, "Notifications are off for Mochis", "Turn them on in System Settings to hear when a bot finishes or needs you", open))
    }
    if s.permission == Some(rune_notify::Permission::NotDetermined) {
        let on = Button::new("Turn On").on_press(State::allow_alerts).build(k).key("allow-alerts");
        amiss.push(setting(k, "Notifications aren't on yet", "Hear when a bot finishes or needs you", on))
    }
    if s.app.is_some() && s.quick_key.is_none() {
        amiss.push(setting(k, "Another app has ⌥Space", "Point and Chat still opens from the menu bar", row()))
    }
    let amiss = (!amiss.is_empty()).then(|| group(k, "Needs a look", amiss));
    let there = format!("Your bots run on {}, with the command-line tools that are signed in there.", s.their_mac());
    let here = "Bots use the command-line tools you're signed in to on this Mac. Grok, OpenCode, Cursor, Copilot, Kimi and a few others show up by themselves once they are installed. Each bot's own settings have its model and how much it thinks.";
    let note = if s.is_gateway() { here } else { &there };
    let more = if s.is_gateway() { more(s, k) } else { vec![] };
    let dictation = s.dictates_with_codex().then(|| {
        let flip = |s: &mut State| {
            s.prefs.mac_dictates = !s.prefs.mac_dictates;
            s.save_prefs()
        };
        let about = "What you dictate goes to OpenAI, through your Codex account. With this off, the Mac's own Dictation takes it down. Voice chat always uses Codex.";
        group(k, "Dictation", [setting(k, "Dictate with Codex", about, switch(k, "codex-dictates", "Dictate with Codex", !s.prefs.mac_dictates, flip))])
    });
    let language = {
        let (own, _) = crate::language::names(crate::language::system());
        let mac = format!("Same as this Mac ({own})");
        let all = [SelectOption::new("", mac.as_str())].into_iter().chain(crate::language::LANGUAGES.iter().map(|(code, name, _)| SelectOption::new(*code, *name))).collect();
        pick(s, "language", "Language", all, &s.prefs.language, |s: &mut State, code: &str| s.set_language(code), k, popups)
    };
    let talks = "Bots talk to you in this language, unless you write in another";
    page()
        .children(amiss)
        .child(group(k, "Appearance", [setting(k, "Theme", "", theme)]))
        .child(group(k, "Language", [setting(k, "Bots' language", talks, language)]))
        .children(dictation)
        .child(col().w_full().gap(12.0).child(group(k, &format!("Tools on {}", s.their_mac()), tools(s, k).chain(more))).child(col().w_full().px(14.0).child(label(note, k.ty.small, k.c.text_faint).wrap())))
        .children(limits(s, k))
}

/// The list of voices a call can have.
pub fn voices(s: &State, key: &str, k: &Kit, popups: &mut Vec<El>) -> El {
    let title = |name: &str| name[..1].to_uppercase() + &name[1..];
    let all = [SelectOption::new("", "Automatic")].into_iter().chain(crate::voice::VOICES.iter().map(|v| SelectOption::new(*v, title(v)))).collect();
    let choose = |s: &mut State, voice: &str| {
        s.prefs.voice = voice.into();
        s.save_prefs()
    };
    pick(s, key, "Voice", all, &s.prefs.voice, choose, k, popups)
}

/// The page for the user's phone.
fn computer(s: &State, k: &Kit) -> El {
    let on = switch(k, "computer-on", "Let bots use the apps on this Mac", s.prefs.computer_use, State::flip_computer);
    let about = "They read a window and see a picture of it, then click, type and scroll. They work in the background: your pointer and the app in front stay yours.";
    let mut all = page().child(group(k, "", [setting(k, "Let bots use the apps on this Mac", about, on)]).key("computer-main"));
    if s.is_gateway() {
        let title = "Show and use this screen on your other Macs";
        let on = switch(k, "mac-screen", title, s.prefs.mac_screen, State::flip_mac_screen);
        let about = "A Mac that uses this one sees its screen on the bot's computer, and its clicks, scrolls and typing work here.";
        let mut rows = vec![setting(k, title, about, on)];
        if s.prefs.mac_screen {
            const MINUTES: [u64; 4] = [3, 10, 30, 60];
            let at = MINUTES.iter().position(|m| *m == s.prefs.mac_screen_linger.max(3));
            let pick = SegmentedControl::new(&["3 min", "10 min", "30 min", "1 hour"], at).label("Stay connected after closing").on_pick(|s: &mut State, i, _| {
                s.prefs.mac_screen_linger = MINUTES[i];
                s.save_prefs()
            });
            let about = "After the other Mac closes the screen, it stays connected this long, so it opens again at once. A change applies from its next connection.";
            rows.push(setting(k, "Stay connected after closing", about, pick.build(k).key("mac-screen-linger")))
        }
        all = all.child(group(k, "", rows).key("mac-screen-group"))
    }
    // The phone's screen needs the same two, from the same place.
    if s.prefs.computer_use || s.prefs.phone_screen || s.prefs.mac_screen {
        let line = |title: &str, about: &str, allowed: Option<bool>, screen: bool, key: &'static str| {
            let control = match allowed {
                Some(true) => row().gap(6.0).center_y().child(rune::icon(&super::CHECK, 14.0).color(k.c.text_muted)).child(label("Allowed", k.ty.small, k.c.text_muted)),
                Some(false) => Button::new("Allow").on_press(move |s: &mut State| s.allow_computer(screen)).build(k),
                None => label("Checking", k.ty.small, k.c.text_muted),
            };
            setting(k, title, about, control.key(key))
        };
        let allowed = s.computer.allowed;
        all = all.child(
            group(
                k,
                "macOS asks you about Mochis",
                [
                    line("Accessibility", "To read the windows of apps, and to click and type in them", allowed.map(|a| a.accessibility), false, "allow-access"),
                    line("Screen Recording", match () {
                        _ if s.prefs.computer_use => "To see a picture of the window it works in",
                        _ if s.prefs.phone_screen && s.prefs.mac_screen => "To show this Mac's screen on your phone and your other Macs",
                        _ if s.prefs.mac_screen => "To show this Mac's screen on your other Macs",
                        _ => "To show this Mac's screen on your phone",
                    }, allowed.map(|a| a.screen), true, "allow-screen"),
                ],
            )
            .key("computer-allowed"),
        );
    }
    if s.prefs.computer_use {
        let choices = &s.computer.choices;
        let mirror = switch(k, "computer-mirror", "Show what a bot does", !choices.hide_mirror, State::flip_mirror);
        let strict = switch(k, "computer-strict", "Ask before a bot uses a new app", choices.strict, State::flip_strict);
        let log = switch(k, "computer-log", "Keep a log of what bots do", choices.log, State::flip_action_log);
        let see = Button::new("Show Log").on_press(State::show_action_log).build(k).key("computer-show-log");
        all = all.child(
            group(
                k,
                "While a bot works",
                [
                    setting(k, "Show what a bot does", "A small window shows the app it works in, and closes when it has been done for a while.", mirror),
                    setting(k, "Ask before a bot uses a new app", "Bots use only the apps you allow below. Otherwise an app is allowed the first time a bot uses it.", strict),
                    setting(k, "Keep a log of what bots do", "Each click, key and text, with the app and the time, in a file on this Mac.", row().gap(10.0).center_y().children(choices.log.then_some(see)).child(log)),
                ],
            )
            .key("computer-while"),
        );
        // What waits for the user's yes comes first.
        let mut listed: Vec<&crate::computer::AppChoice> = choices.apps.iter().collect();
        listed.sort_by_key(|app| (app.approved() || app.revoked_at.is_some(), app.revoked_at.is_some(), std::cmp::Reverse(app.uses)));
        let apps: Vec<El> = listed
            .into_iter()
            .map(|app| {
                let id = app.bundle.clone();
                let (about, word, yes) = match () {
                    _ if app.approved() => (format!("Used {} {}", app.uses, if app.uses == 1 { "time" } else { "times" }), "Remove", false),
                    _ if app.revoked_at.is_some() => ("Removed".to_owned(), "Allow", true),
                    _ => ("A bot asked to use it".to_owned(), "Allow", true),
                };
                let press = Button::new(word).on_press(move |s: &mut State| s.approve_app(&id, yes)).build(k).key(format!("app-{}", app.bundle));
                setting(k, &crate::computer::app_name(&app.bundle), &format!("{about} · {}", app.bundle), press)
            })
            .collect();
        if !apps.is_empty() {
            all = all.child(group(k, "Apps bots may use", apps).key("computer-apps"))
        }
    }
    let fault = s.computer.fault.as_ref().map(|words| label(words, k.ty.small, k.c.danger.fg).wrap().key("computer-fault"));
    let note = "Bots use these tools without asking each time, so only turn this on if you trust your bots with your apps. They are told to ask you in the chat before anything that sends, buys, deletes or posts. Ask a bot to use an app by name, such as Notes or Music. This comes from Alma's computer use.";
    all.children(fault).child(col().w_full().px(14.0).child(label(note, k.ty.small, k.c.text_muted).wrap()).key("computer-note"))
}

fn phone(s: &State, k: &Kit) -> El {
    const SIDE: f32 = 196.0;
    let on = switch(k, "phone-on", "Use Mochis from your phone", s.phones.on, State::flip_phones);
    let about = "Your phone's browser shows your chats, sends messages, and answers questions and requests";
    let mut all = page().child(group(k, "", [setting(k, "Use Mochis from your phone", about, on)]));
    if s.phones.on {
        let place = crate::phone::tailscale().map(|_| {
            let pick = SegmentedControl::new(&["This network", "Tailscale"], Some(usize::from(s.phones.far))).label("Connect over").on_pick(|s: &mut State, i, _| {
                s.phones.far = i == 1;
                s.show_code()
            });
            row().child(pick.build(k).key("phone-place"))
        });
        let how = if s.phones.far {
            "Scan it with your phone's camera. Your phone reaches this Mac from anywhere while both have Tailscale on."
        } else {
            "Scan it with your phone's camera. Your phone has to be on the same Wi-Fi as this Mac."
        };
        let words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(10.0)
            .child(label("Add a phone", k.ty.ui, k.c.text_base))
            .child(label(how, k.ty.small, k.c.text_muted).wrap())
            .child(label("The code works once, and only while you can see it here. Show it only to your own phone: whoever scans it can use your bots.", k.ty.small, k.c.text_muted).wrap())
            .children(place);
        let code = s.phones.code.as_ref().map(|(_, picture)| el().key("phone-code").size(SIDE, SIDE).radius(12.0).pixels(picture).role("img").label("A code to scan with your phone"));
        let card = card(k).child(row().w_full().padding(14.0).gap(18.0).items_start().children(code).child(words));
        all = all.child(card);
        let screen = switch(k, "phone-screen", "Show and use this Mac's screen", s.prefs.phone_screen, State::flip_phone_screen);
        let about = match s.computer.allowed {
            Some(a) if s.prefs.phone_screen && !(a.accessibility && a.screen) => {
                "Mochis needs Accessibility and Screen Recording for this. Allow them in Computer Use."
            }
            _ => "Your phone sees the screen, and its taps, scrolls and typing move this Mac's pointer and keyboard. Whoever has your phone can use your Mac.",
        };
        all = all.child(group(k, "", [setting(k, "Show and use this Mac's screen", about, screen)]).key("phone-screen-group"))
    }
    let phones: Vec<El> = s
        .phones
        .phones
        .iter()
        .map(|p| {
            let id = p.id.clone();
            let added = time::read(&p.added).map_or(String::new(), |at| format!("Added {}", at.format("%-d %b %Y")));
            let remove = Button::new("Remove").on_press(move |s: &mut State| s.remove_phone(&id)).build(k).key(format!("remove-phone-{}", p.id));
            setting(k, &p.name, &added, remove)
        })
        .collect();
    if !phones.is_empty() {
        all = all.child(group(k, "Your phones", phones))
    }
    all.child(
        col().w_full().px(14.0).child(label(
            "There is no account, and nothing goes through a server of ours. Your phone talks to this Mac directly, and your chats are encrypted on the way. Turn this off on a network you don't trust: whoever runs it could give your phone another page in place of ours. The Mac has to be awake, with Mochis open. The phone can't notify you.",
            k.ty.small,
            k.c.text_muted,
        )
        .wrap()),
    )
}

/// The page for the user's other Macs: who may use these bots, or whose this Mac uses.
fn macs(s: &State, k: &Kit) -> El {
    let small = |words: &str| label(words, k.ty.small, k.c.text_muted).wrap();
    let note = |words: &str| col().w_full().px(14.0).child(small(words));
    let fault = s.macs.fault.as_ref().map(|words| label(words, k.ty.small, k.c.danger.fg).wrap().key("macs-fault"));
    if !s.is_gateway() {
        let there = s.their_mac();
        let (title, about) = match s.phase {
            crate::engine::Phase::Ready if s.macs.away.is_none() => (format!("Connected to {there}"), "Your bots run there, and use the browser, files and tools of that Mac"),
            _ => (format!("Looking for {there}"), "Your bots run there. It has to be awake, with Mochis open."),
        };
        let leave = Button::new(if s.macs.sure { "Disconnect Anyway" } else { "Disconnect" }).disabled(s.is_moving() || s.is_busy_with_own()).on_press(State::disconnect).build(k).key("leave-gateway");
        let files = s.macs.shared.fault.clone().or_else(|| s.macs.shared.short.clone()).unwrap_or_else(|| format!("The folder of every bot, kept the same here and on {there}. What you change here changes there. Files over 100 MB stay there."));
        let root = s.macs.places.root.clone();
        let show = move |s: &mut State, tx: &mut rune::Tx| {
            if let Err(e) = tx.open_path(&root) {
                s.notice = Some(format!("Couldn't open the folder. {e}"))
            }
        };
        let show = Button::new("Show").disabled(s.macs.shared.folders.is_empty()).on_press(show).build(k).key("show-shared");
        let offer = s.macs.migrating.as_ref().map(|m| offered(s, k, m, &there));
        let switch = if let Some(moving) = &s.macs.moving {
            let bar = moving.step.part.map(|part| rune_kit::Progress::new(Some(part)).build(k));
            let words = row().w_full().gap(12.0).center_y().child(col().grow(1.0).min_w(0.0).gap(2.0).child(label("Making this Mac the gateway", k.ty.ui, k.c.text_base)).child(small(&moving.step.words)));
            let stop = Button::new("Cancel").on_press(State::stop_moving).build(k).key("stop-moving");
            card(k).child(col().w_full().padding(14.0).gap(10.0).child(words.child(stop)).children(bar)).key("macs-moving")
        } else {
            let about = format!("Every bot, chat and file on {there} is copied here first. Then this Mac runs the bots, and {there} uses them.");
            let check = Button::new("Check").disabled(s.is_moving() || s.is_busy_with_own()).on_press(State::check_own).build(k).key("check-own");
            let own = format!("Moves the bots and tools that {there} doesn't have yet");
            let rows = [setting(k, "Make this Mac the gateway", &about, Button::new("Switch").disabled(s.is_busy_with_own()).on_press(State::take_over).build(k).key("take-over"))];
            let rows = rows.into_iter().chain(s.macs.migrating.is_none().then(|| setting(k, "This Mac's own bots", &own, check)));
            group(k, "", rows).key("macs-switch")
        };
        return page()
            .child(group(k, "", [setting(k, &title, about, leave)]).key("macs-gateway"))
            .children(offer)
            .child(group(k, "", [setting(k, "Files", &files, show)]).key("macs-files"))
            .child(switch)
            .children(fault)
            .child(note(&format!("{there} is the gateway. Its permissions, rules, phones, backups and tools are set there. This Mac keeps a copy of the latest messages in every chat, to read while {there} is away. If you disconnect, the copy is deleted, the files here go to the Trash, and this Mac runs bots of its own again.")).key("macs-note"));
    }
    let on = switch(k, "macs-on", "Make this Mac the gateway", s.macs.on, State::flip_macs);
    let about = "It then runs every bot, with its own browser, files and tools. Your other Macs connect to it and show the same chats.";
    let mut all = page().child(group(k, "", [setting(k, "Make this Mac the gateway", about, on)]).key("macs-main"));
    if let Some(code) = s.macs.code.as_ref().filter(|_| s.macs.on) {
        let copied = code.clone();
        let copy = Button::new("Copy").on_press(move |_: &mut State, tx: &mut rune::Tx| tx.copy(copied.clone())).build(k).key("copy-mac-code");
        let words = label(code, k.ty.mono, k.c.text_base).wrap().selectable(true).key("mac-code");
        let add = col()
            .w_full()
            .padding(14.0)
            .gap(10.0)
            .child(label("Add a Mac", k.ty.ui, k.c.text_base))
            .child(small("On your other Mac, open Settings, Macs, and paste this code. It works once, and only while you can see it here. Whoever has it can use your bots."))
            .child(row().w_full().gap(12.0).center_y().child(col().grow(1.0).min_w(0.0).child(words)).child(copy));
        all = all.child(card(k).child(add).key("macs-add"))
    }
    let added = s.macs.macs.iter().map(|m| {
        let id = m.id.clone();
        let when = time::read(&m.added).map_or(String::new(), |at| format!("Added {}", at.format("%-d %b %Y")));
        setting(k, &m.name, &when, Button::new("Remove").on_press(move |s: &mut State| s.remove_mac(&id)).build(k).key(format!("remove-mac-{}", m.id)))
    });
    if !s.macs.macs.is_empty() {
        all = all.child(group(k, "Your other Macs", added).key("macs-list"))
    }
    if !s.macs.on {
        let ready = !s.macs.busy && !s.macs.invitation.text.trim().is_empty();
        let paste = TextInput::new(&s.macs.invitation)
            .label("Code from the gateway")
            .placeholder("Code from the gateway")
            .width(None)
            .on_edit(|s: &mut State| &mut s.macs.invitation)
            .on_submit(|s: &mut State, _| s.join_gateway())
            .build(k)
            .key("gateway-code");
        let join = Button::new(if s.macs.busy { "Connecting" } else { "Connect" }).variant(ButtonVariant::Submit).disabled(!ready).on_press(State::join_gateway).build(k).key("join-gateway");
        let words = "If another Mac is your gateway, paste its code here. This Mac then shows the bots of the gateway and runs none itself. Its own bots are kept, and come back when you disconnect.";
        let form = col().w_full().padding(14.0).gap(10.0).child(small(words)).child(row().w_full().gap(10.0).center_y().child(col().grow(1.0).min_w(0.0).child(paste)).child(join)).children(fault);
        all = all.child(col().w_full().gap(8.0).child(note("Connect to a gateway")).child(card(k).child(form)).key("macs-join"))
    } else {
        all = all.children(fault)
    }
    all.child(note("There is no account, and nothing goes through a server of ours. Your Macs talk to each other directly, on the same network or over Tailscale, and everything is encrypted with a key that only they have. The gateway has to be awake, with Mochis open.").key("macs-note"))
}

/// What this Mac has of its own that the gateway doesn't, to move there.
fn offered(s: &State, k: &Kit, m: &crate::migrate::Migrating, there: &str) -> El {
    let small = |words: &str| label(words, k.ty.small, k.c.text_muted).wrap();
    if let Some(step) = &m.step {
        if m.offer.is_empty() {
            return col().w_full().px(14.0).child(small(&step.words)).key("migrate-looking");
        }
        let bar = step.part.map(|part| rune_kit::Progress::new(Some(part)).build(k));
        let words = col().grow(1.0).min_w(0.0).gap(2.0).child(label(&format!("Moving to {there}"), k.ty.ui, k.c.text_base)).child(small(&step.words));
        let stop = Button::new("Cancel").on_press(State::stop_migrating).build(k).key("stop-migrating");
        return card(k).child(col().w_full().padding(14.0).gap(10.0).child(row().w_full().gap(12.0).center_y().child(words).child(stop)).children(bar)).key("migrate-moving");
    }
    // One quiet button until the user wants to see the list.
    if !m.open {
        let n = m.offer.bots.len() + m.offer.servers.len();
        let what = match (m.offer.bots.len(), m.offer.servers.len()) {
            (_, 0) => if n == 1 { "bot" } else { "bots" },
            (0, _) => if n == 1 { "tool" } else { "tools" },
            _ => "bots and tools",
        };
        let words = format!("{n} {what} on this Mac aren't on {there} yet");
        let words = if n == 1 { words.replace(" aren't ", " isn't ") } else { words };
        return row()
            .key("migrate-review")
            .w_full()
            .min_h(36.0)
            .px(14.0)
            .gap(6.0)
            .center_y()
            .radius(8.0)
            .hover_fill(k.c.hover)
            .role("button")
            .label(&words)
            .focusable(true)
            .on_press(State::open_offer)
            .child(label(&words, k.ty.small, k.c.text_muted).grow(1.0).min_w(0.0))
            .child(label("Review", k.ty.small, k.c.text_accent))
            .child(rune::icon(&rune_kit::glyphs::CHEVRON_RIGHT, 12.0).color(k.c.text_accent));
    }
    let blue = rune::hex("#3c7eeb").unwrap_or(k.c.text_accent);
    let pick = |at: usize, title: &str, on: bool| {
        Switch::new(on).label(title).hide_label().track_on_color(blue).on_toggle(move |s: &mut State| s.flip_offered(at)).build(&large(k)).key(format!("offer-{at}"))
    };
    let bots = m.offer.bots.iter().enumerate().map(|(at, bot)| {
        let about = if bot.changed { format!("Also on {there}, but this chat has more. It comes as a second bot.") } else { "With its chats, memory, files and skills".into() };
        setting(k, &bot.name, &about, pick(at, &bot.name, bot.take))
    });
    let tools = m.offer.servers.iter().enumerate().map(|(at, tool)| {
        let about = match &tool.needs {
            Some(program) => format!("A tool for every bot. It stays off there until {program} is installed on {there}."),
            None => "A tool for every bot".into(),
        };
        setting(k, &tool.name, &about, pick(m.offer.bots.len() + at, &tool.name, tool.take))
    });
    let head = col()
        .w_full()
        .px(14.0)
        .pt(14.0)
        .pb(4.0)
        .gap(3.0)
        .child(label(&format!("Move from this Mac to {there}"), k.ty.ui, k.c.text_base))
        .child(small(&format!("This Mac has these of its own, and {there} doesn't. What moves stays here too, paused, and comes back if you disconnect.")));
    let ready = m.offer.taken() > 0 && s.link.is_some() && s.macs.away.is_none();
    let buttons = row()
        .w_full()
        .px(14.0)
        .pb(14.0)
        .pt(4.0)
        .gap(8.0)
        .justify_end()
        .child(Button::new("Not Now").variant(ButtonVariant::Ghost).on_press(State::not_now).build(k).key("migrate-not-now"))
        .child(Button::new("Move").variant(ButtonVariant::Submit).disabled(!ready).on_press(State::migrate).build(k).key("migrate-go"));
    let mut all = card(k).child(head);
    for line in bots.chain(tools) {
        all = all.child(row().w_full().px(14.0).child(hairline(k))).child(line)
    }
    all.child(buttons).key("migrate-offer")
}

/// The copies in iCloud Drive: whether this Mac makes them, and which there are to restore.
fn backup(s: &State, k: &Kit) -> El {
    let b = &s.backup;
    let note = |words: &str, ink| col().w_full().px(14.0).child(label(words, k.ty.small, ink).wrap());
    let about = match &b.server {
        Some(other) if !b.saved.on && other.mac != b.saved.mac => format!("{} makes the backups now. If you turn this on, this Mac makes them and that one stops.", other.name),
        _ => "Saves your bots, chats, memories, files and routines after they change, at most once an hour".into(),
    };
    let mut rows = vec![setting(k, "Back up to iCloud Drive", &about, switch(k, "backup-on", "Back up to iCloud Drive", b.saved.on, State::flip_backup))];
    if b.saved.on {
        let last = match (b.busy, b.saved.last) {
            (Some("Backing up"), _) => "Backing up now".into(),
            (_, Some(at)) => time::full(at.into()),
            _ => "Not yet".into(),
        };
        let now = Button::new("Back Up Now").disabled(b.busy.is_some()).on_press(State::back_up).build(k).key("back-up-now");
        rows.push(setting(k, "Last backup", &last, now));
        let code = b.saved.code.clone();
        let copy = Button::new("Copy").on_press(move |_: &mut State, tx: &mut rune::Tx| tx.copy(code.clone())).build(k).key("copy-code");
        let words = col()
            .grow(1.0)
            .min_w(0.0)
            .gap(3.0)
            .child(label("Recovery code", k.ty.ui, k.c.text_base))
            .child(label(&b.saved.code, k.ty.mono, k.c.text_base).key("recovery-code").selectable(true).wrap())
            .child(label("Another Mac needs it to restore a backup. Keep it somewhere else too, such as your passwords app: without it, nobody can open your backups.", k.ty.small, k.c.text_muted).wrap());
        rows.push(row().w_full().px(14.0).py(11.0).gap(16.0).center_y().child(words).child(copy))
    }
    let mut all = page().child(group(k, "", rows).key("backup-main"));
    all = all.children(b.fault.as_ref().map(|words| note(words, k.c.danger.fg).key("backup-fault")));
    all = all.children(b.done.as_ref().map(|words| note(words, k.c.text_base).key("backup-done")));
    let copies: Vec<El> = b.copies.iter().enumerate().map(|(at, copy)| {
        let about = format!("{} · {}", time::full(copy.at.into()), size(copy.size));
        let file = copy.file.clone();
        let open = b.picked.as_ref() == Some(&copy.file);
        let pick = (!open).then(|| Button::new("Restore").disabled(b.busy.is_some()).on_press(move |s: &mut State| s.pick_backup(Some(file.clone()))).build(k).key(format!("restore-{at}")));
        let line = setting(k, &copy.name, &about, row().children(pick));
        if !open {
            return line;
        }
        let asks = s.asks_code(copy);
        let code = asks.then(|| {
            TextInput::new(&b.code)
                .label("Recovery code")
                .placeholder("Recovery code")
                .width(None)
                .on_edit_opt(|s: &mut State| Some(&mut s.backup.code))
                .on_submit(|s: &mut State, _| s.restore_backup())
                .build(k)
                .key("backup-code")
        });
        let busy = b.busy.is_some();
        let ready = !busy && s.link.is_some() && !(asks && b.code.text.trim().is_empty());
        col()
            .w_full()
            .child(line)
            .child(
                col()
                    .key("restore-form")
                    .w_full()
                    .px(14.0)
                    .pb(14.0)
                    .gap(10.0)
                    .child(label("Its bots are added next to the ones here, and nothing here is replaced.", k.ty.small, k.c.text_muted).wrap())
                    .children(code)
                    .child(
                        row()
                            .w_full()
                            .gap(8.0)
                            .justify_end()
                            .child(Button::new("Cancel").variant(ButtonVariant::Ghost).disabled(busy).on_press(|s: &mut State| s.pick_backup(None)).build(k).key("restore-cancel"))
                            .child(Button::new(if busy { "Restoring" } else { "Restore" }).variant(ButtonVariant::Submit).disabled(!ready).on_press(State::restore_backup).build(k).key("restore-go")),
                    ),
            )
    }).collect();
    if !copies.is_empty() {
        all = all.child(group(k, "Backups in iCloud Drive", copies).key("backup-copies"))
    }
    all.child(note(
        "One Mac makes the backups. They are encrypted here before iCloud gets them. Logins, permissions and rules aren't in them, so a restored bot starts with the limits of a new one. iCloud uploads in the background, so what you did last may be missing if this Mac is lost.",
        k.c.text_muted,
    ).key("backup-note"))
}

fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{} MB", b >> 20),
        b => format!("{} KB", (b >> 10).max(1)),
    }
}

/// The user's standing answers, in two parts: what to ask about, and what to allow.
fn rules(s: &State, k: &Kit, popups: &mut Vec<El>) -> El {
    let mut part = |ask: bool, title: &str, about: &str| {
        let ink = if ask { k.c.warning.fg } else { k.c.success.fg };
        let head = col().w_full().px(14.0).py(10.0).child(label(title, k.ty.ui, ink)).child(label(about, k.ty.small, k.c.text_muted).wrap());
        let mut rows = vec![head];
        for (at, rule) in s.prefs.rules.iter().enumerate().filter(|(_, r)| r.ask == ask) {
            let who = if rule.bot.is_empty() { "Every bot".into() } else { s.name(&rule.bot) };
            let what = match (&rule.only_in, rule.kind) {
                (Some(folder), _) if !folder.is_empty() => format!("{who}, only this command, in {folder}"),
                (Some(_), _) => format!("{who}, only this command"),
                (None, _) if ask && rule.words.starts_with('/') => format!("{who}, anything to do with this"),
                (None, Kind::Command) => format!("{who}, commands that {} this", if ask { "have" } else { "start with" }),
                (None, Kind::Folder) => format!("{who}, changes to this file or folder"),
            };
            let remove = IconButton::new(&glyphs::CLOSE).variant(IconButtonVariant::GhostMuted).label(format!("Remove {}", rule.words)).on_press(move |s: &mut State| {
                if at < s.prefs.rules.len() {
                    s.prefs.rules.remove(at);
                    s.save_prefs()
                }
            });
            rows.push(
                row()
                    .key(format!("rule-{at}"))
                    .w_full()
                    .pl(14.0)
                    .pr(10.0)
                    .py(8.0)
                    .gap(12.0)
                    .center_y()
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .child(label(super::first_line(&rule.words), k.ty.mono, k.c.text_base).truncate())
                            .child(label(what, k.ty.small, k.c.text_muted).truncate()),
                    )
                    .child(remove.build(k).key("remove")),
            )
        }
        rows.push(match s.rule.as_ref().filter(|form| form.rule.ask == ask) {
            Some(form) => write_rule(s, k, form, popups),
            None => row().px(1.0).py(8.0).child(
                Button::new("Add Rule")
                    .variant(ButtonVariant::Ghost)
                    .on_press(move |s: &mut State| {
                        let mut form = RuleForm { rule: Rule { ask, ..Default::default() }, ..Default::default() };
                        form.words.focused = true;
                        s.rule = Some(form)
                    })
                    .build(k)
                    .key(if ask { "add-ask" } else { "add-never" }),
            ),
        });
        group(k, "", rows)
    };
    let ask = part(true, "Always ask", "Leave these to you, even when a rule below allows them");
    let never = part(false, "Never ask", "Allow these right away when a bot asks");
    let note = "These answer a bot that asks. What it asks about is up to “Can change” in its own settings, and a bot that can change everything never asks.";
    page().child(col().w_full().px(14.0).child(label(note, k.ty.small, k.c.text_muted).wrap())).child(ask).child(never)
}

fn write_rule(s: &State, k: &Kit, form: &RuleForm, popups: &mut Vec<El>) -> El {
    let folder = Kind::of(&form.words.text) == Kind::Folder;
    let bots = [SelectOption::new("", "Every bot")].into_iter().chain(s.bots.iter().map(|b| SelectOption::new(b.id.clone(), b.name.clone())));
    let who = choice(
        s,
        "rule-bot",
        "Who the rule is for",
        bots.collect(),
        &form.rule.bot,
        |s, id, _| {
            if let Some(form) = &mut s.rule {
                form.rule.bot = id.to_owned()
            }
        },
        k,
        popups,
    );
    let words = TextInput::new(&form.words)
        .label("Command or folder")
        .placeholder("git push, or ~/Notes")
        .width(None)
        .on_edit_opt(|s: &mut State| s.rule.as_mut().map(|f| &mut f.words))
        .on_submit(|s: &mut State, _| s.save_rule())
        .on_key_preview(|s: &mut State, event, _| {
            let leaves = event.key == rune::Key::Escape;
            if leaves {
                s.rule = None
            }
            leaves
        })
        .build(k)
        .key("rule-text");
    let ready = !form.words.text.trim().is_empty();
    let about = match (ready, folder, form.rule.ask) {
        (false, ..) => "The start of a command, or a file or folder",
        (_, true, _) => "Changes to this file or folder",
        (_, _, true) => "Commands that have this",
        (_, _, false) => "Commands that start with this",
    };
    col()
        .key("rule-form")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(words)
        .child(label(about, k.ty.small, k.c.text_muted).key("rule-about"))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(row().child(who))
                .child(row().grow(1.0))
                .child(Button::new("Cancel").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.rule = None).build(k).key("rule-cancel"))
                .child(Button::new("Add").variant(ButtonVariant::Submit).disabled(!ready).on_press(State::save_rule).build(k).key("rule-save")),
        )
}

/// The window's own light or dark, for its title bar and menus.
pub fn scheme(theme: Theme) -> rune::ColorScheme {
    match theme {
        Theme::System => rune::ColorScheme::System,
        Theme::Light => rune::ColorScheme::Light,
        Theme::Dark => rune::ColorScheme::Dark,
    }
}

/// The tools the engine found on this Mac.
fn tools<'a>(s: &'a State, k: &'a Kit) -> impl Iterator<Item = El> + 'a {
    let shown = |p: &&Provider| ["claude", "codex"].contains(&p.id.as_str()) || p.state != "not-installed" && p.id != "acp" && crate::tools::is_known(&p.id);
    s.providers.iter().filter(shown).map(move |p| {
        let on = p.state == "available";
        let about = if on && p.version.is_empty() { String::new() } else if on { format!("Version {}", p.version) } else {
            match p.id.as_str() {
                "claude" => "Run “claude” in Terminal and sign in.".into(),
                "codex" => "Run “codex login” in Terminal and sign in.".into(),
                _ if p.message.is_empty() => "Sign in to it in Terminal.".into(),
                _ => p.message.clone(),
            }
        };
        // The engine looks again at a tool that a bot uses when the bot gets a message.
        let used = !on && s.bots.iter().any(|b| b.provider == p.id);
        let about = if used { format!("{about} Then send its bot a message.") } else { about };
        let checking = matches!(p.state.as_str(), "checking" | "starting" | "not-started");
        let about = if checking { String::new() } else { about };
        let (words, ink) = if checking { ("Checking", k.c.text_faint) } else if on { ("Signed in", k.c.success.fg) } else { ("Not available", k.c.text_faint) };
        setting(k, p.name(), &about, label(words, k.ty.ui, ink))
    })
}

/// How much of each tool's plan is used.
fn limits<'a>(s: &'a State, k: &'a Kit) -> impl Iterator<Item = El> + 'a {
    s.usage.limits.iter().filter_map(move |limit| {
        let tool = s.providers.iter().find(|p| p.id == limit.id && p.state == "available")?;
        let bars = [&limit.primary, &limit.secondary].into_iter().flatten().map(|w| {
            let span = match w.window_duration_mins {
                m if m >= 1440 => format!("{}-day limit", m / 1440),
                m => format!("{}-hour limit", m / 60),
            };
            let resets = time::from_seconds(w.resets_at).filter(|_| w.resets_at > 0);
            let resets = resets.map_or_else(String::new, |at| format!(", starts over {} {}", at.format("%A"), time::clock(at)));
            let words = row()
                .w_full()
                .justify_between()
                .child(label(format!("{span}{resets}"), k.ty.small, k.c.text_muted))
                .child(label(format!("{:.0}%", w.used_percent), k.ty.small, k.c.text_base));
            let bar = Progress::new(Some((w.used_percent / 100.0).clamp(0.0, 1.0) as f32)).build(k).label(span).grow(1.0);
            col().w_full().px(14.0).py(12.0).gap(8.0).child(words).child(row().w_full().child(bar))
        });
        Some(group(k, &format!("{} limits", tool.name()), bars))
    })
}

/// The tools the user added, the others found on this Mac, and a way to add one.
fn more(s: &State, k: &Kit) -> Vec<El> {
    let mut rows = vec![];
    for t in &s.tools {
        let count = match s.models_of(&t.id) {
            0 => "no models yet".into(),
            1 => "1 model".into(),
            n => format!("{n} models"),
        };
        let id = t.id.clone();
        let remove = IconButton::new(&glyphs::CLOSE).variant(IconButtonVariant::GhostMuted).label(format!("Remove {}", t.name)).on_press(move |s: &mut State| s.remove_tool(&id));
        rows.push(setting(k, &t.name, &format!("{} · {count}", t.start()), remove.build(k).key(format!("remove-{}", t.id))))
    }
    let busy = s.adding.as_ref().is_some_and(|a| a.busy);
    for t in s.found.iter().filter(|t| !s.tools.iter().any(|mine| mine.is(t))) {
        let tool = t.clone();
        let add = Button::new("Add").disabled(busy).on_press(move |s: &mut State| s.add_found(&tool)).build(k);
        rows.push(setting(k, &t.name, "Found on this Mac", add.key(format!("add-{}", t.id))))
    }
    rows.push(match &s.adding {
        Some(adding) => add_tool(k, adding),
        None => row().px(1.0).py(8.0).child(
            Button::new("Add a CLI")
                .variant(ButtonVariant::Ghost)
                .on_press(State::start_adding)
                .build(k)
                .key("add-tool"),
        ),
    });
    rows
}

fn add_tool(k: &Kit, adding: &Adding) -> El {
    let command = TextInput::new(&adding.command)
        .label("Command")
        .placeholder("gemini --acp")
        .width(None)
        .on_edit_opt(|s: &mut State| s.adding.as_mut().map(|a| &mut a.command))
        .on_submit(|s: &mut State, _| s.add_tool())
        .on_key_preview(|s: &mut State, event, _| {
            let leaves = event.key == rune::Key::Escape;
            if leaves {
                s.adding = None
            }
            leaves
        })
        .build(k)
        .key("tool-command");
    let about = "The command that starts it. Its models then show up for every bot. It has to speak the Agent Client Protocol (ACP).";
    let (words, ink) = adding.fault.as_ref().map_or((about, k.c.text_muted), |fault| (fault, k.c.danger.fg));
    let ready = !adding.busy && !adding.command.text.trim().is_empty();
    col()
        .key("tool-form")
        .w_full()
        .padding(14.0)
        .gap(10.0)
        .child(command)
        .child(label(words, k.ty.small, ink).wrap().key("tool-about"))
        .child(
            row()
                .w_full()
                .gap(8.0)
                .justify_end()
                .child(Button::new("Cancel").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.adding = None).build(k).key("tool-cancel"))
                .child(Button::new(if adding.busy { "Checking" } else { "Add" }).variant(ButtonVariant::Submit).disabled(!ready).on_press(State::add_tool).build(k).key("tool-save")),
        )
}

fn shortcuts(k: &Kit) -> El {
    let rows = SHORTCUTS.map(|(what, keys)| {
        row().w_full().h(40.0).px(14.0).center_y().justify_between().child(label(what, k.ty.ui, k.c.text_base)).child(label(keys, k.ty.ui, k.c.text_muted))
    });
    group(k, "", rows)
}

/// Updates, which Mochis looks for and downloads by itself, or now.
fn updates(s: &State, k: &Kit) -> El {
    match crate::update::unavailable() {
        _ if s.update_ready.is_some() => {
            let now = Button::new("Restart to Update").variant(ButtonVariant::Submit).on_press(State::restart_to_update);
            let version = s.update_ready.as_deref().filter(|v| !v.is_empty()).map_or("A new version".to_owned(), |v| format!("Mochis {v}"));
            setting(k, "Updates", &format!("{version} is ready. It is installed when Mochis quits, or now"), now.build(k).key("update-now"))
        }
        _ if crate::update::running() => {
            let check = Button::new("Check Now").variant(ButtonVariant::Ghost).on_press(|_: &mut State| crate::update::check());
            setting(k, "Updates", "Mochis looks for a newer version a few times a day and downloads it. A button in the sidebar then restarts into it", check.build(k).key("check-updates"))
        }
        Some(why) => setting(k, "Updates", why, row()),
        None => setting(k, "Updates", "Couldn't start the updater in this copy of Mochis", row()),
    }
}

fn about(s: &State, k: &Kit) -> El {
    let link = |title: &str, about: &str, url: &'static str| {
        let button = Button::new("Open").variant(ButtonVariant::Ghost).on_press(move |s: &mut State, tx: &mut rune::Tx| open_link(s, url, tx));
        setting(k, title, about, button.build(k).key(url))
    };
    let folder = s.log.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let show = Button::new("Show").variant(ButtonVariant::Ghost).on_press(move |s: &mut State, tx: &mut rune::Tx| {
        if let Err(e) = tx.open_path(&folder) {
            s.notice = Some(format!("Couldn't open the folder. {e}"))
        }
    });
    let data = s.is_gateway().then(|| setting(k, "Your data", "Chats, memory and files, kept on this Mac", show.build(k).key("show-data")));
    group(k, "", [
        setting(k, "Mochis", &format!("Version {}, for personal use", env!("CARGO_PKG_VERSION")), row()),
        updates(s, k),
        link("OpenBot", &format!("The engine that runs your bots, version {VERSION}"), "https://github.com/openbot-hub/openbot"),
        link("Bloub", "The flat, plush, sticker and matrix avatars, by Jérémy Perret and MeowSora", BLOUB),
        link("Inter", "The font, by Rasmus Andersson and others", "https://github.com/rsms/inter"),
        link("Rune", "The interface toolkit", "https://github.com/anomalyco/rune"),
        link("Loro", "Keeps chats in step with your phone, by Zixuan Chen and others", "https://github.com/loro-dev/loro"),
        link("Sparkle", "Keeps Mochis up to date", "https://sparkle-project.org"),
    ].into_iter().chain(data))
}
