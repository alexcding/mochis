//! A thread beside the chat: the message it started from, what was said since, and a box to go on.
use super::chat::{composer_dot, markdown, own_colors, said};
use super::{SEND, STOP, inside, label, theme, working};
use crate::state::State;
use crate::types::Message;
use rune::{Color, El, ScrollSpec, col, row};
use rune_kit::{Kit, TextArea};

/// The widest a bubble gets here.
const BUBBLE: f32 = 420.0;

/// The words for how many answers a thread has.
pub fn count(replies: usize) -> String {
    match replies {
        0 => "Thread".into(),
        1 => "1 reply".into(),
        n => format!("{n} replies"),
    }
}

fn bubble(s: &State, k: &Kit, m: &Message) -> El {
    let mine = m.author == "user";
    let (fill, ink) = own_colors(s, k);
    let words = if mine { said(s, k, &m.text, ink) } else { markdown(&m.text, format!("thread-md-{}", m.id), k) };
    let bubble = if mine { theme::mine(k, fill) } else { theme::theirs(k) }.max_w(BUBBLE).child(words);
    let line = row().key(format!("thread-m-{}", m.id)).w_full();
    if mine { line.pl(28.0).justify_end().child(bubble) } else { line.pr(28.0).child(bubble) }
}

pub fn view(s: &State, k: &Kit, id: &str) -> El {
    let Some(thread) = s.thread(id) else {
        return label("This thread has been deleted.", k.ty.ui, k.c.text_faint);
    };
    let source = s.page.messages.iter().find(|m| m.id == thread.source).map(|m| bubble(s, k, m).key("thread-source"));
    let words = if thread.messages.is_empty() { "Ask about this message. The chat goes on without it.".into() } else { count(thread.replies()) };
    let rule = || rune::el().h(1.0).grow(1.0).fill(k.c.border_muted);
    let since = row().w_full().py(10.0).gap(9.0).center_y().child(rule()).child(label(words, k.ty.small, k.c.text_faint)).child(rule());
    let doing = if thread.doing.is_empty() { "Thinking it through" } else { &thread.doing };
    let busy = thread.running.then(|| working(s, k, &s.page.bot_id, doing));
    let error = (!thread.error.is_empty()).then(|| label(&thread.error, k.ty.small, k.c.danger.fg).wrap());
    let list = col()
        .key(format!("thread-{id}"))
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .gap(5.0)
        .scroll(ScrollSpec { stick_bottom: true })
        .children(source)
        .child(since)
        .children(thread.messages.iter().map(|m| bubble(s, k, m)))
        .children(busy)
        .children(error);
    let text = TextArea::new(&s.thread_text)
        .plain()
        .auto_grow(1, 8)
        .width(None)
        .label("Reply in thread")
        .placeholder("Reply")
        .spellcheck(true)
        .on_edit(|s: &mut State| &mut s.thread_text)
        .on_submit(|s: &mut State, _| s.send_thread())
        .build(&inside(k, k.ty.body))
        .key("thread-text");
    let empty = s.thread_text.text.trim().is_empty();
    let send = if thread.running && empty {
        composer_dot(s, k, &STOP, "Stop", true).focusable(true).on_press(State::stop_thread).key("thread-stop")
    } else {
        let button = composer_dot(s, k, &SEND, "Send", !empty).key("thread-send");
        if empty { button } else { button.focusable(true).on_press(State::send_thread) }
    };
    let box_ = row()
        .key("thread-box")
        .w_full()
        .pl(16.0)
        .pr(8.0)
        .py(8.0)
        .gap(9.0)
        .items_end()
        .radius(22.0)
        .fill(k.c.surface_raised)
        .border(0.5, k.c.border_base)
        .shadow(2.0, 8.0, Color::BLACK.alpha(0.06))
        .child(col().grow(1.0).min_w(0.0).min_h(28.0).justify_center().child(text))
        .child(send);
    col().w_full().grow(1.0).min_h(0.0).gap(10.0).child(list).child(box_)
}
