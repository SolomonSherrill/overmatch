//! Level backdrops: animated pixel scenes behind the world, ported from the design canvas, where
//! each is a 240 x 150 picture. Visual only: drawing them reads nothing from the sim and writes
//! nothing to it.
//!
//! A scene is built once into shapes in paint order, each with a colour, an opacity and, if it
//! moves, its animations. Every animation steps (like CSS `steps()`) and moves whole pixels, and
//! each layer keeps its own pace. A frame is drawn on the CPU only when some step has changed, and
//! shown as one sprite behind the world with every backdrop pixel a whole number of screen pixels
//! and the horizon on the range's floor. Fire, flares and tracers glow; nothing else reaches the
//! bloom threshold.

use overmatch_core::tank::{Behind, RunningGear};
use serde::Deserialize;

/// The picture's size, backdrop pixels.
pub const W: usize = 240;
pub const H: usize = 150;
/// The first row of the ground: it lies on the range's floor.
pub const HORIZON: usize = 115;
/// How much brighter than its colour what glows is drawn at full strength (so that bloom takes
/// the brightest of a flicker).
const GLOW: f32 = 3.0;

/// One scene's colours (sRGB, as on the design canvas).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SceneDef {
    pub id: String,
    pub name: String,
    /// Eight steps of sky, top down; a step between each two is mixed in.
    pub sky: Vec<String>,
    pub cloud: String,
    pub cloud2: String,
    pub mountain: String,
    pub hill: String,
    pub ground: String,
    pub ground_top: String,
    pub grass: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    scenes: Vec<SceneDef>,
}

pub const EMBEDDED: &str = include_str!("../../../assets/data/backdrops.ron");

/// The scenes there are, in the order of the file.
pub fn scenes() -> &'static [SceneDef] {
    static SCENES: std::sync::OnceLock<Vec<SceneDef>> = std::sync::OnceLock::new();
    SCENES.get_or_init(|| {
        let scenes = ron::from_str::<File>(EMBEDDED)
            .expect("embedded backdrops.ron must parse")
            .scenes;
        for s in &scenes {
            assert!(
                s.sky.len() == 8,
                "backdrops.ron: {} needs 8 sky colours",
                s.id
            );
        }
        scenes
    })
}

/// "#RRGGBB" as sRGB components.
pub fn hex(s: &str) -> [f32; 3] {
    let v = |i: usize| u8::from_str_radix(s.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0);
    [v(1), v(3), v(5)].map(|c| c as f32 / 255.0)
}

/// sRGB to linear, the way the palette does it (by table: a frame has 36 000 pixels).
fn lin(c: [f32; 3], table: &[f32]) -> [f32; 3] {
    let n = (table.len() - 1) as f32;
    c.map(|v| table[(v.clamp(0.0, 1.0) * n).round() as usize])
}

fn lin_table() -> Vec<f32> {
    (0..=1023).map(|i| (i as f32 / 1023.0).powf(2.2)).collect()
}

/// Halfway (or `f` of the way) from one colour to another, rounded to bytes as the canvas does.
fn mix(a: [f32; 3], b: [f32; 3], f: f32) -> [f32; 3] {
    let byte = |v: f32| (v * 255.0).round();
    [0, 1, 2].map(|i| (byte(a[i]) + (byte(b[i]) - byte(a[i])) * f).round_ties_up() / 255.0)
}

trait RoundUp {
    fn round_ties_up(self) -> f32;
}

impl RoundUp for f32 {
    /// As JavaScript's Math.round: halves go up.
    fn round_ties_up(self) -> f32 {
        (self + 0.5).floor()
    }
}

/// The canvas's random numbers: the same sequence, so that the scenes come out the same.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = (self.0 * 9301 + 49297) % 233280;
        self.0 as f64 / 233280.0
    }
    /// floor(next() * n)
    fn below(&mut self, n: i32) -> i32 {
        (self.next() * n as f64).floor() as i32
    }
}

/// How a value goes through one cycle: (share of the cycle, value) stops.
type Stops = &'static [(f32, f32)];

/// One animation as the canvas has it: what it moves, how many steps between stops, how long a
/// cycle is and how far into it it starts.
#[derive(Clone, Copy, Debug)]
struct Keys {
    x: Stops,
    y: Stops,
    opacity: Stops,
    /// 0: smooth (used only where a value jumps anyway).
    steps: u32,
    dur: f32,
}

#[derive(Clone, Copy, Debug)]
struct Anim {
    keys: Keys,
    dur: f32,
    delay: f32,
    /// On the shape itself its opacity replaces the shape's; on a group it multiplies.
    own: bool,
}

const NONE: Stops = &[];

macro_rules! keys {
    ($name:ident, x: $x:expr, y: $y:expr, o: $o:expr, steps: $s:expr, dur: $d:expr) => {
        const $name: Keys = Keys {
            x: $x,
            y: $y,
            opacity: $o,
            steps: $s,
            dur: $d,
        };
    };
}

keys!(FAR, x: &[(0.0, 0.0), (1.0, -240.0)], y: NONE, o: NONE, steps: 240, dur: 240.0);
keys!(NEAR, x: &[(0.0, 0.0), (1.0, -240.0)], y: NONE, o: NONE, steps: 240, dur: 90.0);
keys!(RISE, x: NONE, y: &[(0.0, 0.0), (1.0, -30.0)], o: &[(0.0, 0.55), (1.0, 0.0)], steps: 30, dur: 7.0);
keys!(FALL, x: &[(0.0, 0.0), (1.0, -10.0)], y: &[(0.0, 0.0), (1.0, 40.0)], o: NONE, steps: 8, dur: 0.8);
keys!(FALL2, x: &[(0.0, 0.0), (1.0, -8.0)], y: &[(0.0, 0.0), (1.0, 56.0)], o: NONE, steps: 14, dur: 1.7);
keys!(FALL3, x: &[(0.0, 0.0), (1.0, -16.0)], y: &[(0.0, 0.0), (1.0, 64.0)], o: NONE, steps: 8, dur: 0.55);
keys!(SNOW, x: &[(0.0, 0.0), (1.0, -12.0)], y: &[(0.0, 0.0), (1.0, 48.0)], o: NONE, steps: 48, dur: 10.0);
keys!(SNOW2, x: &[(0.0, 0.0), (1.0, -8.0)], y: &[(0.0, 0.0), (1.0, 64.0)], o: NONE, steps: 64, dur: 19.0);
keys!(SNOW3, x: &[(0.0, 0.0), (1.0, -20.0)], y: &[(0.0, 0.0), (1.0, 80.0)], o: NONE, steps: 40, dur: 6.5);
keys!(SWAY_A, x: NONE, y: NONE, o: &[(0.0, 1.0), (0.499, 1.0), (0.5, 0.0), (1.0, 0.0)], steps: 0, dur: 1.6);
keys!(SWAY_B, x: NONE, y: NONE, o: &[(0.0, 0.0), (0.499, 0.0), (0.5, 1.0), (1.0, 1.0)], steps: 0, dur: 1.6);
keys!(FLICKER, x: NONE, y: NONE, o: &[(0.0, 0.5), (0.25, 0.8), (0.5, 0.55), (0.75, 0.9), (1.0, 0.5)], steps: 4, dur: 0.9);
const SWAY_X: Stops = &[
    (0.0, 0.0),
    (0.25, 3.0),
    (0.5, 0.0),
    (0.75, -3.0),
    (1.0, 0.0),
];
keys!(SWAY1, x: SWAY_X, y: NONE, o: NONE, steps: 12, dur: 7.0);
keys!(SWAY2, x: SWAY_X, y: NONE, o: NONE, steps: 12, dur: 4.3);
keys!(SWAY3, x: SWAY_X, y: NONE, o: NONE, steps: 8, dur: 2.9);
keys!(TWINKLE, x: NONE, y: NONE, o: &[(0.0, 0.9), (0.4, 0.25), (0.6, 0.6), (1.0, 0.9)], steps: 6, dur: 3.0);
keys!(FLARE, x: &[(0.0, 0.0), (1.0, 6.0)], y: &[(0.0, 0.0), (1.0, 78.0)], o: &[(0.0, 0.0), (0.04, 1.0), (0.92, 1.0), (1.0, 0.0)], steps: 78, dur: 26.0);
keys!(TRACER,
    x: &[(0.0, 0.0), (0.07, -150.0), (1.0, -150.0)],
    y: &[(0.0, 0.0), (0.07, -14.0), (1.0, -14.0)],
    o: &[(0.0, 0.0), (0.01, 1.0), (0.07, 1.0), (0.075, 0.0), (1.0, 0.0)],
    steps: 40, dur: 9.0);
keys!(SHIMMER, x: &[(0.0, 0.0), (0.25, 1.0), (0.75, -1.0), (1.0, 0.0)], y: NONE, o: NONE, steps: 4, dur: 1.1);
keys!(BLOW, x: &[(0.0, 0.0), (1.0, -60.0)], y: &[(0.0, 0.0), (1.0, 6.0)], o: NONE, steps: 20, dur: 1.4);
keys!(EMBER, x: &[(0.0, 0.0), (1.0, -6.0)], y: &[(0.0, 0.0), (1.0, -40.0)], o: &[(0.0, 0.9), (1.0, 0.0)], steps: 20, dur: 5.0);
keys!(BIRD, x: &[(0.0, 0.0), (1.0, -300.0)], y: &[(0.0, 0.0), (1.0, -10.0)], o: NONE, steps: 300, dur: 40.0);
keys!(FLAP_A, x: NONE, y: NONE, o: &[(0.0, 1.0), (0.499, 1.0), (0.5, 0.0), (1.0, 0.0)], steps: 0, dur: 0.5);
keys!(FLAP_B, x: NONE, y: NONE, o: &[(0.0, 0.0), (0.499, 0.0), (0.5, 1.0), (1.0, 1.0)], steps: 0, dur: 0.5);
keys!(FLASH, x: NONE, y: NONE, o: &[(0.0, 0.0), (0.01, 1.0), (0.03, 0.5), (0.05, 0.0), (1.0, 0.0)], steps: 1, dur: 7.0);
keys!(PUFF, x: NONE, y: &[(0.0, 0.0), (0.04, 0.0), (0.55, -14.0), (1.0, -14.0)], o: &[(0.0, 0.0), (0.04, 0.0), (0.06, 0.55), (0.55, 0.0), (1.0, 0.0)], steps: 28, dur: 7.0);

/// A value at share `p` of the cycle, stepped.
fn sample(stops: Stops, p: f32, steps: u32) -> Option<f32> {
    let n = stops.len();
    if n == 0 {
        return None;
    }
    let k = stops.iter().rposition(|s| s.0 <= p).unwrap_or(0).min(n - 2);
    let (a, b) = (stops[k], stops[k + 1]);
    let mut f = ((p - a.0) / (b.0 - a.0).max(1e-6)).clamp(0.0, 1.0);
    if steps > 0 {
        f = (f * steps as f32).floor() / steps as f32;
    }
    Some(a.1 + (b.1 - a.1) * f)
}

impl Anim {
    fn new(keys: Keys, delay: f32, own: bool) -> Anim {
        Anim {
            keys,
            dur: keys.dur,
            delay,
            own,
        }
    }
    fn lasting(mut self, dur: f32) -> Anim {
        self.dur = dur;
        self
    }
    /// Offset (whole pixels) and opacity, `t` seconds in.
    fn at(&self, t: f32) -> (i32, i32, Option<f32>) {
        let p = ((t - self.delay) / self.dur).rem_euclid(1.0);
        let k = &self.keys;
        let px = |v: Option<f32>| v.map_or(0, |v| v.round() as i32);
        (
            px(sample(k.x, p, k.steps)),
            px(sample(k.y, p, k.steps)),
            sample(k.opacity, p, k.steps),
        )
    }
}

/// Pixels of a shape: a rectangle, or rows of spans from a polygon.
#[derive(Clone, Debug)]
enum Shape {
    Rect { x: i32, y: i32, w: i32, h: i32 },
    Spans(Vec<(i32, i32, i32)>),
}

/// Over its last `SEAM` pixels, a profile that runs the picture's width (from x = 0 to x = W, the
/// ends at the bottom) ramps back to the height it starts at, so that it tiles without a step.
const SEAM: f32 = 16.0;

fn seamless(pts: &[(f32, f32)]) -> Vec<(f32, f32)> {
    let w = W as f32;
    let top = |p: &&(f32, f32)| p.1 < H as f32;
    let spans = pts.iter().any(|p| p.0 <= 0.0) && pts.iter().any(|p| p.0 >= w);
    let Some(&(_, y0)) = pts.iter().filter(top).find(|p| p.0 <= 0.0) else {
        return pts.to_vec();
    };
    if !spans {
        return pts.to_vec();
    }
    let mut out = Vec::with_capacity(pts.len());
    for &p in pts {
        if top(&&p) && p.0 > w - SEAM && p.0 < w {
            continue;
        }
        if top(&&p) && p.0 >= w {
            out.push((w, y0));
            continue;
        }
        // (No point of the profile at the right edge: one goes in before the bottom corner.)
        if !top(&&p) && p.0 >= w && !out.iter().any(|q: &(f32, f32)| q.0 >= w && q.1 < H as f32) {
            out.push((w, y0));
        }
        out.push(p);
    }
    out
}

/// A polygon's pixels: those whose middle is inside it.
fn polygon(points: &[(f32, f32)]) -> Shape {
    let (lo, hi) = points.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
        (lo.min(p.1), hi.max(p.1))
    });
    let mut spans = Vec::new();
    for y in (lo.floor() as i32)..(hi.ceil() as i32) {
        let cy = y as f32 + 0.5;
        let mut xs: Vec<f32> = Vec::new();
        for (k, a) in points.iter().enumerate() {
            let b = points[(k + 1) % points.len()];
            if (a.1 <= cy) != (b.1 <= cy) {
                xs.push(a.0 + (cy - a.1) / (b.1 - a.1) * (b.0 - a.0));
            }
        }
        xs.sort_by(f32::total_cmp);
        for pair in xs.chunks(2) {
            if let [x0, x1] = pair {
                // Pixels whose middle is between the two crossings.
                let (a, b) = ((x0 - 0.5).ceil() as i32, (x1 - 0.5).ceil() as i32);
                if a < b {
                    spans.push((y, a, b));
                }
            }
        }
    }
    Shape::Spans(spans)
}

/// Polygon points as the canvas writes them: "x,y x,y ...".
fn points(s: &str) -> Vec<(f32, f32)> {
    s.split_whitespace()
        .filter_map(|p| {
            let (x, y) = p.split_once(',')?;
            Some((x.parse().ok()?, y.parse().ok()?))
        })
        .collect()
}

#[derive(Clone, Debug)]
struct Item {
    shape: Shape,
    /// sRGB.
    color: [f32; 3],
    alpha: f32,
    glows: bool,
    anims: Vec<Anim>,
    /// How far it moves with the world when the camera pans: 0 stays on the screen (the sky,
    /// weather), 1 moves with the world (the ground the tank stands on), what lies between is
    /// parallax (far ridges barely move, near hills more).
    depth: f32,
    /// In front of the ground: weather, birds, flares.
    front: bool,
}

/// One scene, built: what is drawn, in order.
pub struct Picture {
    pub id: String,
    /// sRGB of the topmost sky and of the ground: what lies beyond the picture.
    pub sky0: [f32; 3],
    pub ground: [f32; 3],
    /// sRGB of the sky's lowest band, which haze mixes into what lies above the horizon.
    #[cfg_attr(not(test), allow(dead_code))]
    horizon: [f32; 3],
    /// Drawn once: everything under the first thing that moves or pans.
    base: Vec<Item>,
    /// Drawn anew whenever anything in them moves or pans: what lies behind the ground band
    /// (above the horizon, panning by its depth), what is in front of it (weather, birds,
    /// flares: on the screen), and the band (in the world).
    back: Vec<Item>,
    front: Vec<Item>,
    near: Vec<Item>,
    base_px: Vec<Px>,
    /// Each row of the sky alone: the sides of the picture when it is too small for the window
    /// (zoomed out in the cinematic shot), so nothing that stands still is seen twice.
    sky_rows: Vec<Px>,
    table: Vec<f32>,
}

/// Who adds what, in paint order, and at what depth (see `Item::depth`).
struct Build {
    items: Vec<Item>,
    depth: f32,
    front: bool,
}

impl Build {
    fn new() -> Build {
        Build {
            items: Vec::new(),
            depth: 0.0,
            front: false,
        }
    }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [f32; 3], alpha: f32) -> &mut Item {
        self.push(Shape::Rect { x, y, w, h }, c, alpha)
    }
    fn poly(&mut self, pts: &[(f32, f32)], c: [f32; 3], alpha: f32) -> &mut Item {
        // (A layer that pans wraps round: one that runs the picture's width must meet itself.)
        if self.depth > 0.0 && self.depth < 1.0 {
            return self.push(polygon(&seamless(pts)), c, alpha);
        }
        self.push(polygon(pts), c, alpha)
    }
    fn push(&mut self, shape: Shape, color: [f32; 3], alpha: f32) -> &mut Item {
        self.items.push(Item {
            shape,
            color,
            alpha,
            glows: false,
            anims: Vec::new(),
            depth: self.depth,
            front: self.front,
        });
        self.items.last_mut().expect("just pushed")
    }
    /// Everything added since `from` moves with `anim` too.
    fn group(&mut self, from: usize, anim: Anim) {
        for i in &mut self.items[from..] {
            i.anims.push(anim);
        }
    }
    fn glow_since(&mut self, from: usize) {
        for i in &mut self.items[from..] {
            i.glows = true;
        }
    }
    /// A pattern of rectangles (`tile` big, laid from the origin) over a rectangle.
    fn pattern(
        &mut self,
        area: (i32, i32, i32, i32),
        tile: (i32, i32),
        rects: &[(i32, i32, i32, i32, [f32; 3], f32)],
    ) {
        let (x, y, w, h) = area;
        let (tw, th) = tile;
        for ty in (y.div_euclid(th))..=((y + h).div_euclid(th)) {
            for tx in (x.div_euclid(tw))..=((x + w).div_euclid(tw)) {
                for &(rx, ry, rw, rh, c, a) in rects {
                    let (px, py) = (tx * tw + rx, ty * th + ry);
                    // (Clipped to the area.)
                    let (x0, y0) = (px.max(x), py.max(y));
                    let (x1, y1) = ((px + rw).min(x + w), (py + rh).min(y + h));
                    if x0 < x1 && y0 < y1 {
                        self.rect(x0, y0, x1 - x0, y1 - y0, c, a);
                    }
                }
            }
        }
    }
}

const BLACK: [f32; 3] = [0.0; 3];

/// Depths (see `Item::depth`): the far ridges and the sea, hills, a town's or a factory's
/// skyline, treelines, the band just beyond the ground, and the ground itself.
const D_FAR: f32 = 0.06;
const D_HILLS: f32 = 0.14;
const D_SKYLINE: f32 = 0.24;
const D_TREES: f32 = 0.3;
const D_NEAR: f32 = 0.4;
const D_GROUND: f32 = 1.0;

/// The 2 x 2 dither: two dark pixels of four.
fn dither(b: &mut Build, x: i32, y: i32, w: i32, h: i32, alpha: f32) {
    let a = 0.22 * alpha;
    b.pattern(
        (x, y, w, h),
        (2, 2),
        &[(0, 0, 1, 1, BLACK, a), (1, 1, 1, 1, BLACK, a)],
    );
}

impl Picture {
    pub fn build(def: &SceneDef) -> Picture {
        let scene = def.id.as_str();
        let seed = match scene {
            "town" => 7,
            "winter" => 13,
            _ => 3,
        };
        let mut rnd = Lcg(seed);
        let c = |s: &str| hex(s);
        let sky: Vec<[f32; 3]> = def.sky.iter().map(|s| hex(s)).collect();
        let mut fine = Vec::new();
        for (i, &s) in sky.iter().enumerate() {
            let n = sky.get(i + 1).copied().unwrap_or(s);
            fine.push(s);
            fine.push(mix(s, n, 0.5));
        }

        // (The order of these follows the canvas, so that its random numbers fall the same.)
        let flat = matches!(scene, "desert" | "hills" | "coast" | "battle");
        let ridge = |rnd: &mut Lcg, base: f32, amp: f64, step: usize| {
            let mut pts = vec![(0.0, 150.0)];
            for x in (0..=240).step_by(step) {
                pts.push((x as f32, (base as f64 - rnd.next() * amp).round() as f32));
            }
            pts.push((240.0, 150.0));
            pts
        };
        let mountains = if flat {
            Vec::new()
        } else if scene == "winter" {
            points(
                "0,150 0,96 18,84 30,90 46,72 62,88 80,78 98,92 116,70 134,86 150,80 170,94 190,74 210,88 228,80 240,86 240,150",
            )
        } else {
            ridge(&mut rnd, 104.0, 10.0, 12)
        };
        let hills = if flat {
            Vec::new()
        } else {
            ridge(&mut rnd, 112.0, 5.0, 8)
        };
        let smoke: Vec<(i32, i32, i32, f32)> = (0..14)
            .map(|i| {
                let x = 60 + (i % 3) * 2 - 1 + rnd.below(3);
                (x, 100 - (i % 4), 2 + (i % 3), -i as f32 * 0.5)
            })
            .collect();
        let mut pines = Vec::new();
        let mut x = -4;
        while x < 244 {
            let h = 10 + rnd.below(9);
            let b = 113;
            pines.push(vec![
                (x as f32, b as f32),
                (x as f32 + 3.0, (b - h) as f32),
                (x as f32 + 6.0, b as f32),
            ]);
            x += 5 + rnd.below(4);
        }
        let stone = if scene == "winter" {
            c("#566070")
        } else {
            c("#3E3426")
        };
        let stones: Vec<(i32, i32, i32)> = (0..16)
            .map(|_| {
                let x = rnd.below(238);
                let y = 118 + rnd.below(28);
                (x, y, 1 + rnd.below(3))
            })
            .collect();
        let (mut tufts_a, mut tufts_b) = (Vec::new(), Vec::new());
        let mut x = 1;
        while x < 240 {
            let h = 1 + rnd.below(3);
            tufts_a.push((x, 115 - h, h));
            let shift = if rnd.next() < 0.5 { 1 } else { 0 };
            tufts_b.push((x + shift, 115 - h, h));
            x += 3 + rnd.below(5);
        }

        // Scene pieces behind the near clouds (back), between them and the ground (mid), and in
        // front of everything but the weather (fx).
        let mut back = Build::new();
        let mut mid = Build::new();
        let mut fx = Build::new();
        let mut birds = Build::new();
        (fx.front, birds.front) = (true, true);
        let own = |k: Keys, d: f32| Anim::new(k, d, true);
        let grp = |k: Keys, d: f32| Anim::new(k, d, false);
        match scene {
            "desert" => {
                for (n, (p, f)) in [
                    ("14,105 18,88 22,86 40,86 44,88 47,105", "#8E7864"),
                    ("150,105 154,80 158,78 170,78 173,81 176,105", "#887260"),
                    ("186,105 189,92 204,92 207,105", "#8C7662"),
                    ("0,150 0,106 24,103 52,106 84,101 118,105 150,100 182,104 214,100 240,103 240,150", "#9C805A"),
                    ("0,150 0,111 36,108 72,112 108,108 144,112 180,107 216,111 240,109 240,150", "#8E7350"),
                ]
                .into_iter()
                .enumerate()
                {
                    // (Three mesas far off, then two rows of dunes.)
                    back.depth = [D_FAR, D_FAR, D_FAR, D_HILLS, D_SKYLINE][n];
                    back.poly(&points(p), c(f), 1.0);
                }
                mid.depth = D_HILLS;
                let n = mid.items.len();
                mid.rect(0, 108, 240, 1, c("#8A7054"), 0.35);
                mid.group(n, grp(SHIMMER, 0.0));
                let n = mid.items.len();
                mid.rect(0, 111, 240, 1, c("#7C6551"), 0.3);
                mid.group(n, grp(SHIMMER, -0.5));
            }
            "night" => {
                for _ in 0..42 {
                    let x = rnd.below(240);
                    let y = rnd.below(80);
                    let f = if rnd.next() < 0.3 {
                        "#C9D2E6"
                    } else {
                        "#7E8AA6"
                    };
                    let d = -((rnd.next() * 3.0 * 100.0).round() / 100.0) as f32;
                    back.rect(x, y, 1, 1, c(f), 0.9).anims.push(own(TWINKLE, d));
                }
                back.rect(196, 18, 7, 7, c("#9AA4BA"), 0.8);
                back.rect(198, 19, 4, 4, c("#B8C0D0"), 0.8);
                back.depth = D_TREES;
                let mut x = -3;
                while x < 244 {
                    let h = 6 + rnd.below(7);
                    let xf = x as f32;
                    back.poly(
                        &[(xf, 113.0), (xf + 2.5, (113 - h) as f32), (xf + 5.0, 113.0)],
                        c("#0C1016"),
                        1.0,
                    );
                    x += 4 + rnd.below(5);
                }
                let n = fx.items.len();
                fx.rect(150, 14, 9, 9, c("#E8D9A8"), 0.12);
                fx.rect(152, 16, 5, 5, c("#F0E2B0"), 0.25);
                fx.rect(154, 18, 1, 1, c("#FFF4D0"), 1.0);
                fx.rect(154, 12, 1, 5, c("#8A8C90"), 0.7);
                fx.group(n, grp(FLARE, -6.0));
                fx.glow_since(n);
                fx.items.last_mut().expect("the flare's string").glows = false;
                for (x, y, w, o, d) in [(200, 70, 5, 0.9, -2.0), (230, 62, 4, 0.8, -6.5)] {
                    let n = fx.items.len();
                    fx.rect(x, y, w, 1, c("#E8B060"), o);
                    fx.group(n, grp(TRACER, d));
                    fx.glow_since(n);
                }
            }
            "bocage" => {
                for (y, col, count) in [
                    (104, "#26302A", 16),
                    (110, "#1C2620", 14),
                    (115, "#18201A", 12),
                ] {
                    back.depth = match y {
                        104 => D_HILLS,
                        110 => D_TREES,
                        _ => D_NEAR,
                    };
                    for _ in 0..count {
                        let x = rnd.below(250) - 6;
                        let w = 10 + rnd.below(18);
                        let h = 5 + rnd.below(6);
                        back.rect(x, y - h, w, h, c(col), 1.0);
                        back.rect(x + 2, y - h - 2, w - 4, 2, c(col), 1.0);
                    }
                }
                // (Once across: a layer that pans wraps round by itself.)
                let mist = |b: &mut Build, y: i32, o: f32| {
                    b.rect(10, y, 90, 2, c("#8A949A"), o);
                    b.rect(120, y + 1, 70, 2, c("#8A949A"), o * 0.8);
                    b.rect(200, y - 1, 30, 1, c("#8A949A"), o * 0.7);
                };
                mid.depth = D_HILLS;
                let n = mid.items.len();
                mist(&mut mid, 100, 0.16);
                mid.group(n, grp(FAR, 0.0));
                mid.depth = D_TREES;
                let n = mid.items.len();
                mist(&mut mid, 108, 0.12);
                mid.group(n, grp(NEAR, -30.0));
                let bird = |b: &mut Build, x: i32, y: i32| {
                    b.rect(x, y, 1, 1, c("#1A1E22"), 1.0);
                    b.rect(x - 1, y - 1, 1, 1, c("#1A1E22"), 1.0);
                    b.rect(x + 1, y - 1, 1, 1, c("#1A1E22"), 1.0);
                };
                let n = fx.items.len();
                for (x, y) in [(250, 40), (256, 43), (262, 39)] {
                    bird(&mut fx, x, y);
                }
                fx.group(n, grp(BIRD, -8.0));
                let n = fx.items.len();
                for (x, y) in [(244, 58), (249, 61)] {
                    bird(&mut fx, x, y);
                }
                fx.group(n, grp(BIRD, -27.0));
            }
            "hills" => {
                let mut roll = |base: f64, amp: f64, per: f64, ph: f64, col: &str, depth: f32| {
                    let mut pts: Vec<(f32, f32)> = vec![(0.0, 150.0)];
                    for x in (0..=240).step_by(2) {
                        let xf = x as f64;
                        // (The canvas's own value, not 2 pi: a few points round otherwise.)
                        #[allow(clippy::approx_constant)]
                        let tau = 6.283;
                        let v = base
                            - amp * (0.5 + 0.5 * (xf / per * tau + ph).sin())
                            - amp * 0.35 * (xf / (per * 0.43) * tau + ph * 2.0).sin();
                        // (Math.round, in f64 as the canvas has it.)
                        pts.push((xf as f32, (v + 0.5).floor() as f32));
                    }
                    pts.push((240.0, 150.0));
                    back.depth = depth;
                    back.poly(&pts, c(col), 1.0);
                };
                roll(98.0, 9.0, 150.0, 0.6, "#4A6A64", D_FAR);
                roll(104.0, 8.0, 110.0, 2.1, "#3E5E4E", 0.1);
                roll(109.0, 6.0, 80.0, 4.0, "#34523F", D_HILLS);
                roll(113.0, 4.0, 60.0, 1.3, "#2C4934", D_SKYLINE);
                back.depth = 0.1;
                for (x, y) in [(30, 101), (96, 100), (176, 103)] {
                    back.rect(x, y - 4, 3, 4, c("#24402C"), 1.0);
                    back.rect(x - 1, y - 6, 5, 3, c("#2A4832"), 1.0);
                }
                for (x0, y0, n, d, t, f) in [
                    (250, 34, 4, -5.0, 38.0, 0.42),
                    (248, 52, 3, -21.0, 46.0, 0.5),
                    (252, 24, 2, -33.0, 30.0, 0.36),
                ] {
                    flock(
                        &mut birds,
                        x0,
                        y0,
                        n,
                        6,
                        |i| (i % 2) * 2,
                        |i| (i % 3) * 3 - i,
                        c("#1E2A36"),
                        (d, t, f),
                    );
                }
            }
            "battle" => {
                // (A far ridge with burnt-out tanks and the flashes beyond it; then the churned
                // band nearer by.)
                back.depth = D_FAR;
                back.poly(
                    &points("0,150 0,104 30,103 70,105 110,103 150,104 190,102 240,104 240,150"),
                    c("#2A2624"),
                    1.0,
                );
                let dark = c("#171516");
                for (x, y, tilt) in [(22, 104, false), (172, 103, true), (212, 104, false)] {
                    let (xf, yf) = (x as f32, y as f32);
                    back.poly(
                        &[
                            (xf, yf),
                            (xf + 2.0, yf - 3.0),
                            (xf + 13.0, yf - 3.0),
                            (xf + 15.0, yf),
                        ],
                        dark,
                        1.0,
                    );
                    let turret = if tilt {
                        [
                            (xf + 4.0, yf - 3.0),
                            (xf + 6.0, yf - 6.0),
                            (xf + 10.0, yf - 5.0),
                            (xf + 10.0, yf - 3.0),
                        ]
                    } else {
                        [
                            (xf + 4.0, yf - 3.0),
                            (xf + 5.0, yf - 5.0),
                            (xf + 9.0, yf - 5.0),
                            (xf + 10.0, yf - 3.0),
                        ]
                    };
                    back.poly(&turret, dark, 1.0);
                    let (gx, gy, gw) = if tilt {
                        (x + 1, y - 7, 4)
                    } else {
                        (x + 10, y - 5, 5)
                    };
                    back.rect(gx, gy, gw, 1, dark, 1.0);
                }
                let n = back.items.len();
                back.rect(176, 97, 3, 2, c("#C0602A"), 0.8)
                    .anims
                    .push(own(FLICKER, 0.0));
                back.rect(177, 95, 2, 2, c("#D27A34"), 0.8)
                    .anims
                    .push(own(FLICKER, -0.3));
                back.glow_since(n);
                for i in 0..6 {
                    let s = 3 + (i % 2);
                    back.rect(176 + (i % 2), 94 - i, s, s, c("#3A3230"), 0.5)
                        .anims
                        .push(own(RISE, -i as f32 * 1.2));
                }
                for (i, (x, y, t)) in [
                    (60, 102, 6.3),
                    (96, 101, 9.1),
                    (128, 103, 7.7),
                    (150, 102, 11.3),
                    (232, 102, 8.6),
                ]
                .into_iter()
                .enumerate()
                {
                    let d = -((i as f32 * 2.3 * 10.0).round() / 10.0);
                    let flash = own(FLASH, d).lasting(t);
                    let n = back.items.len();
                    back.rect(x - 3, y - 2, 8, 4, c("#D89A50"), 0.22)
                        .anims
                        .push(flash);
                    back.rect(x, y - 1, 2, 1, c("#F0C070"), 1.0)
                        .anims
                        .push(flash);
                    back.glow_since(n);
                    for k in 0..3 {
                        back.rect(x - 1 + k, y - 3 - k, 3, 3, c("#4A3E38"), 0.6)
                            .anims
                            .push(own(PUFF, d).lasting(t));
                    }
                }
                back.depth = D_NEAR;
                back.poly(
                    &points("0,115 0,108 50,107 100,109 150,107 200,108 240,107 240,115"),
                    c("#2F2925"),
                    1.0,
                );
                for (x, y, w) in [(36, 110, 9), (104, 111, 7), (150, 109, 10), (196, 111, 6)] {
                    back.rect(x, y, w, 1, c("#1E1A17"), 1.0);
                    back.rect(x - 1, y - 1, 2, 1, c("#3A3128"), 1.0);
                    back.rect(x + w - 1, y - 1, 2, 1, c("#3A3128"), 1.0);
                }
                for x in (4..240).step_by(11) {
                    back.rect(x, 106, 1, 2, c("#1A1716"), 1.0);
                }
                for x in (4..240).step_by(2) {
                    back.rect(
                        x,
                        106 + if x % 4 == 0 { 0 } else { 1 },
                        1,
                        1,
                        c("#242020"),
                        1.0,
                    );
                }
                mid.depth = 0.1;
                let n = mid.items.len();
                mid.rect(20, 97, 80, 3, c("#6A5644"), 0.14);
                mid.rect(140, 99, 60, 2, c("#6A5644"), 0.14 * 0.8);
                mid.group(n, grp(FAR, -40.0));
                for (x, y, w, o, d) in [(210, 80, 4, 0.7, -1.0), (236, 88, 3, 0.6, -5.0)] {
                    let n = fx.items.len();
                    fx.rect(x, y, w, 1, c("#E8B060"), o);
                    fx.group(n, grp(TRACER, d));
                    fx.glow_since(n);
                }
            }
            "coast" => {
                back.depth = D_FAR;
                back.rect(0, 99, 240, 16, c("#2A374A"), 1.0);
                back.rect(0, 99, 240, 1, c("#8A8A94"), 0.45);
                back.rect(0, 104, 240, 5, c("#26324A"), 1.0);
                back.rect(0, 109, 240, 6, c("#22304A"), 1.0);
                back.depth = D_SKYLINE;
                // (A headland that falls to the sea before the picture's edge: this layer pans and
                // wraps round, and a cliff cut off at the edge would show its cut.)
                back.poly(
                    &points("186,115 190,100 196,94 206,90 220,88 230,87 235,91 238,100 240,115"),
                    c("#1E2230"),
                    1.0,
                );
                back.poly(
                    &points("196,115 200,104 212,99 226,98 234,100 238,106 240,115"),
                    c("#1A1D28"),
                    1.0,
                );
                back.rect(224, 74, 4, 14, c("#2A2E3A"), 1.0);
                back.rect(223, 72, 6, 2, c("#2A2E3A"), 1.0);
                // (A lamp, not fire: it blinks but does not glow.)
                back.rect(220, 72, 12, 3, c("#E8D9A8"), 0.3)
                    .anims
                    .push(own(FLASH, 0.0).lasting(4.0));
                back.rect(225, 72, 2, 2, c("#FFF0C0"), 1.0)
                    .anims
                    .push(own(FLASH, 0.0).lasting(4.0));
                mid.depth = D_FAR;
                let n = mid.items.len();
                for (x, y, o) in [(40, 98, 1.0), (120, 99, 0.7)] {
                    let ship = c("#1C2232");
                    mid.rect(x, y, 14, 2, ship, o);
                    mid.rect(x + 4, y - 2, 5, 2, ship, o);
                    mid.rect(x + 6, y - 4, 1, 2, ship, o);
                }
                mid.group(n, grp(FAR, -60.0));
                let waves = |b: &mut Build, rnd: &mut Lcg, y: i32, o: f32, count: usize| {
                    for _ in 0..count {
                        let x = rnd.below(240);
                        let w = 3 + rnd.below(6);
                        let y1 = y + rnd.below(4);
                        b.rect(x, y1, w, 1, c("#7488A0"), o);
                        // (Its copy a picture's width on is the wrap's now; the draw stays, so
                        // that the numbers after it fall the same.)
                        let _ = rnd.below(4);
                    }
                };
                let n = mid.items.len();
                waves(&mut mid, &mut rnd, 101, 0.35, 10);
                mid.group(n, grp(FAR, 0.0));
                mid.depth = 0.1;
                let n = mid.items.len();
                waves(&mut mid, &mut rnd, 106, 0.45, 9);
                mid.group(n, grp(NEAR, -20.0));
                mid.depth = D_NEAR;
                let n = mid.items.len();
                mid.rect(0, 114, 240, 1, c("#A8B4C0"), 0.5);
                mid.group(n, grp(SWAY_A, 0.0));
                // (The foam that stops at the headland pans with it.)
                mid.depth = D_SKYLINE;
                let n = mid.items.len();
                mid.rect(0, 113, 186, 1, c("#A8B4C0"), 0.35);
                mid.group(n, grp(SWAY_B, 0.0));
                for (x0, y0, n, d, t, f) in [
                    (250, 60, 2, -9.0, 34.0, 0.6),
                    (254, 44, 3, -24.0, 42.0, 0.7),
                ] {
                    flock(
                        &mut birds,
                        x0,
                        y0,
                        n,
                        7,
                        |_| 0,
                        |i| (i % 2) * 3,
                        c("#B8BEC8"),
                        (d, t, f),
                    );
                }
            }
            "factory" => {
                back.depth = D_SKYLINE;
                let dark = c("#171315");
                for (x, y, w, h) in [
                    (6, 84, 30, 31),
                    (40, 92, 22, 23),
                    (64, 78, 36, 37),
                    (104, 90, 18, 25),
                    (150, 82, 34, 33),
                    (188, 94, 20, 21),
                    (212, 86, 28, 29),
                ] {
                    back.rect(x, y, w, h, dark, 1.0);
                    back.rect(x, y - 3, 4, 3, dark, 1.0);
                    back.rect(x + 8, y - 3, 4, 3, dark, 1.0);
                }
                let darker = c("#141012");
                for (x, y) in [(20, 56), (76, 48), (90, 60), (166, 52)] {
                    back.rect(x, y, 4, 115 - y, darker, 1.0);
                }
                back.rect(120, 58, 2, 57, darker, 1.0);
                back.rect(104, 58, 36, 2, darker, 1.0);
                back.rect(106, 60, 1, 14, darker, 1.0);
                let n = back.items.len();
                for (i, (x, y)) in [
                    (70, 96),
                    (76, 96),
                    (158, 90),
                    (170, 100),
                    (220, 94),
                    (12, 96),
                ]
                .into_iter()
                .enumerate()
                {
                    let f = if i % 2 == 1 { "#C0602A" } else { "#D27A34" };
                    back.rect(x, y, 3, 2, c(f), 0.8)
                        .anims
                        .push(own(FLICKER, -(i as f32) * 0.3));
                }
                back.glow_since(n);
                for (j, (x, y)) in [(21, 56), (77, 48), (91, 60), (167, 52)]
                    .into_iter()
                    .enumerate()
                {
                    for i in 0..5 {
                        let s = 3 + (i % 2);
                        let d = -(i as f32) * 1.4 - j as f32 * 0.7;
                        back.rect(x - 1 + (i % 2), y - 2 - i, s, s, c("#3A3032"), 0.5)
                            .anims
                            .push(own(RISE, d));
                    }
                }
                for _ in 0..10 {
                    let d = -((rnd.next() * 5.0 * 100.0).round() / 100.0) as f32;
                    let x = 60 + rnd.below(130);
                    let y = 100 + rnd.below(14);
                    let f = if rnd.next() < 0.5 {
                        "#E08A3A"
                    } else {
                        "#C86A2A"
                    };
                    let n = fx.items.len();
                    fx.rect(x, y, 1, 1, c(f), 0.9);
                    fx.group(n, grp(EMBER, d));
                    fx.glow_since(n);
                }
            }
            _ => {}
        }

        // The returned object: far clouds, then near ones.
        let clouds = |rnd: &mut Lcg, n: usize, y0: f64, y1: f64, big: bool| {
            let mut out = Vec::new();
            for _ in 0..n {
                let x = rnd.below(240);
                let y = (y0 + rnd.next() * (y1 - y0)).floor() as i32;
                let w = ((if big { 14.0 } else { 8.0 })
                    + rnd.next() * if big { 20.0 } else { 12.0 })
                .floor() as i32;
                for dx in [0, 240] {
                    out.push((x + dx, y, w, 2));
                    out.push((x + dx + 3, y - 1, w - 6, 1));
                    out.push((x + dx + 2, y + 2, w - 3, 1));
                }
            }
            out
        };
        let far = clouds(&mut rnd, 5, 20.0, 60.0, true);
        let near = clouds(&mut rnd, 3, 30.0, 70.0, false);

        let mut b = Build::new();
        for (i, &col) in fine.iter().enumerate() {
            b.rect(0, i as i32 * 8, 240, 8, col, 1.0);
        }
        for (i, &col) in fine.iter().enumerate().skip(1) {
            let y = i as i32 * 8 - 1;
            b.rect(0, y, 240, 2, col, 0.5);
            dither(&mut b, 0, y, 240, 2, 0.6);
        }
        if matches!(scene, "steppe" | "desert") {
            let (x, y, c1, c2) = if scene == "desert" {
                (168, 14, c("#D8C8A0"), c("#F0E4C0"))
            } else {
                (174, 80, c("#B8754A"), c("#D2905C"))
            };
            b.rect(x, y, 14, 14, c1, 1.0);
            b.rect(x - 2, y + 2, 18, 10, c1, 1.0);
            b.rect(x + 2, y - 2, 10, 18, c1, 1.0);
            b.rect(x + 4, y + 2, 6, 6, c2, 1.0);
        }
        // (The canvas draws all of these polygons before all of their rectangles.)
        let (polys, rects): (Vec<Item>, Vec<Item>) = back
            .items
            .drain(..)
            .partition(|i| matches!(i.shape, Shape::Spans(_)));
        back.items = polys.into_iter().chain(rects).collect();
        let base = b.items.len();
        let n = b.items.len();
        for (x, y, w, h) in far {
            b.rect(x, y, w, h, c(&def.cloud), 1.0);
        }
        b.group(n, grp(FAR, 0.0));
        b.depth = D_FAR;
        if !mountains.is_empty() {
            b.poly(&mountains, c(&def.mountain), 1.0);
        }
        if scene == "winter" {
            b.poly(
                &points("42,76 46,72 50,76 112,74 116,70 120,74 186,78 190,74 194,78"),
                c("#5A6878"),
                1.0,
            );
        }
        b.depth = D_HILLS;
        if !hills.is_empty() {
            b.poly(&hills, c(&def.hill), 1.0);
        }
        b.items.append(&mut back.items);
        b.depth = D_SKYLINE;
        if scene == "town" {
            for (x, y, w, h) in [
                (4, 80, 12, 35),
                (18, 90, 7, 25),
                (27, 74, 10, 41),
                (39, 86, 14, 29),
                (70, 82, 10, 33),
                (82, 70, 7, 45),
                (91, 88, 16, 27),
                (146, 84, 12, 31),
                (160, 76, 6, 39),
                (198, 86, 14, 29),
                (214, 78, 8, 37),
                (226, 92, 10, 23),
            ] {
                b.rect(x, y, w, h, c("#191B1E"), 1.0);
            }
            for (x, y) in [
                (7, 86),
                (11, 94),
                (30, 80),
                (30, 88),
                (34, 96),
                (43, 92),
                (73, 88),
                (84, 76),
                (84, 84),
                (150, 90),
                (202, 92),
                (217, 84),
                (230, 96),
            ] {
                b.rect(x, y, 2, 3, c("#2B2E33"), 1.0);
            }
            let n = b.items.len();
            b.rect(58, 104, 10, 3, c("#B65A28"), 1.0)
                .anims
                .push(own(FLICKER, 0.0));
            b.rect(60, 102, 6, 2, c("#D27A34"), 1.0)
                .anims
                .push(own(FLICKER, -0.4));
            b.glow_since(n);
            for (x, y, s, d) in smoke {
                b.rect(x, y, s, s, c("#4A4E55"), 1.0)
                    .anims
                    .push(own(RISE, d));
            }
        }
        b.depth = D_TREES;
        if scene == "winter" {
            for p in &pines {
                b.poly(p, c("#151C24"), 1.0);
            }
        }
        b.depth = 0.0;
        let n = b.items.len();
        for (x, y, w, h) in near {
            b.rect(x, y, w, h, c(&def.cloud2), 1.0);
        }
        b.group(n, grp(NEAR, 0.0));
        b.items.append(&mut mid.items);
        // The ground the tank stands on: it moves with the world.
        b.depth = D_GROUND;
        b.rect(0, HORIZON as i32, 240, 35, c(&def.ground), 1.0);
        b.rect(0, HORIZON as i32, 240, 1, c(&def.ground_top), 1.0);
        dither(&mut b, 0, HORIZON as i32 + 1, 240, 34, 1.0);
        for (x, y, w) in stones {
            b.rect(x, y, w, 1, stone, 1.0);
        }
        if matches!(scene, "steppe" | "town" | "bocage" | "hills") {
            let n = b.items.len();
            for (x, y, h) in tufts_a {
                b.rect(x, y, 1, h, c(&def.grass), 1.0);
            }
            b.group(n, grp(SWAY_A, 0.0));
            let n = b.items.len();
            for (x, y, h) in tufts_b {
                b.rect(x, y, 1, h, c(&def.grass), 1.0);
            }
            b.group(n, grp(SWAY_B, 0.0));
        }
        (b.depth, b.front) = (0.0, true);
        b.items.append(&mut birds.items);
        b.items.append(&mut fx.items);
        if scene == "desert" {
            let n = b.items.len();
            let s = c("#B89A6E");
            b.pattern(
                (0, 80, 300, 70),
                (60, 30),
                &[
                    (4, 3, 2, 1, s, 0.45),
                    (22, 11, 1, 1, s, 0.45),
                    (41, 7, 2, 1, s, 0.45),
                    (13, 21, 1, 1, s, 0.45),
                    (52, 25, 2, 1, s, 0.45),
                    (33, 18, 1, 1, s, 0.45),
                ],
            );
            b.group(n, grp(BLOW, 0.0));
        }
        if scene == "factory" {
            let n = b.items.len();
            let a = c("#7C7672");
            b.pattern(
                (-8, -64, 320, 220),
                (56, 56),
                &[
                    (5, 6, 1, 1, a, 0.6),
                    (29, 14, 1, 1, a, 0.6),
                    (47, 31, 1, 1, a, 0.6),
                    (16, 40, 1, 1, a, 0.6),
                    (38, 50, 1, 1, a, 0.6),
                ],
            );
            b.group(n, grp(SWAY1, 0.0));
            b.group(n, grp(SNOW2, 0.0));
        }
        if scene == "town" {
            let r2 = c("#56616C");
            let n = b.items.len();
            b.pattern(
                (0, -56, 300, 210),
                (56, 56),
                &[
                    (6, 4, 1, 2, r2, 0.35),
                    (25, 17, 1, 2, r2, 0.35),
                    (44, 9, 1, 2, r2, 0.35),
                    (14, 33, 1, 2, r2, 0.35),
                    (35, 44, 1, 2, r2, 0.35),
                    (51, 28, 1, 2, r2, 0.35),
                ],
            );
            b.group(n, grp(FALL2, 0.0));
            let r1 = c("#76828E");
            let n = b.items.len();
            b.pattern(
                (0, -40, 280, 190),
                (40, 40),
                &[
                    (3, 2, 1, 4, r1, 0.45),
                    (17, 11, 1, 3, r1, 0.45),
                    (29, 5, 1, 4, r1, 0.45),
                    (9, 24, 1, 3, r1, 0.45),
                    (23, 30, 1, 4, r1, 0.45),
                    (36, 19, 1, 3, r1, 0.45),
                    (13, 35, 1, 3, r1, 0.45),
                ],
            );
            b.group(n, grp(FALL, 0.0));
            let r3 = c("#909CA8");
            let n = b.items.len();
            b.pattern(
                (0, -64, 310, 220),
                (64, 64),
                &[
                    (10, 6, 1, 6, r3, 0.55),
                    (41, 29, 1, 5, r3, 0.55),
                    (27, 50, 1, 6, r3, 0.55),
                ],
            );
            b.group(n, grp(FALL3, 0.0));
        }
        if scene == "winter" {
            let f2 = c("#8E99A6");
            let n = b.items.len();
            b.pattern(
                (-8, -64, 320, 220),
                (64, 64),
                &[
                    (7, 11, 1, 1, f2, 0.45),
                    (33, 4, 1, 1, f2, 0.45),
                    (52, 23, 1, 1, f2, 0.45),
                    (19, 38, 1, 1, f2, 0.45),
                    (44, 51, 1, 1, f2, 0.45),
                    (3, 57, 1, 1, f2, 0.45),
                ],
            );
            b.group(n, grp(SWAY1, 0.0));
            b.group(n, grp(SNOW2, 0.0));
            let n = b.items.len();
            b.pattern(
                (-8, -48, 300, 206),
                (48, 48),
                &[
                    (5, 3, 1, 1, c("#DCE3EA"), 0.85),
                    (21, 9, 1, 1, c("#A9B4C0"), 0.6),
                    (38, 6, 1, 1, c("#C9D2DC"), 0.75),
                    (13, 22, 1, 1, c("#A9B4C0"), 0.55),
                    (30, 27, 1, 1, c("#DCE3EA"), 0.9),
                    (44, 35, 1, 1, c("#A9B4C0"), 0.6),
                    (8, 41, 1, 1, c("#C9D2DC"), 0.7),
                    (25, 44, 1, 1, c("#A9B4C0"), 0.5),
                ],
            );
            b.group(n, grp(SWAY2, -1.7));
            b.group(n, grp(SNOW, 0.0));
            let f3 = c("#E6EBF0");
            let n = b.items.len();
            b.pattern(
                (-8, -80, 340, 240),
                (80, 80),
                &[
                    (12, 9, 2, 2, f3, 0.9),
                    (57, 34, 2, 2, f3, 0.9),
                    (31, 61, 2, 2, f3, 0.9),
                ],
            );
            b.group(n, grp(SWAY3, -0.6));
            b.group(n, grp(SNOW3, 0.0));
        }
        let mut items = b.items;
        // Haze: what lies further off takes on more of the sky at the horizon.
        let horizon = fine[fine.len() - 1];
        for item in items.iter_mut().filter(|i| !i.glows) {
            item.color = mix(item.color, horizon, haze(item.depth));
        }
        let rest = items.split_off(base);
        debug_assert!(
            items
                .iter()
                .all(|i| i.depth == 0.0 && i.anims.is_empty() && !i.front)
        );
        let (near, rest): (Vec<Item>, Vec<Item>) =
            rest.into_iter().partition(|i| i.depth >= D_GROUND);
        let (front, back): (Vec<Item>, Vec<Item>) = rest.into_iter().partition(|i| i.front);
        let mut scene = Picture {
            id: def.id.clone(),
            sky0: fine[0],
            ground: c(&def.ground),
            horizon,
            base: items,
            back,
            front,
            near,
            base_px: Vec::new(),
            sky_rows: Vec::new(),
            table: lin_table(),
        };
        let mut px = vec![Px::solid(scene.sky0); W * H];
        for item in &scene.base {
            draw(&mut px, W, item, 0, 0, item.alpha);
        }
        // (Each row's commonest colour: the sky, without a sun or a moon.)
        scene.sky_rows = px
            .chunks(W)
            .map(|row| {
                let key = |p: &Px| (p.c.map(f32::to_bits), p.e.to_bits(), p.a.to_bits());
                let mut keys: Vec<_> = row.iter().map(|p| (key(p), *p)).collect();
                keys.sort_by_key(|k| k.0);
                let mut best = (0, row[0]);
                let mut n = 0;
                for i in 0..keys.len() {
                    n = if i > 0 && keys[i].0 == keys[i - 1].0 {
                        n + 1
                    } else {
                        1
                    };
                    if n > best.0 {
                        best = (n, keys[i].1);
                    }
                }
                best.1
            })
            .collect();
        scene.base_px = px;
        scene
    }

    /// Everything that is drawn anew, in the order `placed` has it.
    fn redrawn(&self) -> impl Iterator<Item = &Item> {
        self.back.iter().chain(&self.front).chain(&self.near)
    }

    /// How far each item behind the band is shifted (across, down), whole pixels, with the camera
    /// `pan` pixels of the picture to the right of where the picture was made to be seen from, and
    /// `rise` pixels above it. (The picture stays on the screen; each layer moves by its depth.)
    pub fn shifts(&self, pan: f32, rise: i32, out: &mut Vec<(i32, i32)>) {
        out.clear();
        out.extend((self.back.iter()).map(|i| (shift(i.depth, pan), -shift(i.depth, rise as f32))));
    }

    /// What moves, and how, `t` seconds in: changes exactly when the picture does.
    #[cfg(test)]
    pub fn state(&self, t: f32) -> Vec<(i32, i32, f32)> {
        self.redrawn().map(|i| place(i, t)).collect()
    }

    /// Where everything that moves is `t` seconds in, into `placed`. True if anything moved.
    pub fn moved(&self, t: f32, placed: &mut Vec<(i32, i32, f32)>) -> bool {
        let n = self.back.len() + self.front.len() + self.near.len();
        if placed.len() != n {
            placed.clear();
            placed.extend(self.redrawn().map(|i| place(i, t)));
            return true;
        }
        let mut moved = false;
        for (was, item) in placed.iter_mut().zip(self.redrawn()) {
            let now = place(item, t);
            if *was != now {
                *was = now;
                moved = true;
            }
        }
        moved
    }

    /// The three layers with everything where `placed` has it and what pans shifted by
    /// `shifts` (with the picture `rise` pixels above where it was made to be seen from):
    /// straight into the textures' bytes (half floats, rows top down).
    pub fn texture(
        &self,
        placed: &[(i32, i32, f32)],
        shifts: &[(i32, i32)],
        rise: i32,
        out: &mut Drawn,
        tile: bool,
    ) {
        let (back, rest) = placed.split_at(self.back.len());
        let (front, near) = rest.split_at(self.front.len());
        // Where the world's horizon is in the picture: below it is the ground band's, and under
        // that the plain earth (zoomed out further than the level's fit, the band covers less
        // than this layer does). What stands on the picture's own horizon reaches down to it, so
        // that no sky shows under a hill that has moved less than the ground.
        let ground = (HORIZON as i32 + rise).clamp(0, H as i32);
        out.px.clear();
        out.px.extend_from_slice(&self.base_px);
        for ((item, &(dx, dy, a)), &(by, down)) in self.back.iter().zip(back).zip(shifts) {
            if a > 0.0 {
                draw_panned(&mut out.px, item, dx, dy + down, a, by, ground);
            }
        }
        out.px[ground as usize * W..].fill(Px::CLEAR);
        to_bytes(&out.px, W, &self.table, &mut out.back);
        if tile {
            // The same, with the sky alone behind what pans (it wraps round, so it tiles).
            out.px.clear();
            for &row in &self.sky_rows {
                out.px.extend(std::iter::repeat_n(row, W));
            }
            for ((item, &(dx, dy, a)), &(by, down)) in self.back.iter().zip(back).zip(shifts) {
                if a > 0.0 && item.depth > 0.0 {
                    draw_panned(&mut out.px, item, dx, dy + down, a, by, ground);
                }
            }
            out.px[ground as usize * W..].fill(Px::CLEAR);
            to_bytes(&out.px, W, &self.table, &mut out.tile);
        }
        out.px.clear();
        out.px.resize(W * H, Px::CLEAR);
        for (item, &(dx, dy, a)) in self.front.iter().zip(front) {
            if a > 0.0 {
                draw(&mut out.px, W, item, dx, dy, a);
            }
        }
        to_bytes(&out.px, W, &self.table, &mut out.front);
        out.px.clear();
        out.px.resize(W * BAND_H, Px::CLEAR);
        for (item, &(dx, dy, a)) in self.near.iter().zip(near) {
            if a > 0.0 {
                // (The band repeats along the world: what runs off one end comes in at the other.)
                draw_panned(&mut out.px, item, dx, dy - BAND_TOP as i32, a, 0, 0);
            }
        }
        to_bytes(&out.px, W, &self.table, &mut out.near);
    }

    /// The picture `t` seconds in, seen with the camera `pan` pixels of the picture to the right,
    /// all three layers in one, the band put where it is on the screen: linear colour (glow
    /// brighter than 1) per pixel, rows top down.
    #[cfg(test)]
    pub fn frame(&self, t: f32, pan: f32, out: &mut Vec<[f32; 3]>) {
        let mut placed = Vec::new();
        self.moved(t, &mut placed);
        let mut shifts = Vec::new();
        self.shifts(pan, 0, &mut shifts);
        let mut d = Drawn::default();
        self.texture(&placed, &shifts, 0, &mut d, false);
        let px = |bytes: &[u8], n: usize| {
            let v = |k: usize| {
                f16::from_le_bytes([bytes[n * 8 + 2 * k], bytes[n * 8 + 2 * k + 1]]).to_f32()
            };
            ([v(0), v(1), v(2)], v(3))
        };
        out.clear();
        let band_x = |x: usize| (x as i64 + (pan.round() as i64)).rem_euclid(W as i64) as usize;
        for y in 0..H {
            for x in 0..W {
                let (mut c, _) = px(&d.back, y * W + x);
                let mut over = |(o, a): ([f32; 3], f32)| {
                    c = [0, 1, 2].map(|k| c[k] + (o[k] - c[k]) * a);
                };
                if y >= BAND_TOP {
                    over(px(&d.near, (y - BAND_TOP) * W + band_x(x)));
                }
                over(px(&d.front, y * W + x));
                out.push(c);
            }
        }
    }
}

/// Rows of the picture from the top of the ground band (room for the grass on it) to the bottom.
const BAND_TOP: usize = HORIZON - 4;
const BAND_H: usize = H - BAND_TOP;

/// How much of the sky at the horizon a layer at `depth` takes on: most for the far ridges, less
/// for nearer layers (none from half way to the ground on), none for the sky itself or the ground.
fn haze(depth: f32) -> f32 {
    if depth <= 0.0 || depth >= 1.0 {
        0.0
    } else {
        0.5 * (1.0 - depth / 0.5).max(0.0)
    }
}

/// How far a layer at `depth` is shifted with the camera `pan` pixels of the picture to the right.
fn shift(depth: f32, pan: f32) -> i32 {
    if depth > 0.0 && depth < 1.0 {
        -(pan * depth).round() as i32
    } else {
        0
    }
}

/// A pixel being drawn: colour and glow (weighted by how much is covered, as layers go over each
/// other) and how much of it is covered.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Px {
    c: [f32; 3],
    e: f32,
    a: f32,
}

impl Px {
    const CLEAR: Px = Px {
        c: [0.0; 3],
        e: 0.0,
        a: 0.0,
    };
    fn solid(c: [f32; 3]) -> Px {
        Px { c, e: 0.0, a: 1.0 }
    }
}

/// The layers' texture bytes, and room to draw in.
#[derive(Default)]
pub struct Drawn {
    px: Vec<Px>,
    pub back: Vec<u8>,
    pub front: Vec<u8>,
    pub near: Vec<u8>,
    /// The back layer without what stands still, to tile its sides with (when asked for).
    pub tile: Vec<u8>,
}

/// Pixels as half floats, linear colour with glow, straight alpha.
fn to_bytes(px: &[Px], w: usize, table: &[f32], bytes: &mut Vec<u8>) {
    bytes.resize(px.len() * 8, 0);
    let mut row = vec![0.0f32; w * 4];
    let mut half = vec![f16::ZERO; w * 4];
    for (line, out) in px.chunks(w).zip(bytes.chunks_mut(w * 8)) {
        for (texel, p) in row.as_chunks_mut::<4>().0.iter_mut().zip(line) {
            if p.a <= 0.0 {
                *texel = [0.0; 4];
                continue;
            }
            let c = [p.c[0] / p.a, p.c[1] / p.a, p.c[2] / p.a];
            let l = lin(c, table);
            let k = 1.0 + (GLOW - 1.0) * (p.e / p.a).min(1.0);
            *texel = [l[0] * k, l[1] * k, l[2] * k, p.a.min(1.0)];
        }
        // (A row at a time: converting single values checks the CPU's features each call.)
        half.convert_from_f32_slice(&row);
        for (o, v) in out.as_chunks_mut::<2>().0.iter_mut().zip(&half) {
            *o = v.to_le_bytes();
        }
    }
}

/// A flock of birds that flap: wings up, then flat, crossing at their own pace.
#[allow(clippy::too_many_arguments)]
fn flock(
    b: &mut Build,
    x0: i32,
    y0: i32,
    n: i32,
    gap: i32,
    dx: impl Fn(i32) -> i32,
    dy: impl Fn(i32) -> i32,
    color: [f32; 3],
    (delay, t, flap): (f32, f32, f32),
) {
    let fly = Anim::new(BIRD, delay, false).lasting(t);
    for (keys, wings) in [(FLAP_A, -1), (FLAP_B, 0)] {
        let from = b.items.len();
        for i in 0..n {
            let (x, y) = (x0 + i * gap + dx(i), y0 + dy(i));
            b.rect(x, y, 1, 1, color, 1.0);
            b.rect(x - 1, y + wings, 1, 1, color, 1.0);
            b.rect(x + 1, y + wings, 1, 1, color, 1.0);
        }
        b.group(from, fly);
        b.group(from, Anim::new(keys, 0.0, false).lasting(flap));
    }
}

/// Where an item is and how opaque, `t` seconds in.
fn place(item: &Item, t: f32) -> (i32, i32, f32) {
    let (mut dx, mut dy, mut a) = (0, 0, item.alpha);
    for anim in &item.anims {
        let (x, y, o) = anim.at(t);
        (dx, dy) = (dx + x, dy + y);
        if let Some(o) = o {
            a = if anim.own { o } else { a * o };
        }
    }
    (dx, dy, a)
}

/// Draw `item` moved by (dx, dy) with opacity `a` onto `px`, rows of `w`.
fn draw(px: &mut [Px], w: usize, item: &Item, dx: i32, dy: i32, a: f32) {
    draw_down(px, w, item, dx, dy, a, 0);
}

/// The same, with what stands on the picture's horizon reaching on down to row `ground`.
fn draw_down(px: &mut [Px], w: usize, item: &Item, dx: i32, dy: i32, a: f32, ground: i32) {
    let h = (px.len() / w) as i32;
    let w = w as i32;
    let mut row = |y: i32, x0: i32, x1: i32| {
        if y < 0 || y >= h {
            return;
        }
        let (x0, x1) = (x0.max(0), x1.min(w));
        if x0 >= x1 {
            return;
        }
        for p in &mut px[(y * w + x0) as usize..(y * w + x1) as usize] {
            for k in 0..3 {
                p.c[k] += (item.color[k] - p.c[k]) * a;
            }
            p.e = p.e * (1.0 - a) + if item.glows { a } else { 0.0 };
            p.a += (1.0 - p.a) * a;
        }
    };
    let on = |bottom: i32| bottom >= HORIZON as i32 - 1;
    match &item.shape {
        Shape::Rect { x, y, w, h } => {
            let end = match on(y + h - 1) {
                true => (y + dy + h).max(ground),
                false => y + dy + h,
            };
            for y in (y + dy)..end {
                row(y, x + dx, x + dx + w);
            }
        }
        Shape::Spans(spans) => {
            for &(y, a0, b0) in spans {
                row(y + dy, a0 + dx, b0 + dx);
                if on(y) {
                    for y in (y + dy + 1)..ground {
                        row(y, a0 + dx, b0 + dx);
                    }
                }
            }
        }
    }
}

/// The same for a layer that wraps round along the picture's width, shifted by `by` as well
/// (what stands on the horizon reaching down to row `ground`).
fn draw_panned(px: &mut [Px], item: &Item, dx: i32, dy: i32, a: f32, by: i32, ground: i32) {
    if item.depth <= 0.0 {
        draw(px, W, item, dx, dy, a);
        return;
    }
    let at = (dx + by).rem_euclid(W as i32);
    for x in [at - W as i32, at, at + W as i32] {
        draw_down(px, W, item, x, dy, a, ground);
    }
}

// ----- On screen -----

use crate::attacker::{Attacker, Screen};
use crate::palette::{Ground, Palettes};
use crate::render::CamState;
use crate::state::{Range, Settings, View};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use half::{f16, slice::HalfFloatSliceExt};
use overmatch_core::V2;

/// Behind the world (the canvas is at 0) and in front of the ground beyond the picture.
const BACKDROP_Z: f32 = -2.0;
/// The ground band, and what goes in front of it (weather, birds): both still behind the world.
const BAND_Z: f32 = -1.6;
const FRONT_Z: f32 = -1.3;

/// A texture for a layer, `w` x `h` pixels, empty.
fn layer_image(w: usize, h: usize) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0u8; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}
const GROUND_Z: f32 = -1.0;
const GROUND_BEHIND_Z: f32 = -3.0;

/// The backdrop shown, and what the canvas needs to know of it.
#[derive(Resource)]
pub struct Backdrop {
    defs: Vec<SceneDef>,
    picture: Option<Picture>,
    /// The layers behind the ground band and in front of it (on the screen), and the band (in the
    /// world).
    image: Handle<Image>,
    sprite: Option<Entity>,
    front_image: Handle<Image>,
    front_sprite: Option<Entity>,
    band_image: Handle<Image>,
    band_sprite: Option<Entity>,
    /// When the picture is narrower than the window (the cinematic shot zoomed out): the back
    /// layer's sides (`Drawn::tile`) left and right of it, then the front layer's.
    tile_image: Handle<Image>,
    tiles: [Option<Entity>; 4],
    tiling: bool,
    /// Where everything that moves was drawn last, how far what pans was shifted, and the
    /// layers' bytes.
    placed: Vec<(i32, i32, f32)>,
    shifts: Vec<(i32, i32)>,
    /// How many picture pixels above where the picture was made to be seen from it was drawn.
    rise: i32,
    drawn: Drawn,
    /// The band as last sent: its first column on the range (in its own pixels), how many, and
    /// their size, mm.
    band: (i64, usize, f32),
    band_fresh: bool,
    /// Where the air stays the dark inside of a tank, not the scene (one per tank), and what
    /// they were made from.
    pub shelters: Vec<Enclosed>,
    sheltered: Option<ShelterKey>,
    /// Bumped when `shelters` change.
    pub version: u64,
    /// Time the last frame took here, ms.
    pub ms: f64,
}

impl Backdrop {
    pub fn new(images: &mut Assets<Image>) -> Self {
        Backdrop {
            defs: scenes().to_vec(),
            picture: None,
            image: images.add(layer_image(W, H)),
            front_image: images.add(layer_image(W, H)),
            band_image: images.add(layer_image(1, BAND_H)),
            tile_image: images.add(layer_image(W, H)),
            tiles: [None; 4],
            tiling: false,
            front_sprite: None,
            band_sprite: None,
            shifts: Vec::new(),
            rise: 0,
            drawn: Drawn::default(),
            band: (0, 0, 0.0),
            band_fresh: false,
            sprite: None,
            placed: Vec::new(),

            shelters: Vec::new(),
            sheltered: None,
            version: 0,
            ms: 0.0,
        }
    }

    /// The colour of the shown scene's ground (linear), if one is shown.
    pub fn earth(&self) -> Option<[f32; 3]> {
        self.picture.as_ref().map(|p| p.ground)
    }

    /// Is a scene shown (so that the world's air is clear)?
    pub fn on(&self) -> bool {
        self.picture.is_some()
    }

    /// The scene shown, by id.
    pub fn shown(&self) -> Option<&str> {
        self.picture.as_ref().map(|p| p.id.as_str())
    }

    /// Show this scene, or none. Unknown ids show none.
    pub fn choose(&mut self, id: Option<&str>) {
        if id == self.shown() {
            return;
        }
        self.picture = id
            .and_then(|id| self.defs.iter().find(|d| d.id == id))
            .map(Picture::build);
        self.placed.clear();
        self.shifts.clear();
    }

    /// Draw the picture `t` seconds in, seen with the camera `pan` of the picture's pixels to the
    /// right of where it was made to be seen from, if anything in it moved or panned. True if it
    /// changed.
    pub fn draw(&mut self, t: f32, pan: f32, rise: i32, tile: bool) -> bool {
        let Some(p) = &self.picture else {
            return false;
        };
        // (Fresh pictures have nothing placed: moved.)
        let fresh = self.placed.is_empty() || tile != self.tiling;
        self.tiling = tile;
        let moved = p.moved(t, &mut self.placed);
        let mut shifts = Vec::with_capacity(self.shifts.len());
        p.shifts(pan, rise, &mut shifts);
        let panned = shifts != self.shifts || rise != self.rise;
        self.rise = rise;
        self.shifts = shifts;
        if !(fresh || moved || panned) {
            return false;
        }
        let near = std::mem::take(&mut self.drawn.near);
        p.texture(&self.placed, &self.shifts, rise, &mut self.drawn, tile);
        // (The band is sent again only when it changed.)
        self.band_fresh |= self.drawn.near != near;
        true
    }

    /// Is the cell (i, j) of the range's grid inside a tank, where air keeps its own dark colour?
    pub fn sheltered(&self, i: usize, j: usize) -> bool {
        self.shelters
            .iter()
            .any(|e| e.covers(i, j) || e.gear(i, j).is_some())
    }

    /// Is the air at cell (i, j) where a track is drawn lengthwise (resting on what is under it)?
    pub fn track(&self, i: usize, j: usize) -> bool {
        self.shelters.iter().any(|e| e.track(i, j))
    }

    /// The enclosed air of the tanks of the range, worked out anew when the tanks change.
    pub fn shelter(&mut self, range: &Range) {
        let mm = range.cell_mm();
        let tanks: Vec<_> = range
            .setup
            .tanks
            .iter()
            .enumerate()
            .filter_map(|(t, spec)| {
                let section = range.section(t)?;
                let def = range.data.tank(&spec.tank);
                let paint = def.and_then(|d| d.interior_paint.as_deref()).map(hex);
                // (Lengthwise the running gear is beside the cut: drawn, never simulated.)
                let lengthwise = spec.facing == overmatch_core::Facing::Front;
                let gear = def
                    .and_then(|d| d.running_gear.clone())
                    .filter(|_| lengthwise);
                let behind = section.drawn_behind(&range.data.crew, spec.facing);
                Some((spec.at, parts(section, &range.data), paint, gear, behind))
            })
            .collect();
        let now = ShelterKey { mm, tanks };
        if self.sheltered.as_ref() == Some(&now) {
            return;
        }
        self.shelters = (now.tanks.iter())
            .map(|(at, solids, paint, gear, behind)| {
                Enclosed::new(solids, *at, mm, *paint, gear.as_ref()).with_behind(behind, *at, mm)
            })
            .collect();
        self.sheltered = Some(now);
        self.version += 1;
    }
}

/// What the shelters were made from: the cell size, and each tank's place and solids (shape,
/// and whether it is material or a hole through what came before).
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterKey {
    mm: f64,
    tanks: Vec<(
        V2,
        Vec<(overmatch_core::Shape, Part)>,
        Option<[f32; 3]>,
        Option<RunningGear>,
        Vec<Behind>,
    )>,
}

/// What a solid of a tank is, for its drawing: its shell (armor, a gun's barrel), something
/// inside it (modules), or a hole (a gun's bore).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Shell,
    Inner,
    Hole,
}

/// A tank's solids as its drawing needs them.
pub fn parts(
    section: &overmatch_core::Section,
    data: &overmatch_core::GameData,
) -> Vec<(overmatch_core::Shape, Part)> {
    // (Barrels come last, each a hole and then its walls.)
    let mut barrels = false;
    let solids = section.solids(data).into_iter();
    solids
        .map(|s| {
            barrels |= s.material == overmatch_core::AIR;
            let part = match s.from {
                _ if s.material == overmatch_core::AIR => Part::Hole,
                overmatch_core::tank::Origin::Armor(_) => Part::Shell,
                overmatch_core::tank::Origin::Module(_) if barrels => Part::Shell,
                overmatch_core::tank::Origin::Module(_) => Part::Inner,
            };
            (s.shape, part)
        })
        .collect()
}

/// The air a tank encloses, cell by cell on the range's grid, worked out from its undamaged
/// shapes (so holes shot into it later don't let the scene in), and the back wall drawn there.
#[derive(Clone, Debug, PartialEq)]
pub struct Enclosed {
    i0: usize,
    j0: usize,
    w: usize,
    h: usize,
    inside: Vec<bool>,
    /// For each cell: 0 where the scene shows when it is air (outside, or where the tank's shell
    /// was), `BORE` in a gun's bore, else 1 + the back wall's look there (see `WallLook`).
    wall: Vec<u8>,
    /// The back wall's colours by look, linear.
    colors: [[f32; 3]; WALL_LOOKS],
    /// For each cell: 0, or where the running gear is drawn beside the cut (lengthwise), what of
    /// it shows there (see `GEAR_LOOKS`).
    gear: Vec<u8>,
    /// The running gear's colours by look, linear and dimmed. (Worked out once: the canvas asks
    /// for them cell by cell, every time it paints.)
    gear_colors: [[f32; 3]; GEAR_LOOKS.len()],
    /// For each cell: 0, or where something off the cut is drawn over the back wall (a seat, an
    /// extinguisher), 1 + its colour in `behind_colors`.
    behind: Vec<u16>,
    /// The back wall's plain colour, sRGB: what is behind the cut is dimmed toward it.
    paint: [f32; 3],
    /// Those colours, linear and dimmed: each thing's own, then darker for its edge.
    behind_colors: Vec<[f32; 3]>,
}

/// The running gear drawn beside a lengthwise cut, sRGB: track links, the pins between them, a
/// rubber tyre, a wheel's disc, its hub, a sprocket's teeth. Dimmed, so the cut reads first.
/// Placeholders, visual only.
const GEAR_LOOKS: [[f32; 3]; 6] = [
    [0.29, 0.28, 0.26],
    [0.18, 0.17, 0.16],
    [0.12, 0.12, 0.12],
    [0.35, 0.34, 0.32],
    [0.42, 0.40, 0.37],
    [0.31, 0.30, 0.28],
];
const GEAR_DIM: f32 = 0.6;
/// Track links are this long, mm; their pins take a quarter of that.
const LINK_PITCH_MM: f64 = 140.0;
const TEETH: f64 = 14.0;

/// The back wall (the CutawaySpec board): the tank's own paint a third of the way toward the scene's
/// dark; within a hand's width of the armor further toward it, dithered between the two a little
/// further off; ribs across it with rivets down them, and faint frame lines. All in whole cells.
/// Placeholders, visual only.
const SCENE_DARK: [f32; 3] = [0.165, 0.165, 0.188];
const WALL_TOWARD: f32 = 0.32;
const NEAR_TOWARD: f32 = 0.52;
const RIB_TOWARD: f32 = 0.42;
/// How much darker (toward black) a rivet is than its rib, and a frame line than the wall.
const RIVET_DARKER: f32 = 0.25;
const FRAME_DARKER: f32 = 0.06;
const NEAR_MM: f64 = 140.0;
const DITHER_MM: f64 = 220.0;
const RIB_EVERY_MM: f64 = 550.0;
const RIB_MM: f64 = 28.0;
const FRAME_EVERY_MM: f64 = 500.0;
const FRAME_MM: f64 = 8.0;
const RIVET_EVERY_MM: f64 = 100.0;
/// The wall's looks: by the armor, then away from it; each plain, rib, frame line, rivet.
const WALL_LOOKS: usize = 8;
const BY_ARMOR: usize = 0;
const AWAY: usize = 4;
const BORE: u8 = 255;
/// The paint of a tank without one.
const PAINT: [f32; 3] = [0.78, 0.79, 0.79];

/// `c` mixed `k` of the way toward `to` (sRGB, as the boards mix).
fn toward(c: [f32; 3], to: [f32; 3], k: f32) -> [f32; 3] {
    [0, 1, 2].map(|n| c[n] + (to[n] - c[n]) * k)
}

/// The back wall's plain colour, sRGB.
fn wall_paint(paint: [f32; 3]) -> [f32; 3] {
    toward(paint, SCENE_DARK, WALL_TOWARD)
}

/// The back wall's colours, linear, by look (see `WALL_LOOKS`).
fn wall_colors(paint: [f32; 3]) -> [[f32; 3]; WALL_LOOKS] {
    let table = lin_table();
    let rib = toward(paint, SCENE_DARK, RIB_TOWARD);
    std::array::from_fn(|n| {
        let wall = match n / 4 {
            0 => toward(paint, SCENE_DARK, NEAR_TOWARD),
            _ => wall_paint(paint),
        };
        let c = match n % 4 {
            0 => wall,
            1 => rib,
            2 => toward(wall, [0.0; 3], FRAME_DARKER),
            _ => toward(rib, [0.0; 3], RIVET_DARKER),
        };
        lin(c, &table)
    })
}

/// What lies behind the cut is drawn this far toward the back wall's colour (sRGB), so that it
/// reads as further off but is never lost in the wall.
const BEHIND_TOWARD: f32 = 0.38;
/// Each thing behind the cut has these looks: plain, lit under its top edge, shaded over its
/// bottom edge, and its outline.
const BEHIND_LOOKS: usize = 4;

/// The running gear's colours, linear and dimmed, by look.
fn gear_colors() -> [[f32; 3]; GEAR_LOOKS.len()] {
    let table = lin_table();
    GEAR_LOOKS.map(|c| lin(c, &table).map(|v| v * GEAR_DIM))
}

/// Gaps narrower than this don't let the scene in (the gap under a turret, a vision slit),
/// however long they are, mm.
const SEAL_MM: f64 = 48.0;

impl Enclosed {
    /// `solids` in the tank's drawing, the tank at `at` (mm), cells of `mm`, painted `paint` inside
    /// (sRGB).
    pub fn new(
        solids: &[(overmatch_core::Shape, Part)],
        at: V2,
        mm: f64,
        paint: Option<[f32; 3]>,
        gear: Option<&RunningGear>,
    ) -> Self {
        let outlines: Vec<(Vec<V2>, Part)> = solids
            .iter()
            .map(|(s, part)| (s.outline().into_iter().map(|p| p + at).collect(), *part))
            .collect();
        let track = gear.map(|g| (g.outline(), g.inner()));
        let pts = || {
            outlines
                .iter()
                .flat_map(|o| o.0.iter().copied())
                .chain(track.iter().flat_map(|t| t.0.iter().map(|&p| p + at)))
        };
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for p in pts() {
            lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        let colors = wall_colors(paint.unwrap_or(PAINT));
        if lo.x > hi.x {
            let (inside, wall, gear) = (Vec::new(), Vec::new(), Vec::new());
            return Enclosed {
                i0: 0,
                j0: 0,
                w: 0,
                h: 0,
                inside,
                wall,
                colors,
                gear,
                gear_colors: gear_colors(),
                behind: Vec::new(),
                behind_colors: Vec::new(),
                paint: wall_paint(paint.unwrap_or(PAINT)),
            };
        }
        // A margin of a block or two of air all round, blocks aligned to the box.
        let seal = ((SEAL_MM / mm).round() as usize).max(2);
        let cell = |v: f64| (v / mm).floor().max(0.0) as usize;
        let i0 = cell(lo.x).saturating_sub(2 * seal);
        let j0 = cell(lo.y).saturating_sub(2 * seal);
        let w = (cell(hi.x) + 2 * seal + 1 - i0).div_ceil(seal) * seal;
        let h = (cell(hi.y) + 2 * seal + 1 - j0).div_ceil(seal) * seal;
        // Cells whose middle is in a solid, and the cells of every corner, so thin parts are never
        // lost. A hole counts as solid too: the only ones are gun barrels (the outline of each,
        // bore included), and a gun's bore is no way in.
        let mut solid = vec![false; w * h];
        // What covers each cell last: 0 nothing, 1 the shell, 2 something inside, 3 a hole.
        let mut part = vec![0u8; w * h];
        let code = |p: Part| match p {
            Part::Shell => 1,
            Part::Inner => 2,
            Part::Hole => 3,
        };
        let mut xs = Vec::new();
        for (outline, p) in &outlines {
            let n = outline.len();
            if n < 3 {
                continue;
            }
            for j in 0..h {
                let y = ((j0 + j) as f64 + 0.5) * mm;
                xs.clear();
                for e in 0..n {
                    let (a, b) = (outline[e], outline[(e + 1) % n]);
                    if (a.y <= y) != (b.y <= y) {
                        xs.push(a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x));
                    }
                }
                xs.sort_by(f64::total_cmp);
                for pair in xs.as_chunks::<2>().0 {
                    let from = ((pair[0] / mm - 0.5).ceil() as isize - i0 as isize).max(0) as usize;
                    let to = ((pair[1] / mm - 0.5).ceil() as isize - i0 as isize)
                        .clamp(0, w as isize) as usize;
                    if from < to {
                        solid[j * w + from..j * w + to].fill(true);
                        part[j * w + from..j * w + to].fill(code(*p));
                    }
                }
            }
            for q in outline {
                let (i, j) = (cell(q.x) - i0, cell(q.y) - j0);
                if i < w && j < h {
                    solid[j * w + i] = true;
                    if part[j * w + i] == 0 {
                        part[j * w + i] = code(*p);
                    }
                }
            }
        }
        // Blocks of seal x seal cells, solid if any cell is. The air outside is the blocks reached
        // from the edge through empty ones.
        let (bw, bh) = (w / seal, h / seal);
        let mut blocked = vec![false; bw * bh];
        for j in 0..h {
            for i in 0..w {
                if solid[j * w + i] {
                    blocked[j / seal * bw + i / seal] = true;
                }
            }
        }
        let mut out = vec![false; bw * bh];
        let mut todo: Vec<usize> = (0..bw * bh)
            .filter(|&b| {
                (b % bw == 0 || b % bw == bw - 1 || b / bw == 0 || b / bw == bh - 1) && !blocked[b]
            })
            .collect();
        for &b in &todo {
            out[b] = true;
        }
        let near_of = |k: usize, w: usize, h: usize| {
            let (x, y) = (k % w, k / w);
            [
                (x > 0).then(|| k - 1),
                (x + 1 < w).then(|| k + 1),
                (y > 0).then(|| k - w),
                (y + 1 < h).then(|| k + w),
            ]
        };
        while let Some(b) = todo.pop() {
            for n in near_of(b, bw, bh).into_iter().flatten() {
                if !out[n] && !blocked[n] {
                    out[n] = true;
                    todo.push(n);
                }
            }
        }
        // Then cell by cell: from the air of those blocks into the air of the blocks with material
        // in them that touch one, and no further (so a gap along a wall can't lead inside).
        let edge: Vec<bool> = (0..bw * bh)
            .map(|b| blocked[b] && near_of(b, bw, bh).into_iter().flatten().any(|n| out[n]))
            .collect();
        let block = |k: usize| (k / w) / seal * bw + (k % w) / seal;
        let mut reached = vec![false; w * h];
        let mut todo: Vec<usize> = (0..w * h).filter(|&k| out[block(k)] && !solid[k]).collect();
        for &k in &todo {
            reached[k] = true;
        }
        while let Some(k) = todo.pop() {
            for n in near_of(k, w, h).into_iter().flatten() {
                let b = block(n);
                if !reached[n] && !solid[n] && (out[b] || edge[b]) {
                    reached[n] = true;
                    todo.push(n);
                }
            }
        }
        let inside: Vec<bool> = reached.into_iter().map(|r| !r).collect();
        // The back wall, where the air inside is (and where what is inside it was): darker within a
        // hand's width of the shell, dithered a little further off, in whole cells.
        let (near, dither) = (
            (NEAR_MM / mm).round().max(1.0) as u16,
            (DITHER_MM / mm).round().max(2.0) as u16,
        );
        let far = dither + 1;
        let mut dist = vec![far; w * h];
        let mut todo: std::collections::VecDeque<usize> =
            (0..w * h).filter(|&k| part[k] == 1).collect();
        for &k in &todo {
            dist[k] = 0;
        }
        while let Some(k) = todo.pop_front() {
            let d = dist[k] + 1;
            if d >= far {
                continue;
            }
            for n in near_of(k, w, h).into_iter().flatten() {
                if dist[n] > d && inside[n] && part[n] != 1 {
                    dist[n] = d;
                    todo.push_back(n);
                }
            }
        }
        let whole = |v: f64| (v / mm).round().max(1.0) * mm;
        let (rib, frame, rivet) = (whole(RIB_MM), whole(FRAME_MM), mm);
        let wall = (0..w * h)
            .map(|k| match part[k] {
                _ if !inside[k] => 0,
                1 => 0,
                3 => BORE,
                _ => {
                    let (i, j) = (i0 + k % w, j0 + k / w);
                    let by_armor =
                        dist[k] <= near || (dist[k] <= dither && (i + j).is_multiple_of(2));
                    if by_armor {
                        return 1 + BY_ARMOR as u8;
                    }
                    let (x, y) = ((i as f64 + 0.5) * mm - at.x, (j as f64 + 0.5) * mm - at.y);
                    let on_rib = x.rem_euclid(RIB_EVERY_MM) < rib;
                    let mid_rib = (x.rem_euclid(RIB_EVERY_MM) - 0.5 * rib).abs() < 0.5 * mm + 1e-9;
                    let feature = if on_rib && mid_rib && y.rem_euclid(RIVET_EVERY_MM) < rivet {
                        3
                    } else if on_rib {
                        1
                    } else if y.rem_euclid(FRAME_EVERY_MM) < frame {
                        2
                    } else {
                        0
                    };
                    1 + (AWAY + feature) as u8
                }
            })
            .collect();
        let mut drawn = vec![0u8; w * h];
        if let (Some(g), Some((outer, inner))) = (gear, &track) {
            gear_cells(&mut drawn, g, outer, inner, (i0, j0, w, h), at, mm);
            // (Only beside the tank: never over it or what is inside.)
            for k in 0..w * h {
                if inside[k] || part[k] != 0 {
                    drawn[k] = 0;
                }
            }
        }
        Enclosed {
            i0,
            j0,
            w,
            h,
            inside,
            wall,
            colors,
            gear: drawn,
            gear_colors: gear_colors(),
            behind: Vec::new(),
            behind_colors: Vec::new(),
            paint: wall_paint(paint.unwrap_or(PAINT)),
        }
    }

    /// With what lies off the cut drawn over the back wall (`Section::behind`, in the tank's frame,
    /// the tank at `at`, cells of `mm`): only where the back wall shows. Drawn in order, each over
    /// the one before, as a part is (CutawaySpec): its own colour dimmed toward the wall, outlined a
    /// cell wide in a darker shade of it, lit under its top edge and shaded over its bottom edge.
    pub fn with_behind(mut self, behind: &[Behind], at: V2, mm: f64) -> Self {
        let most = (u16::MAX as usize - 1) / BEHIND_LOOKS;
        if behind.is_empty() || self.w == 0 || behind.len() > most {
            return self;
        }
        let table = lin_table();
        let (w, h) = (self.w, self.h);
        let mut drawn = vec![0u16; w * h];
        let mut colors = Vec::with_capacity(BEHIND_LOOKS * behind.len());
        let centre = |x: usize, y: usize| {
            V2::new(
                ((self.i0 + x) as f64 + 0.5) * mm - at.x,
                ((self.j0 + y) as f64 + 0.5) * mm - at.y,
            )
        };
        let cell = |v: f64, o: usize, n: usize| {
            ((v / mm).floor() as isize - o as isize).clamp(0, n as isize - 1) as usize
        };
        for (n, b) in behind.iter().enumerate() {
            let base = toward(hex(&b.paint), self.paint, BEHIND_TOWARD);
            for c in [
                base,
                toward(base, [1.0; 3], crate::palette::TILE_LIT),
                toward(base, [0.0; 3], crate::palette::TILE_SHADED),
                toward(base, [0.0; 3], crate::palette::TILE_OUTLINE),
            ] {
                colors.push(lin(c, &table));
            }
            let (lo, hi) = b.shape.bbox();
            let (x0, x1) = (cell(lo.x + at.x, self.i0, w), cell(hi.x + at.x, self.i0, w));
            let (y0, y1) = (cell(lo.y + at.y, self.j0, h), cell(hi.y + at.y, self.j0, h));
            let within = |x: isize, y: isize| {
                x >= 0 && y >= 0 && b.shape.contains(centre(x as usize, y as usize))
            };
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let k = y * w + x;
                    if matches!(self.wall[k], 0 | BORE) || !within(x as isize, y as isize) {
                        continue;
                    }
                    let (xi, yi) = (x as isize, y as isize);
                    let edge = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(dx, dy)| !within(xi + dx, yi + dy));
                    let look = if edge {
                        3
                    } else if !within(xi, yi + 2) {
                        1
                    } else if !within(xi, yi - 2) {
                        2
                    } else {
                        0
                    };
                    drawn[k] = (1 + BEHIND_LOOKS * n + look) as u16;
                }
            }
        }
        self.behind = drawn;
        self.behind_colors = colors;
        self
    }

    /// The colour of the running gear drawn at cell (i, j), linear, if it is drawn there.
    pub fn gear(&self, i: usize, j: usize) -> Option<[f32; 3]> {
        let (x, y) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        if x >= self.w || y >= self.h {
            return None;
        }
        match self.gear[y * self.w + x] {
            0 => None,
            n => Some(self.gear_colors[n as usize - 1]),
        }
    }

    /// Is a track drawn at cell (i, j)?
    pub fn track(&self, i: usize, j: usize) -> bool {
        let (x, y) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        x < self.w && y < self.h && matches!(self.gear[y * self.w + x], 1 | 2)
    }

    /// The back wall's colour at cell (i, j), linear, if it shows there (where the cell is air).
    pub fn wall(&self, i: usize, j: usize) -> Option<[f32; 3]> {
        let (x, y) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        if x >= self.w || y >= self.h {
            return None;
        }
        match self.wall[y * self.w + x] {
            0 | BORE => None,
            _ if self.behind.get(y * self.w + x).is_some_and(|&b| b != 0) => {
                Some(self.behind_colors[self.behind[y * self.w + x] as usize - 1])
            }
            n => Some(self.colors[n as usize - 1]),
        }
    }

    /// Does the air at cell (i, j) belong to the tank (its back wall, a bore), so that the scene
    /// does not show through it?
    pub fn covers(&self, i: usize, j: usize) -> bool {
        let (x, y) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        x < self.w && y < self.h && self.wall[y * self.w + x] != 0
    }

    /// Is the cell (i, j) of the grid shut in by the tank (or part of it)?
    #[cfg(test)]
    pub fn inside(&self, i: usize, j: usize) -> bool {
        let (x, y) = (i.wrapping_sub(self.i0), j.wrapping_sub(self.j0));
        x < self.w && y < self.h && self.inside[y * self.w + x]
    }
}

/// The running gear beside a lengthwise cut, into `out` (cells `(i0, j0, w, h)` of the grid,
/// the tank at `at`, cells of `mm`): the wheels, then the track round them, `outer` and
/// `inner` its edges. Codes are 1 + the look in `GEAR_LOOKS`.
fn gear_cells(
    out: &mut [u8],
    g: &RunningGear,
    outer: &[V2],
    inner: &[V2],
    (i0, j0, w, h): (usize, usize, usize, usize),
    at: V2,
    mm: f64,
) {
    use overmatch_core::tank::GearPart;
    let centre = |k: usize| {
        V2::new(
            ((i0 + k % w) as f64 + 0.5) * mm - at.x,
            ((j0 + k / w) as f64 + 0.5) * mm - at.y,
        )
    };
    let cell = |v: f64, o: usize| ((v / mm).floor() as isize - o as isize).max(0) as usize;
    for (c, r, what) in g.circles() {
        let reach = r + g.link_mm;
        let (x0, x1) = (
            cell(c.x + at.x - reach, i0),
            cell(c.x + at.x + reach, i0).min(w.saturating_sub(1)),
        );
        let (y0, y1) = (
            cell(c.y + at.y - reach, j0),
            cell(c.y + at.y + reach, j0).min(h.saturating_sub(1)),
        );
        for y in y0..=y1 {
            for x in x0..=x1 {
                let k = y * w + x;
                let d = centre(k) - c;
                let (dist, angle) = (d.len(), d.y.atan2(d.x));
                let look = match what {
                    GearPart::Sprocket if dist > r && dist <= reach => {
                        let tooth = (angle / std::f64::consts::TAU * TEETH).rem_euclid(1.0) < 0.45;
                        if tooth { 6 } else { 0 }
                    }
                    _ if dist > r => 0,
                    _ if dist < 0.25 * r => 5,
                    GearPart::RoadWheel | GearPart::Roller if dist > 0.85 * r => 3,
                    _ => 4,
                };
                if look != 0 {
                    out[k] = look;
                }
            }
        }
    }
    // The track: inside its outer edge, not inside its inner one, a row of cells at a time.
    let spans = |poly: &[V2], y: f64| {
        let n = poly.len();
        let mut xs: Vec<f64> = (0..n)
            .filter_map(|e| {
                let (a, b) = (poly[e], poly[(e + 1) % n]);
                ((a.y <= y) != (b.y <= y)).then(|| a.x + (y - a.y) / (b.y - a.y) * (b.x - a.x))
            })
            .collect();
        xs.sort_by(f64::total_cmp);
        xs
    };
    let within = |xs: &[f64], x: f64| xs.iter().filter(|&&v| v < x).count() % 2 == 1;
    for y in 0..h {
        let yy = ((j0 + y) as f64 + 0.5) * mm - at.y;
        let (o, i) = (spans(outer, yy), spans(inner, yy));
        if o.is_empty() {
            continue;
        }
        for x in 0..w {
            let xx = ((i0 + x) as f64 + 0.5) * mm - at.x;
            if within(&o, xx) && !within(&i, xx) {
                let pin = ((xx + yy) / LINK_PITCH_MM).rem_euclid(1.0) < 0.25;
                out[y * w + x] = if pin { 2 } else { 1 };
            }
        }
    }
}

/// The camera clears to this colour (only touched when it changes).
fn clear_to(camera: &mut Mut<Camera>, color: Color) {
    if !matches!(camera.clear_color, ClearColorConfig::Custom(c) if c == color) {
        camera.clear_color = ClearColorConfig::Custom(color);
    }
}

pub fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let mut b = Backdrop::new(&mut images);
    let mut spawn = |image: &Handle<Image>, z: f32| {
        let sprite = Sprite {
            image: image.clone(),
            custom_size: Some(Vec2::ONE),
            ..default()
        };
        let at = Transform::from_xyz(0.0, 0.0, z);
        Some(
            commands
                .spawn((
                    sprite,
                    Anchor::BOTTOM_LEFT,
                    at,
                    Visibility::Hidden,
                    NoFrustumCulling,
                ))
                .id(),
        )
    };
    b.sprite = spawn(&b.image, BACKDROP_Z);
    b.front_sprite = spawn(&b.front_image, FRONT_Z);
    b.band_sprite = spawn(&b.band_image, BAND_Z);
    let (tile, front) = (b.tile_image.clone(), b.front_image.clone());
    b.tiles = [
        spawn(&tile, BACKDROP_Z),
        spawn(&tile, BACKDROP_Z),
        spawn(&front, FRONT_Z),
        spawn(&front, FRONT_Z),
    ];
    commands.insert_resource(b);
}

/// The scene to show: the level's own in a level, the one chosen in Settings in the test range,
/// none on the drawing board or the menus, and none in the data views (they keep their plain
/// background).
pub fn wanted(
    attacker: &Attacker,
    editor: &crate::editor::Editor,
    settings: &Settings,
) -> Option<String> {
    if editor.is_open() || settings.view != View::Normal {
        return None;
    }
    match attacker.screen {
        Screen::Level => attacker.level()?.1.backdrop.clone(),
        Screen::Range => settings.backdrop.clone(),
        _ => None,
    }
}

/// Choose, draw and place the backdrop. Visual only: it reads the range and the camera, never
/// the sim.
#[allow(clippy::too_many_arguments)]
pub fn show(
    time: Res<Time<Real>>,
    attacker: Res<Attacker>,
    editor: Res<crate::editor::Editor>,
    range: Res<Range>,
    settings: Res<Settings>,
    pal: Res<Palettes>,
    cam: Res<CamState>,
    mut backdrop: ResMut<Backdrop>,
    mut images: ResMut<Assets<Image>>,
    mut cams: Query<(&mut Camera, &Transform), With<Camera2d>>,
    // (Clippy: the queries are told apart by their filters.)
    mut sprites: Query<
        (&mut Sprite, &mut Transform, &mut Visibility),
        (Without<Ground>, Without<Camera2d>),
    >,
    mut ground: Query<(&mut Sprite, &mut Transform), (With<Ground>, Without<Camera2d>)>,
    cine: Option<Res<crate::cinematic::Cine>>,
) {
    let start = Instant::now();
    let b = &mut *backdrop;
    b.choose(wanted(&attacker, &editor, &settings).as_deref());
    let camera = cams.iter_mut().next();
    // Whole screen pixels per picture pixel, enough to cover the window; the horizon on the
    // floor. A picture pixel is `px_mm` of the world across on the screen now.
    let (pw, ph) = (cam.window.x.max(1.0), cam.window.y.max(1.0));
    let k = (pw / W as f32).ceil().max((ph / H as f32).ceil()).max(1.0);
    // (The cinematic shot zooms out with whole pixels: then the picture may not fill the window,
    // and its sides are tiled.)
    let k = cine.as_ref().and_then(|c| c.picture_px()).unwrap_or(k);
    let tile = (W as f32) * k < pw;
    let band_k = (pw / W as f32).ceil().max((ph / H as f32).ceil()).max(1.0);
    let mm_px = (range.cell_mm() as f32) / cam.ppc.max(1e-6);
    let px_mm = k * mm_px;
    let cam_x = camera.as_ref().map_or(0.0, |c| c.1.translation.x);
    // Up and down the same: the picture stays on the screen and each layer moves by its depth,
    // seen as drawn from the height of the camera's own view of the range (`CamState::home`).
    let lift = camera.as_ref().map_or(0.0, |c| c.1.translation.y) - cam.home.y;
    let rise = (lift / px_mm).round() as i32;
    // Where the picture is seen as it was drawn: from the middle of the first tank (or of the
    // range, if there is none). Away from there, what pans has panned.
    let home = range
        .setup
        .tanks
        .first()
        .zip(range.section(0).and_then(|s| s.bounds()))
        .map_or(0.5 * range.params.window_w_mm as f64, |(t, (lo, hi))| {
            t.at.x + 0.5 * (lo.x + hi.x)
        });
    let pan = (cam_x - home as f32) / px_mm;
    // (The back wall is drawn with or without a backdrop. Its shapes only change with the range.)
    if range.is_changed() || b.sheltered.is_none() {
        b.shelter(&range);
    }
    if b.on() && b.draw(time.elapsed_secs(), pan, rise, tile) {
        // (Swapped, not copied: all of it is drawn anew next time.)
        let tiled = if tile {
            Some((&b.tile_image, &mut b.drawn.tile))
        } else {
            None
        };
        for (image, bytes) in [
            (&b.image, &mut b.drawn.back),
            (&b.front_image, &mut b.drawn.front),
        ]
        .into_iter()
        .chain(tiled)
        {
            if let Some(mut img) = images.get_mut(image) {
                match img.data.as_mut() {
                    Some(d) if d.len() == bytes.len() => std::mem::swap(d, bytes),
                    _ => img.data = Some(bytes.clone()),
                }
            }
        }
    }
    let Some(picture) = &b.picture else {
        for e in [b.sprite, b.front_sprite, b.band_sprite]
            .into_iter()
            .chain(b.tiles)
            .flatten()
        {
            if let Ok((_, _, mut shown)) = sprites.get_mut(e) {
                shown.set_if_neq(Visibility::Hidden);
            }
        }
        // (Back to the palette's.)
        let p = pal.cur();
        if let Some((mut c, _)) = camera {
            clear_to(&mut c, p.clear.color());
        }
        for (mut s, mut t) in &mut ground {
            if s.color != p.ground.color() {
                s.color = p.ground.color();
            }
            if t.translation.z != GROUND_Z {
                t.translation.z = GROUND_Z;
            }
        }
        return;
    };
    let (sky0, earth) = (picture.sky0, picture.ground);
    // The two layers on the screen: across the window, the horizon on the floor.
    let size = Vec2::new(W as f32, H as f32) * px_mm;
    let at = Vec2::new(cam_x - 0.5 * size.x, lift - ((H - HORIZON) as f32) * px_mm);
    for (e, z) in [(b.sprite, BACKDROP_Z), (b.front_sprite, FRONT_Z)] {
        let Some(Ok((mut sprite, mut tf, mut shown))) = e.map(|e| sprites.get_mut(e)) else {
            continue;
        };
        let to = at.extend(z);
        if tf.translation != to {
            tf.translation = to;
        }
        if sprite.custom_size != Some(size) {
            sprite.custom_size = Some(size);
        }
        shown.set_if_neq(Visibility::Inherited);
    }
    for (n, e) in b.tiles.into_iter().enumerate() {
        let Some(Ok((mut sprite, mut tf, mut shown))) = e.map(|e| sprites.get_mut(e)) else {
            continue;
        };
        if !tile {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        }
        let side = if n % 2 == 0 { -1.0 } else { 1.0 };
        let z = if n < 2 { BACKDROP_Z } else { FRONT_Z };
        let to = (at + Vec2::X * side * size.x).extend(z);
        if tf.translation != to {
            tf.translation = to;
        }
        if sprite.custom_size != Some(size) {
            sprite.custom_size = Some(size);
        }
        shown.set_if_neq(Visibility::Inherited);
    }
    // The ground band, in the world: its pixels are a whole number of the world's millimetres
    // along, the size a picture pixel has at the zoom that fits the level, laid from the range's
    // left edge on; they move with the world exactly, in pan and in zoom.
    let band_mm = band_k * range.cell_mm() as f32 / cam.fit_ppc.max(1e-6);
    let first = ((cam_x - 0.5 * pw * mm_px) / band_mm).floor() as i64 - 1;
    let count = ((pw * mm_px / band_mm).ceil() as usize + 3).clamp(1, 1 << 14);
    let now = (first, count, band_mm);
    if b.band != now || b.band_fresh {
        let near = &b.drawn.near;
        let mut bytes = vec![0u8; count * BAND_H * 8];
        for (row, out) in bytes.chunks_mut(count * 8).enumerate() {
            for (n, texel) in out.chunks_mut(8).enumerate() {
                let x = (first + n as i64).rem_euclid(W as i64) as usize;
                let from = (row * W + x) * 8;
                if let Some(src) = near.get(from..from + 8) {
                    texel.copy_from_slice(src);
                }
            }
        }
        if let Some(mut img) = images.get_mut(&b.band_image) {
            if img.width() as usize != count {
                *img = layer_image(count, BAND_H);
            }
            img.data = Some(bytes);
        }
        (b.band, b.band_fresh) = (now, false);
    }
    if let Some(Ok((mut sprite, mut tf, mut shown))) = b.band_sprite.map(|e| sprites.get_mut(e)) {
        let to = Vec3::new(
            first as f32 * band_mm,
            -((H - HORIZON) as f32) * band_mm,
            BAND_Z,
        );
        if tf.translation != to {
            tf.translation = to;
        }
        let size = Vec2::new(count as f32, BAND_H as f32) * band_mm;
        if sprite.custom_size != Some(size) {
            sprite.custom_size = Some(size);
        }
        shown.set_if_neq(Visibility::Inherited);
    }
    if let Some((mut c, _)) = camera {
        clear_to(&mut c, Color::srgb(sky0[0], sky0[1], sky0[2]));
    }
    let earth = Color::srgb(earth[0], earth[1], earth[2]);
    for (mut s, mut t) in &mut ground {
        if s.color != earth {
            s.color = earth;
        }
        if t.translation.z != GROUND_BEHIND_Z {
            t.translation.z = GROUND_BEHIND_Z;
        }
    }
    b.ms = start.elapsed().as_secs_f64() * 1e3;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pictures() -> Vec<Picture> {
        scenes().iter().map(Picture::build).collect()
    }

    /// Ten scenes, each built, each moving, all in whole pixels on the 240 x 150 grid.
    #[test]
    fn every_scene_is_drawn_and_moves() {
        let all = pictures();
        assert_eq!(all.len(), 10);
        let mut ids: Vec<&str> = all.iter().map(|p| p.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 10);
        for p in &all {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            p.frame(0.0, 0.0, &mut a);
            assert_eq!(a.len(), W * H);
            // Something has moved a few seconds later; nothing moves between two steps.
            p.frame(3.7, 0.0, &mut b);
            assert_ne!(a, b, "{}: still", p.id);
            assert_eq!(p.state(3.7), p.state(3.7));
            assert!(p.redrawn().next().is_some(), "{}", p.id);
        }
    }

    /// Only what burns or shines glows: everything else stays under the bloom threshold, and
    /// each scene stays darker than the tank in front of it.
    #[test]
    fn only_fire_reaches_the_bloom_threshold() {
        for p in pictures() {
            let mut glowing = 0;
            for n in 0..200 {
                let mut px = Vec::new();
                p.frame(n as f32 * 0.137, n as f32 * 3.1, &mut px);
                glowing += px.iter().filter(|c| c.iter().any(|&v| v > 1.0)).count();
                let mean: f32 =
                    px.iter().map(|c| (c[0] + c[1] + c[2]) / 3.0).sum::<f32>() / px.len() as f32;
                assert!(mean < 0.3, "{}: mean {mean}", p.id);
            }
            let fiery = ["town", "night", "factory", "battle"].contains(&p.id.as_str());
            assert_eq!(glowing > 0, fiery, "{}: {glowing} glowing pixels", p.id);
            let ok = |item: &Item| !item.glows || item.color.iter().all(|&v| v <= 1.0);
            assert!(p.base.iter().chain(p.redrawn()).all(ok));
        }
    }

    /// The sky is stacked bands with a dithered row at each step: 16 of them, never a gradient.
    #[test]
    fn skies_are_sixteen_bands() {
        for p in pictures() {
            let column: Vec<[f32; 3]> = (0..128).map(|y| p.base_px[y * W].c).collect();
            // (Bands are 8 rows; a band's middle rows are its own colour.)
            let mids: Vec<[f32; 3]> = (0..16).map(|b| column[b * 8 + 3]).collect();
            for (b, mid) in mids.iter().enumerate() {
                for (y, c) in column.iter().enumerate().skip(b * 8 + 1).take(5) {
                    assert_eq!(c, mid, "{} row {y}", p.id);
                }
            }
            // A dithered row at each step: neighbours differ along it.
            for b in 1..16 {
                let y = b * 8;
                let (a, c) = (p.base_px[y * W].c, p.base_px[y * W + 1].c);
                assert_ne!(a, c, "{} step {b}", p.id);
            }
        }
    }

    /// The ground the tank stands on moves with the world exactly (depth 1); everything above the
    /// horizon moves less (parallax), the sky and the weather not at all. Panning shifts each
    /// layer by its depth, in whole pixels.
    #[test]
    fn only_the_ground_moves_with_the_world() {
        for p in pictures() {
            assert!(!p.near.is_empty(), "{}: no ground", p.id);
            for i in &p.near {
                assert_eq!(i.depth, 1.0, "{}", p.id);
                assert!(!i.front);
                let (_, y0, _, _) = extent(i);
                assert!(
                    y0 >= BAND_TOP as i32,
                    "{}: ground drawn at row {y0}, above its band",
                    p.id
                );
            }
            for i in p.base.iter().chain(&p.back).chain(&p.front) {
                assert!(
                    (0.0..1.0).contains(&i.depth),
                    "{}: {} above the horizon",
                    p.id,
                    i.depth
                );
            }
            assert!(
                p.back.iter().any(|i| i.depth > 0.0),
                "{}: nothing pans",
                p.id
            );
            let mut shifts = Vec::new();
            p.shifts(100.0, 0, &mut shifts);
            for (i, (s, _)) in p.back.iter().zip(&shifts) {
                assert_eq!(*s, -(100.0 * i.depth).round() as i32);
            }
        }
    }

    /// Up and down the same (Solomon): with the camera risen, each layer above the horizon is
    /// lowered by its depth in whole pixels, the sky not at all, the world's horizon (where the
    /// band takes over) by all of it; what stands on the picture's horizon reaches down to the
    /// world's, so no sky shows under a hill. Below the camera's home, the same the other way.
    #[test]
    fn the_layers_above_the_horizon_rise_by_their_depth() {
        let blank = |d: &Drawn, n: usize| d.back[n * 8 + 6..n * 8 + 8] == [0, 0];
        for p in pictures() {
            for rise in [-20, 0, 12, 30] {
                let mut shifts = Vec::new();
                p.shifts(0.0, rise, &mut shifts);
                for (i, &(across, down)) in p.back.iter().zip(&shifts) {
                    assert_eq!(across, 0);
                    assert_eq!(down, (rise as f32 * i.depth).round() as i32, "{}", p.id);
                }
                let mut placed = Vec::new();
                p.moved(0.0, &mut placed);
                let mut d = Drawn::default();
                p.texture(&placed, &shifts, rise, &mut d, false);
                let ground = (HORIZON as i32 + rise) as usize;
                for x in 0..W {
                    // Nothing below the world's horizon; above it, nothing left open.
                    for y in ground..H {
                        assert!(blank(&d, y * W + x), "{} rise {rise}: row {y}", p.id);
                    }
                    for y in 0..ground {
                        assert!(
                            !blank(&d, y * W + x),
                            "{} rise {rise}: hole at {x},{y}",
                            p.id
                        );
                    }
                }
                // The sky stays where it is (its top row is no layer's).
                assert_eq!(d.back[..W * 8], {
                    let mut d0 = Drawn::default();
                    let mut s0 = Vec::new();
                    p.shifts(0.0, 0, &mut s0);
                    p.texture(&placed, &s0, 0, &mut d0, false);
                    d0.back[..W * 8].to_vec()
                });
            }
            // Raised, the gap under the far layers is filled with what stands on the horizon,
            // not the sky behind it: just above the world's horizon is what was just above the
            // picture's own.
            let column = |rise: i32, y: usize, x: usize| {
                let mut shifts = Vec::new();
                p.shifts(0.0, rise, &mut shifts);
                let mut placed = Vec::new();
                p.moved(0.0, &mut placed);
                let mut d = Drawn::default();
                p.texture(&placed, &shifts, rise, &mut d, false);
                d.back[(y * W + x) * 8..(y * W + x) * 8 + 6].to_vec()
            };
            let low = HORIZON - 1;
            let mut same = 0;
            for x in 0..W {
                same += (column(30, low + 30, x) == column(0, low, x)) as usize;
            }
            assert!(same > W * 9 / 10, "{}: {same} of {W} columns", p.id);
        }
    }

    /// Columns and rows an item covers: first and one past the last.
    fn extent(i: &Item) -> (i32, i32, i32, i32) {
        match &i.shape {
            Shape::Rect { x, y, w, h } => (*x, *y, x + w, y + h),
            Shape::Spans(s) => (
                s.iter().map(|r| r.1).min().unwrap_or(0),
                s.iter().map(|r| r.0).min().unwrap_or(0),
                s.iter().map(|r| r.2).max().unwrap_or(0),
                s.iter().map(|r| r.0).max().unwrap_or(0) + 1,
            ),
        }
    }

    /// Haze: far layers are close to the sky's colour at the horizon, the middle ones further from
    /// it, the ground in front furthest.
    #[test]
    fn far_layers_fade_into_the_sky() {
        let area = |i: &Item| -> f32 {
            match &i.shape {
                Shape::Rect { w, h, .. } => (w * h) as f32,
                Shape::Spans(s) => s.iter().map(|&(_, a, b)| (b - a) as f32).sum(),
            }
        };
        let mean = |items: &mut dyn Iterator<Item = &Item>| {
            let (mut sum, mut n) = ([0.0f32; 3], 0.0f32);
            for i in items.filter(|i| !i.glows) {
                let w = area(i) * i.alpha;
                sum = [0, 1, 2].map(|k| sum[k] + i.color[k] * w);
                n += w;
            }
            assert!(n > 0.0);
            sum.map(|v| v / n)
        };
        let off = |a: [f32; 3], b: [f32; 3]| {
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
        };
        let mut wrong = Vec::new();
        for p in pictures() {
            let sky = p.horizon;
            let far = mean(&mut p.back.iter().filter(|i| i.depth > 0.0 && i.depth <= 0.1));
            let mid = mean(&mut p.back.iter().filter(|i| i.depth > 0.1));
            let (far_c, mid_c) = (far, mid);
            let (far, mid, near) = (off(far, sky), off(mid, sky), off(p.ground, sky));
            if !(far < mid && mid < near) {
                let hex = |c: [f32; 3]| {
                    c.map(|v| format!("{:02X}", (v * 255.0).round() as u8))
                        .concat()
                };
                wrong.push(format!(
                    "{}: far {far:.3} ({}), middle {mid:.3} ({}), ground {near:.3} ({}), sky {}",
                    p.id,
                    hex(far_c),
                    hex(mid_c),
                    hex(p.ground),
                    hex(sky)
                ));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Every level has a scene, and every scene it names exists.
    #[test]
    fn every_level_has_a_backdrop() {
        let levels =
            overmatch_core::attack::Levels::embedded(&overmatch_core::GameData::embedded());
        let ids: Vec<String> = scenes().iter().map(|d| d.id.clone()).collect();
        for l in &levels.levels {
            let b = l
                .backdrop
                .as_ref()
                .unwrap_or_else(|| panic!("{} has none", l.id));
            assert!(ids.contains(b), "{}: no scene {b}", l.id);
        }
    }

    /// How long working out a tank's inside takes (once, when a tank is placed). A timing.
    #[test]
    #[ignore = "timing: run under the bench lock"]
    fn insides_are_quick() {
        let data = overmatch_core::GameData::embedded();
        for tank in &data.tanks {
            let solids = parts(tank.section(overmatch_core::Facing::Front), &data);
            let t0 = std::time::Instant::now();
            std::hint::black_box(Enclosed::new(
                &solids,
                V2::new(3000.0, 0.0),
                2.0,
                None,
                None,
            ));
            println!(
                "{:10} {:.1} ms at 2 mm",
                tank.id,
                t0.elapsed().as_secs_f64() * 1e3
            );
        }
    }

    /// Every crew seat of every tank, in both cuts and at both cell sizes, is inside its tank,
    /// and the air round the tank is not.
    #[test]
    fn tanks_shut_in_their_crew() {
        let data = overmatch_core::GameData::embedded();
        for tank in &data.tanks {
            for facing in [overmatch_core::Facing::Front, overmatch_core::Facing::Side] {
                let section = tank.section(facing);
                let solids = parts(section, &data);
                for mm in overmatch_core::testing::cells().into_iter().map(f64::from) {
                    let at = V2::new(3000.0, 0.0);
                    let e = Enclosed::new(&solids, at, mm, None, None);
                    let cell = |p: V2| ((p.x / mm) as usize, (p.y / mm) as usize);
                    for seat in section.crew.iter().chain(&section.crew_behind) {
                        let (i, j) = cell(seat.at + at + V2::new(0.0, 300.0));
                        assert!(
                            e.inside(i, j),
                            "{} {facing:?} {mm} mm: {} out in the open",
                            tank.id,
                            seat.role
                        );
                    }
                    // The air at the corners of its box is outside, and so is most of the box.
                    assert!(!e.inside(e.i0, e.j0) && !e.inside(e.i0 + e.w - 1, e.j0 + e.h - 1));
                    let shut =
                        e.inside.iter().filter(|&&s| s).count() as f64 / e.inside.len() as f64;
                    assert!(shut < 0.9, "{} {facing:?}: {shut:.2} of its box", tank.id);
                }
            }
        }
    }

    /// Every tank says what colour it is painted inside.
    #[test]
    fn every_tank_has_an_interior_paint() {
        let data = overmatch_core::GameData::embedded();
        for tank in &data.tanks {
            let paint = tank
                .interior_paint
                .as_deref()
                .unwrap_or_else(|| panic!("{}: no interior_paint", tank.id));
            let ok = paint.len() == 7
                && paint.starts_with('#')
                && paint[1..].chars().all(|c| c.is_ascii_hexdigit());
            assert!(ok, "{}: {paint} is not #RRGGBB", tank.id);
        }
    }

    /// Lengthwise, the running gear is drawn beside the cut: the track runs along the ground and
    /// round the wheels, every wheel shows, all of it dim and none of it over the tank or inside it.
    #[test]
    fn the_running_gear_is_drawn_beside_a_lengthwise_cut() {
        let data = overmatch_core::GameData::embedded();
        for tank in &data.tanks {
            let gear = tank.running_gear.as_ref().unwrap();
            let solids = parts(&tank.front, &data);
            for mm in overmatch_core::testing::cells().into_iter().map(f64::from) {
                let at = V2::new(3000.0, 0.0);
                let e = Enclosed::new(&solids, at, mm, None, Some(gear));
                let what = format!("{} at {mm} mm", tank.id);
                let cell = |p: V2| (((p.x + at.x) / mm) as usize, ((p.y + at.y) / mm) as usize);
                // The track under the middle road wheel, on the ground.
                let w = gear.wheels[gear.wheels.len() / 2];
                let (i, _) = cell(V2::new(w.x, 0.0));
                assert!(
                    (0..3).any(|j| e.track(i, j)),
                    "{what}: no track on the ground"
                );
                for (c, _, part) in gear.circles() {
                    let (i, j) = cell(c);
                    let shown = e.gear(i, j).is_some() || e.inside(i, j) || e.covers(i, j);
                    assert!(shown, "{what}: {part:?} at {c:?} is not drawn");
                }
                for j in e.j0..e.j0 + e.h {
                    for i in e.i0..e.i0 + e.w {
                        if let Some(c) = e.gear(i, j) {
                            assert!(
                                !e.inside(i, j) && !e.covers(i, j),
                                "{what}: drawn over the tank"
                            );
                            assert!(c.iter().all(|&v| v < 0.3), "{what}: {c:?}");
                        }
                    }
                }
                // Not across, where the cut goes through it and it is cells.
                let side = Enclosed::new(&parts(&tank.side, &data), at, mm, None, None);
                assert!(side.gear.iter().all(|&g| g == 0));
            }
        }
    }

    /// The back wall: behind every crew seat, never where the tank's shell is (where that is shot
    /// away, the scene shows), dim, darker near the armor, with ribs and rivets on it.
    #[test]
    fn the_back_wall_is_inside_and_dim() {
        let data = overmatch_core::GameData::embedded();
        for tank in &data.tanks {
            let paint = tank.interior_paint.as_deref().map(hex);
            for facing in [overmatch_core::Facing::Front, overmatch_core::Facing::Side] {
                let section = tank.section(facing);
                let solids = parts(section, &data);
                for mm in overmatch_core::testing::cells().into_iter().map(f64::from) {
                    let at = V2::new(3000.0, 0.0);
                    let e = Enclosed::new(&solids, at, mm, paint, None);
                    let cell = |p: V2| ((p.x / mm) as usize, (p.y / mm) as usize);
                    for seat in section.crew.iter().chain(&section.crew_behind) {
                        let (i, j) = cell(seat.at + at + V2::new(0.0, 300.0));
                        assert!(
                            e.wall(i, j).is_some(),
                            "{} {facing:?} {mm} mm: no wall behind {}",
                            tank.id,
                            seat.role
                        );
                    }
                    let mut seen = [false; WALL_LOOKS];
                    for j in e.j0..e.j0 + e.h {
                        for i in e.i0..e.i0 + e.w {
                            let k = (j - e.j0) * e.w + (i - e.i0);
                            if let Some(c) = e.wall(i, j) {
                                assert!(e.inside(i, j));
                                seen[e.wall[k] as usize - 1] = true;
                                // (Under the bloom threshold.)
                                assert!(c.iter().all(|&v| v < 1.0), "{}: {c:?}", tank.id);
                            }
                            if !e.inside(i, j) {
                                assert!(!e.covers(i, j));
                            }
                        }
                    }
                    // Shaded next to the armor, plain further off, ribs and rivets somewhere.
                    assert!(seen[BY_ARMOR], "{}: no shade by the armor", tank.id);
                    assert!(seen[AWAY], "{} {facing:?} {mm} mm: no plain wall", tank.id);
                    assert!(
                        seen[AWAY + 1] && seen[AWAY + 3],
                        "{} {facing:?} {mm} mm: no ribs or rivets",
                        tank.id
                    );
                    // The shell's own cells show the scene once shot away.
                    let shell = section
                        .solids(&data)
                        .into_iter()
                        .find(|s| matches!(s.from, overmatch_core::tank::Origin::Armor(_)));
                    let p = shell.unwrap().shape.outline()[0] + at;
                    let mid = shell_cell(&e, cell(p));
                    assert!(
                        mid.is_some_and(|(i, j)| !e.covers(i, j)),
                        "{}: the shell is wall",
                        tank.id
                    );
                }
            }
        }
    }

    /// The back wall is the tank's own paint only lightly dimmed (a third of the way toward the
    /// scene's dark, the CutawaySpec board), darker by the armor, and what lies behind the cut is
    /// between its own paint and the wall's.
    #[test]
    fn the_back_wall_is_lightly_dimmed() {
        let ivory = hex("#E4D9BC");
        let table = lin_table();
        let c = wall_colors(ivory);
        let want = lin(toward(ivory, SCENE_DARK, 0.32), &table);
        assert!(
            (0..3).all(|k| (c[AWAY][k] - want[k]).abs() < 1e-3),
            "{:?}",
            c[AWAY]
        );
        assert!((0..3).all(|k| c[BY_ARMOR][k] < c[AWAY][k]));
        // Light: brighter than half the paint (linear), so it never reads as a black hole.
        let paint = lin(ivory, &table);
        assert!((0..3).all(|k| c[AWAY][k] > 0.4 * paint[k]), "{:?}", c[AWAY]);
        let solids = parts(
            overmatch_core::GameData::embedded()
                .tank("tiger")
                .unwrap()
                .section(overmatch_core::Facing::Front),
            &overmatch_core::GameData::embedded(),
        );
        let at = V2::new(3000.0, 0.0);
        let behind = [Behind {
            name: "Radio".into(),
            shape: overmatch_core::Shape::Polygon {
                points: vec![
                    V2::new(1000.0, 1250.0),
                    V2::new(1280.0, 1250.0),
                    V2::new(1280.0, 1500.0),
                    V2::new(1000.0, 1500.0),
                ],
            },
            paint: "#4E5A48".into(),
        }];
        let e = Enclosed::new(&solids, at, 4.0, Some(ivory), None).with_behind(&behind, at, 4.0);
        let mid = e.wall(
            ((1140.0 + at.x) / 4.0) as usize,
            ((1375.0 + at.y) / 4.0) as usize,
        );
        let want = lin(
            toward(hex("#4E5A48"), wall_paint(ivory), BEHIND_TOWARD),
            &table,
        );
        let mid = mid.expect("the radio is drawn");
        assert!(
            (0..3).all(|k| (mid[k] - want[k]).abs() < 1e-3),
            "{mid:?} {want:?}"
        );
    }

    /// What lies off the cut is drawn only where the back wall shows (never over armor, the scene
    /// or a bore), in its own dimmed colour with a darker edge, and never brighter than the wall
    /// may be.
    #[test]
    fn what_lies_behind_the_cut_is_on_the_wall_only() {
        let data = overmatch_core::GameData::embedded();
        let mut drawn_any = false;
        for tank in &data.tanks {
            for facing in [overmatch_core::Facing::Front, overmatch_core::Facing::Side] {
                let section = tank.section(facing);
                if section.behind.is_empty() {
                    continue;
                }
                let solids = parts(section, &data);
                let mm = 4.0;
                let at = V2::new(3000.0, 0.0);
                let bare = Enclosed::new(&solids, at, mm, None, None);
                let e =
                    Enclosed::new(&solids, at, mm, None, None).with_behind(&section.behind, at, mm);
                let (mut inner, mut edge) = (0, 0);
                for j in e.j0..e.j0 + e.h {
                    for i in e.i0..e.i0 + e.w {
                        let k = (j - e.j0) * e.w + (i - e.i0);
                        let b = e.behind[k];
                        if b == 0 {
                            assert_eq!(e.wall(i, j), bare.wall(i, j));
                            continue;
                        }
                        // Only on the wall, and the wall still shows there (in another colour).
                        assert!(
                            bare.wall(i, j).is_some(),
                            "{} {facing:?}: off the wall",
                            tank.id
                        );
                        let c = e.wall(i, j).unwrap();
                        assert!(c.iter().all(|&v| v < 1.0), "{}: {c:?}", tank.id);
                        if (b as usize - 1) % BEHIND_LOOKS == 3 {
                            edge += 1
                        } else {
                            inner += 1
                        }
                    }
                }
                assert!(
                    inner > 0 && edge > 0,
                    "{} {facing:?}: {inner} inner, {edge} edge",
                    tank.id
                );
                drawn_any = true;
            }
        }
        assert!(drawn_any, "no tank draws anything behind its cut");
    }

    /// A cell of the shell near (i, j) (a corner of a plate sits on its edge).
    fn shell_cell(e: &Enclosed, (i, j): (usize, usize)) -> Option<(usize, usize)> {
        (0..9)
            .map(|q| (i + q % 3 - 1, j + q / 3 - 1))
            .find(|&(i, j)| e.inside(i, j) && !e.covers(i, j))
    }

    /// At most 0.3 ms a frame on average over ten seconds at 120 fps, the texture's bytes included.
    /// A timing: run it alone, under the bench lock.
    #[test]
    #[ignore = "timing: run under the bench lock"]
    fn backdrops_fit_their_budget() {
        for p in pictures() {
            let (mut placed, mut shifts, mut drawn) = (Vec::new(), Vec::new(), Drawn::default());
            let frames = 1200;
            let (mut each, mut drawn_n) = (Vec::with_capacity(frames), 0);
            let start = std::time::Instant::now();
            for n in 0..frames {
                let t0 = std::time::Instant::now();
                // (The camera panning all the while, two pixels of the picture a second.)
                let moved = p.moved(n as f32 / 120.0, &mut placed);
                let was = shifts.clone();
                p.shifts(n as f32 / 60.0, 0, &mut shifts);
                if moved || shifts != was {
                    p.texture(&placed, &shifts, 0, &mut drawn, false);
                    std::hint::black_box(&drawn.back);
                    drawn_n += 1;
                }
                each.push(t0.elapsed().as_secs_f64() * 1e3);
            }
            let ms = start.elapsed().as_secs_f64() * 1e3 / frames as f64;
            each.sort_by(f64::total_cmp);
            let (p99, worst) = (each[frames * 99 / 100], each[frames - 1]);
            println!(
                "{:8} {ms:.3} ms a frame, 99% {p99:.3}, worst {worst:.3} ms, drawn {drawn_n} of {frames}",
                p.id
            );
            assert!(ms <= 0.3, "{}: {ms:.3} ms", p.id);
        }
    }
}
