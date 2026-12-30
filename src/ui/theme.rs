//! The window's colors, type and shapes: quiet grays, near black, and round corners.
use rune::{Color, El, TextStyle, col, row};
use rune_kit::{BySize, ButtonMetrics, DialogMetrics, FieldMetrics, Kit, MenuMetrics, PopupRowMetrics, Radius, SegmentedLook, SegmentedMetrics, SwitchLook, SwitchMetrics};

fn hex(code: &str) -> Color {
    rune::hex(code).expect("a color")
}

/// The sidebar's background.
pub fn side(k: &Kit) -> Color {
    hex(if k.dark { "#121212" } else { "#f5f5f5" })
}

/// The kit for a menu: tall rows and large corners.
pub fn menu(k: &Kit) -> Kit {
    let mut k = k.clone();
    k.radius.md = 16.0;
    let style = TextStyle { size: 14.5, line_height: 20.0, ..k.ty.ui };
    (k.ty.ui, k.ty.ui_compact) = (style, style);
    (k.ty.small_medium.weight, k.ty.ui_medium.weight) = (style.weight, style.weight);
    k.metrics.popup_row = Some(PopupRowMetrics { height: 34.0, radius: 10.0, ..PopupRowMetrics::kit(&k) });
    k.metrics.menu = Some(MenuMetrics { padding: 6.0, separator_above: 5.0, separator_below: 5.0, fill: Some(k.c.surface_raised), ..MenuMetrics::kit(&k) });
    k
}

/// How round a bubble is.
pub const BUBBLE: f32 = 19.0;

/// The smallest words: times, and the names under large faces.
pub fn tiny(k: &Kit) -> TextStyle {
    TextStyle { size: 12.0, line_height: 16.0, ..k.ty.small }
}

/// The widest a message gets: this much of the room, and never more than the points.
pub const WIDE: f32 = 0.8;
pub const WIDEST: f32 = 560.0;

/// The room a message has, which keeps a bubble within its share of it.
pub fn room() -> El {
    row().w_full().max_w(WIDEST / WIDE)
}

/// A bubble in a color, with a soft light from above.
pub fn bubble(fill: Color, light: f32) -> El {
    col().max_w_frac(WIDE).min_w(0.0).shrink().px(14.0).py(8.0).gap(10.0).radius(BUBBLE).continuous_corners().fill(fill).gradient(Color::WHITE.alpha(light), Color::WHITE.alpha(0.0))
}

/// A bot's bubble.
pub fn theirs(k: &Kit) -> El {
    let (fill, light) = if k.dark { ("#212121", 0.03) } else { ("#efefef", 0.16) };
    bubble(hex(fill), light).border(0.5, k.c.text_base.alpha(0.06))
}

/// The user's bubble.
pub fn mine(k: &Kit, fill: Color) -> El {
    bubble(fill, if k.dark { 0.01 } else { 0.06 })
}

/// A hairline between two parts of a card, a dialog or a menu.
pub fn hairline(k: &Kit) -> El {
    rune::el().h(0.5).grow(1.0).fill(k.c.text_base.alpha(0.13))
}

/// The kit for a list that opens from a box: white, or a little lighter than what is under it.
pub fn picker(k: &Kit) -> Kit {
    let mut k = k.clone();
    k.c.layer_01 = if k.dark { k.c.layer_02 } else { k.c.surface_raised };
    k
}

/// The heading of a page or a dialog.
pub fn title() -> TextStyle {
    TextStyle::new(17.2, 460.0)
}

pub fn kit(dark: bool) -> Kit {
    let mut k = Kit::neutral(dark);
    let [base, one, two, three, four, ink, muted, faint] = if dark {
        ["#181818", "#202020", "#282828", "#303030", "#3c3c3c", "#f2f2f2", "#a6a6a6", "#858585"]
    } else {
        ["#fcfcfc", "#f5f5f5", "#f0f0f0", "#e4e4e4", "#d6d6d6", "#1c1c1c", "#626262", "#808080"]
    }
    .map(hex);
    let over = |amount| (if dark { Color::WHITE } else { Color::BLACK }).alpha(amount);
    let c = &mut k.c;
    (c.page, c.bg_base, c.bg_deep) = (base, base, base);
    (c.layer_01, c.layer_02, c.layer_03, c.layer_04) = (one, two, three, four);
    let raised = if dark { hex("#242424") } else { Color::WHITE };
    (c.bg_button_neutral, c.surface_raised) = (raised, raised);
    (c.bg_contrast, c.bg_icon_button_contrast) = (ink, ink);
    (c.submit_highlight, c.submit_fg, c.submit_icon) = (Color::TRANSPARENT, base, base);
    (c.text_base, c.text_muted, c.text_faint) = (ink, muted, faint);
    (c.icon_base, c.icon_muted, c.icon_faint) = (ink, muted, faint);
    (c.border_muted, c.border_base, c.border_strong) = (over(0.07), over(0.15), over(0.18));
    (c.hover, c.pressed) = (over(0.05), over(0.08));
    let sized = |style: TextStyle, size, line_height| TextStyle { size, line_height, ..style };
    let t = &mut k.ty;
    (t.ui, t.ui_medium, t.ui_compact) = (sized(t.ui, 14.0, 20.0), sized(t.ui_medium, 14.0, 20.0), sized(t.ui_compact, 14.0, 18.0));
    (t.body, t.body_medium) = (sized(t.body, 15.0, 22.0), sized(t.body_medium, 15.0, 22.0));
    (t.small, t.small_medium) = (sized(t.small, 13.0, 18.0), sized(t.small_medium, 13.0, 18.0));
    // A name is a little stronger than the words under it.
    t.ui_medium.weight = 460.0;
    k.elevation.button_contrast = vec![];
    k.elevation.button_neutral.retain(|layer| layer.blur == 0.0);
    if dark {
        // The built-in ring is too dark to see on a card.
        k.elevation.button_neutral.iter_mut().chain(k.elevation.floating.iter_mut().filter(|layer| layer.blur == 0.0)).for_each(|ring| ring.color = over(0.15))
    }
    k.radius = Radius { xs: 4.0, sm: 7.0, md: 9.0, lg: 12.0, xl: 16.0 };

    let button = |height: f32, padding_x, icon| ButtonMetrics { height, padding_x, radius: height / 2.0, icon };
    k.metrics.button = Some(BySize {
        mini: button(18.0, 8.0, 12.0),
        small: button(22.0, 10.0, 14.0),
        regular: button(28.0, 13.0, 16.0),
        large: button(32.0, 16.0, 16.0),
        extra_large: button(38.0, 20.0, 16.0),
    });
    k.metrics.dialog = Some(DialogMetrics { radius: 20.0, padding: 16.0, fill: Some(if dark { one } else { base }), title: Some(k.ty.ui_medium), ..DialogMetrics::kit(&k) });
    k.metrics.menu = Some(MenuMetrics { padding: 5.0, fill: Some(raised), ..MenuMetrics::kit(&k) });
    k.metrics.field = Some(FieldMetrics { height: 32.0, padding_x: 11.0, radius: 10.0, ..FieldMetrics::kit(&k) });
    let knob = SwitchMetrics { track_width: 32.0, track_height: 20.0, knob_width: 16.0, knob_height: 16.0, inset: 2.0 };
    k.metrics.switch = Some(BySize { mini: knob, ..SwitchMetrics::NS_SWITCH });
    k.metrics.switch_look = Some(SwitchLook::flat(&k));
    k.metrics.segmented = Some(SegmentedMetrics { height: 32.0, inset: 2.0, radius: 10.0, ..SegmentedMetrics::kit(&k) });
    k.metrics.segmented_look = Some(SegmentedLook { track_fill: three, indicator_fill: if dark { four } else { raised }, ..SegmentedLook::flat(&k) });
    k
}
