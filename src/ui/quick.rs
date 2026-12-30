//! Point and Chat: a small panel by the pointer, for a word with a bot about what is on the screen.
use super::{POINT, SEND, alive, avatar, icon_button, inside, label, shimmer, theme};
use crate::prefs::Theme;
use crate::state::{Chat, State};
use rune::{Color, Cx, El, ScrollSpec, col, row};
use rune_kit::{Kit, Markdown, TextArea, glyphs};

/// The panel's window. The card inside is only as tall as it needs to be.
pub const SIZE: (f32, f32) = (440.0, 420.0);

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let k = theme::kit(match s.prefs.theme {
        Theme::System => cx.system_dark(),
        theme => theme == Theme::Dark,
    });
    col().key("quick").w_full().h_full().padding(16.0).child(card(s, &k))
}

fn card(s: &State, k: &Kit) -> El {
    let card = col().w_full().padding(10.0).gap(8.0).radius(22.0).fill(k.c.surface_raised).border(0.5, k.c.border_base).shadow(4.0, 14.0, Color::BLACK.alpha(0.18));
    let Some(bot) = s.open_bot() else {
        return card.child(row().padding(8.0).child(label("Open Mochis and pick a bot first.", k.ty.body, k.c.text_muted)));
    };
    let others = s.roster().into_iter().filter_map(|chat| match chat {
        Chat::Bot(id) if id != bot.id => Some(id),
        _ => None,
    });
    let others = others.take(6).map(|id| {
        let to = id.clone();
        row()
            .key(format!("quick-{id}"))
            .size(30.0, 30.0)
            .center()
            .radius(15.0)
            .hover_fill(k.c.hover)
            .role("button")
            .label(format!("Talk to {}", s.name(&id)))
            .help(s.name(&id))
            .on_press(move |s: &mut State| {
                s.quick_sent = false;
                s.show(Chat::Bot(to.clone()));
                (s.composer.focused, s.quick.focused) = (false, true)
            })
            .child(avatar(s, k, &id, 20.0))
    });
    let top = row()
        .w_full()
        .px(4.0)
        .gap(8.0)
        .center_y()
        .child(alive(s, k, &bot.id, 26.0))
        .child(label(&bot.name, k.ty.body_medium, k.c.text_base).truncate().grow(1.0).min_w(0.0))
        .children(others);
    let files = s.attachments.iter().map(|a| {
        let id = a.id.clone();
        row()
            .key(format!("quick-file-{}", a.id))
            .px(10.0)
            .py(4.0)
            .gap(6.0)
            .center_y()
            .radius(10.0)
            .fill(k.c.layer_02)
            .role("button")
            .label(format!("Remove {}", a.name))
            .on_press(move |s: &mut State| s.attachments.retain(|a| a.id != id))
            .child(label(&a.name, k.ty.small, k.c.text_muted))
            .child(rune::icon(&glyphs::CLOSE, 12.0).color(k.c.icon_muted))
    });
    let files = (!s.attachments.is_empty()).then(|| row().flex_wrap().px(4.0).gap(6.0).children(files));
    let hint = format!("Ask {} about what's on your screen", bot.name);
    let text = TextArea::new(&s.quick)
        .plain()
        .auto_grow(1, 5)
        .width(None)
        .label(&*hint)
        .placeholder(&*hint)
        .on_edit(|s: &mut State| &mut s.quick)
        .on_input_paste(|s: &mut State, content, _| s.paste(content))
        .on_submit(|s: &mut State, _| s.send_quick())
        .build(&inside(k, k.ty.body))
        .key("quick-text");
    let away = s.away_from_bots().then(|| row().px(6.0).child(label(if s.macs.away.is_some() { match s.open.as_ref().map_or(0, |chat| s.macs.outbox.of(chat).count()) {
        0 => format!("{} is away. This is sent once it is back.", s.their_mac()),
        1 => format!("1 message is sent once {} is back.", s.their_mac()),
        n => format!("{n} messages are sent once {} is back.", s.their_mac()),
    } } else { "The bots are starting. You can send this in a moment.".into() }, k.ty.small, k.c.text_muted)));
    let ready = (away.is_none() || s.macs.away.is_some()) && s.can_send() && !(s.quick.text.trim().is_empty() && s.attachments.is_empty());
    let send = row().size(28.0, 28.0).center().radius(14.0).fill(if ready { k.c.text_base } else { k.c.layer_03 }).role("button").label("Send").key("quick-send");
    let send = send.disabled(!ready).child(rune::icon(&SEND, 16.0).color(if ready { k.c.bg_base } else { k.c.text_faint }));
    let send = if ready { send.on_press(State::send_quick) } else { send };
    let point = icon_button(&POINT, "Point at a part of the screen", State::point, k).key("quick-point");
    let line = row().w_full().padding(6.0).gap(6.0).items_end().radius(18.0).fill(k.c.layer_01).border(0.5, k.c.border_muted);
    let line = line.child(point).child(col().grow(1.0).min_w(0.0).min_h(28.0).justify_center().child(text)).child(send);
    card.child(top).children(answer(s, k, &bot.id)).children(files).children(away).child(line)
}

/// What the bot says to the last thing sent from here.
fn answer(s: &State, k: &Kit, id: &str) -> Option<El> {
    if !s.quick_sent {
        return None;
    }
    let since = s.page.messages.iter().rposition(|m| m.author == "user").map_or(0, |at| at + 1);
    let said = s.page.messages[since..].iter().rfind(|m| m.author == "assistant" && !m.text.is_empty());
    let mut out = col().w_full().px(6.0).gap(8.0);
    if s.waits(id) {
        out = out.child(label("It has a question for you in its chat.", k.ty.ui, k.c.text_muted))
    } else if s.turns.contains_key(id) || said.is_none() {
        let doing = super::first_line(s.doing.get(id).map_or("Thinking it through", String::as_str));
        out = out.child(row().w_full().child(shimmer(&doing, k.ty.ui, k)))
    }
    let words = said.map(|m| {
        let words = Markdown::new(&m.text).key(format!("quick-md-{}", m.id)).build(k);
        col().key("quick-answer").w_full().max_h(210.0).scroll(ScrollSpec::default()).child(words)
    });
    Some(out.children(words))
}
