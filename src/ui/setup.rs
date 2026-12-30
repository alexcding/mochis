//! What the chat pane shows while there is no chat: the engine starting, signing in, or no bots.
use super::{label, notice};
use crate::engine::Phase;
use crate::state::{Pane, State};
use rune::{El, col, row};
use rune_kit::{Button, ButtonVariant, Kit, Progress, Spinner};

fn centered(k: &Kit, title: &str, body: &str) -> El {
    col()
        .w_full()
        .max_w(460.0)
        .gap(8.0)
        .items_center()
        .child(label(title, super::theme::title(), k.c.text_base))
        .child(label(body, k.ty.ui, k.c.text_muted).wrap().align(rune::Align::Center))
}

fn busy(k: &Kit, words: &str) -> El {
    row().gap(10.0).center_y().child(Spinner::new().build(k)).child(label(words, k.ty.ui, k.c.text_muted))
}

pub fn view(s: &State, k: &Kit) -> El {
    let mb = |bytes: u64| (bytes + 500_000) / 1_000_000;
    let content = match &s.phase {
        Phase::Downloading(done, total) => {
            centered(k, "Downloading the engine", &format!("{} of {} MB. This happens once.", mb(*done), mb(*total)))
                .child(row().w(240.0).pt(6.0).child(Progress::new(Some(*done as f32 / *total as f32)).build(k)))
        }
        Phase::Checking => busy(k, "Checking the download"),
        Phase::Starting => busy(k, "Starting"),
        Phase::Failed(why) => {
            let again = Button::new("Try Again").variant(ButtonVariant::Submit).on_press(|s: &mut State| {
                if let Some(launch) = s.launch {
                    launch(s)
                }
            });
            centered(k, "The engine isn't running", why)
                .children((!s.log.as_os_str().is_empty()).then(|| label(format!("Log: {}", s.log.display()), k.ty.small, k.c.text_faint).wrap().align(rune::Align::Center).selectable(true)))
                .child(again.build(k).key("start"))
        }
        Phase::Away(why) => {
            let open = Button::new("Settings").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.open_settings(Pane::Macs));
            let trying = row().gap(10.0).center_y().child(Spinner::new().build(k)).child(label("Trying again", k.ty.small, k.c.text_faint));
            centered(k, &format!("Can't connect to {}", s.their_mac()), &format!("Your bots run there. {why}.")).child(trying).child(open.build(k).key("away-settings"))
        }
        Phase::Ready if !s.signed_in() && s.checking_accounts() => busy(k, "Checking your accounts"),
        Phase::Ready if !s.signed_in() && !s.is_gateway() => {
            centered(k, &format!("No tools on {}", s.their_mac()), "Sign in to Claude or Codex there. Your bots run on that Mac, with its tools.")
        }
        Phase::Ready if !s.signed_in() => {
            centered(k, "Sign in to Claude or Codex", "Run “claude” or “codex login” in Terminal, sign in, and come back. Other tools, such as Grok or Cursor, work too.")
                .child(Button::new("Check Again").on_press(State::refresh).build(k).key("check-again"))
        }
        Phase::Ready if s.prefs.started && s.notice.is_none() && s.making() => busy(k, "Making your first bot"),
        Phase::Ready => {
            centered(k, "No bots", "Make one, then tell it its job in the chat.")
                .child(Button::new("New Bot").variant(ButtonVariant::Submit).on_press(State::new_bot).build(k).key("no-bots"))
        }
    };
    let pane = col().key("setup").w_full().grow(1.0).min_h(0.0).center().padding(32.0).window_drag().child(content);
    col().w_full().h_full().children(notice(s, k)).child(pane)
}
