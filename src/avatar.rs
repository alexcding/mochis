//! The bots' faces: our own mochis, and the shapes of Bloub (https://github.com/meowsora/bloub).
//! See `avatars/`.
use rune::{Color, El, ElementShader, ImageCache, Pixels, el};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

pub const BLOUB: &str = "https://github.com/meowsora/bloub";

pub const STYLES: [&str; 5] = ["flat", "plush", "sticker", "matrix", "mochi"];
/// The style of new bots, whose shapes are `MOCHIS`. Bloub draws the others.
pub const MOCHI: usize = 4;

/// The sheets' columns, each with the color Bloub gives that shape.
pub const SHAPES: [(&str, &str); 14] = [
    ("circle", "ink"),
    ("triangle", "orange"),
    ("diamond", "green"),
    ("squircle", "purple"),
    ("capsule", "pink"),
    ("hexagon", "turquoise"),
    ("pebble", "brown"),
    ("cloud", "blue"),
    ("droplet", "turquoise"),
    ("ghost", "purple"),
    ("spark", "red"),
    ("pentagon", "pink"),
    ("octopus", "orange"),
    ("flower", "amber"),
];

/// The same for the mochis.
pub const MOCHIS: [(&str, &str); SHAPES.len()] = [
    ("daifuku", "gray"),
    ("sakura", "pink"),
    ("yomogi", "green"),
    ("kinako", "amber"),
    ("goma", "ink"),
    ("ichigo", "red"),
    ("onigiri", "gray"),
    ("kiri", "orange"),
    ("hishi", "turquoise"),
    ("dango", "green"),
    ("kagami", "gray"),
    ("ramune", "blue"),
    ("mitarashi", "brown"),
    ("imo", "purple"),
];

/// The shapes a style has.
pub fn shapes(style: usize) -> &'static [(&'static str, &'static str); SHAPES.len()] {
    if style == MOCHI { &MOCHIS } else { &SHAPES }
}

/// The sheets' rows. A last row has ink for a dark window.
pub const COLORS: [&str; 11] = ["ink", "brown", "red", "orange", "amber", "green", "turquoise", "blue", "purple", "pink", "gray"];
const ROWS: usize = COLORS.len() + 1;
/// The side of each face's square in them.
const CELL: usize = 320;
/// The sizes each face is kept at, each half of the one before. The shader looks at four dots of a
/// picture for each on the screen, so a small face from a much larger picture would come out rough.
const SIZES: [usize; 3] = [CELL, CELL / 2, CELL / 4];
/// How much larger a picture is than the face in it.
const MARGIN: f32 = 1.38;

/// Bloub's own values for every color after ink, for a light and a dark window.
const INKS: [[u32; 2]; COLORS.len() - 1] = [
    [0xa16c39, 0xa36e3a],
    [0xfb2c3f, 0xfe3342],
    [0xfe6a10, 0xfd690d],
    [0xf69312, 0xf79411],
    [0x13c16f, 0x13c16f],
    [0x15b8a3, 0x15baa6],
    [0x1e86fc, 0x1f87fc],
    [0x905afa, 0x935efd],
    [0xf93498, 0xfd369b],
    [0x959595, 0x777777],
];

/// What a bot is up to, as its face shows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mood {
    Idle,
    /// Between steps, with nothing to say about them.
    Think,
    Work,
    /// Leaning in for the user's answer.
    Listen,
    /// Its reply is coming in.
    Speak,
}

/// One style's pictures, a file for each color: every shape without eyes for `motion` to put moving
/// ones on, and below them the same at rest.
type Files = [&'static [u8]; ROWS];

macro_rules! files {
    ($($style:literal)*) => {
        [$(files!(@ $style "0" "1" "2" "3" "4" "5" "6" "7" "8" "9" "10" "11")),*]
    };
    (@ $style:literal $($row:literal)*) => {
        [$(include_bytes!(concat!("../avatars/", $style, "/", $row, ".webp"))),*]
    };
}
static FILES: [Files; STYLES.len()] = files!("flat" "plush" "sticker" "matrix" "mochi");

/// One face at half the size. Clear parts don't add their color to the edges.
fn half(face: &[u8], side: usize) -> Vec<u8> {
    let at = |x: usize, y: usize| &face[(y * side + x) * 4..][..4];
    let spot = |n: usize| {
        let (x, y) = (n % (side / 2) * 2, n / (side / 2) * 2);
        let four = [at(x, y), at(x + 1, y), at(x, y + 1), at(x + 1, y + 1)];
        let all: u32 = four.iter().map(|p| u32::from(p[3])).sum();
        let mix = |c: usize| (four.iter().map(|p| u32::from(p[c]) * u32::from(p[3])).sum::<u32>() + all / 2).checked_div(all).unwrap_or(0) as u8;
        [mix(0), mix(1), mix(2), ((all + 2) / 4) as u8]
    };
    (0..side * side / 4).flat_map(spot).collect()
}

/// One face without eyes and with them.
type Pair = [Pixels; 2];

/// Reads some shapes in one color, at the sizes `keep` names. The file itself is let go after
/// that, since it takes far more room than what is cut.
fn open<const N: usize>(style: usize, row: usize, shapes: Range<usize>, keep: [usize; N]) -> Vec<[Pair; N]> {
    let image = ImageCache::new(Arc::new(|| {})).load(FILES[style][row]);
    let line = CELL * SHAPES.len();
    assert_eq!(image.wait(), Ok([line as u32, 2 * CELL as u32]));
    let sheet = image.to_rgba().expect("a decoded sheet").2;
    let one = |shape: usize, n: usize| {
        let start = |y: usize| ((n * CELL + y) * line + shape * CELL) * 4;
        let mut face: Vec<u8> = (0..CELL).flat_map(|y| &sheet[start(y)..][..CELL * 4]).copied().collect();
        let mut side = CELL;
        keep.map(|level| {
            while side > SIZES[level] {
                face = half(&face, side);
                side /= 2
            }
            Pixels::from_rgba(side as u32, side as u32, face.clone())
        })
    };
    let pair = |shape: usize| {
        let (body, idle) = (one(shape, 0), one(shape, 1));
        std::array::from_fn(|n| [body[n].clone(), idle[n].clone()])
    };
    // Each shape on a thread of its own takes a fraction of the time.
    std::thread::scope(|threads| {
        let all: Vec<_> = shapes.map(|shape| threads.spawn(move || pair(shape))).collect();
        all.into_iter().map(|one| one.join().expect("a cut face")).collect()
    })
}

/// One face at one of `SIZES`, read when it is first needed. A color's smaller ones are read
/// together, since the user picks among them, and the largest only for the few faces shown large.
fn cut(style: usize, shape: usize, row: usize, level: usize) -> Pair {
    static SMALL: [[OnceLock<Vec<[Pair; 2]>>; ROWS]; STYLES.len()] = [const { [const { OnceLock::new() }; ROWS] }; STYLES.len()];
    static LARGE: LazyLock<Mutex<HashMap<[usize; 3], Pair>>> = LazyLock::new(Mutex::default);
    if level > 0 {
        return SMALL[style][row].get_or_init(|| open(style, row, 0..SHAPES.len(), [1, 2]))[shape][level - 1].clone();
    }
    let mut large = LARGE.lock().unwrap();
    large.entry([style, shape, row]).or_insert_with(|| open(style, row, shape..shape + 1, [0]).remove(0)[0].clone()).clone()
}

/// Which face a bot has, as places in `STYLES`, that style's shapes, and `COLORS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    pub style: usize,
    pub shape: usize,
    pub color: usize,
}

/// The same colors deep enough for white words on them, for the user's bubbles.
const DEEP: [u32; COLORS.len() - 2] = [0x86592e, 0xc82532, 0xd2550a, 0xc2730b, 0x0d9655, 0x0d9381, 0x126fd4, 0x7442d1, 0xc82779];
const STRONG: [u32; COLORS.len() - 2] = [0x9d6937, 0xe72e3b, 0xee620d, 0xda830e, 0x10ab61, 0x10a693, 0x1680f3, 0x8351e4, 0xe52f8b];

/// Reads the pictures of these looks all at once in the background, so that a window with many
/// colors doesn't read them one after another as it first draws.
pub fn warm(looks: impl Iterator<Item = Look>) {
    let files: HashSet<_> = looks.flat_map(|look| [false, true].map(|dark| (look.style, look.row(dark)))).collect();
    for (style, row) in files {
        std::thread::spawn(move || cut(style, 0, row, 1));
    }
}

impl Look {
    /// Reads the look saved as a bot's avatar seed. Any other seed gets a look of its own.
    pub fn new(seed: &str) -> Self {
        let mut parts = seed.strip_prefix("bloub:").unwrap_or(seed).split(':');
        let mut place = |names: &[&str]| parts.next().and_then(|p| names.iter().position(|n| *n == p));
        if let Some(style) = place(&STYLES)
            && let (Some(shape), Some(color)) = (place(&shapes(style).map(|s| s.0)), place(&COLORS))
        {
            return Self { style, shape, color };
        }
        let hash = seed.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
        Self::shaped(MOCHI, hash as usize % SHAPES.len())
    }

    /// A look for a new bot: any mochi in its usual color, but the plain one in place of the pink one.
    pub fn any() -> Self {
        let look = Self::new(&uuid::Uuid::new_v4().to_string());
        if COLORS[look.color] == "pink" { Self::shaped(MOCHI, 0) } else { look }
    }

    /// A shape in its usual color.
    pub fn shaped(style: usize, shape: usize) -> Self {
        let color = COLORS.iter().position(|c| *c == shapes(style)[shape].1).unwrap_or(0);
        Self { style, shape, color }
    }

    pub fn seed(&self) -> String {
        let whose = if self.is_mochi() { "" } else { "bloub:" };
        format!("{whose}{}:{}:{}", STYLES[self.style], shapes(self.style)[self.shape].0, COLORS[self.color])
    }

    pub fn is_mochi(&self) -> bool {
        self.style == MOCHI
    }

    /// The shape's place among those of Bloub and then the mochis.
    pub fn form(&self) -> usize {
        if self.is_mochi() { SHAPES.len() + self.shape } else { self.shape }
    }

    /// The body's color. None for ink, which is the text's own.
    pub fn color(&self, dark: bool) -> Option<Color> {
        if self.is_mochi() && COLORS[self.color] == "gray" {
            // The plain ones.
            return rune::hex("#e6d8c9");
        }
        let [light, night] = INKS[self.color.checked_sub(1)?];
        rune::hex(&format!("#{:06x}", if dark { night } else { light }))
    }

    /// The color of bubbles that go with it, which white reads on. None for ink and gray.
    pub fn deep(&self) -> Option<Color> {
        rune::hex(&format!("#{:06x}", DEEP.get(self.color.checked_sub(1)?)?))
    }

    /// The color of a button that goes with it. None for ink and gray.
    pub fn strong(&self) -> Option<Color> {
        rune::hex(&format!("#{:06x}", STRONG.get(self.color.checked_sub(1)?)?))
    }

    /// A PNG of this face at rest for a place this large, and the face's place in it: left, top,
    /// width and height.
    pub fn still(&self, size: f32, dark: bool) -> Option<(Vec<u8>, [f64; 4])> {
        let [_, picture] = self.pictures(size, dark);
        let side = SIZES[level(size)] as f64;
        let face = side / f64::from(MARGIN) * 1.04;
        let edge = (side - face) / 2.0;
        Some((picture.to_png().ok()?, [edge, edge, face, face]))
    }

    /// The face, drawn by a shader. See `motion`.
    pub fn draw_with(&self, size: f32, dark: bool, shader: ElementShader) -> El {
        self.place(size, self.picture(size * MARGIN, dark).shader(shader))
    }

    /// A picture is larger than its face, so it reaches over the edges.
    fn place(&self, size: f32, picture: El) -> El {
        let edge = (size - size * MARGIN) / 2.0;
        el().size(size, size).child(picture.absolute(edge, edge))
    }

    fn row(&self, dark: bool) -> usize {
        if dark && self.color == 0 { ROWS - 1 } else { self.color }
    }

    /// The face without eyes and with them, with enough dots for a face this large on a sharp screen.
    pub fn pictures(&self, size: f32, dark: bool) -> [Pixels; 2] {
        cut(self.style, self.shape, self.row(dark), level(size))
    }

    fn picture(&self, size: f32, dark: bool) -> El {
        let [_, face] = self.pictures(size / MARGIN, dark);
        el().size(size, size).pixels(&face)
    }
}

/// Which of `SIZES` a face this large needs: the smallest with two dots for each point.
fn level(size: f32) -> usize {
    SIZES.iter().rposition(|side| *side as f32 >= size * MARGIN * 2.0).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_look_reads_back() {
        for (style, shape) in (0..STYLES.len()).flat_map(|style| (0..SHAPES.len()).map(move |shape| (style, shape))) {
            let look = Look { style, shape, color: 10 };
            assert_eq!(Look::new(&look.seed()), look);
        }
        assert_eq!(Look { style: MOCHI, shape: 1, color: 9 }.seed(), "mochi:sakura:pink");
        assert_eq!(Look { style: 1, shape: 9, color: 8 }.seed(), "bloub:plush:ghost:purple");
    }

    #[test]
    fn other_seeds_get_a_steady_look() {
        let look = Look::new("4be1c0a2");
        assert_eq!(look, Look::new("4be1c0a2"));
        assert_eq!(look, Look::shaped(MOCHI, look.shape));
        assert!((0..200).all(|_| COLORS[Look::any().color] != "pink"));
        assert_eq!(Look::new("bloub:plush:unicorn:red").style, MOCHI);
        assert!(SHAPES.iter().chain(&MOCHIS).all(|(_, color)| COLORS.contains(color)));
    }

    #[test]
    fn every_size_has_enough_dots() {
        assert_eq!([15.0, 28.0, 34.0, 52.0, 68.0, 90.0].map(level).map(|n| SIZES[n]), [80, 80, 160, 160, 320, 320]);
        // The largest face the app shows.
        assert!(CELL as f32 >= 90.0 * MARGIN * 2.0)
    }

    #[test]
    fn a_smaller_face_keeps_its_edge_color() {
        let clear = [0, 0, 0, 0];
        let red = [200, 10, 10, 255];
        assert_eq!(half(&[red, clear, clear, red].concat(), 2), [200, 10, 10, 128]);
        assert_eq!(half(&[clear; 4].concat(), 2), clear);
    }

    #[test]
    fn sheets_hold_every_face() {
        for style in 0..STYLES.len() {
            for shape in 0..SHAPES.len() {
                for row in 0..ROWS {
                    // The middle of the face is painted, and the corner is clear.
                    for (level, side) in SIZES.into_iter().enumerate() {
                        // Reading a file again for each large face would take long, so only some are.
                        if level == 0 && (shape + row) % SHAPES.len() != 0 {
                            continue;
                        }
                        for face in cut(style, shape, row, level) {
                            let bytes = face.rgba();
                            assert_eq!((bytes[(side * side / 2 + side / 2) * 4 + 3], bytes[3]), (255, 0), "{} {}", STYLES[style], SHAPES[shape].0);
                        }
                    }
                }
            }
        }
    }
}
