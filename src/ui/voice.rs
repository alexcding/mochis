//! What shows while the user talks: how loud it is, and the bar of a voice chat.
use super::{CAPTIONS, HANG_UP, MIC, MIC_OFF, avatar, label, look};
use crate::state::{Chat, State};
use crate::voice::{Now, Talk};
use rune::{Color, El, TextStyle, col, el, row};
use rune_kit::Kit;

/// The last two seconds of sound, as bars.
pub fn waves(talk: &Talk, ink: Color) -> El {
    row().key("waves").h(26.0).gap(2.0).center_y().children(talk.levels.iter().enumerate().map(|(at, level)| {
        // Speech is quiet as a number: a root brings it up.
        let height = 3.0 + (level.max(0.0) * 3.0).sqrt().min(1.0) * 21.0;
        el().key(format!("wave-{at}")).w(2.0).h(height).radius(1.0).fill(ink)
    }))
}

/// The call's controls over the message box, in whatever chat is open.
pub fn bar(s: &State, k: &Kit) -> Option<El> {
    let talk = s.talk.as_ref()?;
    let bot = s.bot(talk.bot.as_ref()?)?;
    let ink = look(s, &bot.id).deep().unwrap_or(k.c.text_base);
    let button = |key: &'static str, icon, title: &str, act: fn(&mut State)| {
        let ends = key == "hang-up";
        row()
            .key(key)
            .size(28.0, 28.0)
            .center()
            .radius(14.0)
            .fill(if ends { rune::hex("#e02d3c").unwrap_or(k.c.danger.fg) } else { k.c.layer_02 })
            .role("button")
            .label(title)
            .help(title)
            .focusable(true)
            .on_press(act)
            .child(rune::icon(icon, 16.0).color(if ends { Color::WHITE } else { k.c.text_base }))
    };
    let state = match talk.now {
        Now::Starting => "Calling…".into(),
        _ if talk.muted => "Muted".into(),
        Now::Thinking => "Thinking…".into(),
        _ => talk.clock(),
    };
    let id = bot.id.clone();
    let face = row().key("call-bot").label(format!("Open {}", bot.name)).role("button").on_press(move |s: &mut State| s.show(Chat::Bot(id.clone()))).child(avatar(s, k, &bot.id, 24.0));
    let clock = row().h(24.0).px(9.0).center_y().radius(8.0).fill(ink.alpha(0.14)).child(label(state, TextStyle::new(13.0, 500.0), k.c.text_base));
    let controls = row()
        .w_full()
        .gap(8.0)
        .center_y()
        .child(face)
        .child(waves(talk, ink))
        .child(clock)
        .child(row().grow(1.0))
        .child(button("call-captions", &CAPTIONS, if s.prefs.captions_off { "Show captions" } else { "Hide captions" }, |s| {
            s.prefs.captions_off = !s.prefs.captions_off;
            s.save_prefs()
        }))
        .child(button("call-mute", if talk.muted { &MIC_OFF } else { &MIC }, if talk.muted { "Unmute" } else { "Mute" }, State::mute_call))
        .child(button("hang-up", &HANG_UP, "Hang up", State::end_talk));
    let words = talk.caption().filter(|_| !s.prefs.captions_off).map(|(theirs, words)| {
        // The end of a long caption is what was just said.
        let tail = words.char_indices().rev().nth(159).map_or(words.to_owned(), |(at, _)| format!("…{}", &words[at..]));
        let line = label(tail, k.ty.body, if theirs { k.c.text_base } else { k.c.text_muted }).wrap();
        row().key("caption").max_w(560.0).px(12.0).py(6.0).radius(16.0).fill(k.c.layer_02).child(line)
    });
    Some(col().key("call-bar").w_full().gap(8.0).pb(4.0).child(controls).children(words.map(|w| row().w_full().child(w))))
}
