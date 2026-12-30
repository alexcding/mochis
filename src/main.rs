//! Mochis: a team of local AI agents in one window. Rune draws it and the OpenBot engine runs it.
mod alerts;
mod api;
mod avatar;
mod backup;
mod browser;
mod call;
mod codex;
mod engine;
mod find;
mod forms;
mod mac;
mod motion;
mod phone;
mod prefs;
#[cfg(any(test, feature = "previews"))]
mod preview;
mod rules;
mod state;
mod sync;
mod threads;
mod tools;
mod types;
mod ui;
mod voice;

use engine::Phase;
use rune::{App, AppSpec, MenuItem, SharedWindowSpec, Shortcut, Tx, WindowOptions};
use state::{Link, Pane, Panel, State};

fn main() {
    app().run()
}

fn shortcut(keys: &str) -> Shortcut {
    keys.parse().expect("a valid shortcut")
}

type Command = (&'static str, &'static str, &'static str, fn(&mut State, &mut Tx));

/// The menu bar's commands: menu, title, keys, and what each does.
const COMMANDS: [Command; 23] = [
    ("File", "New Bot", "cmd+n", |s, _| s.new_bot()),
    ("File", "New Group Chat", "cmd+shift+n", |s, _| s.new_group()),
    ("File", "Settings…", "cmd+,", |s, _| s.open_settings(Pane::General)),
    ("View", "Jump to…", "cmd+k", |s, tx| if !s.bots.is_empty() {
        s.jump = Some(Default::default());
        tx.focus_when_shown("jump-text", false)
    }),
    ("View", "Find in Chat", "cmd+f", |s, tx| s.start_find(tx)),
    ("View", "Message Box", "cmd+i", |s, _| s.composer.focused = true),
    ("View", "Details", "cmd+shift+i", |s, _| s.toggle_details()),
    ("View", "Bot Settings", "cmd+shift+,", |s, _| if s.open_bot().is_some() { s.show_panel(Panel::Settings) }),
    ("View", "Faces Only", "cmd+b", |s, _| s.toggle_compact()),
    ("Go", "Back", "cmd+[", |s, _| s.go_back(true)),
    ("Go", "Forward", "cmd+]", |s, _| s.go_back(false)),
    ("Go", "Previous Chat", "cmd+alt+up", |s, _| s.step(-1)),
    ("Go", "Next Chat", "cmd+alt+down", |s, _| s.step(1)),
    ("Go", "First Chat", "cmd+1", |s, _| s.show_nth(0)),
    ("Go", "Second Chat", "cmd+2", |s, _| s.show_nth(1)),
    ("Go", "Third Chat", "cmd+3", |s, _| s.show_nth(2)),
    ("Go", "Fourth Chat", "cmd+4", |s, _| s.show_nth(3)),
    ("Go", "Fifth Chat", "cmd+5", |s, _| s.show_nth(4)),
    ("Go", "Sixth Chat", "cmd+6", |s, _| s.show_nth(5)),
    ("Go", "Seventh Chat", "cmd+7", |s, _| s.show_nth(6)),
    ("Go", "Eighth Chat", "cmd+8", |s, _| s.show_nth(7)),
    ("Go", "Ninth Chat", "cmd+9", |s, _| s.show_nth(8)),
    ("Help", "Keyboard Shortcuts", "cmd+/", |s, _| s.open_settings(Pane::Shortcuts)),
];

/// The key of the panel that ⌥Space opens.
pub const QUICK: &str = "quick";

/// The window of Point and Chat.
fn quick_window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(QUICK, "Point and Chat", ui::QUICK_SIZE, ui::quick)
        .options(WindowOptions::launcher_panel().visible(true).always_on_top(true))
        .on_key(|_, event, tx| {
            let leaves = event.key == rune::Key::Escape;
            if leaves {
                tx.close_window()
            }
            leaves
        })
        .on_focus(|s, focused, tx| if !focused && !s.pointing { tx.close_window() })
}

/// Opens Point and Chat by the pointer.
fn open_quick(s: &mut State, tx: &mut Tx) {
    if s.open_bot().is_none()
        && let Some(bot) = s.roster().into_iter().find(|chat| matches!(chat, state::Chat::Bot(_)))
    {
        s.show(bot)
    }
    (s.composer.focused, s.quick.focused, s.quick_sent) = (false, true, false);
    let (width, height) = ui::QUICK_SIZE;
    let spec = quick_window();
    let spec = match mac::near_pointer(width.into(), height.into()) {
        Some(at) => spec.logical_position(at),
        None => spec.centered(),
    };
    tx.open_shared_window(spec);
    tx.focus_window(QUICK)
}

/// Does what was picked in the menu bar.
fn picked(app: &rune::AppHandle<State>, pick: mac::Pick) {
    if !matches!(pick, mac::Pick::PointAndChat | mac::Pick::Quit) {
        app.open();
        app.focus()
    }
    app.update(move |s, tx| match pick {
        mac::Pick::PointAndChat => open_quick(s, tx),
        mac::Pick::Bot(id) => s.show(state::Chat::Bot(id)),
        mac::Pick::Open => {}
        mac::Pick::Settings => s.open_settings(Pane::General),
        mac::Pick::Quit => tx.quit(),
    })
}

/// Opens the chat of a notification that was clicked.
fn hear_clicks(app: Option<rune::AppHandle<State>>) {
    let Some(app) = app else { return };
    rune_notify::on_click(move |click| {
        let Some(chat) = alerts::chat(&click) else { return };
        app.open();
        app.focus();
        app.update(move |s, _| {
            (s.settings, s.jump) = (None, None);
            s.hide_code();
            s.show(chat)
        })
    })
}

/// Takes ⌥Space, unless another app has it.
fn set_quick(s: &mut State) {
    let Some(app) = s.app.clone() else { return };
    match app.register_shortcut(shortcut("alt+space"), open_quick) {
        Ok(id) => s.quick_key = Some(id),
        Err(e) => eprintln!("⌥Space is taken. {e}"),
    }
}

/// Moves the faces on, before every frame. Each window has a clock of its own, so on screen they
/// go by one that all of them share.
fn step(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    static START: std::sync::LazyLock<std::time::Instant> = std::sync::LazyLock::new(std::time::Instant::now);
    s.faces.step(if s.app.is_some() { START.elapsed().as_secs_f64() } else { now });
    s.settle_side();
    let typed = s.composer.text.len();
    if std::mem::replace(&mut s.typed, typed) != typed && s.composer.focused && typed > 0 {
        tx.read_layout("text-box", |s: &mut State, at, _| at.into_iter().for_each(|at| s.faces.read(at)))
    }
    false
}

fn app() -> App<State> {
    let spec = AppSpec {
        min_size: Some((720.0, 460.0)),
        #[cfg(any(test, feature = "previews"))]
        scenes: preview::SCENES,
        fonts: &[include_bytes!("../fonts/Inter.ttf")],
        families: ("Inter, system-ui", "ui-monospace"),
        poll: Some(step),
        ..AppSpec::new("Mochis", (1120.0, 740.0), State::new, ui::view)
    };
    let app = App::new(spec)
        .titlebar(rune::Titlebar::new(60.0).traffic_lights(16.0, 15.0))
        .font_smoothing(rune::FontSmoothing::Off)
        // Faces keep moving. They need no more than this, and less behind another app.
        .ambient_fps(60.0)
        .unfocused_fps(30.0)
        .standard_menus()
        // Bots keep working and routines keep running with the window closed.
        .keep_running()
        .on_quit(|s, _| s.engine.stop());
    let app = COMMANDS.iter().fold(app, |app, (menu, title, keys, act)| {
        app.menu_item(MenuItem::new(*title, *act).menu(*menu).key_equivalent(shortcut(keys)))
    });
    let handle = app.handle();
    app.on_ready(move |_| {
        let (app, app_for_bar) = (handle.clone(), handle.clone());
        handle.update(move |s, tx| {
            if s.app.is_none() {
                s.app = Some(app);
                s.launch = Some(launch);
                let paths = engine::Paths::new();
                s.log = paths.log();
                let file = paths.window();
                s.prefs = prefs::Prefs::read(&file);
                s.prefs_file = Some(file);
                s.start_phones(paths.phones());
                s.start_backup(paths.backup());
                s.user = user();
                mac::install(app_for_bar, picked);
                hear_clicks(s.app.clone());
                set_quick(s);
                s.sync_menu_bar();
                s.check_alerts();
                tx.set_color_scheme(ui::scheme(s.prefs.theme));
                launch(s)
            }
            tx.instant()
        })
    })
}

/// The Mac user's full name.
fn user() -> String {
    let answer = std::process::Command::new("/usr/bin/id").arg("-F").output();
    answer.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default()
}

/// Starts the engine in the background, downloading it first if it isn't here.
fn launch(s: &mut State) {
    let Some(app) = s.app.clone() else { return };
    let (engine, paths) = (s.engine.clone(), engine::Paths::new());
    s.phase = Phase::Starting;
    std::thread::spawn(move || {
        let report = {
            let app = app.clone();
            move |phase| {
                app.update(move |s: &mut State, tx| {
                    if phase != Phase::Ready {
                        s.link = None
                    }
                    s.phase = phase;
                    tx.instant()
                })
            }
        };
        if !paths.installed()
            && let Err(e) = engine::install(&paths, &report)
        {
            return report(Phase::Failed(format!("{e:#}")));
        }
        engine.supervise(&paths, &report, move |api, on| {
            let link = Link::new(api.clone(), app.clone());
            app.update(move |s, tx| {
                s.connected(link);
                tx.instant()
            });
            follow(&app, &api, on)
        });
    });
}

/// Applies the engine's events until this run of it is over. A connection that drops is made again.
fn follow(app: &rune::AppHandle<State>, api: &api::Api, on: &dyn Fn() -> bool) {
    while on() {
        let result = api.events(|event| {
            app.update(move |s, tx| {
                s.apply(event);
                tx.instant()
            })
        });
        if let Err(e) = result {
            eprintln!("The event stream ended. {e:#}")
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
        // What it said meanwhile is lost, so read everything again once it answers.
        if api.get::<serde_json::Value>("/v1/me").is_ok() {
            app.update(|s, _| s.refresh())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn window(scene: &str, dark: bool) -> Runtime<State> {
        let mut window = app().headless_runtime((1120.0, 900.0), Env { system_dark: dark, scale: 2.0 });
        let set = preview::SCENES.iter().find(|(name, _)| *name == scene).unwrap().1;
        window.update(|s, _| set(s));
        window.frame(0.016);
        window
    }

    fn draw_every_scene(dark: bool) {
        std::thread::scope(|threads| {
            for part in 0..4 {
                threads.spawn(move || {
                    for (scene, _) in preview::SCENES.iter().skip(part).step_by(4) {
                        window(scene, dark);
                    }
                });
            }
        })
    }

    #[test]
    fn every_scene_draws_dark() {
        draw_every_scene(true)
    }

    #[test]
    fn every_scene_draws_light() {
        draw_every_scene(false)
    }

    #[test]
    fn picking_a_face_changes_the_form() {
        let mut window = window("new-bot", true);
        window.click("shape-goma");
        window.frame(0.016);
        window.click("color-pink");
        let forms::Sheet::Bot(form) = &window.state.sheet else { panic!("no sheet") };
        assert_eq!(form.look.seed(), "mochi:goma:pink");
    }

    #[test]
    fn a_theme_is_picked_from_its_list() {
        let mut window = window("settings", false);
        for (at, theme) in [(2, prefs::Theme::Dark), (1, prefs::Theme::Light), (0, prefs::Theme::System)] {
            window.click("theme-trigger");
            for _ in 0..20 {
                window.frame(0.05);
            }
            window.click(&format!("theme-option-{at}"));
            window.frame(0.05);
            assert_eq!((window.state.prefs.theme, window.state.menu.clone()), (theme, None));
        }
    }

    #[test]
    fn a_low_window_keeps_the_buttons_of_a_dialog() {
        for (scene, last) in [("new-bot", "save"), ("new-routine", "save"), ("group-settings", "save")] {
            let mut window = app().headless_runtime((720.0, 460.0), Env { system_dark: false, scale: 2.0 });
            let set = preview::SCENES.iter().find(|(name, _)| *name == scene).unwrap().1;
            window.update(|s, _| set(s));
            for _ in 0..20 {
                window.frame(0.05);
            }
            assert!(middle(&window, last).1 < 445.0, "{scene}")
        }
    }

    fn middle(window: &Runtime<State>, key: &str) -> (f32, f32) {
        window.find(key).unwrap_or_else(|| panic!("no {key}"))
    }

    /// Drags one element onto another.
    fn drag(window: &mut Runtime<State>, from: &str, to: &str) {
        // Things move into place over a few frames.
        let settle = |window: &mut Runtime<State>| {
            for _ in 0..20 {
                window.frame(0.05);
            }
        };
        settle(window);
        let (x, y) = middle(window, from);
        window.pointer_down(x, y);
        window.pointer_move(x + 8.0, y + 8.0);
        settle(window);
        // Places to drop on can show up once something is dragged.
        let (to_x, to_y) = middle(window, to);
        window.pointer_move(to_x, to_y);
        settle(window);
        window.pointer_up(to_x, to_y);
        settle(window)
    }

    #[test]
    fn a_chat_can_be_dragged_into_a_section() {
        let mut window = window("section-menu", true);
        window.update(|s, _| s.section_menu = None);
        window.frame(0.016);
        let open = window.state.open.clone();
        drag(&mut window, "chat-g", "zone-2");
        assert_eq!(window.state.prefs.sections[2].chats, ["g"]);
        assert!(!window.state.prefs.sections[0].chats.contains(&"g".to_owned()));
        drag(&mut window, "chat-c", "section-1");
        assert_eq!(window.state.prefs.sections[1].chats.last().unwrap(), "c", "a group can move too");
        assert_eq!((window.state.dragging.clone(), window.state.over, &window.state.open), (None, None, &open));
    }

    #[test]
    fn a_chat_can_be_dragged_to_the_pins_and_a_section_moved() {
        let mut window = window("pinned", true);
        assert_eq!(window.state.prefs.pinned, ["a", "g", "c"]);
        drag(&mut window, "chat-l", "chat-g");
        assert_eq!(window.state.prefs.pinned, ["a", "l", "g", "c"]);
        let names = |s: &State| s.prefs.sections.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert_eq!(names(&window.state), ["Work", "Home"]);
        drag(&mut window, "section-1", "section-0");
        assert_eq!(names(&window.state), ["Home", "Work"]);
        window.click("section-0");
        window.frame(0.5);
        assert!(window.state.prefs.sections[0].closed && window.element_details("chat-m").is_none());
    }

    fn run(window: &mut Runtime<State>, frames: u32) {
        for _ in 0..frames {
            window.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn the_sidebar_folds_without_anything_flying_about() {
        let mut window = window("pinned", false);
        run(&mut window, 60);
        let left = |window: &Runtime<State>| window.presented("main-column").unwrap().0[0];
        for (from, to) in [(280.0, 88.0), (88.0, 280.0)] {
            run(&mut window, 30);
            assert_eq!(left(&window), from);
            window.click("toggle-sidebar");
            window.frame(1.0 / 60.0);
            let seen = |window: &Runtime<State>| ["toggle-sidebar", "settings-row", "chat-a", "chat-l"].map(|key| window.presented(key).unwrap().0);
            let places = seen(&window);
            let mut last = left(&window);
            for _ in 0..12 {
                window.frame(1.0 / 60.0);
                assert_eq!(seen(&window), places, "the buttons and chats stay where they are");
                let now = left(&window);
                assert!((now - to).abs() <= (last - to).abs(), "the chat only goes one way");
                last = now
            }
            assert!((last - to).abs() < 1.0, "it takes a fifth of a second");
            let shown = ["toggle-sidebar", "chat-l"].map(|key| window.presented(key).unwrap().1);
            assert!(shown.iter().all(|shown| *shown > 0.97), "{shown:?}")
        }
    }

    #[test]
    fn the_sidebar_goes_with_the_pointer_and_settles() {
        let mut window = window("pinned", false);
        run(&mut window, 30);
        let width = |window: &Runtime<State>| window.presented("main-column").unwrap().0[0];
        for (to, held, left) in [(330.0, 330.0, 330.0), (180.0, 180.0, 88.0), (120.0, 120.0, 88.0), (200.0, 200.0, 240.0)] {
            let from = middle(&window, "sidebar-grip").0;
            window.pointer_down(from, 400.0);
            window.pointer_move((from + to) / 2.0, 400.0);
            window.pointer_move(to, 400.0);
            window.frame(1.0 / 60.0);
            assert!((width(&window) - held).abs() < 6.0, "{} for {held}", width(&window));
            window.pointer_up(to, 400.0);
            run(&mut window, 30);
            assert!((width(&window) - left).abs() < 6.0, "{} for {left}", width(&window))
        }
    }

    #[test]
    fn a_bot_in_the_list_watches_the_pointer() {
        let mut window = window("pinned", false);
        run(&mut window, 30);
        let (x, y) = middle(&window, "chat-l");
        window.pointer_move(x, y);
        run(&mut window, 2);
        window.pointer_move(x + 1.0, y);
        run(&mut window, 60);
        assert_eq!(window.state.faces.held("l"), 1.0, "the one under the pointer");
        assert_eq!(window.state.faces.held(window.state.open.as_ref().unwrap().id()), 0.0, "and not the open one");
        window.pointer_move(700.0, 400.0);
        run(&mut window, 60);
        assert_eq!(window.state.faces.held("l"), 0.0, "not once the pointer is off it");
        assert_eq!(window.state.faces.held(window.state.open.as_ref().unwrap().id()), 1.0, "but the open one still does");
        run(&mut window, 200);
        assert_eq!(window.state.faces.held(window.state.open.as_ref().unwrap().id()), 0.0, "until the pointer rests")
    }

    #[test]
    fn a_chat_opens_at_its_newest_message() {
        // The page comes a while after the window, and is a little taller than the room there is.
        for height in [470.0, 520.0, 560.0, 600.0, 640.0] {
            let mut window = app().headless_runtime((1120.0, height), Env { system_dark: false, scale: 2.0 });
            let set = preview::SCENES.iter().find(|(name, _)| *name == "not-answered").unwrap().1;
            let mut page = None;
            window.update(|s, _| {
                set(s);
                page = Some(std::mem::take(&mut s.page.messages))
            });
            window.frame(0.016);
            window.update(|s, _| s.page.messages = page.take().unwrap());
            for _ in 0..30 {
                window.frame(0.05);
            }
            let all = window.elements();
            let [last, below] = ["m-10", "composer-box"].map(|key| all.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect);
            assert!(below[1] - last[1] - last[3] >= 50.0, "at {height}: {last:?} above {below:?}");
        }
    }

    #[test]
    fn a_long_question_stays_in_its_card() {
        let window = window("not-answered", true);
        let all = window.elements();
        let [card, words, after] = ["m-9", "question", "m-10"].map(|key| all.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect);
        assert!(words[2] > 200.0 && words[0] + words[2] <= card[0] + card[2] - 10.0, "{words:?} in {card:?}");
        assert!(words[3] > 40.0, "it takes two lines");
        // It stands apart from the bubble that follows.
        assert_eq!(after[1] - card[1] - card[3], 12.0);
    }

    #[test]
    fn one_choice_answers_and_several_wait_for_continue() {
        let mut window = window("pick-any", true);
        let sent = window.state.sent.len();
        window.click("choice-1");
        window.frame(0.016);
        window.click("choice-0");
        window.frame(0.016);
        window.click("continue");
        assert_eq!(window.state.sent.len(), sent, "there is a second question");
        window.frame(0.016);
        window.click("choice-1");
        let (_, path, body) = window.state.sent.last().unwrap();
        let answers = serde_json::json!({"w": ["Failed builds", "Security notices"], "q": ["release"]});
        assert_eq!((path.as_str(), &body["answers"]), ("/v1/prompts/respond", &answers));
    }

    #[test]
    fn right_clicking_opens_the_menus() {
        let mut window = window("section-menu", true);
        window.update(|s, _| s.section_menu = None);
        window.frame(0.016);
        let (x, y) = middle(&window, "section-1");
        window.secondary_down(x, y);
        window.secondary_up(x, y);
        window.frame(0.016);
        let menu = (window.state.section_menu, &window.state.context);
        assert!(matches!(menu, (Some((Some(1), ..)), None)), "{menu:?}");
        window.update(|s, _| s.section_menu = None);
        window.frame(0.016);
        let (x, y) = middle(&window, "chat-g");
        window.secondary_down(x, y);
        window.secondary_up(x, y);
        window.frame(0.016);
        assert!(window.state.context.is_some() && window.state.section_menu.is_none());
    }

    #[test]
    fn signing_in_is_asked_only_once_it_is_checked() {
        let mut window = window("sign-in", true);
        let shown = |window: &mut Runtime<State>| {
            window.frame(0.016);
            window.element_details("check-again").is_some()
        };
        assert!(shown(&mut window));
        window.update(|s, _| s.providers[0].state = "checking".into());
        assert!(!shown(&mut window));
        window.update(|s, _| {
            s.providers[0].state = "available".into();
            s.prefs.started = true
        });
        assert!(!shown(&mut window) && window.element_details("no-bots").is_some());
    }

    #[test]
    fn nothing_moves_when_an_avatar_is_picked() {
        for (scene, below) in [("bot-settings", "duplicate"), ("new-bot", "color-gray")] {
            let mut window = window(scene, true);
            let mut before = None;
            for key in ["style-mochi", "style-flat", "color-red", "style-matrix", "color-gray", "style-sticker", "style-plush", "style-mochi"] {
                window.click(key);
                window.frame(0.5);
                let all = window.elements();
                let places = ["style-mochi", "style-matrix", "color-ink", "color-gray", below]
                    .map(|key| all.iter().find(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}")).rect);
                assert_eq!(*before.get_or_insert(places), places, "{key} in {scene}");
            }
        }
    }

    #[test]
    fn the_buttons_answer_an_approval() {
        let mut window = window("waiting", true);
        window.click("decline");
        let (_, path, body) = window.state.sent.last().unwrap();
        assert_eq!((path.as_str(), &body["decision"]), ("/v1/approvals/respond", &serde_json::json!("decline")));
    }

    #[test]
    fn always_allow_keeps_a_rule() {
        let mut window = window("waiting", false);
        window.click("always");
        let (_, _, body) = window.state.sent.last().unwrap();
        assert_eq!((&body["decision"], window.state.prefs.rules.len()), (&serde_json::json!("accept"), 1));
    }

    #[test]
    fn a_picture_is_pasted_and_text_stays_text() {
        let mut window = window("chat", false);
        window.update(|s, _| s.composer.focused = true);
        window.frame(0.016);
        let picture = || rune::ClipboardImage::from_rgba(1, 1, &[255, 0, 0, 255]).unwrap();
        window.paste_content(rune::ClipboardContent::new("").with_image(picture()));
        window.frame(0.016);
        assert_eq!(window.state.sent.iter().filter(|(how, ..)| how == "UPLOAD").count(), 1);
        window.paste_content(rune::ClipboardContent::new("words").with_image(picture()));
        window.frame(0.016);
        assert_eq!((window.state.composer.text.as_str(), window.state.sent.len()), ("words", 1));
    }

    #[test]
    fn a_call_has_its_controls() {
        let mut window = window("call", true);
        window.click("call-mute");
        assert!(window.state.talk.as_ref().is_some_and(|t| t.muted));
        window.click("call-captions");
        window.frame(0.5);
        assert!(window.state.prefs.captions_off && window.element_details("caption").is_none());
        window.click("hang-up");
        window.frame(0.5);
        assert!(window.state.talk.is_none() && window.element_details("call-bar").is_none());
        window.click("call");
        assert!(window.state.talk.as_ref().is_some_and(|t| t.bot.as_deref() == Some("a")));
    }

    #[test]
    fn dictation_starts_and_stops_from_the_box() {
        let mut window = window("chat", false);
        window.click("dictate");
        assert!(window.state.dictating());
        window.frame(0.016);
        window.click("undictate");
        assert!(window.state.talk.is_none());
    }

    #[test]
    fn a_reply_link_opens_its_thread() {
        let mut window = window("thread", false);
        window.update(|s, _| s.toggle_details());
        window.frame(0.016);
        window.click("replies");
        assert_eq!(window.state.panel, Panel::Thread("t1".into()));
        window.update(|s, _| s.thread_text = rune::TextEdit::new("And the place?"));
        window.frame(0.016);
        window.click("thread-send");
        assert_eq!(window.state.sent.last().unwrap().1, "/v1/agent-tasks/send");
    }

    #[test]
    fn finding_goes_through_a_group_and_escape_leaves() {
        let mut window = window("group", false);
        window.update(|s, tx| s.start_find(tx));
        window.frame(0.016);
        window.frame(0.016);
        window.paste("the");
        window.frame(0.016);
        let find = window.state.find.as_ref().expect("the search is open");
        assert!(find.query.text == "the" && !find.hits.is_empty() && window.state.hit.is_some(), "{:?} {:?}", find.query.text, find.hits);
        window.key(rune::Key::Escape.into());
        window.frame(0.016);
        assert!(window.state.find.is_none() && window.state.hit.is_none());
    }

    #[test]
    fn a_found_message_opens_its_chat() {
        let mut window = window("jump-messages", false);
        window.click("jump-1");
        assert_eq!((&window.state.open, window.state.seek.as_deref()), (&Some(state::Chat::Bot("g".into())), Some("x")));
    }

    #[test]
    fn the_send_button_sends() {
        let mut window = window("waiting", true);
        window.click("send");
        let (_, path, body) = window.state.sent.last().unwrap();
        assert_eq!((path.as_str(), &body["text"]), ("/v1/agents/a/messages", &serde_json::json!("Hold off on the push for now")));
    }

    type Check = fn(&State) -> bool;

    /// Draws until something has happened, and fails with what the engine says if it doesn't.
    fn wait(window: &mut Runtime<State>, what: &str, done: Check) {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        while !done(&window.state) {
            let s = &window.state;
            if start.elapsed() > Duration::from_secs(25) {
                let tail = |page: &types::Page| {
                    let last: Vec<_> = page.messages.iter().rev().take(2).map(|m| (&m.item_type, &m.status, &m.text)).collect();
                    format!("revision {} active {:?} {last:?}", page.revision, page.active_turn_id)
                };
                let path = format!("/v1/agents/{}/conversation-page?limit=5", s.page.bot_id);
                let real = s.link.as_ref().map(|l| l.api.get::<types::Page>(&path).map(|p| tail(&p)));
                let waiting = (s.approvals.len(), &s.prompts, s.takeovers.len());
                panic!("{what}: {:?}\n turns {:?}\n waiting {waiting:?}\n shown {}\n engine {real:?}", s.notice, s.turns, tail(&s.page))
            }
            window.frame(0.05);
            std::thread::sleep(Duration::from_millis(50));
        }
        println!("{what}: {:.1} s", start.elapsed().as_secs_f32());
    }

    /// Starts a new engine with one bot, which has greeted the user and runs on a small model.
    fn live_window() -> Runtime<State> {
        assert!(std::env::var_os("BOTS_DATA").is_some(), "set BOTS_DATA, so this stays out of your own data");
        let mut window = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut window, "engine ready", |s| s.phase == Phase::Ready && !s.models.is_empty() && s.signed_in());
        // The first bot makes itself.
        wait(&mut window, "first bot replied", |s| {
            s.ready() && s.turns.is_empty() && s.page.messages.iter().any(|m| m.author != "user" && !m.text.is_empty())
        });
        assert_eq!((window.state.bots.len(), &*window.state.bots[0].name), (1, "Bot"));
        window.update(|s, _| {
            let model = s.models.iter().find(|m| m.id.contains("haiku")).expect("a Haiku model");
            let model = format!("{}/{}", model.provider, model.id);
            let id = s.bots[0].id.clone();
            s.edit_bot(&id);
            let form = s.form.as_mut().unwrap();
            (form.model, form.effort) = (model, "low".into());
            form.look = avatar::Look { style: 1, shape: 9, color: 9 };
            s.update_bot(forms::Setting::Model);
            s.update_bot(forms::Setting::Look)
        });
        wait(&mut window, "bot changed", |s| s.bots[0].model.contains("haiku") && s.bots[0].avatar_seed == "bloub:plush:ghost:pink");
        window
    }

    /// As `live`, for a tool the user adds. It is a script that talks as an agent does, so this uses
    /// nobody's plan.
    #[test]
    #[ignore = "needs the engine"]
    fn a_cli_is_added_and_used() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::path::PathBuf::from(std::env::var_os("BOTS_DATA").expect("set BOTS_DATA, so this stays out of your own data"));
        // Without this the first bot would greet the user.
        prefs::Prefs { started: true, ..Default::default() }.write(&root.join("window.json")).unwrap();
        let script = root.join("quill");
        std::fs::write(&script, include_str!("../tests/quill.py")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut window = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut window, "engine ready", |s| s.phase == Phase::Ready && s.signed_in());
        window.update(|s, _| s.open_settings(state::Pane::General));
        window.frame(0.016);
        window.click("add-tool");
        window.frame(0.016);
        window.paste("no-such-cli");
        window.frame(0.016);
        window.click("tool-save");
        wait(&mut window, "a wrong command is refused", |s| s.adding.as_ref().is_some_and(|a| a.fault.is_some()));
        assert!(window.state.tools.is_empty());
        let command = script.display().to_string();
        window.update(move |s, _| s.adding.as_mut().unwrap().command = rune::TextEdit::new(command));
        window.frame(0.016);
        window.click("tool-save");
        wait(&mut window, "its models show up", |s| s.adding.is_none() && s.tools.len() == 1 && s.models_of("quill-cli") == 2);
        assert_eq!((window.state.tools[0].name.as_str(), window.state.tools[0].args.as_slice()), ("Quill", ["acp".to_owned()].as_slice()));
        window.update(|s, _| {
            s.settings = None;
            s.new_bot();
            let form = s.bot_form().unwrap();
            form.name = rune::TextEdit::new("Quinn");
            (form.model, form.effort) = ("acp/quill-cli/quill-max".into(), "high".into());
            s.create_bot()
        });
        fn said(s: &State, words: &str) -> bool {
            s.ready() && s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.text == words)
        }
        wait(&mut window, "it runs on the model that was picked", |s| said(s, "quill-max thinking high"));
        window.update(|s, _| {
            let id = s.bots[0].id.clone();
            s.edit_bot(&id);
            s.form.as_mut().unwrap().effort = "low".into();
            s.update_bot(forms::Setting::Thinking)
        });
        wait(&mut window, "it is told to think less", |s| s.bots[0].reasoning_effort == "low");
        say(&mut window, "Again".into());
        wait(&mut window, "and does", |s| said(s, "quill-max thinking low"));
        window.update(|s, _| s.remove_tool("quill-cli"));
        wait(&mut window, "it is removed", |s| s.tools.is_empty());
        wait(&mut window, "and its models", |s| s.models_of("quill-cli") == 0 && s.choices().all(|m| m.provider != "acp"));
        wait(&mut window, "and its bot has another", |s| s.bots[0].provider != "acp");
    }

    #[test]
    fn a_bot_gets_its_model_and_thinking_from_the_lists() {
        let mut window = window("bot-settings", false);
        let pick = |window: &mut Runtime<State>, list: &str, value: &str| {
            window.click(&format!("{list}-trigger"));
            window.frame(0.3);
            let key = window.elements().iter().filter_map(|e| e.key.clone()).find(|key| key.ends_with(value)).unwrap_or_else(|| panic!("no {value} in {:?}", window.elements().iter().filter_map(|e| e.key.clone()).collect::<Vec<_>>()));
            window.click(&key);
            window.frame(0.3)
        };
        pick(&mut window, "model", "codex/gpt-6.3-astra");
        let (_, _, body) = window.state.sent.last().unwrap();
        assert_eq!((&body["provider"], &body["model"], &body["reasoningEffort"]), (&"codex".into(), &"gpt-6.3-astra".into(), &"high".into()), "it thinks as much as before");
        pick(&mut window, "effort", "medium");
        assert_eq!(window.state.sent.last().unwrap().2["reasoningEffort"], "medium");
        // The last line leads to where a tool is added, and its field can be seen there.
        pick(&mut window, "model", "+");
        assert!(window.state.settings == Some(state::Pane::General) && window.state.adding.is_some());
        window.click("tool-command");
    }

    fn say(window: &mut Runtime<State>, text: String) {
        window.update(move |s, _| s.composer = rune::TextEdit::new(text));
        window.frame(0.016);
        window.click("send");
    }

    /// As `live`, for a backup that another Mac restores and then goes on with. It never touches the
    /// user's iCloud Drive.
    #[test]
    #[ignore = "needs the engine and a signed-in claude"]
    fn backup_and_restore() {
        use state::{Chat, Pane};
        let root = std::path::PathBuf::from(std::env::var_os("BOTS_DATA").expect("set BOTS_DATA, so this stays out of your own data"));
        let (cloud, second) = (root.join("shared"), root.join("second"));
        std::fs::create_dir_all(&cloud).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        // SAFETY: nothing else in this test runs yet. It runs by itself.
        unsafe { std::env::set_var("BOTS_CLOUD", &cloud) };
        let replied: Check = |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage");
        let mut old = live_window();
        say(&mut old, "My favorite jam is marmalade. Say only: noted.".into());
        wait(&mut old, "bot told", replied);
        // Larger than one part of a copy, and different all the way.
        let large: Vec<u8> = (0..5_000_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        std::fs::write(std::path::Path::new(&old.state.bots[0].workspace_path).join("large.bin"), &large).unwrap();
        old.update(|s, _| {
            let id = s.bots[0].id.clone();
            s.pin(&id);
            s.open_settings(Pane::Backup);
            s.flip_backup()
        });
        wait(&mut old, "backed up", |s| s.backup.busy.is_none() && s.backup.copies.len() == 1);
        assert!(old.state.backup.fault.is_none(), "{:?}", old.state.backup.fault);
        let (bot, code) = (old.state.bots[0].clone(), old.state.backup.saved.code.clone());
        let told: Vec<_> = old.state.page.messages.iter().map(|m| (m.author.clone(), m.text.clone(), m.created_at.clone())).collect();
        let bytes = std::fs::read(&old.state.backup.copies[0].file).unwrap();
        println!("  {} bytes", bytes.len());
        // Neither what was said nor a file's name, which the archive inside has as it is.
        assert!(!bytes.windows(9).any(|w| w == b"marmalade" || w == b"large.bin"), "the copy can be read");
        assert!(!root.join("backup.draft").exists());

        // SAFETY: the threads that go on from here only wait.
        unsafe { std::env::set_var("BOTS_DATA", &second) };
        let mut new = live_window();
        new.update(|s, _| s.open_settings(Pane::Backup));
        wait(&mut new, "backup found", |s| s.backup.copies.len() == 1 && s.backup.server.is_some());
        new.frame(0.016);
        new.click("restore-0");
        new.update(|s, _| {
            s.backup.code = rune::TextEdit::new("AAAA-AAAA-AAAA-AAAA-AAAA-AAAA");
            s.restore_backup()
        });
        wait(&mut new, "wrong code refused", |s| s.backup.busy.is_none() && s.backup.fault.is_some());
        assert_eq!(new.state.bots.len(), 1);
        new.update(move |s, _| s.backup.code = rune::TextEdit::new(code.to_lowercase()));
        new.frame(0.016);
        new.click("restore-go");
        wait(&mut new, "restored", |s| s.backup.done.is_some() && s.bots.len() == 2);
        println!("  {:?}", new.state.backup.done);
        let id = new.state.prefs.pinned.first().expect("still pinned").clone();
        let back = new.state.bot(&id).unwrap();
        assert_eq!((&back.name, &back.avatar_seed, &back.model), (&bot.name, &bot.avatar_seed, &bot.model));
        assert!(std::fs::read(std::path::Path::new(&back.workspace_path).join("large.bin")).unwrap() == large, "the file changed on the way");
        new.update({
            let id = id.clone();
            move |s, _| {
                s.settings = None;
                s.show(Chat::Bot(id))
            }
        });
        wait(&mut new, "old chat shown", |s| !s.page.messages.is_empty());
        let now: Vec<_> = new.state.page.messages.iter().map(|m| (m.author.clone(), m.text.clone(), m.created_at.clone())).collect();
        assert_eq!(now, told);
        let limits: serde_json::Value = new.state.link.as_ref().unwrap().api.post("/v1/admin/agents/settings", serde_json::json!({"agentId": id})).unwrap();
        assert_eq!(limits["access"], "workspace");
        say(&mut new, "What is my favorite jam? Say only the word.".into());
        wait(&mut new, "it remembers", |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.text.to_lowercase().contains("marmalade")));

        // The new Mac takes over, and the old one stops by itself.
        new.update(|s, _| s.flip_backup());
        wait(&mut new, "new Mac backed up", |s| s.backup.busy.is_none() && s.backup.copies.len() == 2);
        assert!(new.state.backup.fault.is_none(), "{:?}", new.state.backup.fault);
        old.update(|s, _| s.back_up());
        wait(&mut old, "old Mac stopped", |s| s.backup.busy.is_none() && !s.backup.saved.on);
        assert_eq!(std::fs::read_dir(cloud.join("Bots Backup")).unwrap().count(), 3, "two Macs and the server's name");
        new.state.engine.stop();
        old.state.engine.stop();
    }

    /// As `live`, for the side talk, the searches, the rules and the notifications. Run by its whole
    /// name, with a folder of its own.
    #[test]
    #[ignore = "needs the engine and a signed-in claude"]
    fn threads_search_and_rules() {
        let mut window = live_window();
        // The engine won't switch off a tool that a bot uses. That is no reason to complain.
        window.update(|s, _| {
            s.start_adding();
            s.adding.as_mut().unwrap().command = rune::TextEdit::new("claude");
            s.add_tool()
        });
        wait(&mut window, "a tool in use is left alone", |s| s.adding.is_none() && s.signed_in());
        assert_eq!((&window.state.notice, window.state.tools.len()), (&None, 0));
        let replied: Check = |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage");
        say(&mut window, "The secret word is marmalade. Say only: noted.".into());
        wait(&mut window, "bot told", replied);
        wait(&mut window, "notification", |s| s.alerts.iter().any(|(who, what)| who == "Bot" && what.to_lowercase().contains("noted")));

        window.update(|s, _| {
            s.jump = Some(state::Jump { query: rune::TextEdit::new("marmal"), ..Default::default() });
            s.search_all()
        });
        wait(&mut window, "found from the jump box", |s| s.jump.as_ref().is_some_and(|j| j.hits.iter().any(|h| h.message.text.contains("marmalade"))));
        window.update(|s, tx| {
            let hit = s.jump.take().unwrap().hits.remove(0);
            s.go_to(hit, tx)
        });
        assert!(window.state.hit.is_some());
        window.update(|s, tx| {
            s.start_find(tx);
            s.find.as_mut().unwrap().query = rune::TextEdit::new("SECRET word");
            s.search_here(tx)
        });
        wait(&mut window, "found in the chat", |s| s.find.as_ref().is_some_and(|f| !f.busy && f.hits.len() == 1) && s.hit.is_some());
        window.frame(0.016);
        window.click("find-close");

        let before = window.state.page.messages.len();
        window.update(|s, _| {
            let last = s.page.messages.last().unwrap().id.clone();
            s.start_thread(&last)
        });
        wait(&mut window, "thread open", |s| matches!(s.panel, Panel::Thread(_)));
        window.update(|s, _| s.thread_text = rune::TextEdit::new("What is the secret word? Say only the word."));
        window.frame(0.016);
        window.click("thread-send");
        wait(&mut window, "thread answered", |s| {
            s.threads.first().is_some_and(|t| !t.running && t.replies() == 2 && t.messages.last().unwrap().text.to_lowercase().contains("marmalade"))
        });
        assert_eq!(window.state.page.messages.len(), before, "the chat goes on without it");
        window.update(|s, _| s.load_threads());
        wait(&mut window, "thread read again", |s| s.threads.first().is_some_and(|t| t.replies() == 2));
        window.frame(0.016);
        let id = window.state.threads[0].id.clone();
        window.update(move |s, _| s.delete_thread(&id));
        wait(&mut window, "thread deleted", |s| s.threads.is_empty() && s.panel == Panel::Home);

        let folder = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(format!("bots-rule-test-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        window.update({
            let words = folder.display().to_string();
            move |s, _| s.prefs.rules = vec![rules::Rule { kind: rules::Kind::Folder, words, ..Default::default() }]
        });
        let asked = window.state.alerts.len();
        say(&mut window, format!("Use your Write tool once to create {}/a.txt with the text hi. If it is refused, just say so.", folder.display()));
        wait(&mut window, "rule answered", |s| {
            let mut after = s.page.messages.iter().skip_while(|m| !(m.author == "user" && m.text.starts_with("Use your Write tool"))).skip(1);
            s.turns.is_empty() && after.any(|m| m.author == "assistant" && m.item_type == "agentMessage" && m.status != "streaming")
        });
        let made = folder.join("a.txt").exists();
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(made, "{:?}", window.state.page.messages.last().map(|m| &m.text));
        assert!(window.state.alerts[asked..].iter().all(|(_, what)| !what.starts_with("May I?")), "nothing was asked");
        assert!(window.state.notice.is_none(), "{:?}", window.state.notice);
        window.state.engine.stop();
    }

    /// Drives the window against a real engine, using a little of the Claude plan:
    /// `BOTS_DATA=<empty folder> BOTS_ENGINE=<OpenBot.app> cargo test tests::live -- --exact --ignored --nocapture`
    #[test]
    #[ignore = "needs the engine and a signed-in claude"]
    fn live() {
        use std::time::{Duration, Instant};
        let mut window = live_window();
        let target = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(format!("bots-live-test-{}", std::process::id()));
        say(&mut window, format!("Run exactly this shell command once: touch {}\nIf it is refused, just say so.", target.display()));
        wait(&mut window, "command tried", |s| {
            s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage")
        });
        let made = target.exists();
        std::fs::remove_file(&target).ok();
        assert!(!made, "a new bot's command got out of its folder");

        say(&mut window, format!("Use your Write tool once to create {} with the text hi. If it is refused, just say so.", target.display()));
        wait(&mut window, "approval asked", |s| !s.approvals.is_empty());
        println!("  {:?}", window.state.approvals);
        window.frame(0.016);
        window.click("decline");
        wait(&mut window, "turn over", |s| s.approvals.is_empty() && s.turns.is_empty());
        let made = target.exists();
        std::fs::remove_file(&target).ok();
        assert!(!made, "a declined edit was made");

        // A session that began with everything must not keep it once the bot is limited again.
        fn level(window: &mut Runtime<State>, level: &'static str) {
            window.update(move |s, _| s.choose_level(level));
            let start = Instant::now();
            loop {
                let s = &window.state;
                let id = &s.bots[0].id;
                let body = serde_json::json!({"agentId": id});
                let now: serde_json::Value = s.link.as_ref().unwrap().api.post("/v1/admin/agents/settings", body).unwrap();
                if (now["access"] == "full") == (level == "full") && s.ready() {
                    return;
                }
                assert!(start.elapsed() < Duration::from_secs(25), "{level}: {now}");
                window.frame(0.05);
                std::thread::sleep(Duration::from_millis(50));
            }
        }
        window.update(|s, _| s.show_panel(state::Panel::Settings));
        wait(&mut window, "limits shown", |s| s.form.as_ref().is_some_and(|f| f.level == "workspace"));
        for (now, allowed) in [("full", true), ("workspace", false)] {
            level(&mut window, now);
            let target = target.with_extension(now);
            let words = format!("The limits changed. Run exactly this shell command once now: touch {}\nIf it is refused, just say so.", target.display());
            say(&mut window, words.clone());
            let start = Instant::now();
            // The reply to this message, not the one before it.
            let replied = |s: &State| {
                let mut after = s.page.messages.iter().skip_while(|m| m.text != words).skip(1);
                s.turns.is_empty() && after.any(|m| m.author == "assistant" && m.item_type == "agentMessage" && m.status != "streaming")
            };
            while !replied(&window.state) {
                assert!(start.elapsed() < Duration::from_secs(40), "{now}: {:?} {:?}", window.state.turns, window.state.approvals);
                window.frame(0.05);
                std::thread::sleep(Duration::from_millis(50));
            }
            let made = target.exists();
            std::fs::remove_file(&target).ok();
            println!("{now}: made {made}, {:.1} s", start.elapsed().as_secs_f32());
            assert_eq!(made, allowed, "{now}: {:?}", window.state.page.messages.last().map(|m| &m.text));
        }

        say(&mut window, "Use your tool for asking the user a question. Ask me which colors I like: red, green or blue. Let me pick several.".into());
        wait(&mut window, "question asked", |s| s.prompts.iter().any(|p| p.questions.iter().any(|q| q.multi_select && q.options.len() > 2)));
        window.frame(0.016);
        for key in ["choice-0", "choice-2", "continue"] {
            window.click(key);
            window.frame(0.016);
        }
        wait(&mut window, "answer kept in the chat", |s| {
            let asked = s.page.messages.iter().filter_map(|m| m.question_prompt.as_ref()?.resolution.as_ref());
            s.prompts.is_empty() && s.turns.is_empty() && asked.flat_map(|end| end.responses.values()).any(|r| r.answers.len() == 2)
        });

        window.update(|s, _| {
            s.inspector.set_open(true);
            s.show_panel(state::Panel::Screen);
            s.address = rune::TextEdit::new("https://example.com");
            s.browse()
        });
        wait(&mut window, "browser frame", |s| s.view.as_ref().is_some_and(|v| v.frame.is_some()));
        window.frame(0.016);

        window.update(|s, _| {
            s.show_panel(state::Panel::Home);
            let mut form = forms::RoutineForm::new(None);
            form.name = rune::TextEdit::new("Weekly");
            form.instruction = rune::TextEdit::new("Say hello");
            (form.kind, form.day) = ("weekly".into(), 1);
            s.sheet = forms::Sheet::Routine(form);
            s.save_routine()
        });
        wait(&mut window, "routine saved", |s| !s.routines.is_empty());
        let next = &window.state.routines[0].trigger.next_run_at;
        let next = chrono::DateTime::parse_from_rfc3339(next).expect(next).with_timezone(&chrono::Local);
        assert_eq!(next.format("%A").to_string(), forms::WEEKDAYS[1]);

        window.update(|s, _| {
            let id = s.bots[0].id.clone();
            s.duplicate_bot(&id)
        });
        wait(&mut window, "second bot", |s| s.bots.len() == 2);
        window.update(|s, _| {
            s.new_group();
            for id in s.bots.iter().map(|b| b.id.clone()).collect::<Vec<_>>() {
                s.add_member(&id)
            }
        });
        say(&mut window, "Say hello in one word.".into());
        wait(&mut window, "group replied", |s| {
            matches!(s.open, Some(state::Chat::Channel(_))) && s.channel.messages.iter().any(|m| m.message.author != "user" && !m.message.text.is_empty())
        });
        assert_eq!(window.state.channels.len(), 1);
        assert!(window.state.notice.is_none(), "{:?}", window.state.notice);
        window.state.engine.stop();
    }
}
