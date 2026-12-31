//! What shows while the user dictates: how loud it is.
use crate::voice::Talk;
use rune::{Color, El, el, row};

/// The last two seconds of sound, as bars.
pub fn waves(talk: &Talk, ink: Color) -> El {
    row().key("waves").h(26.0).gap(2.0).center_y().children(talk.levels.iter().enumerate().map(|(at, level)| {
        // Speech is quiet as a number: a root brings it up.
        let height = 3.0 + (level.max(0.0) * 3.0).sqrt().min(1.0) * 21.0;
        el().key(format!("wave-{at}")).w(2.0).h(height).radius(1.0).fill(ink)
    }))
}
