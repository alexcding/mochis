//! Mochis: a team of local AI agents in one window. Rune draws it and the OpenBot engine runs it.
mod alerts;
mod api;
mod avatar;
mod backup;
mod browser;
mod call;
mod codex;
mod computer;
mod screen;
mod update;
mod engine;
mod find;
mod forms;
mod keep;
mod mac;
mod language;
mod look;
mod video;
mod macs;
mod motion;
mod market;
mod migrate;
mod moving;
mod outbox;
mod phone;
mod pictures;
mod prefs;
mod relocate;
#[cfg(any(test, feature = "previews"))]
mod preview;
mod rules;
mod shared;
mod state;
mod sync;
mod threads;
mod tools;
mod types;
mod ui;
mod voice;

use engine::Phase;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use rune::{App, AppSpec, MenuItem, SharedWindowSpec, Shortcut, Tx, WindowOptions};
use state::{Link, Pane, Panel, State};

fn main() {
    // The engine starts this program as the bots' tool server for Computer Use.
    let args: Vec<_> = std::env::args_os().collect();
    if args.get(1).is_some_and(|a| a == computer::FLAG) {
        return computer::serve(std::path::Path::new(args.get(2).map_or("".as_ref(), |a| a.as_os_str())));
    }
    // Before anything opens the folder, it moves to its new name.
    relocate::run();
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
    ("File", "Marketplace…", "cmd+shift+m", |s, _| s.open_market()),
    ("View", "Jump to…", "cmd+k", |s, tx| if !s.bots.is_empty() {
        s.jump = Some(Default::default());
        tx.focus_when_shown("jump-text", false)
    }),
    ("View", "Find in Chat", "cmd+f", |s, tx| s.start_find(tx)),
    ("View", "Message Box", "cmd+i", |s, _| s.composer.focused = true),
    ("View", "Details", "cmd+shift+i", |s, _| s.toggle_details()),
    ("View", "Bot Settings", "cmd+shift+,", |s, _| if s.open_bot().is_some() { s.show_panel(Panel::Settings) }),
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
        // Whatever is picked shows, so the gateway's screen closes.
        mac::Pick::Bot(id) => {
            s.close_look();
            s.show(state::Chat::Bot(id))
        }
        mac::Pick::Settings => {
            s.close_look();
            s.open_settings(Pane::General)
        }
        mac::Pick::Open => {}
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
            s.close_look();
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
        .on_quit(|s, _| s.engine.stop())
        // The gateway's screen stops while no one can see it, and comes back with the window.
        .on_visibility(|s, visible, tx| {
            s.visible = visible;
            s.watch();
            if s.look_shown() {
                tx.focus_when_shown("look", false)
            }
        });
    // While the gateway's screen fills the window, a command's shortcut is the gateway's, or the screen makes way.
    // Pictures shown large and a file's menu make way too, so that nothing changes out of sight.
    let app = COMMANDS.iter().fold(app, |app, &(menu, title, keys, act)| {
        let item = MenuItem::with_action(title, move |s: &mut State, tx: &mut Tx| {
            if !s.screen_takes(keys, mac::from_keyboard()) {
                (s.viewing, s.file_menu) = (None, None);
                act(s, tx)
            }
        });
        app.menu_item(item.menu(menu).key_equivalent(shortcut(keys)))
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
                (s.macs.copies, s.macs.places) = (paths.copies(), paths.shared());
                s.start_macs(paths.macs());
                s.macs.paths = Some(paths.clone());
                s.start_phones(paths.phones());
                s.start_backup(paths.backup());
                s.user = user();
                mac::install(app_for_bar, picked);
                mac::watch_pointer();
                update::start(s.app.clone());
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
    let (engine, paths) = (s.engine.clone(), s.macs.paths.clone().unwrap_or_else(engine::Paths::new));
    s.phase = Phase::Starting;
    let turn = s.macs.turn.clone();
    let mine = turn.fetch_add(1, Ordering::SeqCst) + 1;
    // The user may have gone over to another Mac's bots, or tried again.
    let on = move || turn.load(Ordering::SeqCst) == mine;
    if let Some(gateway) = s.macs.gateway.clone() {
        let kept = Arc::new(keep::Kept::new(&paths.copies(), &gateway.id, &gateway.name));
        s.macs.outbox = outbox::Outbox::read(kept.unsent());
        s.sweep_files(&kept);
        s.macs.shared = shared::Report { folders: s.macs.places.folders(), ..Default::default() };
        (s.macs.kept, s.macs.away) = (Some(kept.clone()), None);
        let (places, poke) = (paths.shared(), s.macs.poke.clone());
        std::thread::spawn(move || stay(&app, &gateway, &kept, &places, &poke, &on));
        return;
    }
    std::thread::spawn(move || {
        let report = {
            let (app, on) = (app.clone(), on.clone());
            move |phase| {
                let on = on.clone();
                app.update(move |s: &mut State, tx| {
                    if !on() {
                        return;
                    }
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
        engine.supervise(&paths, &report, move |api, runs| {
            if on() {
                let link = Link::new(api.clone(), app.clone());
                app.update(move |s, tx| {
                    s.connected(link);
                    tx.instant()
                });
                follow(&app, &api, &|| on() && runs())
            }
        });
    });
}

/// Shows the bots of another Mac for as long as this one uses them. It is asked again and again while
/// it is away.
fn stay(app: &rune::AppHandle<State>, gateway: &macs::Gateway, kept: &Arc<keep::Kept>, places: &shared::Places, poke: &AtomicBool, on: &(impl Fn() -> bool + Clone + Send + 'static)) {
    // A Mac that is asleep takes long to give up on. The chats don't wait for that.
    let (window, still) = (app.clone(), on.clone());
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        window.update(move |s, tx| {
            if still() && s.link.is_none() && s.phase == Phase::Starting {
                s.show_copy();
                tx.instant()
            }
        })
    });
    let codex = engine::find("codex", &engine::search_path()).is_some();
    while on() {
        match gateway.connect() {
            Ok((door, api)) => {
                let (link, door, still) = (Link::new(api.clone(), app.clone()), Arc::new(door), on.clone());
                let held = door.clone();
                app.update(move |s, tx| {
                    if still() {
                        (s.macs.door, s.macs.codex, s.macs.away) = (Some(held), codex, None);
                        s.connected(link);
                        tx.instant()
                    }
                });
                let answers = Arc::new(AtomicBool::new(true));
                let (still, there) = (on.clone(), answers.clone());
                kept.clone().follow(api.clone(), move || still() && there.load(Ordering::SeqCst));
                let (still, there, window) = (on.clone(), answers.clone(), app.clone());
                let mine = on.clone();
                let tell = move |report| {
                    let mine = mine.clone();
                    window.update(move |s: &mut State, tx: &mut rune::Tx| {
                        if mine() {
                            s.files_moved(report);
                            tx.instant()
                        }
                    })
                };
                shared::follow(gateway.clone(), places.clone(), macs::name(), move || still() && there.load(Ordering::SeqCst), tell);
                follow_until(app, &api, &|| on() && answers.load(Ordering::SeqCst), |well| {
                    // What was said while the events were away isn't in the copy.
                    kept.changed();
                    answers.store(well, Ordering::SeqCst)
                });
                door.shut()
            }
            Err(e) => {
                let (still, removed) = (on.clone(), e.is::<macs::Unknown>());
                app.update(move |s, tx| {
                    if still() {
                        if removed {
                            s.forget_gateway()
                        } else {
                            s.show_copy()
                        }
                        if s.macs.away.is_none() {
                            (s.link, s.phase) = (None, Phase::Away(e.to_string()))
                        }
                        tx.instant()
                    }
                });
                // Three seconds, or less if the user asks to try now.
                for _ in 0..30 {
                    if poke.swap(false, Ordering::SeqCst) || !on() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100))
                }
            }
        }
    }
}

/// Applies the engine's events until this run of it is over. A connection that drops is made again.
fn follow(app: &rune::AppHandle<State>, api: &api::Api, on: &dyn Fn() -> bool) {
    follow_until(app, api, on, |_| {})
}

/// The same, and says after each connection that dropped whether the engine still answers.
fn follow_until(app: &rune::AppHandle<State>, api: &api::Api, on: &dyn Fn() -> bool, answers: impl Fn(bool)) {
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
        if !on() {
            return;
        }
        // What it said meanwhile is lost, so read everything again once it answers.
        let well = api.get::<serde_json::Value>("/v1/me").is_ok();
        answers(well);
        if well {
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
    fn pictures_show_in_the_chat() {
        let window = window("pictures", false);
        // Those that came, one still on its way, and a file that isn't a picture.
        assert!(["picture-wide", "picture-tall", "picture-coming"].iter().all(|k| window.find(k).is_some()));
        assert!(window.find("picture-pdf").is_none());
    }

    #[test]
    fn a_picture_opens_large_and_closes() {
        let mut window = window("pictures", false);
        window.click("picture-tall");
        window.frame(0.016);
        window.frame(0.016);
        assert_eq!(window.presented_focus_key(), Some("pictures"));
        let at = |window: &Runtime<State>| window.state.viewing.as_ref().map(|v| (v.item().name.clone(), v.at, v.items.len()));
        // The message's pictures, and not its PDF.
        assert_eq!(at(&window), Some(("poster.png".into(), 0, 2)));
        assert!(["picture-large", "picture-download", "picture-thumb-1"].iter().all(|k| window.find(k).is_some()));
        window.key(rune::Key::Right.into());
        window.frame(0.016);
        assert_eq!(at(&window), Some(("map.png".into(), 1, 2)));
        window.key(rune::Key::Right.into());
        window.frame(0.016);
        window.click("picture-thumb-1");
        assert_eq!(at(&window), Some(("map.png".into(), 1, 2)));
        window.key(rune::Key::Escape.into());
        window.frame(0.016);
        assert!(window.state.viewing.is_none() && window.find("picture-large").is_none() && window.find("picture-tall").is_some());
    }

    #[test]
    fn a_picture_leaves_the_chat_where_it_was() {
        let mut window = window("pictures", false);
        // A long chat, as a real one is, with much after the pictures.
        window.update(|s, _| {
            let newer: Vec<_> = (0..40).map(|n| types::Message { id: format!("newer-{n}"), ..s.page.messages[0].clone() }).collect();
            s.page.messages.extend(newer);
        });
        for _ in 0..10 {
            window.frame(0.016);
        }
        let (x, y) = (560.0, 450.0);
        window.wheel(x, y, 5000.0);
        for _ in 0..30 {
            window.frame(0.016);
        }
        let scrolled = middle(&window, "picture-tall");
        // Far from its end, where a chat that follows its end would go back to.
        assert!(scrolled.1 > 0.0 && scrolled.1 < 860.0 && window.find("latest").is_some(), "the chat didn't scroll up: {scrolled:?}");
        // Pressed where it is, as `click` would first scroll it into view, and looked at for a while, with a
        // scroll and a press over it that reach nothing under it.
        window.pointer_down(scrolled.0, scrolled.1);
        window.pointer_up(scrolled.0, scrolled.1);
        for _ in 0..30 {
            window.frame(0.016);
        }
        assert!(window.state.viewing.is_some());
        window.wheel(560.0, 450.0, 400.0);
        window.pointer_down(40.0, 450.0);
        window.pointer_up(40.0, 450.0);
        for _ in 0..30 {
            window.frame(0.016);
        }
        assert!(window.state.viewing.is_some());
        // It is where it was as soon as the picture closes, with Escape or the button.
        window.key(rune::Key::Escape.into());
        window.frame(0.016);
        assert_eq!(middle(&window, "picture-tall"), scrolled);
        window.pointer_down(scrolled.0, scrolled.1);
        window.pointer_up(scrolled.0, scrolled.1);
        for _ in 0..60 {
            window.frame(0.016);
        }
        window.click("picture-close");
        window.frame(0.016);
        assert_eq!(middle(&window, "picture-tall"), scrolled);
    }

    #[test]
    fn a_chat_at_its_end_follows_what_came_under_a_picture() {
        let mut window = window("pictures", false);
        let more = |window: &mut Runtime<State>, from: usize| {
            window.update(move |s, _| {
                let newer: Vec<_> = (from..from + 20).map(|n| types::Message { id: format!("newer-{n}"), ..s.page.messages[0].clone() }).collect();
                s.page.messages.extend(newer);
            });
            for _ in 0..30 {
                window.frame(0.016);
            }
        };
        more(&mut window, 0);
        assert!(!window.state.away);
        let item = crate::pictures::Item { name: "a.png".into(), source: crate::pictures::Source::Attachment { id: "tall".into(), size: 1 }, size: [10, 10] };
        window.update(move |s, _| s.view_pictures(vec![item], 0));
        window.frame(0.016);
        // Replies come while it is open.
        more(&mut window, 20);
        window.key(rune::Key::Escape.into());
        for _ in 0..30 {
            window.frame(0.016);
        }
        assert!(window.state.viewing.is_none());
        assert!(!window.state.away && window.find("latest").is_none(), "the chat stayed above what came");
        // And it goes on following.
        more(&mut window, 40);
        assert!(!window.state.away);
    }

    #[test]
    fn tab_stays_in_a_picture() {
        let rect = |window: &Runtime<State>| window.elements().into_iter().find(|e| e.key.as_deref() == Some("picture-large")).map(|e| e.rect);
        let mut window = window("picture-large", false);
        window.frame(0.016);
        // It comes at its size, with nothing growing into it.
        let at_once = rect(&window);
        for _ in 0..30 {
            window.frame(0.016);
        }
        assert!(at_once.is_some() && rect(&window) == at_once);
        for _ in 0..8 {
            window.key(rune::Key::Tab.into());
            window.frame(0.016);
            let key = window.presented_focus_key().unwrap_or_default().to_owned();
            assert!(["pictures", "picture-download", "picture-close"].contains(&key.as_str()) || key.starts_with("picture-thumb-"), "focus went to {key}");
        }
        window.key(rune::Key::Escape.into());
        window.frame(0.016);
        assert!(window.state.viewing.is_none());
    }

    #[test]
    fn the_pointer_stays_in_the_window_while_in_control() {
        let app = app();
        let handle = app.handle();
        let mut window = app.headless_runtime((1120.0, 900.0), Env { system_dark: false, scale: 2.0 });
        window.update(move |s, _| {
            preview::SCENES[0].1(s);
            s.look = Some(crate::look::Look::open(crate::macs::Gateway::default(), handle, true))
        });
        // No gateway answers, and the next try is seconds away: meanwhile, a screen shows.
        for _ in 0..200 {
            window.frame(0.016);
            if window.state.look.as_ref().is_some_and(|l| l.fault.is_some()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        window.update(|s, _| {
            let look = s.look.as_mut().unwrap();
            (look.video, look.fault) = (Some((1600.0, 1000.0)), None)
        });
        window.frame(0.016);
        assert_eq!(mac::kept(), None, "only watching");
        window.click("look-take");
        window.frame(0.016);
        assert_eq!(mac::kept(), Some(([0.0, 0.0, 1120.0, 900.0], (1120.0, 900.0))));
        window.click("look-stop");
        window.frame(0.016);
        assert_eq!(mac::kept(), None, "the pointer goes anywhere again");
        window.click("look-take");
        window.frame(0.016);
        // Closing the screen lets it go too.
        window.update(|s, _| s.look = None);
        window.frame(0.016);
        assert_eq!(mac::kept(), None);
    }

    #[test]
    fn going_elsewhere_closes_a_picture() {
        let mut window = window("picture-large", false);
        window.update(|s, _| s.show(crate::state::Chat::Bot("g".into())));
        window.frame(0.016);
        assert!(window.state.viewing.is_none() && window.find("picture-large").is_none());
        // And Settings, from the menu bar's icon too, comes over it.
        let mut window = crate::tests::window("picture-large", false);
        window.update(|s, _| s.open_settings(Pane::General));
        window.frame(0.016);
        assert!(window.state.viewing.is_none() && window.find("picture-large").is_none());
    }

    #[test]
    fn a_large_picture_has_its_size_before_it_comes() {
        let mut window = window("pictures", false);
        window.click("picture-tall");
        window.frame(0.016);
        let size = |window: &Runtime<State>| window.elements().into_iter().find(|e| e.key.as_deref() == Some("picture-large")).map(|e| (e.rect[2].round(), e.rect[3].round()));
        let before = size(&window);
        // As tall as there is room for, though its preview is 600 points tall.
        assert_eq!(before.map(|(_, h)| h), Some(686.0));
        window.update(|s, _| s.viewing.as_mut().unwrap().whole = Some((preview::sky(1000, 1500), [1000, 1500])));
        window.frame(0.016);
        assert_eq!(size(&window), before);
        // Over the small one, which stays under it until it is drawn.
        assert!(window.find("picture-whole").is_some());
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
    fn the_marketplace_lists_searches_and_opens() {
        let mut window = window("market-agents", false);
        assert!(window.find("listing-research").is_some() && window.find("listing-ops").is_some() && window.find("chip-all").is_some());
        window.update(|s, _| s.market.query = rune::TextEdit::new("digest"));
        window.frame(0.016);
        assert!(window.find("listing-ops").is_some() && window.find("listing-research").is_none());
        window.click("listing-ops");
        window.frame(0.016);
        assert_eq!(window.state.market.picked.as_deref(), Some("ops"));
        assert!(window.find("market-add").is_some());
        window.click("market-back");
        window.frame(0.016);
        window.click("market-apps");
        window.frame(0.016);
        assert_eq!(window.state.market.open, Some(market::Kind::Apps));
        window.click("close-market");
        window.frame(0.016);
        assert!(window.state.market.open.is_none());
        let mut window = window_of("market-skill");
        window.click("skill-bot-0");
        window.frame(0.016);
        assert!(window.state.market.ticked.is_empty(), "unticked");
    }

    /// Every page of the Marketplace starts at the same place: the list, each kind's page, and the forms.
    #[test]
    fn the_marketplace_pages_start_in_one_place() {
        let start = |scene: &str, key: &str| {
            let mut window = window(scene, false);
            window.frame(0.016);
            let (at, _) = window.presented(key).unwrap_or_else(|| panic!("{scene} has no {key}"));
            let (head, _) = window.presented("market-head").unwrap();
            (at[0], at[1], head[1])
        };
        // Long words wrap inside their card instead of running past it.
        let mut agent = window("market-agent", false);
        agent.update(|s, _| {
            let mut c = market::sample();
            c.agents[0].description = "You are Research Desk. ".repeat(40);
            s.market.catalog = Some(std::sync::Arc::new(c))
        });
        agent.frame(0.016);
        let (text, _) = agent.presented("agent-words-text").unwrap();
        let (detail, _) = agent.presented("market-detail").unwrap();
        assert!(text[0] + text[2] <= detail[0] + detail[2] + 0.5 && text[3] > 60.0, "the instructions wrap: {text:?} in {detail:?}");
        assert!(window("market-agents", false).find("market-github").is_some() && window("market-agent", false).find("market-github").is_none(), "the note is on the list only");
        let list = start("market-agents", "market-list");
        for (scene, key) in [("market-agent", "market-detail"), ("market-skill", "market-detail"), ("market-app", "market-detail"), ("market-own-app", "own-form"), ("market-own-skill", "own-form")] {
            let page = start(scene, key);
            assert_eq!((page.0, page.2), (list.0, list.2), "{scene} lines up on the left and its top row is in the same place");
            // The list has the chips above it; a page doesn't, so it starts higher, at the same place on each.
            assert_eq!(page.1, start("market-agent", "market-detail").1, "{scene} starts at the same height");
        }
    }

    fn window_of(scene: &str) -> Runtime<State> {
        window(scene, false)
    }

    #[test]
    fn what_to_move_is_picked_on_the_card() {
        let mut window = window("macs-offer", false);
        // One quiet button, until it is pressed.
        assert!(window.find("migrate-review").is_some() && window.find("migrate-offer").is_none() && window.find("check-own").is_none());
        window.click("migrate-review");
        window.frame(0.016);
        assert!(window.find("migrate-offer").is_some() && window.find("migrate-review").is_none());
        // While it moves, the list can't be folded or changed, and Not Now does nothing.
        window.update(|s, _| s.macs.migrating.as_mut().unwrap().step = Some(moving::Step { words: "Copying".into(), part: None }));
        window.update(|s, _| {
            s.open_offer();
            s.flip_offered(0);
            s.not_now()
        });
        let m = window.state.macs.migrating.as_ref().unwrap();
        assert!(m.open && m.offer.bots[0].take && window.state.is_migrating() && window.state.is_moving());
        window.update(|s, _| s.macs.migrating.as_mut().unwrap().step = None);
        window.click("offer-2");
        window.frame(0.016);
        let taken = |w: &Runtime<State>| w.state.macs.migrating.as_ref().map(|m| (m.offer.bots.iter().map(|b| b.take).collect::<Vec<_>>(), m.offer.servers[0].take));
        assert_eq!(taken(&window), Some((vec![true, true], false)));
        window.click("offer-0");
        window.frame(0.016);
        assert_eq!(taken(&window), Some((vec![false, true], false)));
        window.click("migrate-not-now");
        window.frame(0.016);
        assert!(window.state.macs.migrating.is_none() && window.find("check-own").is_some());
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
    fn the_words_of_a_dialog_stay_inside_it() {
        let mut window = window("pinned", false);
        let bot = window.state.bots[0].id.clone();
        window.update(move |s, _| s.sheet = forms::Sheet::Delete(forms::Target::Bot(bot)));
        run(&mut window, 30);
        let (words, _) = window.presented("delete-words").expect("the words show");
        let (cancel, _) = window.presented("cancel").unwrap();
        let (delete, _) = window.presented("delete").unwrap();
        // Within the width of the two buttons, which is the dialog's inside.
        assert!(words[0] >= cancel[0] - 0.5 && words[0] + words[2] <= delete[0] + delete[2] + 0.5, "{words:?} {cancel:?} {delete:?}");
    }

    #[test]
    fn a_downloaded_update_waits_behind_one_button() {
        let mut window = window("pinned", false);
        run(&mut window, 10);
        assert!(window.find("update-ready").is_none(), "nothing to install, no button");
        window.update(|s, _| s.update_ready = Some("0.1.2".into()));
        run(&mut window, 10);
        // Before the Marketplace.
        let x = |w: &Runtime<State>, key: &str| w.presented(key).unwrap().0[0];
        assert!(x(&window, "update-ready") < x(&window, "market"));
        // Not while bots move, and a bot at work makes it ask once.
        window.update(|s, _| s.macs.migrating = Some(migrate::sample()));
        window.update(|s, _| s.macs.migrating.as_mut().unwrap().step = Some(moving::Step { words: "Copying".into(), part: None }));
        window.click("update-ready");
        window.frame(0.016);
        assert!(window.state.notice.as_deref().is_some_and(|n| n.starts_with("Bots are being moved")));
        window.update(|s, _| s.macs.migrating = None);
        let bot = window.state.bots[0].id.clone();
        window.update(move |s, _| {
            s.turns.insert(bot, Default::default());
        });
        window.click("update-ready");
        window.frame(0.016);
        assert!(window.state.notice.as_deref().is_some_and(|n| n.contains("is at work")));
        window.click("update-ready");
        window.frame(0.016);
        assert!(window.state.notice.as_deref().is_some_and(|n| n.starts_with("Installing the update")));
    }

    #[test]
    fn the_sidebar_goes_with_the_pointer_and_settles() {
        let mut window = window("pinned", false);
        run(&mut window, 30);
        let width = |window: &Runtime<State>| window.presented("main-column").unwrap().0[0];
        for (to, held, left) in [(330.0, 330.0, 330.0), (180.0, 240.0, 240.0), (120.0, 240.0, 240.0), (300.0, 300.0, 300.0)] {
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
    fn right_clicking_a_file_opens_its_menu() {
        let mut window = window("memory", false);
        let (path, starred) = ("/Users/me/Ada/review.pdf", |w: &Runtime<State>| w.state.prefs.starred.iter().any(|p| **p == *"/Users/me/Ada/review.pdf"));
        assert!(starred(&window));
        let (x, y) = middle(&window, &format!("file-{path}"));
        window.secondary_down(x, y);
        window.secondary_up(x, y);
        window.frame(0.016);
        assert_eq!(window.state.file_menu.as_ref().map(|(p, ..)| p.clone()), Some(path.into()));
        let items = ["Open", "Download", "Show in Finder", "Copy path", "Move to Trash"];
        assert!(items.iter().all(|name| !window.find_all_by_role("menuitem", name).is_empty()), "{items:?}");
        window.click_by_role("menuitem", "Move to Trash");
        window.frame(0.016);
        assert!(window.state.file_menu.is_none());
        let asked = window.take_trash_requests();
        assert_eq!(asked.iter().map(|r| r.paths.clone()).collect::<Vec<_>>(), [vec![std::path::PathBuf::from(path)]]);
        window.complete_trash(asked[0].id, Ok(()));
        window.frame(0.016);
        // It leaves the list, and its star with it.
        assert!(!window.state.files.iter().any(|f| f.path == std::path::Path::new(path)) && !starred(&window));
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
    fn wait(window: &mut Runtime<State>, what: &str, done: impl Fn(&State) -> bool) {
        wait_for(window, what, 25, done)
    }

    /// The same, for something that takes longer.
    fn wait_for(window: &mut Runtime<State>, what: &str, patience: u64, done: impl Fn(&State) -> bool) {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        while !done(&window.state) {
            let s = &window.state;
            if start.elapsed() > Duration::from_secs(patience) {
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
        assert!(std::env::var_os("MOCHIS_DATA").is_some(), "set MOCHIS_DATA, so this stays out of your own data");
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
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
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

    /// A second Mac uses the bots of the first one: it chats, reads a file and watches the browser there.
    /// Then it is removed, and has its own bots again. Uses a little of the user's Claude plan.
    /// The real Marketplace, from GitHub: an agent comes with its skills and routines, a skill goes on a bot
    /// and off again, and apps connect. Uses a little of the user's Claude plan, for the first bot.
    #[test]
    #[ignore = "needs the engine and an account"]
    fn the_marketplace_adds_for_real() {
        let mut window = live_window();
        let api = window.state.link.as_ref().unwrap().api.clone();
        window.update(|s, _| s.show_market(market::Kind::Agents));
        wait_for(&mut window, "the listing came", 120, |s| s.market.catalog.is_some() || s.market.fault.is_some());
        let catalog = window.state.market.catalog.clone().unwrap_or_else(|| panic!("{:?}", window.state.market.fault));
        assert!(catalog.agents.len() >= 20 && catalog.skills.len() >= 40 && catalog.apps.len() >= 200, "{} {} {}", catalog.agents.len(), catalog.skills.len(), catalog.apps.len());
        assert!(catalog.skills.iter().all(|s| !s.name.is_empty() && !s.description.is_empty()));

        // An agent with skills and a routine.
        let agent = catalog.agents.iter().find(|a| !a.skills.is_empty() && !a.routines.is_empty()).unwrap().clone();
        let slug = agent.slug.clone();
        window.update(move |s, _| s.pick_listing(Some(slug)));
        window.frame(0.016);
        window.click("market-add");
        let name = agent.name.clone();
        wait_for(&mut window, "the agent is a bot", 60, move |s| s.market.fault.is_some() || (s.market.open.is_none() && s.bots.iter().any(|b| b.name == name)));
        assert!(window.state.market.fault.is_none(), "{:?} {:?}", window.state.market.fault, window.state.market.busy);
        let bot = window.state.bots.iter().find(|b| b.name == agent.name).unwrap().clone();
        let has = market::skills_of(&api, &bot.id).unwrap();
        assert!(agent.skills.iter().all(|s| has.contains(s)), "{has:?}");
        let routines: Vec<serde_json::Value> = api.get(&format!("/v1/agents/{}/routines", api::encode(&bot.id))).unwrap();
        assert_eq!(routines.len(), agent.routines.len());
        let listed: Vec<types::Bot> = api.get("/v1/agents").unwrap();
        assert_eq!(listed.iter().find(|b| b.id == bot.id).map(|b| b.title.as_str()), Some(agent.title.as_str()));
        let skill_file = std::path::Path::new(&bot.workspace_path).join(".claude/skills").join(&agent.skills[0]);
        assert!(skill_file.join("SKILL.md").is_file() && skill_file.join("LICENSE.txt").is_file() && skill_file.join("NOTICE.txt").is_file());

        // A skill on the first bot, and off again.
        let first = window.state.bots.iter().find(|b| b.name == "Bot").unwrap().id.clone();
        let skill = catalog.skills.iter().find(|s| !agent.skills.contains(&s.slug)).unwrap().slug.clone();
        let (open, slug) = (skill.clone(), skill.clone());
        window.update(move |s, _| {
            s.show_market(market::Kind::Skills);
            s.pick_listing(Some(open))
        });
        wait(&mut window, "the bots' skills are known", |s| s.market.has.is_some());
        let id = first.clone();
        window.update(move |s, _| {
            s.tick_bot(&id);
            s.save_skill(&slug)
        });
        wait_for(&mut window, "it is saved", 60, |s| s.market.busy.is_none() && s.market.has.as_ref().is_some_and(|h| !h.is_empty()));
        assert!(market::skills_of(&api, &first).unwrap().contains(&skill), "{:?}", window.state.market.fault);
        let (id, slug) = (first.clone(), skill.clone());
        window.update(move |s, _| {
            s.tick_bot(&id);
            s.save_skill(&slug)
        });
        wait_for(&mut window, "it is taken off", 60, |s| s.market.busy.is_none() && s.market.has.as_ref().is_some_and(|h| h.is_empty()));
        assert!(!market::skills_of(&api, &first).unwrap().contains(&skill));

        // An app with no sign-in, and one with a browser sign-in.
        let open = catalog.apps.iter().find(|a| a.access() == market::Access::Open && a.server["transport"] == "http").unwrap().clone();
        let slug = open.slug.clone();
        window.update(move |s, _| {
            s.show_market(market::Kind::Apps);
            s.pick_listing(Some(slug.clone()));
            s.connect_app(&slug)
        });
        let app = open.clone();
        wait_for(&mut window, "the app is connected", 30, move |s| s.market.busy.is_none() && s.market.servers.iter().any(|c| app.is(c)));
        let slug = open.slug.clone();
        window.update(move |s, _| s.disconnect_app(&slug));
        let app = open.clone();
        wait_for(&mut window, "and disconnected", 30, move |s| !s.market.servers.iter().any(|c| app.is(c)));
        window.update(|s, _| {
            s.pick_listing(Some("notion".into()));
            s.connect_app("notion")
        });
        wait_for(&mut window, "its sign-in page shows", 40, |s| s.market.open.is_none() && s.panel == state::Panel::Screen && s.notice.as_deref().is_some_and(|n| n.contains("Sign in to Notion")));
        api.post::<serde_json::Value>("/v1/admin/mcp-servers/sign-in/cancel", serde_json::json!({"url": "https://mcp.notion.com/mcp"})).ok();

        // An app of one's own, from a pasted config, and taken away again.
        window.update(|s, _| {
            s.show_market(market::Kind::Apps);
            s.add_own();
            s.own_app_mut().unwrap().paste = rune::TextEdit::new(r#"{"mcpServers": {"Pears": {"command": "/bin/cat", "args": ["--pears"]}}}"#);
            s.fill_pasted();
            s.connect_own()
        });
        let own = |s: &State| s.market.servers.iter().find(|c| c["command"] == "/bin/cat" && c["args"][0] == "--pears").and_then(|c| c["id"].as_str().map(str::to_owned));
        wait_for(&mut window, "the own app is a tool", 30, move |s| s.market.busy.is_none() && own(s).is_some());
        assert!(matches!(window.state.market.custom, market::Custom::None), "{:?}", window.state.market.fault);
        window.frame(0.016);
        let id = own(&window.state).unwrap();
        assert!(window.find(&format!("own-app-{id}")).is_some(), "it shows under Your own");
        window.update(move |s, _| s.remove_own(&id));
        wait_for(&mut window, "the own app is gone", 30, move |s| own(s).is_none());

        // A skill written here, and one from GitHub, on the first bot and off again.
        let id = first.clone();
        window.update(move |s, _| {
            s.show_market(market::Kind::Skills);
            s.add_own();
            let form = s.own_skill_mut().unwrap();
            (form.written, form.ticked) = (true, vec![id]);
            (form.name, form.about, form.words) = (rune::TextEdit::new("Pear Counter"), rune::TextEdit::new("Use when asked to count pears"), rune::TextEdit::new("Count the pears."));
            s.save_own_skill()
        });
        wait_for(&mut window, "the written skill is on the bot", 30, |s| s.market.busy.is_none() && s.market.skills_on.as_ref().is_some_and(|on| on.contains_key("pear-counter")));
        window.update(|s, _| s.remove_own_skill("pear-counter"));
        wait_for(&mut window, "and off", 30, |s| s.market.skills_on.as_ref().is_some_and(|on| !on.contains_key("pear-counter")));
        let id = first.clone();
        window.update(move |s, _| {
            s.add_own();
            let form = s.own_skill_mut().unwrap();
            (form.link, form.ticked) = (rune::TextEdit::new("https://github.com/anthropics/skills/tree/main/skills/internal-comms"), vec![id]);
            s.find_own_skill()
        });
        wait_for(&mut window, "the GitHub skill is found", 60, |s| s.market.busy.is_none() && (s.market.fault.is_some() || matches!(&s.market.custom, market::Custom::Skill(f) if f.found.is_some())));
        let market::Custom::Skill(form) = &window.state.market.custom else { panic!("{:?}", window.state.market.fault) };
        let found = form.found.clone().unwrap_or_else(|| panic!("{:?}", window.state.market.fault));
        assert!(found.files.iter().any(|(n, _)| n == "SKILL.md") && found.files.iter().any(|(n, _)| n.starts_with("examples/")), "{:?}", found.files.iter().map(|f| &f.0).collect::<Vec<_>>());
        let slug = found.slug.clone();
        window.update(|s, _| s.save_own_skill());
        let wanted = slug.clone();
        wait_for(&mut window, "the GitHub skill is on the bot", 30, move |s| s.market.busy.is_none() && s.market.skills_on.as_ref().is_some_and(|on| on.contains_key(&wanted)));
        assert!(market::skills_of(&api, &first).unwrap().contains(&slug));
        let gone = slug.clone();
        window.update(move |s, _| s.remove_own_skill(&gone));
        wait_for(&mut window, "and off again", 30, move |s| s.market.skills_on.as_ref().is_some_and(|on| !on.contains_key(&slug)));
        window.state.engine.stop()
    }

    /// The messages of a bot's chat that the user sees, counted.
    fn visible(api: &api::Api, bot: &str) -> usize {
        let (mut count, mut path) = (0, format!("/v1/agents/{}/conversation-page?limit=50", api::encode(bot)));
        for _ in 0..40 {
            let page: types::Page = api.get(&path).unwrap();
            count += page.messages.len();
            if !page.page_info.has_older {
                break;
            }
            path = format!("/v1/agents/{}/conversation-page?limit=50&before={}", api::encode(bot), api::encode(&find::cursor(&page.page_info.older_cursor)));
        }
        count
    }

    fn routines_of(api: &api::Api, bot: &str) -> Vec<(String, bool)> {
        let all: Vec<serde_json::Value> = api.get(&format!("/v1/agents/{}/routines", api::encode(bot))).unwrap();
        all.iter().map(|r| (r["name"].as_str().unwrap_or_default().to_owned(), r["active"] == true)).collect()
    }

    /// A Mac with a bot and a tool of its own connects to a gateway, and moves them there. Then nothing is offered
    /// again, and its own bot is back when it disconnects. Uses a little of the user's Claude plan.
    #[test]
    #[ignore = "needs the engine and an account"]
    fn own_bots_move_to_the_gateway() {
        use state::Pane;
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
        let second = root.join("second");
        std::fs::create_dir_all(&second).unwrap();

        // The second Mac first, on its own: its first bot, in a section, with a file and a tool.
        // SAFETY: nothing else reads it yet.
        unsafe { std::env::set_var("MOCHIS_DATA", &second) };
        let mut other = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut other, "its own first bot replied", |s| {
            s.ready() && s.bots.len() == 1 && s.turns.is_empty() && s.page.messages.iter().any(|m| m.author != "user" && !m.text.is_empty())
        });
        let own = other.state.bots[0].clone();
        let origin = prefs::origin_of(&other.state.prefs.origins, &own.id).expect("a Mochis id").to_owned();
        std::fs::write(std::path::Path::new(&own.workspace_path).join("plum.txt"), "damson").unwrap();
        let id = own.id.clone();
        other.update(move |s, _| {
            s.prefs.sections.push(prefs::Section { name: "Mine".into(), chats: vec![id], closed: false });
            s.save_prefs()
        });
        let tool = serde_json::json!({"config": {"id": "", "name": "Plums", "transport": "stdio", "enabled": false, "command": "/bin/cat", "args": ["--plums"],
            "env": [], "envPassthrough": [], "workingDirectory": "", "url": "", "headers": []}});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/mcp-servers/save", tool).unwrap();
        // An app with a key, a skill added in Mochis, one the user made by hand, and something the bot downloaded.
        let keyed = serde_json::json!({"config": {"id": "", "name": "Damsons", "transport": "http", "enabled": false, "command": "", "args": [],
            "env": [], "envPassthrough": [], "workingDirectory": "", "url": "https://damsons.invalid/mcp", "headers": [{"key": "Authorization", "value": "Bearer plum-key"}]}});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/mcp-servers/save", keyed).unwrap();
        let folder = std::path::Path::new(&own.workspace_path);
        let written = market::written_skill("Pear notes", "Use when the user talks about pears.", "Count the pears.").unwrap();
        market::place_own(folder.parent().unwrap(), folder, &written.slug, Some(&written.files)).unwrap();
        std::fs::create_dir_all(folder.join(".agents/skills/handmade")).unwrap();
        std::fs::write(folder.join(".agents/skills/handmade/SKILL.md"), "---\nname: handmade\ndescription: Made by hand.\n---\nHello.\n").unwrap();
        std::fs::create_dir_all(folder.join("Downloads")).unwrap();
        std::fs::write(folder.join("Downloads/report.csv"), "plums,3\n").unwrap();
        // A routine that runs on the gateway after the move, and is paused here. A tool and a bot that aren't
        // picked stay behind.
        let routine = serde_json::json!({"name": "Daily", "instruction": "Say hello.", "active": true, "timezone": "UTC", "schedule": {"kind": "daily", "time": "04:00"}});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>(&format!("/v1/agents/{}/routines", own.id), routine).unwrap();
        let quinces = serde_json::json!({"config": {"id": "", "name": "Quinces", "transport": "stdio", "enabled": false, "command": "/bin/cat", "args": ["--quinces"],
            "env": [], "envPassthrough": [], "workingDirectory": "", "url": "", "headers": []}});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/mcp-servers/save", quinces).unwrap();
        let model = other.state.models.iter().find(|m| m.id.contains("haiku")).map(|m| (m.provider.clone(), m.id.clone())).expect("a Haiku model");
        let stays = serde_json::json!({"name": "Stays", "description": "", "provider": model.0, "model": model.1, "reasoningEffort": "low", "avatarSeed": "stays", "avatarHue": null, "initialMessage": forms::INTRODUCTION});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/agents", stays).unwrap();
        wait(&mut other, "the second bot is made", |s| s.bots.len() == 2 && s.turns.is_empty());
        let said = visible(&other.state.link.as_ref().unwrap().api, &own.id);

        // SAFETY: as above.
        unsafe { std::env::set_var("MOCHIS_DATA", &root) };
        let mut gateway = live_window();
        gateway.update(|s, _| s.open_settings(Pane::Macs));
        gateway.frame(0.016);
        gateway.click("macs-on");
        gateway.frame(0.016);
        let code = gateway.state.macs.code.clone().expect("a code to copy");
        let place = std::env::var("MOCHIS_PLACE").unwrap_or("127.0.0.1".into());
        let code = format!("{}@{place}", code.split_once('@').unwrap().0);
        other.update(move |s, _| {
            s.open_settings(Pane::Macs);
            s.macs.invitation = rune::TextEdit::new(code)
        });
        other.frame(0.016);
        other.click("join-gateway");
        wait_for(&mut other, "what it has is offered", 90, |s| s.macs.migrating.as_ref().is_some_and(|m| m.step.is_none()));
        let offer = other.state.macs.migrating.as_ref().unwrap().offer.clone();
        let first = offer.bots.iter().find(|b| b.id == own.id).expect("its first bot is offered");
        assert_eq!((first.origin.as_str(), first.changed, offer.bots.len()), (origin.as_str(), false, 2));
        let mut tools = offer.servers.iter().map(|t| (t.name.as_str(), t.needs.is_none())).collect::<Vec<_>>();
        tools.sort();
        assert_eq!(tools, [("Damsons", true), ("Plums", true), ("Quinces", true)], "and not Mochis's own tool");
        // Stays and Quinces aren't picked.
        let left = offer.bots.iter().position(|b| b.name == "Stays").unwrap();
        let quince = offer.bots.len() + offer.servers.iter().position(|t| t.name == "Quinces").unwrap();
        other.update(move |s, _| {
            s.flip_offered(left);
            s.flip_offered(quince)
        });
        wait(&mut other, "the gateway's bot shows", |s| s.phase == Phase::Ready && s.bots.len() == 1 && s.bots[0].id == gateway.state.bots[0].id);
        other.click("migrate-review");
        other.frame(0.016);
        other.click("migrate-go");
        wait_for(&mut other, "it moved", 180, |s| s.macs.migrating.is_none() && s.notice.as_deref().is_some_and(|n| n.starts_with("Moved 1 bot and 2 tools to ")));

        let came = |s: &State| s.prefs.origins.iter().find(|(_, o)| *o == origin).map(|(id, _)| id.clone());
        wait(&mut gateway, "the bot came with its Mochis id and section", |s| {
            s.bots.len() == 2 && came(s).is_some_and(|id| s.bot(&id).is_some() && s.prefs.sections.iter().any(|x| x.name == "Mine" && x.chats == [id.clone()]))
        });
        let new = gateway.state.bot(&came(&gateway.state).unwrap()).unwrap().clone();
        let there = std::path::Path::new(&new.workspace_path);
        let read = |name: &str| std::fs::read_to_string(there.join(name)).unwrap_or_else(|e| panic!("{name} came along: {e}"));
        assert_eq!(read("plum.txt"), "damson");
        assert_eq!(read("Downloads/report.csv"), "plums,3\n");
        assert!(read(&format!(".claude/skills/{}/SKILL.md", written.slug)).contains("Count the pears.") && there.join(format!(".agents/skills/{}/.mochis-market", written.slug)).is_file(), "its skill came, still one Mochis can take off");
        assert!(read(".agents/skills/handmade/SKILL.md").contains("Made by hand."));
        let tools = gateway.state.link.as_ref().unwrap().api.get::<serde_json::Value>("/v1/mcp-servers").unwrap().to_string();
        assert!(tools.contains("--plums") && tools.matches("\"Plums\"").count() == 1, "{tools}");
        assert!(tools.contains("plum-key") && tools.matches("\"Damsons\"").count() == 1, "the app came with its key: {tools}");
        assert!(!tools.contains("Quinces"), "a tool that wasn't picked isn't there: {tools}");
        assert!(!gateway.state.bots.iter().any(|b| b.name == "Stays"), "a bot that wasn't picked stays");
        let there_api = &gateway.state.link.as_ref().unwrap().api;
        assert_eq!(visible(there_api, &new.id), said, "every message of its chat came");
        assert_eq!(routines_of(there_api, &new.id), [("Daily".to_owned(), true)], "its routine runs there");
        wait(&mut other, "the second Mac shows it too", |s| s.bots.len() == 2 && s.prefs.sections.iter().any(|x| x.name == "Mine" && x.chats == [new.id.clone()]));

        // What is there already isn't offered again: only what stayed is, and the list opens when asked.
        other.update(|s, _| {
            s.notice = None;
            s.check_own()
        });
        wait_for(&mut other, "only what stayed is offered", 90, |s| s.macs.migrating.as_ref().is_some_and(|m| m.step.is_none()));
        let offer = other.state.macs.migrating.as_ref().unwrap();
        assert!(offer.open, "asked, it shows the list");
        assert_eq!(offer.offer.bots.iter().map(|b| (b.name.as_str(), b.changed)).collect::<Vec<_>>(), [("Stays", false)]);
        assert_eq!(offer.offer.servers.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Quinces"]);
        other.update(|s, _| s.not_now());

        other.update(|s, _| s.set_gateway(None));
        wait_for(&mut other, "its own bots are back", 60, |s| s.is_gateway() && s.phase == Phase::Ready && s.bots.len() == 2 && s.bot(&own.id).is_some());
        assert_eq!(other.state.prefs.sections.iter().map(|x| (x.name.as_str(), x.chats.clone())).collect::<Vec<_>>(), [("Mine", vec![own.id.clone()])]);
        assert_eq!(routines_of(&other.state.link.as_ref().unwrap().api, &own.id), [("Daily".to_owned(), false)], "here its routine waits, paused");

        // A chat with it here that the gateway doesn't have makes it worth moving again, as a second bot.
        let first = own.id.clone();
        other.update(move |s, _| {
            s.settings = None;
            s.show(state::Chat::Bot(first))
        });
        wait(&mut other, "its chat shows", |s| s.ready() && s.turns.is_empty());
        say(&mut other, "Say only: pear.".into());
        wait(&mut other, "it answers here", |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.text.to_lowercase().contains("pear")));
        gateway.update(|s, _| s.open_settings(Pane::Macs));
        gateway.frame(0.016);
        let code = gateway.state.macs.code.clone().expect("a new code");
        let code = format!("{}@{place}", code.split_once('@').unwrap().0);
        other.update(move |s, _| {
            s.open_settings(Pane::Macs);
            s.macs.invitation = rune::TextEdit::new(code);
            s.join_gateway()
        });
        wait_for(&mut other, "it is offered again", 90, |s| s.macs.migrating.as_ref().is_some_and(|m| m.step.is_none()));
        let offer = other.state.macs.migrating.as_ref().unwrap().offer.clone();
        let mut again = offer.bots.iter().map(|b| (b.name.clone(), b.id == own.id, b.changed)).collect::<Vec<_>>();
        again.sort();
        assert_eq!(again, [(own.name.clone(), true, true), ("Stays".to_owned(), false, false)]);
        assert_eq!(offer.servers.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["Quinces"]);
        other.state.engine.stop();
        gateway.state.engine.stop()
    }

    /// The bots hear the Mac's language, then the one picked, and answer in it. Uses a little of the user's
    /// Claude plan.
    #[test]
    #[ignore = "needs the engine and an account"]
    fn the_bots_talk_in_the_language_picked() {
        let mut window = live_window();
        let rules = |w: &Runtime<State>| w.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/admin/host/shared-instructions", serde_json::json!({})).unwrap();
        // OpenBot's bots are also told who they are, on the line before.
        let mac = format!("{}\n{}", language::IDENTITY, language::line(language::system()));
        wait(&mut window, "the Mac's language is told", |s| s.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/admin/host/shared-instructions", serde_json::json!({})).is_ok_and(|r| r["rules"].as_str() == Some(mac.as_str())));
        window.update(|s, _| s.set_language("fr"));
        wait(&mut window, "French is told", |s| {
            s.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/admin/host/shared-instructions", serde_json::json!({})).is_ok_and(|r| r["enabled"] == true && r["rules"].as_str().is_some_and(|t| t.contains("French") && t.matches("Language: ").count() == 1))
        });
        say(&mut window, "Name one fruit, in one word.".into());
        wait(&mut window, "it answers in French", |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && !m.text.is_empty()));
        let answer = window.state.page.messages.last().unwrap().text.to_lowercase();
        assert!(["pomme", "banane", "fraise", "orange", "poire", "cerise", "mangue", "raisin", "ananas", "kiwi", "pêche", "citron"].iter().any(|f| answer.contains(f)), "{answer} {}", rules(&window));
        window.state.engine.stop()
    }

    /// A move that is stopped at once leaves nothing on the gateway, and can be started again.
    #[test]
    #[ignore = "needs the engine and an account"]
    fn a_stopped_move_leaves_nothing_there() {
        use state::Pane;
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
        let second = root.join("second");
        std::fs::create_dir_all(&second).unwrap();
        // SAFETY: nothing else reads it yet.
        unsafe { std::env::set_var("MOCHIS_DATA", &second) };
        let mut other = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut other, "its own first bot replied", |s| s.ready() && s.bots.len() == 1 && s.turns.is_empty() && s.page.messages.iter().any(|m| m.author != "user" && !m.text.is_empty()));
        let tool = serde_json::json!({"config": {"id": "", "name": "Figs", "transport": "stdio", "enabled": false, "command": "/bin/cat", "args": ["--figs"],
            "env": [], "envPassthrough": [], "workingDirectory": "", "url": "", "headers": []}});
        other.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/mcp-servers/save", tool).unwrap();

        // SAFETY: as above.
        unsafe { std::env::set_var("MOCHIS_DATA", &root) };
        let mut gateway = live_window();
        let tools_there = |g: &Runtime<State>| g.state.link.as_ref().unwrap().api.get::<serde_json::Value>("/v1/mcp-servers").unwrap().to_string();
        let had = (gateway.state.bots.len(), tools_there(&gateway).contains("--figs"));
        gateway.update(|s, _| s.open_settings(Pane::Macs));
        gateway.frame(0.016);
        gateway.click("macs-on");
        gateway.frame(0.016);
        let code = gateway.state.macs.code.clone().expect("a code to copy");
        let place = std::env::var("MOCHIS_PLACE").unwrap_or("127.0.0.1".into());
        let code = format!("{}@{place}", code.split_once('@').unwrap().0);
        other.update(move |s, _| {
            s.open_settings(Pane::Macs);
            s.macs.invitation = rune::TextEdit::new(code);
            s.join_gateway()
        });
        wait_for(&mut other, "what it has is offered", 90, |s| s.macs.migrating.as_ref().is_some_and(|m| m.step.is_none()));
        assert!(!other.state.is_moving(), "looking at its own bots didn't stop the user");
        wait(&mut other, "the gateway's bot shows", |s| s.phase == Phase::Ready && s.bots.len() == 1);
        other.update(|s, _| {
            s.open_offer();
            s.migrate();
            assert!(s.is_moving() && s.is_busy_with_own(), "while it moves, nothing else changes");
            s.stop_migrating()
        });
        wait_for(&mut other, "it stopped", 180, |s| s.macs.migrating.as_ref().is_some_and(|m| m.step.is_none()));
        assert!(other.state.macs.fault.is_none(), "stopping isn't a fault: {:?}", other.state.macs.fault);
        assert!(!other.state.is_moving());
        // Nothing arrived, and nothing was left behind.
        std::thread::sleep(std::time::Duration::from_secs(3));
        gateway.frame(0.016);
        let bots: Vec<types::Bot> = gateway.state.link.as_ref().unwrap().api.get("/v1/agents").unwrap();
        assert_eq!((bots.len(), tools_there(&gateway).contains("--figs")), had, "the gateway is as it was");
        // It can go now.
        other.update(|s, _| s.migrate());
        wait_for(&mut other, "it moved", 180, |s| s.macs.migrating.is_none() && s.notice.as_deref().is_some_and(|n| n.starts_with("Moved 1 bot and 1 tool to ")));
        other.state.engine.stop();
        gateway.state.engine.stop()
    }

    #[test]
    #[ignore = "needs the engine and an account"]
    fn two_macs() {
        use state::{Pane, Panel};
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
        let second = root.join("second");
        std::fs::create_dir_all(&second).unwrap();
        let engines = |of: &std::path::Path| {
            let found = std::process::Command::new("/usr/bin/pgrep").args(["-f", &format!("user-data-dir={}/data", of.display())]).output().unwrap();
            String::from_utf8_lossy(&found.stdout).lines().count()
        };
        let mut gateway = live_window();
        gateway.update(|s, _| s.open_settings(Pane::Macs));
        gateway.frame(0.016);
        gateway.click("macs-on");
        gateway.frame(0.016);
        let code = gateway.state.macs.code.clone().expect("a code to copy");
        // Its name at home needs the network, which this shouldn't, unless MOCHIS_PLACE has an address there.
        let place = std::env::var("MOCHIS_PLACE").unwrap_or("127.0.0.1".into());
        let code = format!("{}@{place}", code.split_once('@').unwrap().0);

        // Without this the second Mac would make a bot of its own.
        // Its own section waits while it uses the other Mac's bots.
        let mine = prefs::Section { name: "Mine".into(), ..Default::default() };
        prefs::Prefs { started: true, sections: vec![mine], ..Default::default() }.write(&second.join("window.json")).unwrap();
        // SAFETY: the threads that go on from here only wait.
        unsafe { std::env::set_var("MOCHIS_DATA", &second) };
        let mut other = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut other, "second engine ready", |s| s.phase == Phase::Ready && s.signed_in());
        assert!(other.state.bots.is_empty() && engines(&second) > 0);
        other.update(move |s, _| {
            s.open_settings(Pane::Macs);
            s.macs.invitation = rune::TextEdit::new(code)
        });
        other.frame(0.016);
        other.click("join-gateway");
        wait(&mut other, "the first Mac's bot shows", |s| !s.is_gateway() && s.phase == Phase::Ready && s.bots.len() == 1 && s.ready());
        wait(&mut gateway, "the first Mac lists it", |s| s.macs.macs.len() == 1);
        assert_ne!(gateway.state.macs.code.as_deref().map(|c| c.split_once('@').unwrap().0.to_owned()), None, "the next Mac gets a new code");

        // The bot's computer is the gateway. Open details stream nothing; pressing the card connects and fills
        // the window, once the gateway lets it.
        let bot = other.state.bots[0].id.clone();
        other.update(move |s, _| {
            s.settings = None;
            s.show(state::Chat::Bot(bot));
            s.inspector.set_open(true);
            s.show_panel(Panel::Home)
        });
        // The gateway's window answers whether it may, so both run.
        let both = |other: &mut Runtime<State>, gateway: &mut Runtime<State>, what: &str, done: &dyn Fn(&State) -> bool| {
            let start = std::time::Instant::now();
            while !done(&other.state) {
                assert!(start.elapsed() < std::time::Duration::from_secs(30), "{what}: {:?}", other.state.look.as_ref().map(|l| (l.fault.clone(), l.frame.is_some())));
                other.frame(0.016);
                gateway.frame(0.016);
                std::thread::sleep(std::time::Duration::from_millis(30))
            }
        };
        for _ in 0..10 {
            other.frame(0.016);
        }
        assert!(other.state.look.is_none(), "nothing streams until the card is pressed");
        other.click("screen-preview");
        other.frame(0.016);
        both(&mut other, &mut gateway, "the gateway says it doesn't show its screen", &|s| s.look.as_ref().and_then(|l| l.fault.as_deref()).is_some_and(|f| f.contains("doesn't show its screen")));
        other.frame(0.016);
        assert!(other.presented("look-words").is_some(), "the window says why");
        gateway.update(|s, _| s.flip_mac_screen());
        // The card tries again by itself.
        both(&mut other, &mut gateway, "the screen, or why not, comes", &|s| s.look.as_ref().is_some_and(|l| l.picture().is_some() || l.fault.as_deref().is_some_and(|f| !f.contains("doesn't show its screen"))));
        let shown = other.state.look.as_ref().unwrap().picture().is_some();
        // A gateway as new as this one sends HEVC video, not pictures.
        assert!(!shown || other.state.look.as_ref().unwrap().video.is_some(), "video, not pictures");
        // Video from a helper that can encode it, pictures otherwise; the test's helper is this project's.
        std::thread::sleep(std::time::Duration::from_millis(600));
        for _ in 0..20 {
            other.frame(0.016);
            gateway.frame(0.016);
        }
        eprintln!("The gateway's screen: {}", other.state.look.as_ref().map(|l| l.fault.clone().unwrap_or(if l.video.is_some() { format!("video {:?}", l.video) } else { "a picture".into() })).unwrap());
        other.frame(0.016);
        assert!(other.state.look.as_ref().is_some_and(|l| l.full));
        if shown {
            // Filling the window asks for a sharper video, which starts again at that size.
            both(&mut other, &mut gateway, "the sharper video", &|s| s.look.as_ref().and_then(|l| l.video).is_some_and(|(w, _)| w > 320.0));
            eprintln!("The full view: {:?}", other.state.look.as_ref().unwrap().video);
        }
        assert!(other.presented(if shown { "look-screen" } else { "look-words" }).is_some());
        // It only watches until control is taken, and Stop gives it back.
        assert!(!other.state.look.as_ref().unwrap().control);
        if shown {
            other.click("look-take");
            other.frame(0.016);
            assert!(other.state.look.as_ref().unwrap().control && other.presented("look-stop").is_some());
            // The pointer stays in the window meanwhile.
            assert_eq!(mac::kept(), Some(([0.0, 0.0, 1120.0, 900.0], (1120.0, 900.0))));
            // A menu's shortcut is the gateway's while in control, and opens nothing here.
            other.update(|s, _| assert!(s.screen_takes("cmd+n", true)));
            assert!(other.state.look.as_ref().is_some_and(|l| l.full) && other.state.creating.is_none());
            other.click("look-stop");
            other.frame(0.016);
            assert!(!other.state.look.as_ref().unwrap().control && other.presented("look-take").is_some());
            assert_eq!(mac::kept(), None, "the pointer goes anywhere again");
        } else {
            assert!(other.presented("look-back").is_some());
        }
        // Off screen, nothing is streamed; back on screen, the screen fills the window again.
        other.update(|s, _| {
            s.visible = false;
            s.watch()
        });
        assert!(other.state.look.is_none(), "it stops while the window is hidden");
        other.update(|s, _| {
            s.visible = true;
            s.watch()
        });
        assert!(other.state.look.as_ref().is_some_and(|l| l.full && !l.control), "it fills the window again");
        if shown {
            both(&mut other, &mut gateway, "the video again", &|s| s.look.as_ref().is_some_and(|l| l.video.is_some()));
        }
        other.click("look-close");
        other.frame(0.016);
        // It stays connected, small, for as long as the gateway's setting says, and no less than three minutes.
        assert!(other.state.look.as_ref().is_some_and(|l| !l.full), "it stays connected for a while");
        let lingers = other.state.look_until.unwrap() - std::time::Instant::now();
        assert!(lingers > look::GRACE - std::time::Duration::from_secs(5), "{lingers:?}");
        // While only watching, a menu command first closes the screen, so what it does shows.
        other.click("screen-preview");
        other.frame(0.016);
        other.update(|s, _| assert!(!s.screen_takes("cmd+,", false)));
        assert!(other.state.look.as_ref().is_some_and(|l| !l.full));
        // Then the connection closes.
        other.update(|s, _| {
            s.look_until = Some(std::time::Instant::now());
            s.keep_look()
        });
        assert!(other.state.look.is_none(), "it closes after the grace period");
        gateway.update(|s, _| s.flip_mac_screen());

        // The sidebar is the same on both, whichever Mac arranges it. Folding stays with each.
        let names = |s: &State| s.prefs.sections.iter().map(|s| s.name.clone()).collect::<Vec<_>>();
        assert!(names(&other.state).is_empty(), "{:?}", names(&other.state));
        let ada = gateway.state.bots[0].id.clone();
        gateway.update(move |s, _| {
            s.prefs.sections.push(prefs::Section { name: "Work".into(), chats: vec![ada], closed: false });
            s.save_prefs()
        });
        wait(&mut other, "the section shows on the second Mac", |s| s.prefs.sections.iter().any(|s| s.name == "Work" && s.chats.len() == 1));
        other.update(|s, _| {
            s.prefs.sections[0].closed = true;
            s.prefs.sections.push(prefs::Section { name: "Home".into(), ..Default::default() });
            s.save_prefs()
        });
        wait(&mut gateway, "the second Mac's section shows there", |s| s.prefs.sections.iter().any(|s| s.name == "Home"));
        assert!(!gateway.state.prefs.sections[0].closed && other.state.prefs.sections[0].closed);
        for _ in 0..40 {
            other.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(100))
        }
        assert_eq!(names(&other.state), ["Work", "Home"], "nothing older came back");
        let start = std::time::Instant::now();
        while engines(&second) > 0 {
            assert!(start.elapsed().as_secs() < 15, "the second engine still runs");
            std::thread::sleep(std::time::Duration::from_millis(200))
        }

        other.update(|s, _| s.settings = None);
        gateway.update(|s, _| s.settings = None);
        let replied: Check = |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage");
        say(&mut other, "Write the word marmalade into a new file jam.txt in your folder. Then say only: done.".into());
        wait(&mut other, "it is at work", |s| !s.turns.is_empty());
        wait(&mut other, "the bot answers the second Mac", replied);
        let last = other.state.page.messages.last().unwrap().id.clone();
        let here = std::path::Path::new(&gateway.state.bots[0].workspace_path).join("jam.txt");
        assert!(here.starts_with(&root) && !here.starts_with(&second), "{here:?}");
        assert!(std::fs::read_to_string(&here).unwrap().contains("marmalade"));
        for _ in 0..100 {
            gateway.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(20))
        }
        assert_eq!(gateway.state.page.messages.last().map(|m| m.id.clone()), Some(last), "both show the same chat");

        other.update(|s, _| s.show_panel(Panel::Memory));
        wait(&mut other, "the file is listed", |s| s.files.iter().any(|f| f.name == "jam.txt"));
        let (bot, linked) = (other.state.bots[0].id.clone(), other.state.macs.gateway.clone().unwrap());
        let copy = linked.fetch(&bot, &here).unwrap();
        assert!(copy != here && std::fs::read_to_string(&copy).unwrap().contains("marmalade"));

        // Its folder is the same on both, and an edit on the second Mac reaches the bot's own file.
        wait(&mut other, "the bot's folder came", |s| s.macs.shared.folders.values().any(|f| f.join("jam.txt").is_file()));
        let shared = other.state.shared(&here).unwrap();
        assert!(shared.starts_with(second.join("Mochis")) && std::fs::read_to_string(&shared).unwrap().contains("marmalade"));
        std::fs::write(&shared, "cardamom").unwrap();
        let start = std::time::Instant::now();
        while std::fs::read_to_string(&here).unwrap() != "cardamom" {
            assert!(start.elapsed().as_secs() < 20, "the edit didn't arrive");
            other.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        println!("the edit arrived after {:.1} s", start.elapsed().as_secs_f32());

        other.update(|s, _| {
            s.show_panel(Panel::Screen);
            s.address = rune::TextEdit::new("https://example.com");
            s.browse()
        });
        wait(&mut other, "the first Mac's browser shows", |s| s.view.as_ref().is_some_and(|v| v.frame.is_some()));

        // It may be put to sleep, or stop sharing for a while. The other Mac finds it again by itself.
        // Meanwhile it shows the chats from its copy, and keeps what is written.
        wait(&mut other, "the chats are copied", |s| s.macs.kept.as_ref().is_some_and(|k| k.at().is_some()));
        std::thread::sleep(std::time::Duration::from_secs(6));
        let last = gateway.state.page.messages.last().unwrap().id.clone();
        gateway.update(|s, _| s.flip_macs());
        wait(&mut other, "the first Mac is away", |s| s.macs.away.is_some());
        other.update(|s, _| {
            let chat = s.open.take().unwrap();
            s.page = Default::default();
            s.show(chat)
        });
        wait(&mut other, "the copy shows", |s| s.bots.len() == 1 && !s.page.messages.is_empty());
        // Whatever else was asked for has its answer by then.
        for _ in 0..20 {
            other.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(20))
        }
        assert_eq!(other.state.page.messages.last().unwrap().id, last);
        assert!(!other.state.ready() && other.state.notice.is_none(), "{:?}", other.state.notice);
        for words in ["Say only: apple.", "Say only: pear."] {
            say(&mut other, words.into())
        }
        // A file waits with its message too.
        let spice = second.join("spice.txt");
        std::fs::write(&spice, "saffron").unwrap();
        other.update(move |s, _| s.attach(vec![spice]));
        wait(&mut other, "the file is with the message", |s| s.attachments.len() == 1);
        say(&mut other, "Read the attached file and say only the word in it.".into());
        assert_eq!(other.state.macs.outbox.all.len(), 3, "{:?}", other.state.notice);
        gateway.update(|s, _| s.flip_macs());
        wait(&mut other, "it is back", |s| s.phase == Phase::Ready && s.macs.away.is_none() && s.bots.len() == 1 && s.ready());
        wait(&mut other, "what was written meanwhile is sent", |s| s.macs.outbox.all.is_empty());
        wait(&mut other, "the bot answers it", |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.text.to_lowercase().contains("saffron")));
        let asked: Vec<&str> = other.state.page.messages.iter().filter(|m| m.author == "user" && m.text.starts_with("Say only: ")).map(|m| m.text.as_str()).collect();
        assert_eq!(asked, ["Say only: apple.", "Say only: pear."], "each once, in order");
        assert!(std::fs::read_dir(second.join("remote/chats")).unwrap().count() == 1);
        // The database stays on the gateway, and what the other Mac keeps doesn't mix with an engine's.
        let found = std::process::Command::new("/usr/bin/find").arg(second.join("remote")).args(["-name", "*.db*", "-o", "-name", "*.sqlite*"]).output().unwrap();
        assert!(found.status.success() && found.stdout.is_empty(), "{}", String::from_utf8_lossy(&found.stdout));
        assert!(second.join("remote/files.json").is_file() && root.join("data/openbot.db").is_file() && !root.join("remote").exists());

        gateway.update(|s, _| {
            let id = s.macs.macs[0].id.clone();
            s.remove_mac(&id)
        });
        wait(&mut other, "it is told that it was removed", |s| matches!(&s.phase, Phase::Away(why) if why.contains("doesn't know this Mac")));
        assert!(other.state.bots.is_empty() && std::fs::read_dir(second.join("remote/chats")).unwrap().count() == 0, "its chats are gone");
        wait(&mut other, "and its files", |s| !s.macs.places.root.exists());
        other.update(|s, _| s.set_gateway(None));
        wait(&mut other, "its own engine is back", |s| s.is_gateway() && s.phase == Phase::Ready && s.signed_in());
        assert_eq!(names(&other.state), ["Mine"], "its own sidebar is back");
        assert_eq!(names(&gateway.state), ["Work", "Home"]);
        assert!(other.state.bots.is_empty() && gateway.state.bots.len() == 1);
        other.state.engine.stop();
        gateway.state.engine.stop()
    }

    fn say(window: &mut Runtime<State>, text: String) {
        window.update(move |s, _| s.composer = rune::TextEdit::new(text));
        window.frame(0.016);
        window.click("send");
    }

    /// As `live`, for a Mac that takes over from the gateway, which then takes over again.
    #[test]
    #[ignore = "needs the engine and a signed-in claude"]
    fn the_gateway_moves() {
        use state::Pane;
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
        let second = root.join("second");
        std::fs::create_dir_all(&second).unwrap();
        // SAFETY: nothing else in this test runs yet. It runs by itself.
        unsafe { std::env::set_var("MOCHIS_MACS_PLACE", "127.0.0.1:47831") };
        let replied: Check = |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage");
        let mut one = live_window();
        say(&mut one, "My favorite jam is marmalade. Say only: noted.".into());
        wait(&mut one, "bot told", replied);
        let folder = std::path::PathBuf::from(&one.state.bots[0].workspace_path);
        // Larger than one part of a copy, and different all the way.
        let large: Vec<u8> = (0..5_000_000u32).flat_map(|n| n.wrapping_mul(2_654_435_761).to_le_bytes()).collect();
        std::fs::write(folder.join("large.bin"), &large).unwrap();
        std::fs::write(folder.join("plan.txt"), "Thursday").unwrap();
        let routine = serde_json::json!({
            "name": "Daily", "instruction": "Say hello.", "active": true, "timezone": "UTC", "schedule": {"kind": "daily", "time": "04:00"},
        });
        let of = format!("/v1/agents/{}/routines", one.state.bots[0].id);
        one.state.link.as_ref().unwrap().api.post::<serde_json::Value>(&of, routine).unwrap();
        let bot = &one.state.bots[0].id;
        let once = serde_json::json!({
            "owner": {"kind": "agent", "id": bot}, "name": "Once", "instruction": "Say hello.", "active": true, "timezone": "UTC",
            "schedule": {"kind": "once", "date": "2099-01-01", "time": "04:00"},
        });
        one.state.link.as_ref().unwrap().api.post::<serde_json::Value>("/v1/routines-once/create", once).unwrap();
        let mut group = serde_json::json!({"type": "save", "draft": {"name": "Team", "title": "", "instructions": "", "members": [{"agentId": bot}], "leadAgentId": bot}});
        state::address(&mut group, "team-to-move");
        let api = &one.state.link.as_ref().unwrap().api;
        api.post::<serde_json::Value>(state::COMMANDS, group).unwrap();
        let weekly = serde_json::json!({
            "channelId": "team-to-move", "name": "Weekly", "instruction": "Say hello.", "active": true, "timezone": "UTC", "schedule": {"kind": "weekly", "weekday": 1, "time": "04:00"},
        });
        api.post::<serde_json::Value>("/v1/channels/routines/create", weekly).unwrap();
        // The database says which routines run, also while the engine doesn't.
        let running = |root: &std::path::Path| {
            let found = std::process::Command::new("/usr/bin/sqlite3").arg(root.join("data/openbot.db")).arg("select (select count(*) from projection_agent_routines where active = 1) || ' ' || (select count(*) from projection_channel_routines where active = 1)").output().unwrap();
            String::from_utf8_lossy(&found.stdout).trim().to_owned()
        };
        assert_eq!(running(&root), "2 1");
        one.update(|s, _| {
            let id = s.bots[0].id.clone();
            s.pin(&id);
            s.prefs.rules = vec![rules::Rule { ask: true, words: "git push".into(), bot: id, ..Default::default() }];
            s.open_settings(Pane::Macs)
        });
        one.frame(0.016);
        one.click("macs-on");
        one.frame(0.016);
        let code = one.state.macs.code.clone().expect("a code to copy");

        let allow = rules::Rule { words: "git".into(), ..Default::default() };
        prefs::Prefs { started: true, rules: vec![allow], ..Default::default() }.write(&second.join("window.json")).unwrap();
        // SAFETY: the threads that go on from here only wait.
        unsafe {
            std::env::set_var("MOCHIS_DATA", &second);
            std::env::set_var("MOCHIS_MACS_PLACE", "127.0.0.1:47832")
        };
        let mut two = app().headless_runtime_with_on_ready((1120.0, 900.0), Env::default());
        wait(&mut two, "second engine ready", |s| s.phase == Phase::Ready && s.signed_in());
        two.update(move |s, _| {
            s.open_settings(Pane::Macs);
            s.macs.invitation = rune::TextEdit::new(code)
        });
        two.frame(0.016);
        two.click("join-gateway");
        wait(&mut two, "the bot shows", |s| !s.is_gateway() && s.phase == Phase::Ready && s.bots.len() == 1 && s.ready());
        wait(&mut two, "its folder came", |s| s.macs.shared.folders.values().any(|f| f.join("plan.txt").is_file() && f.join("large.bin").is_file()));
        // Two choices of its own window, and an edit that the gateway doesn't have yet.
        let here = two.state.macs.shared.folders.values().next().unwrap().clone();
        two.update(|s, _| {
            let id = s.bots[0].id.clone();
            s.pin(&id)
        });
        std::fs::write(here.join("plan.txt"), "Friday").unwrap();

        // Both windows go on during a move, as each asks the other.
        fn both(from: &mut Runtime<State>, to: &mut Runtime<State>, what: &str, until: impl Fn(&State, &State) -> bool) -> Vec<String> {
            let (start, mut seen) = (std::time::Instant::now(), vec![]);
            while !until(&from.state, &to.state) {
                assert!(start.elapsed().as_secs() < 90, "{what}: {:?} {:?} {:?} {seen:?}", to.state.macs.fault, to.state.phase, from.state.phase);
                from.frame(0.05);
                to.frame(0.05);
                if let Some(moving) = &to.state.macs.moving
                    && seen.last() != Some(&moving.step.words)
                {
                    assert!(!to.state.can_send());
                    seen.push(moving.step.words.clone())
                }
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            println!("  {what}: {:.1} s", start.elapsed().as_secs_f32());
            seen
        }
        // One that is called off changes nothing.
        two.frame(0.016);
        two.click("take-over");
        both(&mut one, &mut two, "the gateway holds still", |from, _| from.macs.leaving.is_some());
        assert!(!one.state.can_send());
        two.update(|s, _| s.stop_moving());
        both(&mut one, &mut two, "it is called off", |from, to| to.macs.moving.is_none() && from.macs.leaving.is_none());
        assert!(one.state.is_gateway() && !two.state.is_gateway() && one.state.can_send() && two.state.macs.fault.is_none());

        let old = one.state.bots[0].clone();
        two.frame(0.016);
        two.click("take-over");
        let seen = both(&mut one, &mut two, "it moved", |from, to| to.macs.moving.is_none() && to.is_gateway() && !from.is_gateway() && to.macs.fault.is_none());
        println!("  {seen:#?}");
        assert!(seen.iter().any(|words| words.starts_with("Copying from")));
        let ready = |s: &State| s.phase == Phase::Ready && s.macs.away.is_none() && s.bots.len() == 1 && s.signed_in();
        both(&mut one, &mut two, "both show the bot", |from, to| ready(from) && ready(to));
        assert_eq!(two.state.macs.macs.len(), 1, "the old gateway is one of its Macs");
        let new = two.state.bots[0].clone();
        assert_eq!((&new.name, &new.model, &two.state.prefs.pinned), (&old.name, &old.model, &vec![new.id.clone()]));
        assert_eq!(two.state.prefs.rules, [rules::Rule { ask: true, words: "git push".into(), bot: new.id.clone(), ..Default::default() }]);
        assert_eq!(one.state.prefs.rules[0].bot, old.id, "its own bots keep their rules");
        assert_eq!(running(&root), "0 0", "the old bots start nothing by themselves");
        assert_eq!(running(&second), "2 1");
        assert_eq!((two.state.channels.len(), two.state.channels[0].members[0].agent_id.as_str()), (1, new.id.as_str()));
        let moved = std::path::PathBuf::from(&new.workspace_path);
        assert!(moved.starts_with(&second) && std::fs::read(moved.join("large.bin")).unwrap() == large);
        assert_eq!(std::fs::read_to_string(moved.join("plan.txt")).unwrap(), "Friday", "the last edit came along");
        assert!(second.join("data/openbot.db").is_file() && root.join("remote").is_dir());
        both(&mut one, &mut two, "its own copy is gone", |_, _| !here.exists() && std::fs::read_dir(second.join("remote/chats")).map_or(0, |all| all.count()) == 0);
        two.update(|s, _| {
            s.settings = None;
            let id = s.bots[0].id.clone();
            s.show(state::Chat::Bot(id))
        });
        both(&mut one, &mut two, "the old chat shows", |_, to| to.ready() && to.page.messages.iter().any(|m| m.text.contains("marmalade")));
        say(&mut two, "What is my favorite jam? Say only the word.".into());
        wait(&mut two, "the bot remembers", |s| s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.text.to_lowercase().contains("marmalade")));

        // And back. The bot that stayed behind is older, so it goes.
        both(&mut one, &mut two, "the first Mac has the files", |from, _| from.macs.shared.folders.values().any(|f| f.join("plan.txt").is_file()));
        one.update(|s, _| s.take_over());
        both(&mut two, &mut one, "it moved back", |from, to| to.macs.moving.is_none() && to.is_gateway() && !from.is_gateway());
        both(&mut two, &mut one, "only the newer bot is left", |from, to| ready(from) && ready(to));
        let last = one.state.bots[0].clone();
        assert!(last.id != old.id && one.state.prefs.pinned == [last.id.clone()], "{:?}", one.state.prefs.pinned);
        assert_eq!(std::fs::read_to_string(std::path::Path::new(&last.workspace_path).join("plan.txt")).unwrap(), "Friday");
        assert_eq!((one.state.macs.macs.len(), one.state.prefs.rules.len(), &one.state.prefs.rules[0].bot), (1, 1, &last.id));
        assert_eq!((running(&root).as_str(), one.state.channels.len()), ("2 1", 1));
        assert!(one.state.macs.server.as_ref().unwrap().saved().strays.is_empty());
        two.state.engine.stop();
        one.state.engine.stop()
    }

    /// As `live`, for a backup that another Mac restores and then goes on with. It never touches the
    /// user's iCloud Drive.
    #[test]
    #[ignore = "needs the engine and a signed-in claude"]
    fn backup_and_restore() {
        use state::{Chat, Pane};
        let root = std::path::PathBuf::from(std::env::var_os("MOCHIS_DATA").expect("set MOCHIS_DATA, so this stays out of your own data"));
        let (cloud, second) = (root.join("shared"), root.join("second"));
        std::fs::create_dir_all(&cloud).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        // SAFETY: nothing else in this test runs yet. It runs by itself.
        unsafe { std::env::set_var("MOCHIS_CLOUD", &cloud) };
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
        unsafe { std::env::set_var("MOCHIS_DATA", &second) };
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
    /// `MOCHIS_DATA=<empty folder> MOCHIS_ENGINE=<OpenBot.app> cargo test tests::live -- --exact --ignored --nocapture`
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

    /// The bots use an app through the helper. Only a look at Finder, so nothing on the screen changes.
    #[test]
    #[ignore = "needs the engine, a signed-in claude, and Accessibility and Screen Recording for whatever runs it"]
    fn a_bot_looks_at_an_app() {
        let me = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/mochis");
        assert!(me.is_file() && computer::helper().is_some(), "run cargo build, and helper/build.sh target/helper/mochis-computer-use");
        // SAFETY: nothing else in this test runs yet. It runs by itself.
        unsafe { std::env::set_var("MOCHIS_SELF", &me) };
        let mut window = live_window();
        window.update(|s, _| s.flip_computer());
        wait(&mut window, "the helper runs", |s| s.computer.allowed.is_some() || s.computer.fault.is_some());
        let allowed = window.state.computer.allowed.unwrap_or_else(|| panic!("{:?}", window.state.computer.fault));
        assert!(allowed.accessibility && allowed.screen, "{allowed:?}");
        let api = window.state.link.as_ref().unwrap().api.clone();
        let listed = || api.get::<serde_json::Value>("/v1/mcp-servers").unwrap();
        let start = std::time::Instant::now();
        while !listed().to_string().contains(computer::FLAG) {
            assert!(start.elapsed().as_secs() < 10, "{:?} {}", window.state.computer.fault, listed());
            window.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        println!("  {}", listed());
        // The bot has the skill, as the engine sees it, from a folder its command-line tool reads.
        let bot = window.state.bots[0].id.clone();
        let skills = || api.post::<serde_json::Value>("/v1/admin/skills/list", serde_json::json!({"agentId": bot})).unwrap();
        let start = std::time::Instant::now();
        let skill = loop {
            let all = skills();
            let found = all.as_array().or(all["skills"].as_array()).into_iter().flatten().find(|s| s["slug"] == "mochis-computer-use").cloned();
            if let Some(found) = found {
                break found;
            }
            assert!(start.elapsed().as_secs() < 10, "no skill: {all}");
            window.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(100))
        };
        println!("  {skill}");
        assert!(skill["problem"].is_null() && skill["enabled"] == true, "{skill}");

        say(&mut window, "Call your get_app_state tool once with bundle com.apple.finder. Then reply with only the app name it reported.".into());
        let (start, mut asked) = (std::time::Instant::now(), vec![]);
        loop {
            let s = &window.state;
            if s.turns.is_empty() && s.page.messages.last().is_some_and(|m| m.author == "assistant" && m.item_type == "agentMessage") {
                break;
            }
            assert!(start.elapsed().as_secs() < 90, "{:?} {:?}", s.page.messages.iter().rev().take(3).map(|m| (&m.item_type, &m.text)).collect::<Vec<_>>(), s.approvals);
            if let Some(a) = s.approvals.first() {
                asked.push(format!("{} {}", a.kind, a.command));
                let id = a.request_id.clone();
                window.update(move |s, _| s.decide(id, true));
            }
            window.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        let used: Vec<_> = window.state.page.messages.iter().map(|m| format!("{}: {}", m.item_type, m.text.chars().take(120).collect::<String>())).collect();
        println!("  asked {asked:?}\n  {used:#?}");
        assert!(window.state.page.messages.last().unwrap().text.contains("Finder"));

        window.update(|s, _| s.flip_computer());
        let start = std::time::Instant::now();
        while listed().to_string().contains(computer::FLAG) {
            assert!(start.elapsed().as_secs() < 10, "the tools stayed");
            window.frame(0.05);
            std::thread::sleep(std::time::Duration::from_millis(50))
        }
        std::thread::sleep(std::time::Duration::from_millis(500));
        let socket = window.state.macs.paths.clone().unwrap_or_else(engine::Paths::new).computer();
        assert!(!socket.exists(), "the helper stopped");
        let start = std::time::Instant::now();
        while skills().to_string().contains("mochis-computer-use") {
            assert!(start.elapsed().as_secs() < 10, "the skill stayed");
            std::thread::sleep(std::time::Duration::from_millis(100))
        }
        window.state.engine.stop();
    }
}
