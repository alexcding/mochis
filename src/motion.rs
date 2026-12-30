//! How a face moves: Bloub's loops (https://github.com/meowsora/bloub, MIT), worked out for every
//! frame. Lengths are in body radii with y pointing down, angles in degrees and times in seconds.
use crate::avatar::{Look, Mood, SHAPES};
use rune::{El, ElementShader, Live, ShaderSpec, ShaderUniforms};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::sync::LazyLock;

/// The width of a picture.
const VIEW: f32 = 3.05;
/// The size the sheets' eyes were drawn for. Smaller faces have larger eyes.
const DRAWN: f32 = 80.0;

// A shape here is a `Look::form`: Bloub's, and then the mochis.

/// Each shape's outline and how far out its eyes may go, clockwise from the right.
const RAYS: usize = 128;
static OUTLINES: LazyLock<Vec<[[f32; RAYS]; 2]>> = LazyLock::new(|| {
    let files: [&[u8]; 2] = [include_bytes!("../avatars/shapes.bin"), include_bytes!("../avatars/mochi/shapes.bin")];
    let floats: Vec<f32> = files.iter().flat_map(|file| file.as_chunks::<4>().0).map(|b| f32::from_le_bytes(*b)).collect();
    floats.as_chunks::<RAYS>().0.as_chunks::<2>().0.to_vec()
});
static AROUND: LazyLock<[[f32; 2]; RAYS]> = LazyLock::new(|| {
    std::array::from_fn(|n| {
        let (y, x) = (n as f32 / RAYS as f32 * TAU).sin_cos();
        [x, y]
    })
});
/// Where each shape's eyes sit, and how far they travel across and up.
const EYES: [[f32; 3]; SHAPES.len()] = [
    [0.0, 0.74, 0.68],
    [0.09, 0.51, 0.51],
    [0.0, 0.64, 0.57],
    [0.0, 0.74, 0.68],
    [0.0, 0.74, 0.52],
    [0.0, 0.74, 0.68],
    [0.0, 0.74, 0.68],
    [0.0, 0.67, 0.61],
    [0.06, 0.57, 0.53],
    [-0.05, 0.67, 0.64],
    [0.0, 0.45, 0.41],
    [0.04, 0.69, 0.63],
    [-0.06, 0.61, 0.62],
    [0.01, 0.4, 0.35],
];

/// How high each mochi's face was drawn, in `avatars/mochi.ts`.
const FACES: [f32; SHAPES.len()] = [97.0, 84.0, 101.0, 100.0, 97.0, 102.0, 78.0, 92.0, 85.0, 79.0, 82.0, 90.0, 103.0, 97.0];
/// One unit of that drawing, in body radii.
const UNIT: f32 = 0.82 / (160.0 / VIEW);
/// A mochi's drawn eye, how far the eyes are from the middle, and how far below them it smiles.
const DOT: [f32; 2] = [9.0 * UNIT, 16.0 * UNIT];
const ASIDE: f32 = 19.0 * UNIT;
const SMILE: f32 = 0.1;

fn is_mochi(shape: usize) -> bool {
    shape >= SHAPES.len()
}

/// Where a shape's eyes sit, and how far they travel across and up.
fn place(shape: usize) -> [f32; 3] {
    if is_mochi(shape) { [(FACES[shape - SHAPES.len()] - 82.0) * UNIT, 0.42, 0.3] } else { EYES[shape] }
}

fn lerp(from: f32, to: f32, t: f32) -> f32 {
    from + (to - from) * t
}

/// Goes from 0 to 1 and comes to rest at both ends.
fn ease(t: f32, start: f32, end: f32) -> f32 {
    let u = ((t - start) / (end - start)).clamp(0.0, 1.0);
    u * u * u * (10.0 + u * (6.0 * u - 15.0))
}

/// Rises, holds and falls.
fn pulse(t: f32, [start, peak, release, end]: [f32; 4]) -> f32 {
    ease(t, start, peak) * (1.0 - ease(t, release, end))
}

/// A face at one moment. Both eyes are alike.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    /// Where it looks: right, up, and its tilt.
    gaze: [f32; 3],
    gap: f32,
    eye: [f32; 2],
    x: f32,
    y: f32,
    turn: f32,
    squash: f32,
    scale: f32,
    /// How firmly its foot stays where it is.
    ground: f32,
}

const REST: Pose = Pose { gaze: [12.0, 8.0, -4.0], gap: 0.535, eye: [0.216, 0.453], x: 0.0, y: 0.0, turn: 0.0, squash: 0.0, scale: 1.0, ground: 1.0 };
/// How a face sits when nothing happens: leaning to the left, and looking up and to the right.
const HOME: Pose = Pose { gaze: [40.0, 24.0, -7.0], gap: 0.6, eye: [0.225, 0.5], turn: -18.0, ..REST };
/// Looking straight ahead.
const FRONT: Pose = Pose { gaze: [0.0, 5.0, 0.0], ..REST };
const ASLEEP: Pose = Pose { gaze: [0.0, -6.0, 0.0], eye: [0.283, 0.092], ..REST };

/// How a face that doesn't move sits.
#[derive(Clone, Copy)]
pub enum Still {
    Home,
    Front,
    Asleep,
}

impl Pose {
    fn blend(self, to: Self, t: f32) -> Self {
        let mix = |a, b| lerp(a, b, t);
        Self {
            gaze: std::array::from_fn(|n| mix(self.gaze[n], to.gaze[n])),
            gap: mix(self.gap, to.gap),
            eye: std::array::from_fn(|n| mix(self.eye[n], to.eye[n])),
            x: mix(self.x, to.x),
            y: mix(self.y, to.y),
            turn: mix(self.turn, to.turn),
            squash: mix(self.squash, to.squash),
            scale: mix(self.scale, to.scale),
            ground: mix(self.ground, to.ground),
        }
    }

    fn aim(&mut self, yaw: f32, pitch: f32, roll: f32, weight: f32) {
        self.gaze = [lerp(self.gaze[0], yaw, weight), lerp(self.gaze[1], pitch, weight), lerp(self.gaze[2], roll, weight)]
    }

    fn lift(&mut self, amount: f32) {
        self.eye[1] *= 1.0 + 0.22 * amount;
        self.gap += 0.035 * amount
    }

    fn shut(&mut self, amount: f32) {
        self.eye = [lerp(self.eye[0], (self.eye[0] * 0.98).max(0.283), amount), lerp(self.eye[1], 0.092, amount)]
    }
}

/// How long a mood's loop takes, and how long it takes to get into it.
fn times(mood: Mood) -> (f64, f64) {
    match mood {
        Mood::Idle => (7.6, 0.3),
        Mood::Think => (5.6, 0.32),
        Mood::Work => (3.2, 0.36),
        Mood::Listen => (4.8, 0.26),
        Mood::Speak => (5.2, 0.32),
    }
}

/// The pose some seconds into a mood. `offset` sets a bot's blinks apart from the others'.
fn pose(mood: Mood, seconds: f64, offset: f32) -> Pose {
    let (period, _) = times(mood);
    let clock = seconds.rem_euclid(period) as f32;
    let t = clock / period as f32;
    let bump = |start, peak, release, end| pulse(t, [start, peak, release, end]);
    let wave = |phase: f32, cycles: f32| (1.0 - (TAU * (cycles * t + phase)).cos()) / 2.0;
    let blink = |peak: f32, long: f32| pulse(clock, [peak - 0.36 * long, peak, peak + 0.09 * long, peak + 0.64 * long]);
    let mut p = if mood == Mood::Idle { HOME } else { REST };
    match mood {
        // Two slow breaths, and a look to each side.
        Mood::Idle => {
            let breath = 0.62 * wave(0.0, 2.0) + 0.38 * wave(0.0, 3.0);
            let drift = bump(0.12, 0.19, 0.337, 0.43) - bump(0.635, 0.68, 0.81, 0.93);
            (p.x, p.squash) = (0.012 * drift, -0.019 * breath);
            p.turn += 1.6 * drift;
            p.gaze[0] += 4.5 * drift;
            p.gaze[1] += 1.7 * breath;
            p.shut(blink(1.86 + offset, 0.157) + blink(5.93 - offset, 0.205))
        }
        // Looks up, and the eyes lead the head when it changes sides.
        Mood::Think => {
            let (gaze, head) = (bump(0.31, 0.394, 0.675, 0.797), bump(0.325, 0.459, 0.691, 0.867));
            let (dip, breath) = (bump(0.47, 0.61, 0.69, 0.755), wave(0.05, 2.0));
            p.aim(-21.0 + 40.0 * gaze, 24.0 + 3.0 * breath - 6.0 * dip, -3.0 + 6.0 * gaze, 0.94);
            (p.x, p.y, p.turn) = (-0.05 + 0.094 * head, -0.036 * breath, -6.2 + 13.4 * head);
            (p.squash, p.ground) = (-0.012 * breath, 0.0);
            p.shut(blink(1.69, 0.172) + blink(4.34, 0.163))
        }
        // Reads two lines, and goes back faster after each.
        Mood::Work => {
            let first = 0.54 * ease(t, 0.085, 0.165) + 0.46 * ease(t, 0.241, 0.321) - ease(t, 0.376, 0.444);
            let second = 0.63 * ease(t, 0.524, 0.594) + 0.29 * ease(t, 0.684, 0.747) - 0.92 * ease(t, 0.809, 0.886);
            let down = bump(0.38, 0.457, 0.783, 0.864);
            let scan = bump(0.109, 0.35, 0.36, 0.526) + bump(0.53, 0.756, 0.8, 0.967);
            p.aim(-18.0 + 36.0 * (first + second), -13.0 - 8.0 * down, 0.0, 0.96);
            (p.x, p.y, p.turn, p.squash) = (-0.032 + 0.075 * scan, 0.011 * down, -1.8 + 3.9 * scan, 0.047 + 0.022 * down);
            p.shut(blink(2.96, 0.145))
        }
        // Leans in, eyes wide.
        Mood::Listen => {
            let volume = 0.74 * bump(0.04, 0.142, 0.22, 0.38) + bump(0.43, 0.48, 0.65, 0.78) + 0.61 * bump(0.79, 0.836, 0.86, 0.98);
            let breath = wave(0.0, 2.0);
            p.aim(-4.5 - 3.5 * volume, 1.0 + 0.95 * breath, 1.5, 0.96);
            p.lift(0.42 + 0.31 * volume);
            (p.x, p.y, p.turn) = (-0.043 - 0.037 * volume, 0.009 * volume, -5.1 - 3.6 * volume);
            (p.squash, p.scale, p.ground) = (0.024 * volume - 0.013 * breath, 1.054 + 0.032 * volume, 0.0);
            p.shut(blink(1.94, 0.148) * (1.0 - volume))
        }
        // Two phrases, with a rest between them.
        Mood::Speak => {
            let (opening, ending) = (bump(0.0, 0.138, 0.188, 0.417), bump(0.456, 0.612, 0.708, 0.963));
            p.aim(2.2 * opening - 1.5 * ending, 2.0 + 4.0 * opening - 2.6 * ending, 0.0, 0.94);
            p.lift(0.21 * opening + 0.09 * ending);
            p.shut(blink(2.28, 0.196));
            let presence = bump(0.0, 0.13, 0.81, 1.0);
            let (first, second) = (bump(0.016, 0.166, 0.21, 0.455), bump(0.472, 0.648, 0.721, 0.974));
            (p.x, p.turn) = (0.032 * first + 0.008 * second, 0.46 * presence + 1.55 * first + 0.42 * second);
            (p.squash, p.scale) = (-0.009 * first - 0.005 * second, 1.0 + 0.009 * presence + 0.017 * first + 0.012 * second)
        }
    }
    // Every mood leans as the resting face does, and these two look the same way.
    if mood != Mood::Idle {
        p.turn += HOME.turn
    }
    if matches!(mood, Mood::Listen | Mood::Speak) {
        p.gaze = std::array::from_fn(|n| p.gaze[n] + HOME.gaze[n]);
        p.gap += HOME.gap - REST.gap
    }
    p
}

/// The pose as a shape has it. Only the round ones look far aside: the eyes of the others stay
/// near the middle, where the body is as wide.
fn suited(shape: usize, mut p: Pose) -> Pose {
    const ROUND: [&str; 5] = ["circle", "triangle", "capsule", "pebble", "droplet"];
    if is_mochi(shape) {
        // A mochi sits upright, looks ahead, and is softer.
        (p.gaze[0], p.gaze[1], p.gaze[2]) = (p.gaze[0] * 0.35, p.gaze[1] * 0.35, 0.0);
        (p.turn, p.squash) = ((p.turn - HOME.turn) * 0.5, p.squash * 2.2)
    } else if !ROUND.contains(&SHAPES[shape].0) {
        (p.gaze[0], p.gaze[1]) = (p.gaze[0] * 0.45, p.gaze[1] * 0.45)
    }
    p
}

/// Where a pose puts the body, kept inside the picture.
struct Body {
    at: [f32; 2],
    scale: [f32; 2],
    roll: f32,
}

fn body(shape: usize, p: &Pose) -> Body {
    const LIMIT: f32 = VIEW / 2.0 - 0.065;
    let (sin, cos) = p.turn.to_radians().sin_cos();
    let bounds = |width: f32| {
        let scale = [p.scale * width, p.scale / width];
        let (mut left, mut right, mut low, mut high, mut foot) = (0f32, 0f32, 0f32, 0f32, 0f32);
        for (r, [dx, dy]) in OUTLINES[shape][0].iter().zip(AROUND.iter()) {
            let (x, y) = (r * dx * scale[0], r * dy * scale[1]);
            let (px, py) = (x * cos - y * sin, x * sin + y * cos);
            (left, right, low, high, foot) = (left.min(px), right.max(px), low.min(py), high.max(py), foot.max(r * dy))
        }
        (left, right, low, high, p.y + (foot - high) * p.ground, scale)
    };
    let (left, right, low, high, lift, scale) = bounds(1.0 + p.squash);
    Body { at: [p.x.clamp(-LIMIT - left, LIMIT - right), lift.clamp(-LIMIT - low, LIMIT - high)], scale, roll: p.turn.to_radians() }
}

type Matrix = [f32; 4];

fn times_matrix([a, b, c, d]: Matrix, [e, f, g, h]: Matrix) -> Matrix {
    [a * e + c * f, b * e + d * f, a * g + c * h, b * g + d * h]
}

fn inverse([a, b, c, d]: Matrix) -> Matrix {
    let det = a * d - b * c;
    let det = if det.abs() < 1e-6 { 1e-6 } else { det };
    [d / det, -b / det, -c / det, a / det]
}

/// The two eyes on the body: their middles, and what each does to an eye that faces ahead.
struct Eyes {
    at: [[f32; 2]; 2],
    matrix: [Matrix; 2],
    size: [f32; 2],
}

fn eyes(shape: usize, p: &Pose, size: f32) -> Eyes {
    // Small faces have larger eyes, and thicker ones.
    let weight = 1.0 / (1.0 + (size / 80.0).powf(2.2));
    let [w, h] = if is_mochi(shape) { [p.eye[0] * DOT[0] / REST.eye[0], p.eye[1] * DOT[1] / REST.eye[1]] } else { p.eye };
    let stroke = w.min(h);
    let extra = stroke * weight * 0.24 * (1.0 - ease(stroke, 0.185, 0.4));
    let across = 1.0 - ease(w - h, 0.0, 0.5);
    let wide = w * (1.0 + weight * 0.24 * across) + extra * across;
    let tall = h * (1.0 + weight * 0.24) + extra;
    let gap = p.gap + 0.6 * (wide - w);

    let [yaw, pitch, roll] = p.gaze.map(|angle| angle.to_radians().sin_cos());
    let ((sy, cy), (sp, cp), (sr, cr)) = (yaw, pitch, roll);
    let (right_x, right_y) = (cy * cr + sy * sp * sr, cp * sr);
    let (down_x, down_y) = ((sy * sp * cr - cy * sr) * 0.68, 0.68 * cp * cr + 0.32);
    // An eye's outline: a bar with round ends.
    let (r, half) = (wide.min(tall) / 2.0, (wide - tall).abs() / 2.0);
    let outline: [[f32; 2]; 32] = std::array::from_fn(|n| {
        let [x, y] = AROUND[n * 4].map(|v| v * r);
        if tall > wide { [x, y + half.copysign(y)] } else { [x + half.copysign(x), y] }
    });
    let mut inner = [0f32; 2];
    let matrix = std::array::from_fn(|n| {
        let side = [-1.0, 1.0][n];
        let a = 0.68 * (right_x * 0.964 - side * sy * cp * 0.265) + 0.32 * 0.964;
        let b = 0.68 * (right_y * 0.964 + side * sp * 0.265);
        inner[n] = outline.iter().map(|[x, y]| -side * (a * x + down_x * y)).fold(f32::MIN, f32::max);
        [a, b, down_x, down_y]
    });
    let apart = (right_x * gap).max(inner[0] + inner[1] + 0.18) / 2.0;
    let [rest, travel_x, travel_y] = place(shape);
    let (dx, dy) = (sy * cp * travel_x, rest - sp * travel_y);
    let at = [-1.0, 1.0].map(|side| [dx + side * apart, dy + side * gap * right_y / 2.0]);

    // Draw them in until they are inside the body.
    let [radii, safe] = &OUTLINES[shape];
    let mut fit = 1f32;
    for (n, [a, b, c, d]) in matrix.iter().enumerate() {
        for [x, y] in &outline {
            let (x, y) = (at[n][0] + a * x + c * y, at[n][1] + b * x + d * y);
            let place = (y.atan2(x) / TAU).rem_euclid(1.0) * RAYS as f32;
            let (ray, part) = (place as usize % RAYS, place.fract());
            let limit = |rays: &[f32; RAYS]| lerp(rays[ray], rays[(ray + 1) % RAYS], part);
            fit = fit.min(limit(safe).min(limit(radii)).max(0.05) / x.hypot(y).max(1e-6))
        }
    }
    Eyes { at: at.map(|v| v.map(|v| v * fit)), matrix: matrix.map(|m: Matrix| m.map(|v| v * fit)), size: [wide, tall] }
}

/// The eyes in the sheets.
fn in_sheet(shape: usize) -> Eyes {
    if is_mochi(shape) {
        let [y, ..] = place(shape);
        return Eyes { at: [[-ASIDE, y], [ASIDE, y]], matrix: [[1.0, 0.0, 0.0, 1.0]; 2], size: DOT };
    }
    eyes(shape, &REST, DRAWN)
}

/// What the shader needs for one frame: the way back from the picture to the body, the body's
/// place and that of a mochi's smile, the way back from each eye to the drawn one, and the eyes' middles.
fn frame(shape: usize, p: &Pose, size: f32) -> [[f32; 4]; 5] {
    let body = body(shape, p);
    let (sin, cos) = body.roll.sin_cos();
    let [sx, sy] = body.scale;
    let (now, drawn) = (eyes(shape, p, size * (sx * sy).sqrt()), in_sheet(shape));
    let back = |n: usize| {
        let fill = |e: &Eyes| {
            let ([a, b, c, d], [w, h]) = (e.matrix[n], e.size);
            [a * w, b * w, c * h, d * h]
        };
        times_matrix(fill(&drawn), inverse(fill(&now)))
    };
    let [[lx, ly], [rx, ry]] = now.at;
    // Bloub's have none, so theirs is out of sight.
    let smile = if is_mochi(shape) { [(lx + rx) / 2.0, (ly + ry) / 2.0 + SMILE] } else { [9.0; 2] };
    [[cos / sx, -sin / sy, sin / sx, cos / sy], [body.at[0], body.at[1], smile[0], smile[1]], back(0), back(1), [lx, ly, rx, ry]]
}

/// Puts the drawn eyes on the body without them, each where the pose has it.
static DRAW: LazyLock<ShaderSpec> = LazyLock::new(|| {
    ShaderSpec::new(
        r#"
const VIEW: f32 = 3.05;

fn cell(at: vec2<f32>) -> vec2<f32> {
    return clamp(at / VIEW + 0.5, vec2<f32>(0.0), vec2<f32>(1.0));
}

// How much of a point is the drawn eye's, or its glow's.
fn part(from_middle: vec2<f32>, straight: vec4<f32>) -> f32 {
    let size = u_rune.params[0].xy;
    let p = mat2x2<f32>(straight.xy, straight.zw) * from_middle;
    let bar = vec2<f32>(p.x, p.y - clamp(p.y, -(size.y - size.x) / 2.0, (size.y - size.x) / 2.0));
    let out = length(bar) - size.x / 2.0;
    return 1.0 - smoothstep(u_rune.params[0].z, u_rune.params[0].w, out);
}

fn face(uv: vec2<f32>) -> vec4<f32> {
    let p = (uv - 0.5) * VIEW - u_rune.params[5].xy;
    let back = u_rune.params[4];
    let at = mat2x2<f32>(back.xy, back.zw) * p;
    if (max(abs(at.x), abs(at.y)) > VIEW / 2.0) {
        return vec4<f32>(0.0);
    }
    var color = rune_tex0(cell(at));
    let drawn = u_rune.params[1];
    let now = u_rune.params[8];
    let left = mat2x2<f32>(u_rune.params[6].xy, u_rune.params[6].zw) * (at - now.xy);
    let right = mat2x2<f32>(u_rune.params[7].xy, u_rune.params[7].zw) * (at - now.zw);
    let whole = color.a;
    color = mix(color, rune_tex1(cell(drawn.xy + left)) * whole, part(left, u_rune.params[2]));
    color = mix(color, rune_tex1(cell(drawn.zw + right)) * whole, part(right, u_rune.params[3]));
    let from_smile = at - u_rune.params[5].zw;
    let edge = max(abs(from_smile.x) - 0.11, abs(from_smile.y) - 0.05);
    let smile = (drawn.xy + drawn.zw) / 2.0 + vec2<f32>(0.0, 0.1) + from_smile;
    return mix(color, rune_tex1(cell(smile)) * whole, 1.0 - smoothstep(0.005, 0.025, edge));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let px = 0.25 / max(u_rune.pixel_size, vec2<f32>(1.0));
    return (face(in.uv + px) + face(in.uv - px) + face(in.uv + vec2<f32>(px.x, -px.y)) + face(in.uv + vec2<f32>(-px.x, px.y))) / 4.0;
}
"#,
    )
});

/// How long the eyes stay on the pointer after it stops, and on the message box after a key.
const WATCH: f64 = 2.5;
const READ: f64 = 1.2;
/// How long a glance up lasts, and how long passes before the next.
const PERK: [f64; 2] = [0.6, 1.5];
const NOD: f64 = 0.5;

/// Where a face looks to see a point, right and up, each from -1 to 1. Near the face it looks
/// ahead, and it gets no farther aside once the point is 240 away.
fn toward([x, y, w, h]: [f32; 4], [px, py]: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (px - x - w / 2.0, py - y - h / 2.0);
    let far = dx.hypot(dy);
    if far <= 4.0 {
        return [0.0; 2];
    }
    let part = (far / 240.0).min(1.0);
    let much = 0.75 * part * (2.0 - part);
    [dx / far * much, -dy / far * much]
}

/// What takes a face's eyes off its loop: where they are, how much they are held there, how wide
/// they are, and when the face last nodded.
#[derive(Clone, Copy)]
struct Watching {
    at: [f32; 2],
    hold: f32,
    wide: f32,
    nod: f64,
}

impl Default for Watching {
    fn default() -> Self {
        Self { at: [0.0; 2], hold: 0.0, wide: 0.0, nod: f64::NEG_INFINITY }
    }
}

impl Watching {
    /// Goes a part of the way to where it should be, the same in a second at any frame rate.
    fn step(&mut self, to: Option<[f32; 2]>, wide: bool, seconds: f32) {
        let part = 1.0 - 0.86f32.powf(seconds * 60.0);
        let near = |from: f32, to: f32| if (to - from).abs() < 0.001 { to } else { lerp(from, to, part) };
        if let Some(to) = to {
            // The eyes come from the loop, not from where they last looked.
            self.at = if self.hold == 0.0 { to } else { [near(self.at[0], to[0]), near(self.at[1], to[1])] }
        }
        self.hold = near(self.hold, if to.is_some() { 1.0 } else { 0.0 });
        self.wide = near(self.wide, if wide { 1.0 } else { 0.0 })
    }

    fn show(&self, shape: usize, p: &mut Pose, now: f64) {
        let [x, y] = self.at;
        // The eyes sit on a body that leans, so the way there is turned back by as much.
        let (sin, cos) = p.turn.to_radians().sin_cos();
        let (right, down) = (x * cos - y * sin, -x * sin - y * cos);
        // A ball turns less than the others, and a triangle has little room for its eyes.
        let ([yaw, pitch], [far, high]) = match SHAPES.get(shape).map_or("mochi", |shape| shape.0) {
            "circle" => ([18.0, 14.0], [0.03, 0.024]),
            "triangle" => ([14.3, 10.45], [0.07, 0.055]),
            _ => ([26.0, 19.0], [0.07, 0.055]),
        };
        p.aim(yaw * right, -pitch * down, 0.0, self.hold);
        (p.x, p.y) = (p.x + far * x * self.hold, p.y - high * y * self.hold);
        p.eye = [p.eye[0] * (1.0 + 0.6 * self.wide), p.eye[1] * (1.0 + 0.5 * self.wide)];
        let nod = ((now - self.nod) / NOD) as f32;
        if (0.0..1.0).contains(&nod) {
            p.gaze[1] -= 16.0 * (nod * TAU / 2.0).sin().powi(2)
        }
    }
}

/// What a face did before its mood changed.
#[derive(Clone, Copy)]
enum Before {
    Loop(Mood, f64),
    Pose(Pose),
}

/// One face on screen.
struct Face {
    shape: usize,
    size: f32,
    mood: Mood,
    since: f64,
    before: Option<Before>,
    offset: f32,
    /// Where it is in the window, if it can watch something there.
    place: Option<[f32; 4]>,
    watching: Watching,
    live: [Live<[f32; 4]>; 5],
}

impl Face {
    fn pose(&self, now: f64) -> Pose {
        let arriving = pose(self.mood, now - self.since, self.offset);
        let gone = ((now - self.since) / times(self.mood).1) as f32;
        let leaving = match self.before {
            Some(Before::Loop(mood, since)) if gone < 1.0 => pose(mood, now - since, self.offset),
            Some(Before::Pose(pose)) if gone < 1.0 => pose,
            _ => return arriving,
        };
        leaving.blend(arriving, ease(gone, 0.0, 1.0))
    }

    /// Goes over to another mood from wherever the face is.
    fn turn(&mut self, mood: Mood, now: f64) {
        if mood == self.mood {
            return;
        }
        let settled = self.before.is_none() || now - self.since >= times(self.mood).1;
        self.before = Some(if settled { Before::Loop(self.mood, self.since) } else { Before::Pose(self.pose(now)) });
        (self.mood, self.since) = (mood, now)
    }

    fn show(&self, now: f64) {
        let mut pose = suited(self.shape, self.pose(now));
        self.watching.show(self.shape, &mut pose, now);
        for (live, value) in self.live.iter().zip(frame(self.shape, &pose, self.size)) {
            live.set(value);
        }
    }
}

/// Every moving face, by whose it is and its size.
#[derive(Default)]
pub struct Faces {
    all: RefCell<HashMap<(String, u32), Face>>,
    now: Cell<f64>,
    /// The pointer, and the middle of what is being typed, each with when it last changed.
    pointer: Cell<Option<([f32; 2], f64)>>,
    typing: Cell<Option<([f32; 2], f64)>>,
    perked: Cell<Option<f64>>,
    /// The bot whose chat is open, and the one under the pointer.
    open: RefCell<Option<String>>,
    under: RefCell<Option<String>>,
    /// Whether the pointer is over the list of bots.
    listed: Cell<bool>,
    /// Whether the Mac asks for less motion.
    pub still: Cell<bool>,
}

impl Faces {
    /// Moves every face to where it is at `now`.
    pub fn step(&self, now: f64) {
        let seconds = (now - self.now.replace(now)).clamp(0.0, 0.1) as f32;
        if self.still.get() {
            return;
        }
        let (open, under) = (self.open.borrow(), self.under.borrow());
        let lately = |what: Option<([f32; 2], f64)>, long: f64| what.filter(|(_, at)| now - at < long).map(|(at, _)| at);
        let (pointer, typing) = (lately(self.pointer.get(), WATCH), lately(self.typing.get(), READ));
        let perked = self.perked.get().is_some_and(|at| now - at < PERK[0]);
        // One bot at a time has its eyes on something: the open one on what is typed, or else the
        // one under the pointer. The open one follows the pointer only away from the list.
        let away = under.is_none() && !self.listed.get();
        for ((who, _), face) in self.all.borrow_mut().iter_mut() {
            let (open, under) = (open.as_ref() == Some(who), under.as_ref() == Some(who));
            // A bot at work has its eyes on that.
            let free = matches!(face.mood, Mood::Idle | Mood::Listen) && face.place.is_some();
            let place = face.place.unwrap_or_default();
            let read = typing.filter(|_| open).map(|at| {
                let [x, _] = toward(place, at);
                [x.abs().max(0.5).copysign(x), -0.2]
            });
            let follows = typing.is_none() && (under || open && away);
            let to = read.or_else(|| pointer.filter(|_| follows).map(|at| toward(place, at)));
            face.watching.step(to.filter(|_| free), free && (under || open && perked), seconds);
            face.show(now)
        }
    }

    /// The pointer moved, over the list of bots or elsewhere, or left the window.
    pub fn point(&self, at: Option<[f32; 2]>, listed: bool) {
        self.pointer.set(at.map(|at| (at, self.now.get())));
        self.listed.set(listed);
        if !listed {
            // A row that went away under the pointer never says that the pointer left it.
            *self.under.borrow_mut() = None
        }
    }

    /// The pointer came onto a bot in the list, or left it.
    pub fn hover(&self, who: &str, on: bool) {
        let mut under = self.under.borrow_mut();
        if on {
            *under = Some(who.to_owned())
        } else if under.as_deref() == Some(who) {
            *under = None
        }
    }

    /// Something was typed in a box at this place. The open bot looks at where its words start.
    pub fn read(&self, [x, y, w, h]: [f32; 4]) {
        self.typing.set(Some(([x + w * 0.3, y + h / 2.0], self.now.get())))
    }

    /// The pointer came to the message box, and the open bot looks up.
    pub fn perk(&self) {
        let now = self.now.get();
        if self.perked.get().is_none_or(|at| now - at >= PERK[1]) {
            self.perked.set(Some(now))
        }
    }

    /// Nods to a message.
    pub fn nod(&self, who: &str) {
        let now = self.now.get();
        self.all.borrow_mut().iter_mut().filter(|((id, _), _)| id == who).for_each(|(_, face)| face.watching.nod = now)
    }

    pub fn open(&self, who: Option<&str>) {
        if self.open.borrow().as_deref() != who {
            *self.open.borrow_mut() = who.map(str::to_owned)
        }
    }

    /// The faces that may have something to watch: whose they are, and their size.
    pub fn watchers(&self) -> Vec<(String, f32)> {
        let (open, under) = (self.open.borrow(), self.under.borrow());
        let mine = |who: &String| open.as_ref() == Some(who) || under.as_ref() == Some(who);
        self.all.borrow().iter().filter(|((who, _), _)| mine(who)).map(|((who, _), face)| (who.clone(), face.size)).collect()
    }

    /// How much the eyes of a bot are held on something, at the most.
    #[cfg(test)]
    pub fn held(&self, who: &str) -> f32 {
        self.all.borrow().iter().filter(|((id, _), _)| id == who).map(|(_, face)| face.watching.hold).fold(0.0, f32::max)
    }

    /// Where a face is in the window, or that it isn't there.
    pub fn place(&self, who: &str, size: f32, at: Option<[f32; 4]>) {
        if let Some(face) = self.all.borrow_mut().get_mut(&(who.to_owned(), size.to_bits())) {
            face.place = at
        }
    }

    /// The face of `who`, moving as its mood has it.
    pub fn draw(&self, who: &str, look: Look, size: f32, mood: Mood, dark: bool) -> El {
        if self.still.get() {
            return still(look, size, dark, Still::Home);
        }
        let now = self.now.get();
        let mut all = self.all.borrow_mut();
        let face = all.entry((who.to_owned(), size.to_bits())).or_insert_with(|| {
            // Bots start at different places in the loop, so they don't breathe and blink together.
            let hash = who.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into()));
            let part = f64::from(hash % 97) / 97.0;
            let live = std::array::from_fn(|_| Live::new([0.0; 4]));
            Face { shape: look.form(), size, mood, since: -part * times(mood).0, before: None, offset: part as f32 * 0.9, place: None, watching: Default::default(), live }
        });
        face.shape = look.form();
        face.turn(mood, now);
        face.show(now);

        let set = face.live.iter().fold(drawn(look), |set, live| set.live_vec4(live));
        look.draw_with(size, dark, shader(look, size, dark, set).with_clock())
    }
}

/// A face that doesn't move.
pub fn still(look: Look, size: f32, dark: bool, how: Still) -> El {
    let pose = match how {
        Still::Home => HOME,
        Still::Front => FRONT,
        Still::Asleep => ASLEEP,
    };
    // `suited` takes a mochi's lean from the usual one.
    let pose = if look.is_mochi() { Pose { turn: HOME.turn, ..pose } } else { pose };
    let set = frame(look.form(), &suited(look.form(), pose), size).into_iter().fold(drawn(look), |set, value| set.vec4(value));
    look.draw_with(size, dark, shader(look, size, dark, set))
}

/// What the shader needs to know about the picture with eyes.
fn drawn(look: Look) -> ShaderUniforms {
    let drawn = in_sheet(look.form());
    let ([[lx, ly], [rx, ry]], [w, h]) = (drawn.at, drawn.size);
    // How far around an eye its own light or shadow goes, and where the body's begins.
    let (near, far) = if look.is_mochi() { (0.01, 0.03) } else if look.style == 3 { (0.05, 0.13) } else { (0.03, 0.07) };
    ShaderUniforms::new().vec4([w, h, near, far]).vec4([lx, ly, rx, ry]).vec4(inverse(drawn.matrix[0])).vec4(inverse(drawn.matrix[1]))
}

fn shader(look: Look, size: f32, dark: bool, set: ShaderUniforms) -> ElementShader {
    let [body, eyes] = look.pictures(size, dark);
    ElementShader::new(&*DRAW).texture(&body).texture(&eyes).uniforms(set)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avatar::MOCHI;

    const FORMS: usize = 2 * SHAPES.len();

    const MOODS: [Mood; 5] = [Mood::Idle, Mood::Think, Mood::Work, Mood::Listen, Mood::Speak];

    fn far(a: &[[f32; 4]; 5], b: &[[f32; 4]; 5]) -> f32 {
        // The body's place and the eyes' middles, which is what the user sees move.
        [1, 4].iter().flat_map(|n| (0..4).map(move |i| (a[*n][i] - b[*n][i]).abs())).fold(0.0, f32::max)
    }

    #[test]
    fn every_loop_is_smooth() {
        for mood in MOODS {
            let (period, _) = times(mood);
            for shape in 0..FORMS {
                let at = |n: u32| frame(shape, &suited(shape, pose(mood, f64::from(n) / 60.0, 0.4)), 35.0);
                for n in 0..(period * 60.0) as u32 + 2 {
                    let step = far(&at(n), &at(n + 1));
                    assert!(step.is_finite() && step < 0.09, "{mood:?} {} jumps {step} at frame {n}", shape);
                }
            }
        }
    }

    #[test]
    fn a_new_mood_blends_in() {
        let mut face = Face { shape: 0, size: 35.0, mood: Mood::Idle, since: -2.0, before: None, offset: 0.0, place: None, watching: Default::default(), live: std::array::from_fn(|_| Live::new([0.0; 4])) };
        let mut last = frame(0, &face.pose(0.0), 35.0);
        for n in 0..240 {
            let now = f64::from(n) / 60.0;
            // The second change comes while the first is still blending.
            match n {
                20 => face.turn(Mood::Think, now),
                28 => face.turn(Mood::Work, now),
                120 => face.turn(Mood::Idle, now),
                _ => {}
            }
            let next = frame(0, &face.pose(now), 35.0);
            assert!(far(&last, &next) < 0.09, "jumps {} at {n}", far(&last, &next));
            last = next
        }
    }

    /// How far right and up of its body's middle a face's eyes are.
    fn seen(face: &Face) -> [f32; 2] {
        let [back, _, _, _, [lx, ly, rx, ry]] = std::array::from_fn(|n| face.live[n].get());
        let [a, b, c, d] = inverse(back);
        let (x, y) = ((lx + rx) / 2.0, (ly + ry) / 2.0);
        [a * x + c * y, -(b * x + d * y)]
    }

    #[test]
    fn one_bot_at_a_time_watches_the_pointer() {
        for shape in 0..FORMS {
            let faces = Faces::default();
            let look = if is_mochi(shape) { Look { style: MOCHI, shape: shape - SHAPES.len(), color: 1 } } else { Look { style: 0, shape, color: 1 } };
            for who in ["open", "under", "other"] {
                faces.draw(who, look, 38.0, Mood::Idle, false);
                faces.place(who, 38.0, Some([100.0, 100.0, 38.0, 38.0]))
            }
            faces.open(Some("open"));
            let eyes = |who: &str| seen(&faces.all.borrow()[&(who.to_owned(), 38f32.to_bits())]);
            let mut now = 0.0;
            // The open one follows elsewhere, and in the list only the one under the pointer does.
            for (listed, one) in [(false, "open"), (true, "under"), (false, "open")] {
                let mut look_at = |at: [f32; 2]| {
                    faces.point(Some(at), listed);
                    faces.hover("under", listed);
                    for _ in 0..60 {
                        let before = eyes(one);
                        now += 1.0 / 60.0;
                        faces.step(now);
                        let after = eyes(one);
                        assert!((after[0] - before[0]).hypot(after[1] - before[1]) < 0.2, "{} jumps", shape)
                    }
                    for who in ["open", "under", "other"] {
                        assert_eq!(faces.held(who), if who == one { 1.0 } else { 0.0 }, "{who} when {one} should")
                    }
                    eyes(one)
                };
                let (right, left) = (look_at([700.0, 119.0]), look_at([-500.0, 119.0]));
                let (up, down) = (look_at([119.0, -500.0]), look_at([119.0, 700.0]));
                assert!(right[0] > left[0] + 0.12, "{} {right:?} {left:?}", shape);
                assert!(up[1] > down[1] + 0.08, "{} {up:?} {down:?}", shape)
            }
            // Between two rows no bot does.
            faces.point(Some([700.0, 119.0]), true);
            (0..60).for_each(|n| faces.step(now + f64::from(n) / 60.0));
            assert!(["open", "under", "other"].iter().all(|who| faces.held(who) == 0.0))
        }
    }

    #[test]
    fn eyes_go_back_to_their_loop() {
        let faces = Faces::default();
        faces.draw("a", Look { style: 0, shape: 0, color: 1 }, 38.0, Mood::Idle, false);
        faces.place("a", 38.0, Some([0.0, 0.0, 38.0, 38.0]));
        faces.open(Some("a"));
        let hold = || faces.all.borrow().values().next().unwrap().watching.hold;
        let run = |from: f64, to: f64| (0..((to - from) * 60.0) as u32).for_each(|n| faces.step(from + f64::from(n) / 60.0));
        faces.point(Some([400.0, 0.0]), false);
        run(0.0, 1.0);
        assert_eq!(hold(), 1.0);
        run(1.0, 4.5);
        assert_eq!(hold(), 0.0);
        // Typing takes them from the pointer, and leaving the window lets them go.
        faces.point(Some([400.0, 0.0]), false);
        faces.read([-300.0, 500.0, 100.0, 20.0]);
        run(4.5, 5.4);
        assert!(faces.all.borrow().values().next().unwrap().watching.at[0] <= -0.5);
        run(5.4, 6.5);
        assert!(faces.all.borrow().values().next().unwrap().watching.at[0] > 0.5);
        faces.point(None, false);
        run(6.5, 7.5);
        assert_eq!(hold(), 0.0);
        // A bot at work keeps its eyes on that.
        faces.draw("a", Look { style: 0, shape: 0, color: 1 }, 38.0, Mood::Work, false);
        faces.point(Some([400.0, 0.0]), false);
        run(7.5, 8.5);
        assert_eq!(hold(), 0.0)
    }

    #[test]
    fn at_rest_a_face_is_the_drawn_one() {
        for shape in 0..SHAPES.len() {
            let [back, place, left, right, _] = frame(shape, &REST, DRAWN);
            for (found, wanted) in back.iter().chain(&left).chain(&right).zip([1.0, 0.0, 0.0, 1.0].iter().cycle()) {
                assert!((found - wanted).abs() < 1e-4, "{shape}: {found} for {wanted}")
            }
            assert!(place[..2].iter().all(|v| v.abs() < 1e-4))
        }
    }

    #[test]
    fn eyes_stay_on_the_body() {
        for mood in MOODS {
            for shape in 0..FORMS {
                for n in 0..80 {
                    let eyes = eyes(shape, &suited(shape, pose(mood, f64::from(n) / 10.0, 0.0)), 20.0);
                    for [x, y] in eyes.at {
                        let ray = ((y.atan2(x) / TAU).rem_euclid(1.0) * RAYS as f32) as usize % RAYS;
                        assert!(x.hypot(y) < OUTLINES[shape][0][ray], "{mood:?} {}", shape)
                    }
                }
            }
        }
    }
}
