//! The window: a roster of bots and groups, the open chat, and its details.
mod chat;
mod group;
mod market;
mod panel;
mod quick;
mod settings;
mod setup;
mod sheets;
mod sidebar;
mod theme;
mod thread;
pub mod time;
mod voice;

pub use quick::{SIZE as QUICK_SIZE, view as quick};
pub use panel::opens_itself;
pub use settings::scheme;

use crate::avatar::Look;
use crate::engine::Phase;
use crate::prefs::Theme;
use crate::state::{Chat, State};
use rune::{Color, Cx, Cycle, El, Icon, LoopSpec, Spring, TextStyle, col, el, row, text};
use rune_kit::shell::{PaneMotion, SplitView};
use rune_kit::{Button, ButtonVariant, FieldMetrics, IconButton, IconButtonVariant, Kit, TextAreaMetrics};

macro_rules! icons {
    ($($name:ident = $id:literal $body:literal;)*) => {$(
        pub static $name: Icon = Icon { name: $id, view: 16.0, body: $body };
    )*};
}
icons! {
    ADD = "bots-add" r#"<path d="M8 1.9V14.1M1.9 8H14.1" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#;
    MIC_FULL = "bots-mic-full" r#"<rect x="5.7" y="1.4" width="4.6" height="8.2" rx="2.3" fill="currentColor"/><path d="M3.3 7.2Q3.3 11.8 8 11.8Q12.7 11.8 12.7 7.2M8 12V14.4" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" fill="none"/>"#;
    COG = "bots-cog" r#"<circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M6.52 3.68L6.77 2.85Q6.86 2.36 7.43 2.28L8.57 2.28Q9.14 2.36 9.23 2.85L9.48 3.68Q10.16 4.25 11.00 4.56L11.85 4.35Q12.31 4.19 12.67 4.64L13.24 5.64Q13.45 6.17 13.08 6.49L12.48 7.12Q12.33 8.00 12.48 8.88L13.08 9.51Q13.45 9.83 13.24 10.36L12.67 11.36Q12.31 11.81 11.85 11.65L11.00 11.44Q10.16 11.75 9.48 12.32L9.23 13.15Q9.14 13.64 8.57 13.72L7.43 13.72Q6.86 13.64 6.77 13.15L6.52 12.32Q5.84 11.75 5.00 11.44L4.15 11.65Q3.69 11.81 3.33 11.36L2.76 10.36Q2.55 9.83 2.92 9.51L3.52 8.88Q3.67 8.00 3.52 7.12L2.92 6.49Q2.55 6.17 2.76 5.64L3.33 4.64Q3.69 4.19 4.15 4.35L5.00 4.56Q5.84 4.25 6.52 3.68Z" stroke="currentColor" stroke-width="1.1" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    FIND = "bots-find" r#"<circle cx="6.9" cy="6.9" r="4.1" stroke="currentColor" stroke-width="1.05" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M9.9 9.9L13.2 13.2" stroke="currentColor" stroke-width="1.15" stroke-linecap="round" fill="none"/>"#;
    SEND = "bots-send" r#"<path d="M8 12.5V3.5M4 7.5L8 3.5L12 7.5" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    STOP = "bots-stop" r#"<rect x="4.5" y="4.5" width="7" height="7" rx="1.5" fill="currentColor"/>"#;
    RELOAD = "bots-reload" r#"<path d="M12.5 8A4.5 4.5 0 1 1 11 4.6M12.5 2.5V5H10" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    PENCIL = "bots-pencil" r#"<path d="M3.5 12.5L4 10L10.5 3.5L12.5 5.5L6 12Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#;
    SCREEN = "bots-screen" r#"<rect x="2.5" y="3" width="11" height="7.5" rx="1.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M6 13H10M8 10.5V13" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
    CODE = "bots-code" r#"<path d="M5.6 4.6L2.4 8L5.6 11.4M10.4 4.6L13.6 8L10.4 11.4" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    STORE = "bots-store" r#"<rect x="2.5" y="2.5" width="4.3" height="4.3" rx="1.1" stroke="currentColor" stroke-width="0.9" fill="none"/><rect x="9.2" y="2.5" width="4.3" height="4.3" rx="1.1" stroke="currentColor" stroke-width="0.9" fill="none"/><rect x="2.5" y="9.2" width="4.3" height="4.3" rx="1.1" stroke="currentColor" stroke-width="0.9" fill="none"/><path d="M11.35 9.2V13.5M9.2 11.35H13.5" stroke="currentColor" stroke-width="0.9" stroke-linecap="round" fill="none"/>"#;
    EYE = "bots-eye" r#"<path d="M1.8 8C3.2 5.3 5.4 3.9 8 3.9S12.8 5.3 14.2 8C12.8 10.7 10.6 12.1 8 12.1S3.2 10.7 1.8 8Z" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round" fill="none"/><circle cx="8" cy="8" r="2" stroke="currentColor" stroke-width="1.1" fill="none"/>"#;
    POINTER = "bots-pointer" r#"<path d="M3.5 2.8L12.4 6.6L8.6 8.1L7.1 11.9Z" stroke="currentColor" stroke-width="1.1" stroke-linejoin="round" fill="none"/><path d="M8.6 8.1L12.2 11.7" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/><path d="M3 13.2H6" stroke="currentColor" stroke-width="1.1" stroke-linecap="round"/>"#;
    SHRINK = "bots-shrink" r#"<path d="M9.5 6.5L13.5 2.5M9.5 6.5V3.4M9.5 6.5H12.6M6.5 9.5L2.5 13.5M6.5 9.5V12.6M6.5 9.5H3.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    UPDATE = "bots-update" r#"<path d="M5 12.2H4.6Q2 12 2 9.7Q2 7.6 4.1 7.2Q4.5 3.7 8 3.7Q11.2 3.7 11.8 6.7Q14 7 14 9.4Q14 12 11.4 12.2H11M8 7.8V13.4M6.1 11.5L8 13.4L9.9 11.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    GEAR = "bots-gear" r#"<circle cx="8" cy="8" r="1.9" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M6.9 2.6Q8 1.9 9.1 2.6L12.1 4.3Q13.2 4.9 13.2 6.2V9.8Q13.2 11.1 12.1 11.7L9.1 13.4Q8 14.1 6.9 13.4L3.9 11.7Q2.8 11.1 2.8 9.8V6.2Q2.8 4.9 3.9 4.3Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#;
    REPLY = "bots-reply" r#"<path d="M6.5 4L3 7.5L6.5 11M3 7.5H9.5A3.5 3.5 0 0 1 13 11V12" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    TRASH = "bots-trash" r#"<path d="M3 4.5H13M6.2 4.5V3H9.8V4.5M4.3 4.5L4.9 13H11.1L11.7 4.5M6.8 7V10.6M9.2 7V10.6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    UP = "bots-up" r#"<path d="M8 13V3M4 7L8 3L12 7" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    DOWNLOAD = "bots-download" r#"<path d="M8 2.6V9.8M5 6.9L8 9.9L11 6.9M2.8 10.4V11.8Q2.8 13.2 4.2 13.2H11.8Q13.2 13.2 13.2 11.8V10.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    DOWN = "bots-down" r#"<path d="M8 3V13M4 9L8 13L12 9" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    PIN = "bots-pin" r#"<path d="M9.7 2.5L13.5 6.3L10.9 7.3L10.2 11L5 5.8L8.7 5.1ZM7.4 8.6L3 13" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    FOLDER = "bots-folder" r#"<path d="M2 11.5V4.5Q2 3.3 3.2 3.3H5.8L7.4 5H12.8Q14 5 14 6.2V11.5Q14 12.7 12.8 12.7H3.2Q2 12.7 2 11.5Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="none"/>"#;
    FOLDER_ADD = "bots-folder-add" r#"<path d="M14 8V6.2Q14 5 12.8 5H7.4L5.8 3.3H3.2Q2 3.3 2 4.5V11.5Q2 12.7 3.2 12.7H8.5M12.5 10.2V14.2M10.5 12.2H14.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    BELL = "bots-bell" r#"<path d="M8.6 2.7Q4.6 2.2 4.4 6.4Q4.4 9 3.2 10.8H12.8Q11.8 9.3 11.6 7.6M6.6 13Q8 14 9.4 13" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><circle cx="11.7" cy="4.2" r="1.8" fill="currentColor"/>"#;
    HIDE = "bots-hide" r#"<path d="M3 3L13 13M6 4.3Q11.4 2.7 14 8Q13.2 9.6 12 10.6M10 11.7Q4.6 13.3 2 8Q2.8 6.4 4 5.4M6.7 6.7A1.9 1.9 0 0 0 9.3 9.3" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    KEYS = "bots-keys" r#"<rect x="1.8" y="4" width="12.4" height="8" rx="1.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M4.4 6.6H4.5M7 6.6H7.1M9.6 6.6H9.7M11.6 6.6H11.7M5.6 9.5H10.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    INFO = "bots-info" r#"<circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M8 7.4V11M8 5.1V5.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    MIC = "bots-mic" r#"<rect x="6" y="2" width="4" height="7.2" rx="2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M3.6 7.6Q3.8 11.4 8 11.4Q12.2 11.4 12.4 7.6M8 11.4V14" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    PHONE = "bots-phone" r#"<rect x="4.4" y="1.8" width="7.2" height="12.4" rx="1.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M7.2 12H8.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    SMILE = "bots-smile" r#"<circle cx="8" cy="8" r="5.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M5.6 9.4Q8 11.8 10.4 9.4M6 6.3V6.5M10 6.3V6.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    MORE = "bots-more" r#"<path d="M3.6 8H3.7M8 8H8.1M12.4 8H12.5" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" fill="none"/>"#;
    FILE = "bots-file" r#"<path d="M4.4 2H9L12.4 5.4V12.6Q12.4 14 11 14H5Q3.6 14 3.6 12.6V3Q3.6 2 4.4 2ZM9 2V5.4H12.4" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    STAR = "bots-star" r#"<path d="M8 2.2L9.8 5.9L13.8 6.5L10.9 9.3L11.6 13.4L8 11.4L4.4 13.4L5.1 9.3L2.2 6.5L6.2 5.9Z" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    STARRED = "bots-starred" r#"<path d="M8 2.2L9.8 5.9L13.8 6.5L10.9 9.3L11.6 13.4L8 11.4L4.4 13.4L5.1 9.3L2.2 6.5L6.2 5.9Z" stroke="currentColor" stroke-width="1.2" stroke-linejoin="round" fill="currentColor"/>"#;
    SHIELD = "bots-shield" r#"<path d="M8 2L13 3.8V7.6Q13 11.8 8 14Q3 11.8 3 7.6V3.8ZM5.8 8L7.4 9.6L10.3 6.5" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    CHART = "bots-chart" r#"<path d="M3.4 13V8.4M8 13V3M12.6 13V6" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    POINT = "bots-point" r#"<path d="M2.6 5V4Q2.6 2.6 4 2.6H5M11 2.6H12Q13.4 2.6 13.4 4V5M2.6 11V12Q2.6 13.4 4 13.4H5M7 7L13.6 9.2L10.6 10.6L9.2 13.6Z" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    THREAD = "bots-thread" r#"<path d="M3 3.2H13Q14 3.2 14 4.2V9.8Q14 10.8 13 10.8H7.6L4.6 13.4V10.8H3Q2 10.8 2 9.8V4.2Q2 3.2 3 3.2ZM5.2 6H10.8M5.2 8.2H8.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    MUTE = "bots-mute" r#"<path d="M3 3L13 13M5.2 4Q4.4 5 4.4 6.6Q4.4 9 3.2 10.8H10.8M6.6 13Q8 14 9.4 13M6.8 2.8Q11.2 1.8 11.6 6.6Q11.7 8 12.2 9.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    WAVES = "bots-waves" r#"<path d="M1.4 5.8V10.2M4.7 2V14M8 5V11M11.3 2V14M14.6 5.8V10.2" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" fill="none"/>"#;
    MIC_OFF = "bots-mic-off" r#"<path d="M3 3L13 13M6 6V7.2Q6 9.2 8 9.2M10 7.4V4Q10 2 8 2Q6.7 2 6.2 3.1M3.6 7.6Q3.8 11.4 8 11.4Q9.6 11.4 10.6 10.8M12.4 7.6Q12.4 8.6 12 9.4M8 11.4V14" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    CAPTIONS = "bots-captions" r#"<rect x="2" y="3.4" width="12" height="9.2" rx="2.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><path d="M4.8 8H4.9M8 8H8.1M11.1 8H11.2" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" fill="none"/>"#;
    HANG_UP = "bots-hang-up" r#"<path d="M2.4 9.6Q2 7.6 4 6.7Q8 5 12 6.7Q14 7.6 13.6 9.6Q13.4 10.8 12.2 10.5L10.8 10.1Q9.9 9.8 9.9 8.9V8.3Q8 7.8 6.1 8.3V8.9Q6.1 9.8 5.2 10.1L3.8 10.5Q2.6 10.8 2.4 9.6Z" fill="currentColor"/>"#;
    MACS = "bots-macs" r#"<path d="M2.6 9.6V4.4Q2.6 3 4 3H10Q11.400 3 11.400 4.400V5M1.600 11.600H6.200" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/><rect x="8.200" y="7" width="6" height="6.200" rx="1.300" stroke="currentColor" stroke-width="1.2" fill="none"/>"#;
    CLOUD = "bots-cloud" r#"<path d="M5 12.4H4.6Q2 12.2 2 9.9Q2 7.8 4.1 7.4Q4.5 3.9 8 3.9Q11.2 3.9 11.8 6.9Q14 7.2 14 9.6Q14 12.2 11.4 12.4H11M8 13.2V8.4M6 10.2L8 8.2L10 10.2" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    CURSOR = "bots-cursor" r#"<path d="M4 2.6L12.2 8.4L8.6 9L10.6 13L9 13.8L7 9.8L4.4 12.2Z" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    CHECK = "bots-check" r#"<path d="M3.6 8.4L6.7 11.5L12.6 4.9" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" fill="none"/>"#;
    PAUSE = "bots-pause" r#"<circle cx="8" cy="8" r="5.5" stroke="currentColor" stroke-width="1.2" fill="none"/><path d="M6.7 6V10M9.3 6V10" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" fill="none"/>"#;
}

/// The grey behind a picked row.
fn wash(k: &Kit) -> Color {
    k.c.layer_03
}

/// A white card with a hairline around it.
fn card(k: &Kit) -> El {
    col().w_full().radius(14.0).continuous_corners().fill(k.c.surface_raised).border(0.5, k.c.border_muted)
}

/// How large to draw an icon so that it looks as large as the others.
fn icon_size(icon: &'static Icon) -> f32 {
    use rune_kit::glyphs::{CLOSE, PLUS, SEARCH};
    let is = |other| std::ptr::eq(icon, other);
    if is(&CLOSE) {
        22.0
    } else if is(&PLUS) {
        21.0
    } else if is(&SEARCH) || is(&FIND) || is(&COG) {
        19.0
    } else {
        20.0
    }
}

/// A round white button that floats over a pane.
fn round<M>(icon: &'static Icon, title: &str, press: impl rune::IntoPressHandler<M>, k: &Kit) -> El {
    row()
        .size(36.0, 36.0)
        .center()
        .radius(18.0)
        .fill(k.c.surface_raised)
        .hover_fill(k.c.layer_02)
        .border(0.5, k.c.border_muted)
        .role("button")
        .label(title)
        .help(title)
        .focusable(true)
        .on_press(press)
        .child(rune::icon(icon, icon_size(icon)).color(k.c.text_base))
}

/// The kit for a field that sits in a box of ours, and has no padding of its own.
fn inside(k: &Kit, style: TextStyle) -> Kit {
    let mut k = k.clone();
    k.c.text_faint = rune::hex(if k.dark { "#6e6e6e" } else { "#adadad" }).unwrap_or(k.c.text_faint);
    k.metrics.text_area = Some(TextAreaMetrics { style, padding: 0.0 });
    (k.ty.ui, k.ty.ui_compact) = (style, style);
    k
}

/// The same for a one-line field, without the room beside its text.
fn bare(k: &Kit, style: TextStyle) -> Kit {
    let mut k = inside(k, style);
    k.metrics.field = k.metrics.field.map(|field| FieldMetrics { padding_x: 0.0, ..field });
    k
}

/// The same, with the darker hint of a dialog.
fn clear(k: &Kit, style: TextStyle) -> Kit {
    let mut bare = bare(k, style);
    bare.c.text_faint = k.c.text_faint;
    bare
}

/// How a pane opens and closes: nearly there in a tenth of a second.
const SLIDE: Spring = Spring::new(0.12, 0.0);

/// The height of the bar across the top of each pane.
const BAR: f32 = 60.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    time::set_clock(cx.system_hour_cycle());
    let k = theme::kit(match s.prefs.theme {
        Theme::System => cx.system_dark(),
        theme => theme == Theme::Dark,
    });
    s.faces.still.set(cx.is_reduced_motion());
    // While the user controls the gateway's screen, the pointer stays in the window, until they stop or press
    // Option twice, or go to another app.
    let window = cx.window_size();
    let control = s.look.as_ref().is_some_and(|l| l.control) && s.look_shown();
    crate::mac::keep_pointer(control.then_some(([0.0, 0.0, window.0, window.1], window)));
    let mut layer = vec![];
    let ready = s.phase == Phase::Ready && (!s.bots.is_empty() || s.open.is_some());
    let main = match &s.open {
        _ if !ready => setup::view(s, &k),
        _ if s.creating.as_ref().is_some_and(|c| c.shown) => chat::creating(s, &k),
        _ if s.group.is_some() => group::view(s, &k),
        Some(Chat::Bot(_)) => chat::bot(s, &k, &mut layer),
        Some(Chat::Channel(_)) => chat::channel(s, &k, &mut layer),
        None => col().w_full().h_full().child(bar()),
    };
    let sidebar = sidebar::view(s, &k, &mut layer);
    let side = s.side();
    let mut split = SplitView::new(main)
        .sidebar(&side, |s: &mut State| &mut s.sidebar, sidebar)
        .sidebar_padding(0.0, 0.0)
        .titlebar(false)
        .hide_sidebar_toggle()
        .flat_main(true)
        .main_min_width(380.0)
        .pane_motion(PaneMotion::new().spring(SLIDE))
        .grip_step(16.0, 16.0)
        .reduced_motion(cx.is_reduced_motion());
    if ready && s.open.is_some() && s.group.is_none() && !s.creating.as_ref().is_some_and(|c| c.shown) {
        let details = panel::view(s, &k, &mut layer);
        split = split.inspector(&s.inspector, |s: &mut State| &mut s.inspector, el().w_full().h_full().fill(k.c.bg_base).child(details));
    }
    sheets::view(s, &k, cx.window_size(), &mut layer);
    settings::view(s, &k, cx.window_size(), &mut layer);
    market::view(s, &k, cx.window_size(), &mut layer);
    sidebar::jump(s, &k, cx.window_size(), &mut layer);
    s.faces.open(s.open_bot().map(|b| b.id.as_str()));
    // Pictures shown large fill the window at once. They lie over the rest, which stays as it is under them: a chat
    // drawn afresh comes back at its end, and a long one takes a while to find its height again.
    if s.viewing.is_some() {
        let window = cx.window_size();
        layer.push(chat::pictures(s, &k, window).absolute(0.0, 0.0).size(window.0, window.1));
    }
    // The gateway's screen fills the window.
    if let Some(look) = s.look.as_ref().filter(|_| s.look_shown()) {
        return rune_kit::root(panel::look(s, &k, look, cx.window_size()), vec![]).on_window_focus(focus);
    }
    rune_kit::root(split.background(Some(theme::side(&k))).build(&k), layer)
        .on_pointer_move_local(|s: &mut State, at, tx| {
            s.faces.point(Some([at.x, at.y]), at.x < s.side().width());
            for (who, size) in s.faces.watchers() {
                tx.read_layout(face_key(&who, size), move |s: &mut State, at, _| s.faces.place(&who, size, at))
            }
            tx.live_only()
        })
        .on_hover_change(|s: &mut State, on, tx| {
            if !on {
                s.faces.point(None, false)
            }
            tx.live_only()
        })
        .on_window_focus(focus)
}

/// The window gains or loses focus, whatever fills it.
fn focus(s: &mut State, on: bool, tx: &mut rune::Tx) {
    s.focused = on;
    if on {
        s.back()
    } else {
        s.faces.point(None, false)
    }
    tx.live_only()
}

pub fn label(value: impl Into<String>, font: TextStyle, color: Color) -> El {
    text(value.into()).font(font).color(color)
}

/// The bar at the top of a pane, which also moves the window.
fn bar() -> El {
    row().key("bar").w_full().h(BAR).px(12.0).gap(10.0).center_y().window_drag()
}

fn icon_button<M>(icon: &'static Icon, title: &str, press: impl rune::IntoPressHandler<M>, k: &Kit) -> El {
    IconButton::new(icon).variant(IconButtonVariant::GhostMuted).label(title).help(title).on_press(press).build(k)
}

/// The look a bot has. A bot that has been deleted still gets one, from its id.
fn look(s: &State, id: &str) -> Look {
    Look::new(s.bot(id).map(|b| b.avatar_seed.as_str()).filter(|seed| !seed.is_empty()).unwrap_or(id))
}

/// A bot's face, showing what it is up to.
fn avatar(s: &State, k: &Kit, id: &str, size: f32) -> El {
    s.faces.draw(id, look(s, id), size, s.mood(id), k.dark)
}

/// The user's initials.
fn initials(s: &State) -> String {
    s.user.split_whitespace().filter_map(|word| word.chars().next()).take(2).collect()
}

/// A chat's face: the bot's own, or a group's first two overlapping.
fn face(s: &State, k: &Kit, chat: &Chat, size: f32) -> El {
    face_on(s, k, chat, size, k.c.bg_base)
}

pub use panel::show_file;
pub use sheets::capital;

/// The key of a face that watches the pointer.
pub fn face_key(id: &str, size: f32) -> String {
    format!("face-{size}-{id}")
}

/// A chat's face over a color, which shows between two that overlap.
fn face_on(s: &State, k: &Kit, chat: &Chat, size: f32, ground: Color) -> El {
    let members = match chat {
        // The key tells where the face is, for what it watches.
        Chat::Bot(id) => return el().child(alive(s, k, id, size).key(face_key(id, size))),
        Chat::Channel(id) => s.channel(id).map(|c| c.members.as_slice()).unwrap_or_default(),
    };
    if let [only] = members {
        // The user is behind the only bot.
        let (user, bot) = (size * 0.69, size * 0.64);
        let (edge, ring) = (size - bot, bot * 1.13);
        let words = TextStyle { size: size * 0.18, line_height: size * 0.24, ..k.ty.small_medium };
        let user = row().absolute(0.0, 0.0).size(user, user).center().radius(user / 2.0).fill(k.c.text_base.alpha(0.05)).border(0.5, k.c.border_muted).child(label(initials(s), words, k.c.text_muted));
        let gap = el().absolute(edge - (ring - bot) / 2.0, edge - (ring - bot) / 2.0).size(ring, ring).radius(ring / 2.0).fill(ground);
        return el().size(size, size).child(user).child(gap).child(avatar(s, k, &only.agent_id, bot).absolute(edge, edge));
    }
    let part = size * 0.6;
    let places = [(0.0, 0.0), (size - part, size - part)];
    el().size(size, size).children(members.iter().zip(places).map(|(m, (x, y))| avatar(s, k, &m.agent_id, part).absolute(x, y)))
}

/// The parts of a loop in which the dots show, and the face.
static DOTS: [(f32, f32); 6] = [(0.0, 0.0), (0.48, 0.0), (0.54, 1.0), (0.92, 1.0), (0.98, 0.0), (1.0, 0.0)];
static FACE: [(f32, f32); 6] = [(0.0, 1.0), (0.48, 1.0), (0.54, 0.0), (0.92, 0.0), (0.98, 1.0), (1.0, 1.0)];
static PULSE: [(f32, f32); 3] = [(0.0, 0.35), (0.5, 1.0), (1.0, 0.35)];

/// A bot's face. While it works, three dots in its color take turns with the face.
fn alive(s: &State, k: &Kit, id: &str, size: f32) -> El {
    let face = avatar(s, k, id, size);
    if !s.turns.contains_key(id) || s.waits(id) {
        return face;
    }
    let ink = look(s, id).color(k.dark).unwrap_or(k.c.text_base);
    let dot = size * 0.24;
    let dots = (0..3).map(|n| {
        let pulse = Cycle { period: 1.1, phase: 1.0 - n as f32 * 0.18, stops: &PULSE, still: 0.7, fps: Cycle::DISPLAY_RATE };
        el().size(dot, dot).radius(dot / 2.0).fill(ink).cycle(pulse)
    });
    let turn = |stops, still| Cycle { period: 5.0, phase: 0.0, stops, still, fps: Cycle::DISPLAY_RATE };
    el().size(size, size)
        .child(el().absolute(0.0, 0.0).cycle(turn(&FACE, 1.0)).child(face))
        .child(row().absolute(0.0, 0.0).size(size, size).center().gap(size * 0.1).cycle(turn(&DOTS, 0.0)).children(dots))
}

/// A bot at work: its face, which takes turns with three dots, and what it is doing.
fn working(s: &State, k: &Kit, id: &str, doing: &str) -> El {
    let doing = first_line(doing);
    row()
        .key("working")
        .w_full()
        .mt(10.0)
        .gap(10.0)
        .center_y()
        .help(format!("{}: {doing}", s.name(id)))
        .child(alive(s, k, id, 26.0))
        .child(shimmer(&doing, k.ty.body, k).shrink())
}

/// Quiet words with a brighter band passing over them.
fn shimmer(words: &str, font: TextStyle, k: &Kit) -> El {
    const BAND: f32 = 90.0;
    // The band needs only a rough width. The words are cut off where they really end.
    let width = words.chars().map(|c| if c.is_ascii() { 0.5 } else { 1.0 }).sum::<f32>() * font.size + 20.0;
    let slide = |from: f32, to: f32| {
        LoopSpec::slide(f64::from((width + BAND * 2.0) / 130.0), [from / BAND, 0.0], [to / BAND, 0.0]).easing(rune::Easing::LINEAR)
    };
    let bright = el().absolute(0.0, 0.0).w(BAND).h_full().looping(slide(BAND, -width)).child(label(words, font, k.c.text_base).absolute(0.0, 0.0));
    let band = el().absolute(0.0, 0.0).w(BAND).h_full().clip_fade(BAND / 2.0, 0.0, BAND / 2.0, 0.0).looping(slide(-BAND, width)).child(bright);
    row().min_w(0.0).clip_x().child(label(words, font, k.c.text_faint).truncate().min_w(0.0)).child(band)
}

/// A line across the top for something that went wrong.
/// Says that the chats come from the copy on this Mac, and how old it is.
fn away(s: &State, k: &Kit) -> Option<El> {
    let words = if let Some(leaving) = &s.macs.leaving {
        format!("Everything is moving to {}. You can go on once that is done.", leaving.name)
    } else if let Some(moving) = &s.macs.moving {
        format!("Everything is moving to this Mac. {}.", moving.step.words)
    } else {
        format!("{} is away. Last updated: {}", s.their_mac(), time::full(s.macs.away?))
    };
    Some(col().key("away").w_full().px(16.0).py(8.0).justify_center().fill(k.c.layer_01).items_center().child(label(words, k.ty.small, k.c.text_muted).wrap().w_full().min_w(0.0).align(rune::Align::Center)))
}

fn notice(s: &State, k: &Kit) -> Option<El> {
    let message = s.notice.as_ref()?;
    Some(
        row()
            .key("notice")
            .w_full()
            .px(16.0)
            .py(6.0)
            .gap(8.0)
            .center_y()
            .fill(k.c.danger.bg)
            .child(label(message, k.ty.ui, k.c.danger.fg).wrap().grow(1.0).selectable(true))
            .child(Button::new("Dismiss").variant(ButtonVariant::Ghost).on_press(|s: &mut State| s.notice = None).build(k).key("dismiss")),
    )
}

pub fn first_line(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or_default().chars().take(120).collect()
}

/// Opens a link in the user's browser.
fn open_link(s: &mut State, url: &str, tx: &mut rune::Tx) {
    if let Err(e) = tx.open_url(url) {
        s.notice = Some(format!("Couldn't open the link. {e}"))
    }
}
