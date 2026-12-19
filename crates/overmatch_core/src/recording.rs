//! A shot recorded as it is simulated, to be played back at a steady rate.
//!
//! The sim runs as fast as it can; what is on screen is read from the recording. Frames are
//! taken closely enough for the slowest playback speed. Everything is stored as it is drawn
//! (a byte or so per cell and quantity), and only what changed: each grid chunk has its own
//! list of versions, so any frame can be shown directly, forward or backward. They are kept packed,
//! without loss (`pack`).
//!
//! Recording only reads the sim. It is not a replay: re-running the inputs is (`session`).

use crate::aim::Cells;
use crate::attack::{Progress, Rules};
use crate::crew::Place;
use crate::data::{AIR, MatId};
use crate::debris::DebrisKind;
use crate::dummy::Look;
use crate::events::{EventKind, SimEvent};
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK, Grid};
use crate::hash::Fnv;
use crate::modules::{CellSeen, ModuleCard, ModuleRules, TankModules, TankState};
use crate::outcome::{Outcome, ShotReport};
use crate::pack::{KEY_EVERY, pack, pack_sparse, unpack};
use crate::plane::{Flags, PAGE};
use crate::session::Session;
use crate::share::share;
use crate::shell::{Body, BodyKind, ShellCell};
use crate::sim::{Sim, SimPhase};
use crate::stood::Stood;
use crate::tracks::{Stretch, Tracker};
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::{PI, TAU};
use std::sync::Arc;

/// The numbers of the specks that show squash heads' pads: after any particle's.
const PAD_IDS: u32 = 0x8000_0000;

/// Sim time per display second at 1x, for each part of a shot (placeholders, all here):
/// - `FLIGHT` while the fired shell flies freely (1/250 of real time);
/// - easing down to `SLOW` over the last `EASE_S` of sim time before its first contact, which the
///   recorder sees coming in the cells ahead of it;
/// - `SLOW` from then until it has stopped, gone out of the range or broken up (1/1000);
/// - then one smooth ramp up to `SETTLING`, normal speed, over `RAMP_S` of display time, which
///   holds until the next shot. Chunks that hit something, spall on the crew or falling dummies
///   never slow the display down again.
pub const FLIGHT: f64 = 1.0 / 250.0;
pub const SLOW: f64 = 1e-3;
pub const SETTLING: f64 = 1.0;
/// How long before its first contact the display begins to slow down, s of sim time. (At 1/250
/// to 1/1000 that is about a third of a second on screen.)
pub const EASE_S: f64 = 0.6e-3;
/// How long the ramp up to normal speed takes on screen, s.
pub const RAMP_S: f64 = 0.5;

/// 0 to 1 and back, with no corner at either end.
fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The rate with the first contact `tau` s of sim time ahead: `FLIGHT` far from it, `SLOW` there,
/// in between evenly on a log scale (as the eye sees speed).
pub fn approach_rate(tau: f64) -> f64 {
    SLOW * (FLIGHT / SLOW).powf(smooth(tau / EASE_S))
}

/// The rate `u` s into the ramp up from `from`.
pub fn ramp_rate(from: f64, u: f64) -> f64 {
    from * (SETTLING / from).powf(smooth(u / RAMP_S))
}

/// Display time that `dt` s of sim time take on the ramp up from `from`, `u` s into it. Moves
/// `u` on. (Past its end, at `SETTLING`.)
fn ramp_time(from: f64, u: &mut f64, mut dt: f64) -> f64 {
    let mut s = 0.0;
    while dt > 0.0 && *u < RAMP_S {
        let h = (1e-3f64).min(RAMP_S - *u);
        let r = ramp_rate(from, *u + 0.5 * h);
        if r * h >= dt {
            let h = dt / r;
            (*u, s) = (*u + h, s + h);
            return s;
        }
        (*u, s, dt) = (*u + h, s + h, dt - r * h);
    }
    s + dt / SETTLING
}

/// How long until the fired shell `b` first touches anything, s of sim time, looking no further
/// than `most`: along its path, across its width, through the cells, down to the ground, and at
/// the crew and loose bodies (by a circle round each).
fn contact_in(sim: &Sim, b: &Body, most: f64) -> f64 {
    let speed = b.speed();
    if speed < 1.0 {
        return 0.0;
    }
    let way = b.vel * (1.0 / speed);
    let (cell, r) = (sim.cell_mm, b.radius());
    let half = b.half_width().max(0.5 * cell);
    let reach = speed * most * 1e3;
    let g = &sim.grid;
    let mut best = reach;
    // (Only what lies across the path: the crew and bodies at rest.)
    let from = b.com_world();
    let loose = sim.loose(&sim.data).into_iter().filter(|l| {
        let to = l.at - from;
        to.dot(way) > -l.r && to.dot(way) < reach + r + l.r && to.dot(way.perp()).abs() < l.r + half
    });
    // (Bodies by their cells, once; the crew by point, as the cells are.)
    let mut crew = Vec::new();
    for l in loose {
        match l.body_ahead(from, way, half) {
            Some(first) => best = first.map_or(best, |d| best.min(d - r)),
            None => crew.push(l),
        }
    }
    let lanes = (2.0 * half / cell).ceil().max(1.0) as usize;
    for lane in 0..=lanes {
        let o = b.com_world() + way.perp() * (2.0 * half * lane as f64 / lanes as f64 - half);
        let mut t = 0.0;
        while t - r < best {
            let p = o + way * t;
            if p.y <= 0.0 {
                best = best.min(t - r);
                break;
            }
            let solid = g
                .cell_at(p.x, p.y)
                .is_some_and(|(i, j)| g.mat[g.idx(i, j)] != AIR);
            if solid || crew.iter().any(|l| l.meets(p)) {
                best = best.min(t - r);
                break;
            }
            t += 0.5 * cell;
        }
    }
    (best.max(0.0) * 1e-3 / speed).min(most)
}

/// A shell slower than this has stopped, as far as there is anything to see of it, m/s. (Into
/// steel, it has 1 % of its energy left and less than a millimetre to go.)
const SPENT_M_S: f64 = 50.0;

/// What the shell has turned into (see `marks`) has slowed down below this, m/s, as far as slow
/// playback goes. (Placeholder: at 1/1000 it still crosses 15 cm of the screen in a second at the
/// impact zoom. At 50 m/s, the shell's own, an APHE burst kept playback slow for 38 s on screen; at
/// 150, 5 to 12 s for every kind of shell.)
const SLOWED_M_S: f64 = 150.0;

/// A shell that has gone this far past the last thing it touched, with nothing ahead of it, is as
/// good as out of the range, mm.
const GONE_MM: f64 = 1500.0;

/// Has this shell left everything behind? (The range is much longer than what stands in it, and
/// nothing would be seen for a long time but a shell flying off.)
/// `last` is where it last touched something, or came in.
fn gone(sim: &Sim, b: &Body, last: V2) -> bool {
    (b.pos - last).len() >= GONE_MM && nothing_ahead(sim, b.pos, b.vel, b.radius(), Some(b.id))
}

/// Is there nothing ahead of something at `pos` going at `vel` (`radius` round, mm; `id` its
/// own if it is a body) that it could still meet: no material, no piece it would catch up with
/// and no crew?
fn nothing_ahead(sim: &Sim, pos: V2, vel: V2, radius: f64, id: Option<u32>) -> bool {
    let g = &sim.grid;
    let way = vel * (1.0 / vel.len().max(1e-9));
    // (By chunks, and a chunk to either side of its path: near misses count as something ahead.)
    let step = 0.5 * CHUNK as f64 * sim.cell_mm;
    let wide = radius + 2.0 * step;
    let lanes = (2.0 * wide / step).ceil() as usize;
    for lane in 0..=lanes {
        let mut p = pos + way.perp() * (2.0 * wide * lane as f64 / lanes as f64 - wide);
        // (One beside the range comes in later, if at all.)
        while let Some((i, j)) = g.cell_at(p.x, p.y.max(0.0)) {
            if !g.mat.is_blank(g.tile(j / CHUNK * g.chunks_w + i / CHUNK)) {
                return false;
            }
            p = p + way * step;
        }
    }
    let near = |at: V2| {
        let d = at - pos;
        d.dot(way) > 0.0 && d.cross(way).abs() < 300.0
    };
    // Pieces that it will catch up with. (A plug flies along in front of it.)
    let caught = |o: &Body| {
        let lies = o.alive && !o.exited && (o.asleep || (vel - o.vel).dot(way) > SPENT_M_S);
        lies && Some(o.id) != id && near(o.pos)
    };
    if sim.bodies.iter().any(caught) {
        return false;
    }
    !(0..sim.crew.dummies.len()).any(|k| sim.crew.places(k).iter().any(|p| near(p.pos)))
}

/// Does anything that the fired shell has turned into (see `marks`) still fly: not yet slowed down
/// (`SLOWED_M_S`), and not yet gone (`GONE_MM` from where it came from, with nothing ahead of it)? `gone`:
/// pieces and particles (false, true) already found gone, which they stay: they only fly off.
fn marked_flies(sim: &Sim, last: Option<V2>, gone: &mut BTreeSet<(bool, u32)>) -> bool {
    let marks = &sim.marks;
    let bodies = sim.bodies.iter().filter(|b| {
        b.alive
            && !b.exited
            && !b.asleep
            && !b.primary
            && b.speed() > SLOWED_M_S
            && marks.body(b.id)
    });
    for b in bodies {
        if gone.contains(&(false, b.id)) {
            continue;
        }
        // (Pieces come from where the shell hit.)
        if !self::gone(sim, b, last.unwrap_or(b.pos)) {
            return true;
        }
        gone.insert((false, b.id));
    }
    let fast = |d: &&crate::debris::Debris| {
        d.alive && !d.resting && d.speed() as f64 > SLOWED_M_S && marks.particle(d.id)
    };
    for d in sim.debris.iter().filter(fast) {
        if gone.contains(&(true, d.id)) {
            continue;
        }
        let (at, v) = (
            V2::new(d.x as f64, d.y as f64),
            V2::new(d.vx as f64, d.vy as f64),
        );
        let from = V2::new(d.ox as f64, d.oy as f64);
        if (at - from).len() < GONE_MM || !nothing_ahead(sim, at, v, 0.0, None) {
            return true;
        }
        gone.insert((true, d.id));
    }
    false
}

/// Is the shell that was fired last still on its way: not stopped, out of the range or broken up?
fn under_way(sim: &Sim, last: Option<V2>) -> bool {
    let flies = |b: &Body| {
        b.alive
            && !b.exited
            && !b.asleep
            && b.speed() > SPENT_M_S
            && !gone(sim, b, last.unwrap_or(b.pos))
    };
    sim.report.outcome != Some(Outcome::Shattered)
        && sim.bodies.iter().any(|b| b.primary && flies(b))
}

/// What is going on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Motion {
    /// Nothing moves and nothing cools.
    Idle,
    /// Only heat is left.
    Cooling,
    /// Only dummies are still falling.
    Falling,
    /// Pieces are flying or falling.
    Settling,
    /// A shell is in the air.
    Flight,
    /// Contact, or stress waves in a plate.
    Impact,
}

impl Motion {
    pub fn of(sim: &Sim) -> Motion {
        let moving = |b: &&Body| b.alive && !b.exited && !b.asleep;
        match sim.phase() {
            SimPhase::Impact => Motion::Impact,
            SimPhase::Idle => Motion::Idle,
            _ => {
                let mut bodies = sim.bodies.iter().filter(moving).peekable();
                let any = bodies.peek().is_some();
                if bodies.any(|b| b.kind == BodyKind::Shell && b.speed() > SPENT_M_S) {
                    Motion::Flight
                } else if any || sim.debris.iter().any(|d| d.alive && !d.resting) {
                    Motion::Settling
                } else if sim.crew.moving() {
                    Motion::Falling
                } else {
                    Motion::Cooling
                }
            }
        }
    }

    /// Recorded frames per display second at 1x: one for each frame at 120 fps and 0.05x.
    fn density(self) -> f64 {
        match self {
            Motion::Cooling => 30.0,
            _ => 2400.0,
        }
    }
}

/// The most display time between two frames while something moves, s.
const LONGEST_WAIT_S: f64 = 0.05;

/// During an impact, how far the fastest body goes between two looks at the cells, in cells.
const LOOK_EVERY_CELLS: f64 = 0.25;

/// How a grid cell looks, apart from stress and heat.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct CellLook {
    /// Plate it came from, 1-based; 0 = none.
    pub owner: u16,
    pub mat: MatId,
    cover: u8,
    sound: u8,
    /// 0 = none (inside the material), else the direction in 1/254 turns.
    normal: u8,
}

impl CellLook {
    /// What all cells of a chunk look like, if that is the same and takes no looking at each.
    fn of_all(g: &Grid, tile: usize, k: usize) -> Option<Self> {
        let f = [&g.integ, &g.crush, &g.eat, &g.cover, &g.nx, &g.ny];
        let same = g.mat.uniform(tile).is_some()
            && g.owner.uniform(tile).is_some()
            && f.iter().all(|p| p.uniform(tile).is_some());
        same.then(|| Self::of(g, k))
    }

    fn of(g: &Grid, k: usize) -> Self {
        if g.mat[k] == AIR {
            return Self::default();
        }
        let (nx, ny) = (g.nx[k], g.ny[k]);
        let normal = if nx == 0.0 && ny == 0.0 {
            0
        } else {
            let turn = ny.atan2(nx) / std::f32::consts::TAU + 0.5;
            1 + (turn * 254.0).round() as u8 % 254
        };
        CellLook {
            owner: g.owner[k],
            mat: g.mat[k],
            cover: (g.cover[k].clamp(0.0, 1.0) * 255.0).round() as u8,
            sound: g.sound_code(k),
            normal,
        }
    }
    pub fn cover(self) -> f32 {
        self.cover as f32 / 255.0
    }
    /// How whole it is: 1 = undamaged, 0 = all crushed or eaten away.
    pub fn sound(self) -> f32 {
        self.sound as f32 / 255.0
    }
    /// Outward normal at a surface.
    pub fn normal(self) -> Option<(f32, f32)> {
        (self.normal > 0).then(|| {
            let turn = (self.normal - 1) as f32 / 254.0 - 0.5;
            let (s, c) = (turn * std::f32::consts::TAU).sin_cos();
            (c, s)
        })
    }
}

/// Stress on a logarithmic scale, 1 MPa to 60 GPa in steps of 9%. Compression positive.
pub fn stress_code(mpa: f32) -> i8 {
    if mpa.abs() < 1.0 {
        return 0;
    }
    let q = (mpa.abs().log2() * 8.0).round().clamp(1.0, 127.0) as i8;
    if mpa > 0.0 { q } else { -q }
}

pub fn stress_mpa(code: i8) -> f32 {
    if code == 0 {
        return 0.0;
    }
    let p = 2f32.powf(code.unsigned_abs() as f32 / 8.0);
    if code > 0 { p } else { -p }
}

/// Temperature above ambient, finer where it is cool: under 1 K at first, 19 K at 3500 K.
pub fn heat_code(kelvin: f32) -> u8 {
    if kelvin <= AMBIENT_K + 0.5 {
        return 0;
    }
    let x = ((kelvin - AMBIENT_K) / HEAT_SPAN_K).clamp(0.0, 1.0);
    (x.powf(1.0 / 1.5) * 255.0).round() as u8
}

pub fn heat_kelvin(code: u8) -> f32 {
    AMBIENT_K + HEAT_SPAN_K * (code as f32 / 255.0).powf(1.5)
}

const HEAT_SPAN_K: f32 = 3200.0;

type Solid = [CellLook; PAGE];
type Stress = [i8; PAGE];
type Heat = [u8; PAGE];

/// A picture of a chunk as bytes, each kind of them together.
trait Page: Sized {
    const BYTES: usize;
    /// It is much the same from one version to the next.
    const STEADY: bool = true;
    fn to_bytes(&self) -> Vec<u8>;
    fn from_bytes(b: &[u8]) -> Self;
}

impl Page for Solid {
    const BYTES: usize = 6 * PAGE;
    fn to_bytes(&self) -> Vec<u8> {
        let mut b = vec![0; Self::BYTES];
        for (q, c) in self.iter().enumerate() {
            let [low, high] = c.owner.to_le_bytes();
            let all = [low, high, c.mat, c.cover, c.sound, c.normal];
            for (plane, v) in all.into_iter().enumerate() {
                b[plane * PAGE + q] = v;
            }
        }
        b
    }
    fn from_bytes(b: &[u8]) -> Self {
        let b: [&[u8]; 6] = std::array::from_fn(|plane| &b[plane * PAGE..][..PAGE]);
        std::array::from_fn(|q| CellLook {
            owner: u16::from_le_bytes([b[0][q], b[1][q]]),
            mat: b[2][q],
            cover: b[3][q],
            sound: b[4][q],
            normal: b[5][q],
        })
    }
}

impl Page for Stress {
    const BYTES: usize = PAGE;
    const STEADY: bool = false;
    fn to_bytes(&self) -> Vec<u8> {
        self.iter().map(|&v| v as u8).collect()
    }
    fn from_bytes(b: &[u8]) -> Self {
        std::array::from_fn(|q| b[q] as i8)
    }
}

impl Page for Heat {
    const BYTES: usize = PAGE;
    fn to_bytes(&self) -> Vec<u8> {
        self.to_vec()
    }
    fn from_bytes(b: &[u8]) -> Self {
        std::array::from_fn(|q| b[q])
    }
}

/// A debris particle as drawn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Speck {
    pub x: f32,
    pub y: f32,
    vx: f32,
    vy: f32,
    pub mat: MatId,
    heat: u8,
    pub kind: DebrisKind,
}

impl Speck {
    /// Where it is `dt` seconds after its frame.
    pub fn after(self, dt: f32) -> (f32, f32) {
        (
            self.x + self.vx * dt * 1000.0,
            self.y + self.vy * dt * 1000.0,
        )
    }
    pub fn temp(self) -> f32 {
        heat_kelvin(self.heat)
    }
}

/// The particles of a frame, packed: alone, or as what has become of those of another.
#[derive(Debug, Default)]
struct Specks {
    key: Option<Arc<Specks>>,
    /// Time since then, s.
    dt: f32,
    len: usize,
    data: Box<[u8]>,
}

/// Bytes that describe a particle: which one of the key's it is (2), place and speed (4 x 4), and
/// the rest.
const SPECK_BYTES: usize = 21;
/// In place of a number: it is not among the key's.
const NEW: u16 = u16::MAX;

impl Speck {
    const NONE: Speck = Speck {
        x: 0.0,
        y: 0.0,
        vx: 0.0,
        vy: 0.0,
        mat: AIR,
        heat: 0,
        kind: DebrisKind::Spall,
    };

    /// What it would be `dt` later if nothing happened to it.
    fn expected(self, dt: f32) -> Speck {
        let (x, y) = self.after(dt);
        Speck { x, y, ..self }
    }

    fn words(self) -> [u32; 4] {
        [self.x, self.y, self.vx, self.vy].map(f32::to_bits)
    }
}

impl Specks {
    /// `all` with the number of each among those of the key.
    fn pack(all: &[Speck], of: &[u16], key: Option<(&Arc<Specks>, &[Speck])>, dt: f32) -> Self {
        let n = all.len();
        let mut b = vec![0u8; n * SPECK_BYTES];
        let mut next = 0u16;
        for (i, (s, &k)) in all.iter().zip(of).enumerate() {
            let mut put = |plane: usize, v: u8| b[plane * n + i] = v;
            let was = match key {
                Some((_, key)) if k != NEW => key[k as usize].expected(dt),
                _ => Speck::NONE,
            };
            // (Mostly they follow in the same order.)
            let step = k.wrapping_sub(next).to_le_bytes();
            put(0, step[0]);
            put(1, step[1]);
            if k != NEW {
                next = k + 1;
            }
            for (w, (now, was)) in s.words().into_iter().zip(was.words()).enumerate() {
                let d = now.wrapping_sub(was) as i32;
                let d = ((d << 1) ^ (d >> 31)) as u32;
                for (p, v) in d.to_le_bytes().into_iter().enumerate() {
                    put(2 + 4 * w + p, v);
                }
            }
            put(18, s.mat.wrapping_sub(was.mat));
            put(19, s.heat.wrapping_sub(was.heat));
            put(20, s.kind as u8);
        }
        Specks {
            key: key.map(|k| k.0.clone()),
            dt,
            len: n,
            data: pack(&b, None),
        }
    }

    fn unpack(&self) -> Vec<Speck> {
        let n = self.len;
        if n == 0 {
            return Vec::new();
        }
        let key = self.key.as_ref().map(|k| k.unpack());
        let b = unpack(&self.data, n * SPECK_BYTES, None);
        let mut next = 0u16;
        let speck = |i: usize| {
            let get = |plane: usize| b[plane * n + i];
            let k = next.wrapping_add(u16::from_le_bytes([get(0), get(1)]));
            let was = match &key {
                Some(key) if k != NEW => key[k as usize].expected(self.dt),
                _ => Speck::NONE,
            };
            if k != NEW {
                next = k + 1;
            }
            let words = was.words();
            let [x, y, vx, vy] = std::array::from_fn(|w| {
                let d = u32::from_le_bytes(std::array::from_fn(|p| get(2 + 4 * w + p)));
                let d = (d >> 1) ^ (d & 1).wrapping_neg();
                f32::from_bits(words[w].wrapping_add(d))
            });
            Speck {
                x,
                y,
                vx,
                vy,
                mat: was.mat.wrapping_add(get(18)),
                heat: was.heat.wrapping_add(get(19)),
                kind: match get(20) {
                    0 => DebrisKind::Spall,
                    1 => DebrisKind::Ejecta,
                    3 => DebrisKind::Jet,
                    4 => DebrisKind::Pad,
                    _ => DebrisKind::ShellFragment,
                },
            }
        };
        (0..n).map(speck).collect()
    }
}

/// The particles last recorded, and their key.
struct SpecksNow {
    /// In the order of the sim, with the numbers they have there.
    now: Vec<Speck>,
    packed: Arc<Specks>,
    key: Arc<Specks>,
    key_now: Vec<Speck>,
    /// Number in the sim and place in the key, sorted.
    key_ids: Vec<(u32, u16)>,
    key_time: f64,
    since: u8,
}

impl SpecksNow {
    fn new(time: f64) -> Self {
        SpecksNow {
            now: Vec::new(),
            packed: Arc::default(),
            key: Arc::default(),
            key_now: Vec::new(),
            key_ids: Vec::new(),
            key_time: time,
            since: KEY_EVERY,
        }
    }

    /// Those of now. The bytes they take, if they are not the same.
    fn take(&mut self, all: Vec<Speck>, ids: &[u32], time: f64) -> usize {
        if all == self.now {
            return 0;
        }
        self.since += 1;
        // (Their places in it must fit.)
        let fits = self.key_now.len() < NEW as usize;
        if self.since < KEY_EVERY && fits {
            let mut next = 0;
            let of = |id: &u32| {
                // (Nearly always the one after the last.)
                let k = match ids_at(&self.key_ids, next, *id) {
                    Some(k) => k,
                    None => return NEW,
                };
                next = k.0 + 1;
                k.1
            };
            let of: Vec<u16> = ids.iter().map(of).collect();
            let dt = (time - self.key_time) as f32;
            let key = Some((&self.key, &self.key_now[..]));
            self.packed = Arc::new(Specks::pack(&all, &of, key, dt));
        } else {
            self.since = 0;
            self.packed = Arc::new(Specks::pack(&all, &vec![NEW; all.len()], None, 0.0));
            self.key = self.packed.clone();
            self.key_now = all.clone();
            let places = ids.iter().enumerate().take(NEW as usize);
            self.key_ids = places.map(|(i, &id)| (id, i as u16)).collect();
            self.key_ids.sort_unstable();
            self.key_time = time;
        }
        self.now = all;
        self.packed.data.len() + size_of::<Specks>()
    }
}

/// Where `id` is in a sorted list (try `guess` first), and its place.
fn ids_at(list: &[(u32, u16)], guess: usize, id: u32) -> Option<(usize, u16)> {
    let i = match list.get(guess) {
        Some(g) if g.0 == id => guess,
        _ => list.binary_search_by_key(&id, |k| k.0).ok()?,
    };
    Some((i, list[i].1))
}

/// Where a body's cells are in its own frame. Shared by all frames until it bends.
#[derive(Debug, Default)]
struct Layout {
    bent: f64,
    /// Body-frame place, lattice place, material, coverage and owner of each.
    cells: Vec<(f32, f32, i32, i32, MatId, f32, u16)>,
}

/// Integrity (0: gone) of each cell of a body, then the heat of each; packed.
#[derive(Debug)]
struct Skin {
    key: Option<Arc<Skin>>,
    len: usize,
    data: Box<[u8]>,
}

impl Skin {
    fn unpack(&self) -> Vec<u8> {
        let key = self.key.as_ref().map(|k| k.unpack());
        unpack(&self.data, self.len, key.as_deref())
    }
}

/// A body as last recorded.
struct Known {
    layout: Arc<Layout>,
    skin: Arc<Skin>,
    now: Vec<u8>,
    key: Arc<Skin>,
    key_now: Vec<u8>,
    since: u8,
}

type Parts = (Arc<Layout>, Arc<Skin>);

/// A body in one frame.
#[derive(Clone, Debug)]
struct Pose {
    id: u32,
    kind: BodyKind,
    primary: bool,
    asleep: bool,
    pos: V2,
    angle: f64,
    vel: V2,
    com: V2,
    push: V2,
    bend: f64,
    caliber: f32,
    radius: f32,
    layout: Arc<Layout>,
    skin: Arc<Skin>,
}

/// A dummy in one frame.
#[derive(Clone, Debug)]
pub struct Figure {
    /// Of each of its pieces.
    pub places: Vec<Place>,
    pub look: Arc<Look>,
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Sim time, s.
    pub time: f64,
    pub step: u64,
    pub motion: Motion,
    /// Display time at 1x since the start of the recording, s.
    pub screen_s: f64,
    /// The fired shell is still under way, so the display is slow.
    pub slow: bool,
    /// Sim time per display second reached by now.
    pub rate: f64,
    /// How many of the recording's events have happened.
    pub events: usize,
    pub report: Arc<ShotReport>,
    poses: Box<[Pose]>,
    crew: Arc<[Figure]>,
    debris: Arc<Specks>,
    /// When the particles were looked at.
    debris_time: f64,
    /// Something is on fire.
    burning: bool,
}

impl Frame {
    /// Something is on fire.
    pub fn burning(&self) -> bool {
        self.burning
    }

    /// Where the fired shell is, if it is under way: its body-frame origin (mm) and axis angle
    /// (radians). For drawing (the cinematic shot ends exactly there).
    pub fn primary_pose(&self) -> Option<(V2, f64)> {
        let p = self.poses.iter().find(|p| p.primary)?;
        Some((p.pos, p.angle))
    }
}

/// The versions of one chunk, packed one behind the other.
#[derive(Clone, Default)]
struct Track {
    at: Vec<Version>,
    data: Vec<u8>,
}

#[derive(Clone, Copy)]
struct Version {
    /// The frame from which it holds.
    frame: u32,
    start: u32,
    /// The version it is the difference from (or itself).
    key: u32,
}

impl Track {
    /// How many of them have begun by frame `f`.
    fn by(&self, f: u32) -> usize {
        self.at.partition_point(|v| v.frame <= f)
    }

    fn push(&mut self, frame: u32, p: Packed) {
        let n = self.at.len() as u32;
        self.at.push(Version {
            frame,
            start: self.data.len() as u32,
            key: match p.whole {
                true => n,
                false => self.at.last().map_or(n, |v| v.key),
            },
        });
        self.data.extend_from_slice(&p.data);
    }

    fn get<T: Page>(&self, n: usize) -> T {
        let v = self.at[n];
        let key = (v.key as usize != n).then(|| self.bytes(v.key as usize, T::BYTES, None));
        T::from_bytes(&self.bytes(n, T::BYTES, key.as_deref()))
    }

    fn bytes(&self, n: usize, len: usize, key: Option<&[u8]>) -> Vec<u8> {
        unpack(&self.data[self.at[n].start as usize..], len, key)
    }
}

/// A new version of a chunk.
struct Packed {
    /// A key, not the difference from the last one.
    whole: bool,
    data: Box<[u8]>,
}

/// A chunk as last recorded (empty: never), and its key.
#[derive(Clone, Default)]
struct Last {
    now: Vec<u8>,
    key: Vec<u8>,
    since: u8,
}

impl Last {
    /// Pack what it looks like now, if that is something new. (Nothing at all needs no entry
    /// where there has never been anything.)
    fn take<T: Page>(&mut self, x: &T) -> Option<Packed> {
        let x = x.to_bytes();
        let same = match self.now.is_empty() {
            true => x.iter().all(|&v| v == 0),
            false => self.now == x,
        };
        if same {
            return None;
        }
        if !T::STEADY {
            let data = pack_sparse(&x);
            self.now = x;
            return Some(Packed { whole: true, data });
        }
        self.since += 1;
        let whole = self.now.is_empty() || self.since >= KEY_EVERY;
        let data = pack(&x, (!whole).then_some(&self.key[..]));
        if whole {
            self.since = 0;
            self.key.clone_from(&x);
        }
        self.now = x;
        Some(Packed { whole, data })
    }
}

/// New frames, on their way from the recorder to the recording.
#[derive(Default)]
pub struct Batch {
    frames: Vec<Frame>,
    solid: Vec<(usize, u32, Packed)>,
    stress: Vec<(usize, u32, Packed)>,
    heat: Vec<(usize, u32, Packed)>,
    events: Vec<SimEvent>,
    tracks: Vec<Stretch>,
    bytes: usize,
    /// Steps at which the live sim's state was hashed, with the hash.
    pub hashes: Vec<(u64, u64)>,
}

impl Batch {
    /// Memory taken by what is drawn, bytes (about).
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.hashes.is_empty()
    }
}

/// Takes frames from a running sim.
pub struct Recorder {
    next: f64,
    frame: u32,
    motion: Motion,
    /// The fired shell is under way (or was at the last frame).
    slow: bool,
    /// It has touched something.
    met: bool,
    /// Once it is done: the rate the ramp up began at, and how far into it the display is, s.
    ramp: Option<(f64, f64)>,
    /// Where it last touched something, or came in.
    last: Option<V2>,
    /// What it turned into that has nothing ahead of it any more (see `marked_flies`).
    gone: BTreeSet<(bool, u32)>,
    /// Display rate reached (sim s per display s).
    rate: f64,
    screen_s: f64,
    /// How far the fastest body has gone since the last look at the cells, mm.
    moved_mm: f64,
    time: f64,
    events: usize,
    first_event: usize,
    version: Vec<u32>,
    was_active: Flags,
    was_hot: Flags,
    solid: Vec<Last>,
    stress: Vec<Last>,
    heat: Vec<Last>,
    bodies: BTreeMap<u32, Known>,
    /// Each dummy's look, and the version it is of.
    looks: Vec<(u32, Arc<Look>)>,
    crew: Arc<[Figure]>,
    debris: SpecksNow,
    debris_time: f64,
    tracker: Tracker,
    report: Arc<ShotReport>,
}

/// Grid cells of chunk `c`: (place in the chunk, index in the grid).
fn chunk_cells(g: &Grid, c: usize) -> impl Iterator<Item = (usize, usize)> {
    let (x0, y0) = (c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
    let (nx, ny) = (CHUNK.min(g.w - x0), CHUNK.min(g.h - y0));
    let first = g.idx(x0, y0);
    let up = g.stride();
    (0..ny).flat_map(move |y| (0..nx).map(move |x| (y * CHUNK + x, first + y * up + x)))
}

impl Recorder {
    /// Records `sim` from now on; only events after the first `events` are kept.
    pub fn new(sim: &Sim, events: usize) -> Self {
        let n = sim.grid.chunk_version.len();
        let slow = under_way(sim, None);
        Recorder {
            next: sim.time,
            frame: 0,
            motion: Motion::of(sim),
            last: None,
            gone: BTreeSet::new(),
            slow,
            met: false,
            ramp: None,
            rate: if slow { FLIGHT } else { SETTLING },
            screen_s: 0.0,
            moved_mm: 0.0,
            time: sim.time,
            events,
            first_event: events,
            version: vec![0; n],
            was_active: Flags::new(n),
            was_hot: Flags::new(n),
            solid: vec![Last::default(); n],
            stress: vec![Last::default(); n],
            heat: vec![Last::default(); n],
            bodies: BTreeMap::new(),
            looks: Vec::new(),
            crew: Arc::new([]),
            debris: SpecksNow::new(sim.time),
            tracker: Tracker::default(),
            debris_time: sim.time,
            report: Arc::new(sim.report.clone()),
        }
    }

    /// When the particles were last looked at: between two looks they are not recorded.
    #[cfg(test)]
    pub(crate) fn debris_time(&self) -> f64 {
        self.debris_time
    }

    /// Display time recorded so far, s at 1x.
    pub fn screen_s(&self) -> f64 {
        self.screen_s
    }

    /// Take a frame if one is due. Call after every step.
    pub fn observe(&mut self, sim: &Sim, out: &mut Batch) {
        if let Some(b) = sim.bodies.iter().rfind(|b| b.primary && b.alive)
            && (b.in_contact || self.last.is_none())
        {
            self.last = Some(b.pos);
        }
        let news = sim.events.len() > self.events;
        if sim.time < self.next && !news && self.frame > 0 {
            return;
        }
        let motion = Motion::of(sim);
        // During an impact what takes most room is sampled less often than positions: the
        // cells each time something has moved far enough to matter. (If the plate is drawn
        // much older than the shell, the shell seems to lie in cells it has already cut.)
        let fast = motion == Motion::Impact && self.motion == motion && self.frame > 0 && !news;
        let moving = sim.bodies.iter().filter(|b| b.alive && !b.exited);
        let top = moving.map(|b| b.top_speed()).fold(0.0, f64::max);
        self.moved_mm += top * (sim.time - self.time) * 1e3;
        let looks = !fast || self.moved_mm >= LOOK_EVERY_CELLS * sim.cell_mm;
        if looks {
            self.moved_mm = 0.0;
        }
        let waves = !fast || self.frame.is_multiple_of(2);
        self.take(sim, motion, waves, looks, out);
    }

    /// Take a complete frame now.
    pub fn finish(&mut self, sim: &Sim, out: &mut Batch) {
        self.take(sim, Motion::of(sim), true, true, out);
        let tracks = out.tracks.len();
        self.tracker.finish(&mut out.tracks);
        out.bytes += (out.tracks.len() - tracks) * size_of::<Stretch>();
    }

    fn take(&mut self, sim: &Sim, motion: Motion, waves: bool, looks: bool, out: &mut Batch) {
        let g = &sim.grid;
        let f = self.frame;
        self.frame += 1;
        let dt = sim.time - self.time;
        // (Since the last frame, at the rate it set.)
        let screen = match &mut self.ramp {
            Some((from, u)) => {
                let mut on = *u;
                let s = ramp_time(*from, &mut on, dt);
                // (A long step of the sim is shown in no more than the longest gap: the ramp goes
                // on from where the display is, so the speed never jumps.)
                *u = if s > LONGEST_WAIT_S {
                    *u + LONGEST_WAIT_S
                } else {
                    on
                };
                self.rate = ramp_rate(*from, *u);
                s
            }
            None => dt / self.rate,
        };
        // (Where the sim itself takes long steps nothing fast is going on: no gap on screen is
        // longer than this, and the ramp is that much further on.)
        self.screen_s += screen.min(LONGEST_WAIT_S);
        self.time = sim.time;
        self.motion = motion;
        // Once the shell is done the display is slow again only for the next one.
        let fired = |e: &SimEvent| matches!(e.kind, EventKind::Fired { .. });
        let fired = sim.events[self.events..].iter().rfind(|e| fired(e));
        if let Some(e) = fired {
            self.last = Some(e.pos);
            (self.met, self.ramp) = (false, None);
            self.gone.clear();
        }
        let was = self.slow;
        // (Until the shell and everything it has turned into have stopped, gone out of the slice
        // or have nothing more ahead of them.)
        self.slow = (self.slow || fired.is_some())
            && (under_way(sim, self.last) || marked_flies(sim, self.last, &mut self.gone));
        if self.slow {
            let shell = sim.bodies.iter().rfind(|b| b.primary && b.alive);
            self.met |= sim.report.first_contact_s.is_some() || shell.is_some_and(|b| b.in_contact);
            self.rate = match (self.met, shell) {
                (false, Some(b)) => approach_rate(contact_in(sim, b, EASE_S)),
                _ => SLOW,
            };
        } else if was {
            self.ramp = Some((self.rate, 0.0));
        }
        self.next = sim.time + self.rate / motion.density() * 0.999;
        // (The first is a complete picture: everything counts as changed.)
        let mut jobs = Vec::new();
        for c in 0..self.version.len() {
            let tile = g.tile(c);
            let on = || f == 0 || g.chunk_active.get(c) || self.was_active.get(c);
            let stress = waves && on() && !(g.p.is_blank(tile) && self.stress[c].now.is_empty());
            let changed = looks && (f == 0 || g.chunk_version[c] != self.version[c]);
            let looked = changed || looks && (g.chunk_hot.get(c) || self.was_hot.get(c));
            let air = looked && g.mat.is_blank(tile);
            let solid = changed && !(air && self.solid[c].now.is_empty());
            let heat = looked && !(air && self.heat[c].now.is_empty());
            if changed {
                self.version[c] = g.chunk_version[c];
            }
            if looked {
                self.was_hot.set(c, g.chunk_hot.get(c));
            }
            let mut job = |yes: bool, what: What| {
                if yes {
                    let last = std::mem::take(&mut what.of(self)[c]);
                    jobs.push((c, what, last, None));
                }
            };
            job(stress, What::Stress);
            job(solid, What::Solid);
            job(heat, What::Heat);
        }
        if waves {
            self.was_active = g.chunk_active.clone();
        }
        let cells = (jobs.len() * PAGE) as u64;
        share(&mut jobs, cells, &|jobs: &mut [Job]| {
            for (c, what, last, new) in jobs {
                *new = match what {
                    What::Stress => last.take(&stress_of(g, *c)),
                    What::Solid => last.take(&solid_of(g, *c)),
                    What::Heat => last.take(&heat_of(g, *c)),
                };
            }
        });
        for (c, what, last, new) in jobs {
            what.of(self)[c] = last;
            if let Some(p) = new {
                out.bytes += p.data.len() + size_of::<Version>();
                let to = match what {
                    What::Stress => &mut out.stress,
                    What::Solid => &mut out.solid,
                    What::Heat => &mut out.heat,
                };
                to.push((c, f, p));
            }
        }
        if looks {
            let specks = sim.debris.iter().filter(|d| d.alive).map(|d| Speck {
                x: d.x,
                y: d.y,
                vx: if d.resting { 0.0 } else { d.vx },
                vy: if d.resting { 0.0 } else { d.vy },
                mat: d.mat,
                heat: heat_code(d.temp),
                kind: d.kind,
            });
            let ids = sim.debris.iter().filter(|d| d.alive).map(|d| d.id);
            let mut specks: Vec<Speck> = specks.collect();
            let mut ids: Vec<u32> = ids.collect();
            // The pads squashed onto armor, a speck per cell they cover (numbered after any
            // particle, so that the key still finds them).
            let cell = sim.cell_mm as f32;
            let mut pad: Vec<(i32, i32)> = sim
                .fuzes
                .pad_bits()
                .map(|p| {
                    (
                        (p.x as f32 / cell).floor() as i32,
                        (p.y as f32 / cell).floor() as i32,
                    )
                })
                .collect();
            pad.sort_unstable();
            pad.dedup();
            let filler = || sim.data.material_id("explosive").unwrap_or(AIR);
            let filler = if pad.is_empty() { AIR } else { filler() };
            for (n, (i, j)) in pad.into_iter().enumerate() {
                specks.push(Speck {
                    x: (i as f32 + 0.5) * cell,
                    y: (j as f32 + 0.5) * cell,
                    vx: 0.0,
                    vy: 0.0,
                    mat: filler,
                    heat: heat_code(AMBIENT_K),
                    kind: DebrisKind::Pad,
                });
                ids.push(PAD_IDS + n as u32);
            }
            self.debris_time = sim.time;
            out.bytes += self.debris.take(specks, &ids, sim.time);
            let tracks = out.tracks.len();
            self.tracker.look(&sim.debris, sim.time, &mut out.tracks);
            out.bytes += (out.tracks.len() - tracks) * size_of::<Stretch>();
        }
        let bodies = sim.bodies.iter().filter(|b| b.alive && !b.exited);
        let poses: Vec<Pose> = bodies.map(|b| self.pose(b, looks, out)).collect();
        let crew = &sim.crew;
        self.looks.truncate(crew.dummies.len());
        let figure = |(k, d): (usize, &crate::dummy::Dummy)| {
            if self.looks.get(k).is_none_or(|l| l.0 != d.version) {
                let last = self.looks.get(k).map(|l| &*l.1);
                let look = d.look(&crew.def, last);
                out.bytes += look.bytes(last);
                let new = (d.version, Arc::new(look));
                match self.looks.get_mut(k) {
                    Some(l) => *l = new,
                    None => self.looks.push(new),
                }
            }
            Figure {
                places: crew.places(k),
                look: self.looks[k].1.clone(),
            }
        };
        let figures: Vec<Figure> = crew.dummies.iter().enumerate().map(figure).collect();
        out.bytes += poses.len() * size_of::<Pose>() + size_of::<Frame>();
        // (They stand still most of the time.)
        let same =
            |(a, b): (&Figure, &Figure)| a.places == b.places && Arc::ptr_eq(&a.look, &b.look);
        if figures.len() != self.crew.len() || !figures.iter().zip(&*self.crew).all(same) {
            out.bytes += figures.len() * size_of::<Figure>();
            self.crew = figures.into();
        }
        if *self.report != sim.report {
            out.bytes += size_of::<ShotReport>();
            self.report = Arc::new(sim.report.clone());
        }
        out.events
            .extend_from_slice(&sim.events[self.events.min(sim.events.len())..]);
        self.events = sim.events.len();
        out.frames.push(Frame {
            time: sim.time,
            step: sim.steps,
            motion,
            screen_s: self.screen_s,
            slow: self.slow,
            rate: self.rate,
            events: self.events - self.first_event,
            report: self.report.clone(),
            poses: poses.into(),
            crew: self.crew.clone(),
            debris: self.debris.packed.clone(),
            debris_time: self.debris_time,
            burning: sim.on_fire(),
        });
    }

    /// The skin of body `id` now.
    fn skin(&mut self, id: u32, now: Vec<u8>, out: &mut Batch) -> Arc<Skin> {
        let len = now.len();
        if let Some(k) = self.bodies.get_mut(&id).filter(|k| k.now.len() == len) {
            if k.now == now {
                return k.skin.clone();
            }
            k.since += 1;
            if k.since < KEY_EVERY {
                let data = pack(&now, Some(&k.key_now));
                out.bytes += data.len() + size_of::<Skin>();
                let key = Some(k.key.clone());
                k.skin = Arc::new(Skin { key, len, data });
                k.now = now;
                return k.skin.clone();
            }
        }
        let data = pack(&now, None);
        out.bytes += data.len() + size_of::<Skin>();
        let skin = Arc::new(Skin {
            key: None,
            len,
            data,
        });
        let layout = self.bodies.get(&id).map(|k| k.layout.clone());
        let known = Known {
            layout: layout.unwrap_or_default(),
            skin: skin.clone(),
            key: skin.clone(),
            key_now: now.clone(),
            now,
            since: 0,
        };
        self.bodies.insert(id, known);
        skin
    }

    fn pose(&mut self, b: &Body, looks: bool, out: &mut Batch) -> Pose {
        let known = self.bodies.get(&b.id);
        // (A bend of 2 mrad moves the tip of a shell a fraction of a millimetre.)
        let layout = match known {
            Some(k) if (k.layout.bent - b.bent).abs() < 2e-3 => k.layout.clone(),
            _ => {
                let cell =
                    |c: &ShellCell| (c.a as f32, c.b as f32, c.ka, c.kb, c.mat, c.cover, c.owner);
                let cells: Vec<_> = b.cells.iter().map(cell).collect();
                out.bytes += cells.len() * 28;
                let bent = b.bent;
                Arc::new(Layout { bent, cells })
            }
        };
        let skin = match known {
            Some(k) if !looks => k.skin.clone(),
            _ => {
                let whole = |c: &ShellCell| match c.alive {
                    true => 1 + (c.integ.clamp(0.0, 1.0) * 254.0).round() as u8,
                    false => 0,
                };
                let heat = |c: &ShellCell| match c.alive {
                    true => heat_code(c.temp),
                    false => 0,
                };
                let now = b.cells.iter().map(whole).chain(b.cells.iter().map(heat));
                self.skin(b.id, now.collect(), out)
            }
        };
        let known = self.bodies.get_mut(&b.id).expect("it has a skin");
        known.layout = layout.clone();
        Pose {
            id: b.id,
            kind: b.kind,
            primary: b.primary,
            asleep: b.asleep,
            pos: b.pos,
            angle: b.angle,
            vel: b.vel,
            com: b.com,
            push: b.push,
            bend: b.bend_filt,
            caliber: b.caliber_mm as f32,
            radius: b.penetrator_radius() as f32,
            layout,
            skin,
        }
    }
}

/// What can be seen of a chunk.
#[derive(Clone, Copy)]
enum What {
    Stress,
    Solid,
    Heat,
}

impl What {
    fn of(self, r: &mut Recorder) -> &mut Vec<Last> {
        match self {
            What::Stress => &mut r.stress,
            What::Solid => &mut r.solid,
            What::Heat => &mut r.heat,
        }
    }
}

/// A chunk to look at, what it looked like, and what is new.
type Job = (usize, What, Last, Option<Packed>);

fn stress_of(g: &Grid, c: usize) -> Stress {
    let mut x = [0; PAGE];
    // (Most cells of most chunks carry next to nothing.)
    if !g.p.is_blank(g.tile(c)) {
        for (q, k) in chunk_cells(g, c) {
            if g.p[k].abs() >= 1.0 && g.mat[k] != AIR {
                x[q] = stress_code(g.p[k]);
            }
        }
    }
    x
}

fn solid_of(g: &Grid, c: usize) -> Solid {
    let mut x = [CellLook::default(); PAGE];
    let cells = chunk_cells(g, c);
    let first = g.idx(c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
    match CellLook::of_all(g, g.tile(c), first) {
        Some(one) => cells.for_each(|(q, _)| x[q] = one),
        None => cells.for_each(|(q, k)| x[q] = CellLook::of(g, k)),
    }
    x
}

fn heat_of(g: &Grid, c: usize) -> Heat {
    let mut x = [0; PAGE];
    // (Most chunks are as cool as the air.)
    if g.temp.uniform(g.tile(c)) != Some(AMBIENT_K) {
        for (q, k) in chunk_cells(g, c) {
            if g.mat[k] != AIR {
                x[q] = heat_code(g.temp[k]);
            }
        }
    }
    x
}

/// Everything recorded so far.
#[derive(Default)]
pub struct Recording {
    pub w: usize,
    pub h: usize,
    pub cell_mm: f32,
    pub chunks_w: usize,
    pub frames: Vec<Frame>,
    pub events: Vec<SimEvent>,
    pub hashes: Vec<(u64, u64)>,
    /// Where the fragments went.
    pub tracks: Vec<Stretch>,
    /// Memory taken, bytes (about).
    pub bytes: usize,
    /// Which cells the modules of each tank are. (They change only with the range, and then a new
    /// recording begins.)
    modules: Arc<[TankModules]>,
    /// What stood there when it began. (The same goes for that.)
    stood: Arc<Stood>,
    /// The crew of each tank, and whether its ammunition had cooked off before.
    crews: Arc<[(Vec<usize>, bool)]>,
    solid: Vec<Track>,
    stress: Vec<Track>,
    heat: Vec<Track>,
    /// Chunks with anything in their tracks.
    used: Vec<usize>,
}

impl Recording {
    /// An empty recording for a sim of this shape.
    pub fn new(sim: &Sim) -> Self {
        let g = &sim.grid;
        let n = g.chunk_version.len();
        Recording {
            w: g.w,
            h: g.h,
            cell_mm: g.cell_mm,
            chunks_w: g.chunks_w,
            modules: sim.modules.as_slice().into(),
            stood: Arc::new(Stood::of(sim)),
            crews: (0..sim.tanks.len())
                .map(|t| (sim.tanks[t].crew.clone(), sim.cooked_off(t)))
                .collect(),
            solid: vec![Track::default(); n],
            stress: vec![Track::default(); n],
            heat: vec![Track::default(); n],
            ..Default::default()
        }
    }

    /// A single frame of a sim as it is.
    pub fn still(sim: &Sim) -> Self {
        let mut rec = Recording::new(sim);
        let mut batch = Batch::default();
        Recorder::new(sim, sim.events.len()).finish(sim, &mut batch);
        rec.extend(batch);
        rec
    }

    pub fn extend(&mut self, batch: Batch) {
        let solid = batch.solid.iter().map(|x| x.0);
        let stress = batch.stress.iter().map(|x| x.0);
        for c in solid.chain(stress).chain(batch.heat.iter().map(|x| x.0)) {
            let all = [&self.solid[c], &self.stress[c], &self.heat[c]];
            if all.iter().all(|t| t.at.is_empty()) {
                self.used.push(c);
            }
        }
        // (A chunk can be new in more than one way.)
        self.used.sort_unstable();
        self.used.dedup();
        for (c, f, x) in batch.solid {
            self.solid[c].push(f, x);
        }
        for (c, f, x) in batch.stress {
            self.stress[c].push(f, x);
        }
        for (c, f, x) in batch.heat {
            self.heat[c].push(f, x);
        }
        self.frames.extend(batch.frames);
        self.events.extend(batch.events);
        self.hashes.extend(batch.hashes);
        self.tracks.extend(batch.tracks);
        self.bytes += batch.bytes;
    }

    /// The last frame at or before display time `s` (seconds at 1x from the start), and how
    /// far `s` is on the way to the next one (0 to 1).
    pub fn frame_at(&self, s: f64) -> (usize, f64) {
        let n = self.frames.partition_point(|f| f.screen_s <= s);
        let f = n.saturating_sub(1);
        let part = match (self.frames.get(f), self.frames.get(n)) {
            (Some(a), Some(b)) if n > 0 => (s - a.screen_s) / (b.screen_s - a.screen_s),
            _ => 0.0,
        };
        (f, part)
    }

    /// The first frame by which event number `n` has happened.
    pub fn frame_of_event(&self, n: usize) -> usize {
        self.frames.partition_point(|f| f.events <= n)
    }
}

/// One frame of a recording laid out for drawing. A cell of it is known by its chunk and its
/// place in there, in one number: `chunk * PAGE + place`.
#[derive(Default)]
pub struct Scene {
    pub w: usize,
    pub h: usize,
    pub cell_mm: f32,
    pub chunks_w: usize,
    pub chunks_h: usize,
    /// What each chunk shows (none: blank).
    solid: Vec<Option<Arc<Solid>>>,
    stress: Vec<Option<Arc<Stress>>>,
    heat: Vec<Option<Arc<Heat>>>,
    /// Bumped whenever something in the chunk changes: look and heat, and stress.
    pub version: Vec<u32>,
    pub stress_version: Vec<u32>,
    /// Bumped only when the chunk's cells change (not their heat).
    pub solid_version: Vec<u32>,
    /// Version shown of each chunk's solid, stress and heat tracks (0: none, blank).
    shown: Vec<[usize; 3]>,
    /// The next frame shown is the first of its recording.
    fresh: bool,
    pub bodies: Vec<Body>,
    pub crew: Vec<Figure>,
    parts: Vec<Parts>,
    debris: Vec<Speck>,
    /// What those are unpacked from.
    specks: Option<Arc<Specks>>,
    /// Time since the particles were looked at, s.
    debris_age: f32,
    pub time: f64,
    pub motion: Option<Motion>,
    /// Something is on fire.
    pub burning: bool,
    modules: Arc<[TankModules]>,
    /// What stood there before it was damaged.
    pub stood: Arc<Stood>,
    /// Each tank's crew, and whether its ammunition has cooked off by now.
    crews: Vec<(Vec<usize>, bool)>,
    /// Which scene this is: no two have the same number, so what is painted from one (whose
    /// chunk versions count from zero like any other's) is never taken for another's.
    generation: Generation,
}

/// A number no other scene has, for as long as the program runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Generation(u64);

impl Default for Generation {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Generation(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A chunk's cells, row by row from the bottom.
#[derive(Clone, Copy)]
pub struct ChunkLook<'a> {
    solid: &'a Solid,
    stress: Option<&'a Stress>,
    heat: Option<&'a Heat>,
}

impl ChunkLook<'_> {
    /// Look, stress code and heat code of the cell at a place in the chunk.
    #[inline]
    pub fn at(&self, q: usize) -> (CellLook, i8, u8) {
        let stress = self.stress.map_or(0, |x| x[q]);
        (self.solid[q], stress, self.heat.map_or(0, |x| x[q]))
    }
}

impl Scene {
    /// Which scene this is (see `generation`). A new one, or one laid out anew for a recording of
    /// another size, has another number.
    pub fn generation(&self) -> u64 {
        self.generation.0
    }

    /// Forget what was shown: the next `show` is of another recording. Keeps the canvas (and
    /// its version counters), so chunks that look the same are not drawn again.
    pub fn switch(&mut self, rec: &Recording) {
        if (self.w, self.h, self.cell_mm) != (rec.w, rec.h, rec.cell_mm) {
            let c = rec.solid.len();
            *self = Scene {
                w: rec.w,
                h: rec.h,
                cell_mm: rec.cell_mm,
                chunks_w: rec.chunks_w,
                chunks_h: c / rec.chunks_w.max(1),
                solid: vec![None; c],
                stress: vec![None; c],
                heat: vec![None; c],
                version: vec![0; c],
                stress_version: vec![0; c],
                solid_version: vec![0; c],
                ..Default::default()
            };
        }
        self.shown = vec![[usize::MAX; 3]; self.version.len()];
        self.fresh = true;
        self.modules = rec.modules.clone();
        self.stood = rec.stood.clone();
        self.parts.clear();
        self.bodies.clear();
    }

    /// Lay out a frame, with what moves carried on `part` of the way to the next one.
    pub fn show(&mut self, rec: &Recording, frame: usize, part: f64) {
        let Some(f) = rec.frames.get(frame) else {
            return;
        };
        let at = frame as u32;
        let all = 0..if self.fresh { self.shown.len() } else { 0 };
        let used = if self.fresh { &[][..] } else { &rec.used };
        for c in all.chain(used.iter().copied()) {
            let [a, b, d] = self.shown[c];
            let now = [
                rec.solid[c].by(at),
                rec.stress[c].by(at),
                rec.heat[c].by(at),
            ];
            self.shown[c] = now;
            if a != now[0] {
                let changed = turn_to(&mut self.solid[c], &rec.solid[c], now[0]) as u32;
                self.version[c] += changed;
                self.solid_version[c] += changed;
            }
            if b != now[1] {
                self.stress_version[c] +=
                    turn_to(&mut self.stress[c], &rec.stress[c], now[1]) as u32;
            }
            if d != now[2] {
                self.version[c] += turn_to(&mut self.heat[c], &rec.heat[c], now[2]) as u32;
            }
        }
        self.fresh = false;
        self.show_bodies(f);
        self.crew.clear();
        self.crew.extend_from_slice(&f.crew);
        let next = rec.frames.get(frame + 1).filter(|_| part > 0.0);
        self.time = f.time;
        if let Some(n) = next {
            self.time += (n.time - f.time) * part;
            for b in &mut self.bodies {
                if let Some(q) = n.poses.iter().find(|q| q.id == b.id) {
                    b.pos = b.pos + (q.pos - b.pos) * part;
                    b.angle += (q.angle - b.angle) * part;
                }
            }
            for (a, b) in self.crew.iter_mut().zip(&*n.crew) {
                for (p, q) in a.places.iter_mut().zip(&b.places) {
                    // (The angle is kept within half a turn: go the short way round.)
                    let turn = (q.angle - p.angle + PI).rem_euclid(TAU) - PI;
                    p.pos = p.pos + (q.pos - p.pos) * part;
                    p.angle += turn * part;
                }
            }
        }
        if !self
            .specks
            .as_ref()
            .is_some_and(|s| Arc::ptr_eq(s, &f.debris))
        {
            self.debris = f.debris.unpack();
            self.specks = Some(f.debris.clone());
        }
        self.debris_age = (self.time - f.debris_time) as f32;
        self.motion = Some(f.motion);
        self.burning = f.burning;
        self.crews.clear();
        self.crews.extend_from_slice(&rec.crews);
        for e in &rec.events[..f.events.min(rec.events.len())] {
            if let EventKind::CookOff { tank, .. } = e.kind
                && let Some(c) = self.crews.get_mut(tank as usize)
            {
                c.1 = true;
            }
        }
    }

    fn show_bodies(&mut self, f: &Frame) {
        let mut old: BTreeMap<u32, (Body, Parts)> = self
            .bodies
            .drain(..)
            .zip(self.parts.drain(..))
            .map(|(b, p)| (b.id, (b, p)))
            .collect();
        for p in &f.poses {
            let mut b = match old.remove(&p.id) {
                Some((b, (l, s))) if Arc::ptr_eq(&l, &p.layout) => {
                    let mut b = b;
                    if !Arc::ptr_eq(&s, &p.skin) {
                        dress(&mut b, &p.skin);
                    }
                    b
                }
                _ => {
                    type Laid = (f32, f32, i32, i32, MatId, f32, u16);
                    let cell = |&(a, b, ka, kb, mat, cover, owner): &Laid| ShellCell {
                        a: a as f64,
                        b: b as f64,
                        ka,
                        kb,
                        mat,
                        mass: 0.0,
                        area_mm2: 0.0,
                        penetrator: true,
                        integ: 1.0,
                        temp: AMBIENT_K,
                        alive: true,
                        owner,
                        melted: 0.0,
                        cover,
                    };
                    let mut b = Body {
                        id: p.id,
                        cells: p.layout.cells.iter().map(cell).collect(),
                        cell_mm: self.cell_mm as f64,
                        ..Body::blank()
                    };
                    dress(&mut b, &p.skin);
                    b
                }
            };
            b.kind = p.kind;
            b.primary = p.primary;
            b.asleep = p.asleep;
            (b.pos, b.angle, b.vel, b.com) = (p.pos, p.angle, p.vel, p.com);
            (b.push, b.bend_filt) = (p.push, p.bend);
            b.caliber_mm = p.caliber as f64;
            b.extent.pen_r = p.radius as f64;
            self.bodies.push(b);
            self.parts.push((p.layout.clone(), p.skin.clone()));
        }
    }

    /// The particles and where they are now.
    pub fn debris(&self) -> impl Iterator<Item = (Speck, (f32, f32))> {
        let age = self.debris_age;
        self.debris.iter().map(move |&d| (d, d.after(age)))
    }

    pub fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        let (i, j) = ((x / self.cell_mm).floor(), (y / self.cell_mm).floor());
        let inside = i >= 0.0 && j >= 0.0 && i < self.w as f32 && j < self.h as f32;
        inside.then(|| self.cell(i as usize, j as usize))
    }

    /// The cell in column `i`, row `j`.
    #[inline]
    pub fn cell(&self, i: usize, j: usize) -> usize {
        let c = j / CHUNK * self.chunks_w + i / CHUNK;
        c * PAGE + j % CHUNK * CHUNK + i % CHUNK
    }

    /// Column and row of cell `k`.
    pub fn ij(&self, k: usize) -> (usize, usize) {
        let (c, q) = (k / PAGE, k % PAGE);
        (
            c % self.chunks_w * CHUNK + q % CHUNK,
            c / self.chunks_w * CHUNK + q / CHUNK,
        )
    }

    /// What chunk `c` shows, if it is not blank.
    pub fn chunk(&self, c: usize) -> Option<ChunkLook<'_>> {
        Some(ChunkLook {
            solid: self.solid[c].as_deref()?,
            stress: self.stress[c].as_deref(),
            heat: self.heat[c].as_deref(),
        })
    }

    /// Nothing but air in chunk `c`.
    #[inline]
    pub fn is_blank(&self, c: usize) -> bool {
        self.solid[c].is_none()
    }

    #[inline]
    pub fn look(&self, k: usize) -> CellLook {
        let x = self.solid[k / PAGE].as_ref();
        x.map_or(CellLook::default(), |x| x[k % PAGE])
    }

    /// Nothing but air in the chunk in chunk column `ci`, row `cj`, as far as is shown.
    pub fn chunk_is_air(&self, ci: usize, cj: usize) -> bool {
        self.solid
            .get(cj * self.chunks_w + ci)
            .is_none_or(|s| s.as_ref().is_none_or(|s| s.iter().all(|c| c.mat == AIR)))
    }

    fn seen(&self, i: usize, j: usize) -> CellSeen {
        let c = self.look(self.cell(i, j));
        (c.mat != AIR).then(|| (c.owner, c.sound()))
    }

    /// What has become of the modules of tank `t` by now.
    pub fn tank_state(&self, rules: &ModuleRules, t: usize) -> TankState {
        let m = self.modules.get(t);
        m.map_or_else(TankState::default, |m| {
            m.state(rules, |i, j| self.seen(i, j))
        })
    }

    /// How far tank `t` is from being knocked out by now.
    pub fn progress(&self, modules: &ModuleRules, rules: &Rules, t: usize) -> Progress {
        let Some((crew, cooked)) = self.crews.get(t) else {
            return Progress::default();
        };
        let crew = crew.iter().filter_map(|&k| self.crew.get(k));
        let state = self.tank_state(modules, t);
        Progress::new(rules, modules, &state, *cooked, crew.map(|f| f.look.state))
    }

    /// Which of the `modules` of tank `t` number `index` of its section is at this place, mm.
    pub fn module_at(&self, t: usize, index: usize, at: V2) -> Option<usize> {
        let k = self.cell_at(at.x as f32, at.y as f32)?;
        self.modules.get(t)?.at(index, self.ij(k))
    }

    /// The parts of tank `t`'s modules, in the order `tank_state` gives their states (a gun is two:
    /// its breech and its barrel).
    pub fn module_parts(&self, t: usize) -> &[crate::modules::ModuleCells] {
        self.modules.get(t).map_or(&[], |m| &m.modules)
    }

    /// The outline of part `n` of tank `t`'s modules where it is in the grid now, mm (see
    /// `ModuleCells::outline`).
    pub fn part_outline(&self, t: usize, n: usize) -> Vec<(V2, V2)> {
        let Some(m) = self.module_parts(t).get(n) else {
            return Vec::new();
        };
        m.outline(|i, j| self.seen(i, j))
    }

    /// The box part `n` of tank `t`'s modules was in when it was put there, mm.
    pub fn part_box(&self, t: usize, n: usize) -> Option<(V2, V2)> {
        let (i0, j0, w, h) = self.module_parts(t).get(n)?.place();
        let c = self.cell_mm as f64;
        let lo = V2::new(i0 as f64, j0 as f64) * c;
        Some((lo, lo + V2::new(w as f64, h as f64) * c))
    }

    /// A number that is the same as long as all the cells are.
    pub fn cells_version(&self) -> u64 {
        let mut sum = Fnv::default();
        self.solid_version.iter().for_each(|&v| sum.u64(v as u64));
        sum.finish()
    }

    /// A number that is the same as long as the cells `part_outline` looks at are.
    pub fn part_version(&self, t: usize, n: usize) -> u64 {
        let Some(m) = self.module_parts(t).get(n) else {
            return 0;
        };
        let (i0, j0, w, h) = m.place();
        let mut sum = Fnv::default();
        for cy in j0 / CHUNK..(j0 + h).div_ceil(CHUNK).min(self.chunks_h) {
            for cx in i0 / CHUNK..(i0 + w).div_ceil(CHUNK).min(self.chunks_w) {
                sum.u64(self.solid_version[cy * self.chunks_w + cx] as u64);
            }
        }
        sum.finish()
    }

    /// The outline of the cells of part `n` of tank `t`'s modules that have come loose (a barrel shot
    /// off, a piece knocked out), where those pieces are now, mm.
    pub fn part_loose_outline(&self, t: usize, n: usize) -> Vec<(V2, V2)> {
        let Some(m) = self.module_parts(t).get(n) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for b in &self.bodies {
            let mine = |c: &&ShellCell| c.alive && m.has(c.owner);
            // (Most pieces have nothing of it.)
            if !b.cells.iter().any(|c| mine(&c)) {
                continue;
            }
            let mine = b.cells.iter().filter(mine);
            let mut places: BTreeMap<(i32, i32), (f64, f64)> =
                mine.map(|c| ((c.ka, c.kb), (c.a, c.b))).collect();
            // A piece of barrel is a piece of tube: its bore is inside it.
            if m.kind == crate::tank::ModuleKind::Barrel {
                let reach = (m.width_mm() / b.cell_mm).ceil() as i32;
                let (lo, hi) = places.keys().fold(
                    ((i32::MAX, i32::MAX), (i32::MIN, i32::MIN)),
                    |(l, h), &(a, b)| ((l.0.min(a), l.1.min(b)), (h.0.max(a), h.1.max(b))),
                );
                let has = |p: &BTreeMap<(i32, i32), (f64, f64)>, k| p.contains_key(&k);
                // (Body-frame places go with lattice places, from any one cell.)
                let (&(ka0, kb0), &(a0, b0)) = places.iter().next().expect("it has cells");
                let mut bore = Vec::new();
                for ka in lo.0..=hi.0 {
                    for kb in lo.1..=hi.1 {
                        let both = |da: i32, db: i32| {
                            let side = |s: i32| {
                                (1..=reach)
                                    .any(|n| has(&places, (ka + s * n * da, kb + s * n * db)))
                            };
                            side(1) && side(-1)
                        };
                        if !has(&places, (ka, kb)) && (both(1, 0) || both(0, 1)) {
                            let at = (
                                a0 + (ka - ka0) as f64 * b.cell_mm,
                                b0 + (kb - kb0) as f64 * b.cell_mm,
                            );
                            bore.push(((ka, kb), at));
                        }
                    }
                }
                places.extend(bore);
            }
            let half = 0.5 * b.cell_mm;
            let world = |a: f64, bb: f64| b.pos + b.body_to_world_vec(V2::new(a, bb));
            for (&(ka, kb), &(a, bb)) in &places {
                for (da, db) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if places.contains_key(&(ka + da, kb + db)) {
                        continue;
                    }
                    // The side facing the missing neighbour: out by half a cell, and half a cell
                    // either way along it.
                    let (dx, dy) = (da as f64 * half, db as f64 * half);
                    let (p, q) = ((a + dx - dy, bb + dy + dx), (a + dx + dy, bb + dy - dx));
                    out.push((world(p.0, p.1), world(q.0, q.1)));
                }
            }
        }
        out
    }

    /// What there is to say about number `n` of the `modules` of tank `t` by now.
    pub fn module_card(&self, rules: &ModuleRules, t: usize, n: usize) -> Option<ModuleCard> {
        let m = self.modules.get(t)?;
        m.card(n, rules, |i, j| self.seen(i, j))
    }

    /// Stress and heat codes of cell `k`.
    #[inline]
    pub fn stress(&self, k: usize) -> i8 {
        self.stress[k / PAGE].as_ref().map_or(0, |x| x[k % PAGE])
    }
    #[inline]
    pub fn heat(&self, k: usize) -> u8 {
        self.heat[k / PAGE].as_ref().map_or(0, |x| x[k % PAGE])
    }

    #[inline]
    pub fn is_air(&self, k: usize) -> bool {
        self.look(k).mat == AIR
    }

    /// Material of plate `owner` (any, if none is given) along a line, mm.
    pub fn los_thickness(&self, from: V2, dir: V2, length: f64, owner: Option<u16>) -> f64 {
        let step = 0.25 * self.cell_mm as f64;
        let mut sum = 0.0;
        for q in 0..(length / step) as usize {
            let p = from + dir * (q as f64 * step);
            if let Some(k) = self.cell_at(p.x as f32, p.y as f32) {
                let c = self.look(k);
                if c.mat != AIR && owner.is_none_or(|o| o == c.owner) {
                    sum += step * c.cover() as f64;
                }
            }
        }
        sum
    }
}

fn dress(b: &mut Body, skin: &Skin) {
    let skin = skin.unpack();
    let (whole, heat) = skin.split_at(skin.len() / 2);
    for (c, (&integ, &heat)) in b.cells.iter_mut().zip(whole.iter().zip(heat)) {
        c.alive = integ > 0;
        c.integ = (integ.max(1) - 1) as f32 / 254.0;
        c.temp = heat_kelvin(heat);
    }
    let first = b.cells.iter().find(|c| c.alive);
    b.extent.mat = first.map_or(AIR, |c| c.mat);
    let live = || b.cells.iter().filter(|c| c.alive).map(|c| c.a);
    let (tail, nose) = (
        live().fold(f64::MAX, f64::min),
        live().fold(f64::MIN, f64::max),
    );
    (b.extent.tail_a, b.extent.nose_a) = (tail, nose);
}

/// Show version `n` of a chunk (0: blank). True if that changed anything.
fn turn_to<T: Copy + PartialEq + Default, const N: usize>(
    shown: &mut Option<Arc<[T; N]>>,
    track: &Track,
    n: usize,
) -> bool
where
    [T; N]: Page,
{
    let new = n.checked_sub(1).map(|q| track.get::<[T; N]>(q));
    // (A chunk shot away altogether is as blank as one that never was.)
    let new = new.filter(|x| x.iter().any(|v| *v != T::default()));
    let same = match (&*shown, &new) {
        (Some(a), Some(b)) => **a == *b,
        (a, b) => a.is_none() && b.is_none(),
    };
    *shown = new.map(Arc::new);
    !same
}

/// A session running on its own, recording itself, until nothing happens any more.
pub struct Run {
    pub session: Session,
    recorder: Recorder,
    /// The outcome is known (and the state at that moment hashed).
    decided: bool,
    done: bool,
    start: f64,
}

/// A run ends after this much sim time even if something is still cooling, s.
const MAX_RUN_S: f64 = 60.0;

impl Run {
    /// `events`: how many of the sim's events are old news.
    pub fn new(session: Session, events: usize) -> Self {
        Run {
            recorder: Recorder::new(&session.sim, events),
            decided: session.sim.report.outcome.is_some(),
            start: session.sim.time,
            done: false,
            session,
        }
    }

    pub fn done(&self) -> bool {
        self.done
    }

    /// Take up to `n` steps, adding what there is to see to `out`. The state is hashed when
    /// the shot is decided and at the end.
    pub fn advance(&mut self, n: usize, out: &mut Batch) {
        if self.done {
            return;
        }
        let sim = &mut self.session.sim;
        self.recorder.observe(sim, out);
        for _ in 0..n {
            sim.step();
            self.recorder.observe(sim, out);
            if !self.decided && sim.report.outcome.is_some() {
                self.decided = true;
                out.hashes.push((sim.steps, sim.state_hash()));
            }
            if sim.phase() == SimPhase::Idle || sim.time > self.start + MAX_RUN_S {
                self.recorder.finish(sim, out);
                out.hashes.push((sim.steps, sim.state_hash()));
                self.done = true;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::FireCommand;
    use crate::{DummySpec, GameData, RangeSetup, Resolution, SimParams};

    fn shot(cell_mm: f32) -> Session {
        let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 60.0, 20.0);
        // (The default window is low: the shell passes at knee height.)
        for x in [1000.0, 1200.0] {
            setup.dummies.push(DummySpec {
                role: "loader".into(),
                pose: "standing".into(),
                cut: Default::default(),
                at: V2::new(x, 0.0),
            });
        }
        let mut s = Session::new(&GameData::embedded(), SimParams::default(), &setup, 7);
        s.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: setup.plates[0].center - V2::new(400.0, 0.0),
            vel: V2::new(760.0, 0.0),
            yaw_deg: 0.0,
        });
        s
    }

    fn record(session: Session) -> (Recording, Run) {
        let mut rec = Recording::new(&session.sim);
        let mut run = Run::new(session, 0);
        while !run.done() {
            let mut b = Batch::default();
            run.advance(500, &mut b);
            rec.extend(b);
        }
        (rec, run)
    }

    /// A shell that has left everything behind counts as gone; one that still has something ahead,
    /// even if it will only graze it, does not.
    #[test]
    fn a_shell_is_gone_once_nothing_is_ahead_of_it() {
        let data = GameData::embedded();
        let cell_mm = 4.0;
        // A thin plate to go through, and 3.8 m further on one whose top edge is `over` mm
        // under the shell's path (and just under the border of a chunk).
        let rate_at_far_plate = |far: Option<(f64, f64)>| {
            let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 20.0, 0.0);
            setup.plates[0].center.y = 640.0;
            if let Some((x, over)) = far {
                let mut p = setup.plates[0].clone();
                p.thickness_mm = 60.0;
                p.height_mm = 400.0;
                p.center = V2::new(x, 640.0 - over - 200.0);
                setup.plates.push(p);
            }
            let mut sim = crate::Sim::new(&data, SimParams::test_range(), &setup, 3);
            sim.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(300.0, 640.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            });
            let mut rec = Recorder::new(&sim, 0);
            let mut batch = Batch::default();
            let shell = |s: &Sim| s.bodies.iter().find(|b| b.primary).unwrap().pos.x;
            while shell(&sim) < 4550.0 && sim.time < 0.02 {
                sim.step();
                rec.observe(&sim, &mut batch);
            }
            assert!(shell(&sim) >= 4550.0, "the shell did not get there");
            // (The shell alone: the spall it knocked out of the thin plate has a rule of its own.)
            under_way(&sim, rec.last)
        };
        assert!(!rate_at_far_plate(None), "slow with nothing ahead");
        for over in [-150.0, 0.0, 10.0, 30.0] {
            assert!(rate_at_far_plate(Some((4700.0, over))), "{over} mm over");
        }
        // Behind it there is nothing left to wait for.
        assert!(!rate_at_far_plate(Some((700.0 + 1400.0, 600.0))));
    }

    /// Recording must not touch the sim, and running the inputs again must arrive at every
    /// hash taken on the way.
    #[test]
    fn the_hashes_of_a_run_come_back_from_its_inputs() {
        let data = GameData::embedded();
        let (rec, run) = record(shot(4.0));
        assert_eq!(rec.hashes.len(), 2, "decided, and at rest");
        for &(step, hash) in &rec.hashes {
            let mut again = run.session.log.rerun(&data, step);
            while !again.advance(1000) {}
            assert_eq!(again.sim.state_hash(), hash, "at step {step}");
        }
    }

    /// A squash head's pad shows on the armor's face from when it squashes until it goes off.
    #[test]
    fn a_squash_heads_pad_is_seen_until_it_goes_off() {
        let data = GameData::embedded();
        let res = Resolution { cell_mm: 4.0 };
        let v = data.shell("hesh_105").unwrap().muzzle_velocity;
        let spec =
            crate::scenario::ScenarioSpec::single_plate(res, "rha", 120.0, 0.0, "hesh_105", v);
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let mut rec = Recording::new(&sim);
        let mut recorder = Recorder::new(&sim, 0);
        let mut scene = Scene::default();
        scene.switch(&rec);
        let (mut with_pad, mut after) = (0, 0);
        while sim.time < 1e-3 {
            let mut b = Batch::default();
            recorder.finish(&sim, &mut b);
            rec.extend(b);
            scene.show(&rec, rec.frames.len() - 1, 0.0);
            let shown = scene
                .debris()
                .filter(|s| s.0.kind == DebrisKind::Pad)
                .count();
            let pads = sim.fuzes.pad_bits().count();
            assert_eq!(shown > 0, pads > 0, "at {:.1} us", sim.time * 1e6);
            with_pad += (shown > 0) as usize;
            after += (sim.fuzes.has_burst(1) && shown == 0) as usize;
            for _ in 0..20 {
                sim.step();
            }
        }
        assert!(
            with_pad > 0 && after > 0,
            "{with_pad} frames with a pad, {after} after"
        );
    }

    /// What is played back is what the sim looked like, whether reached by playing, or by
    /// jumping back and forth.
    #[test]
    fn scenes_match_the_sim() {
        let s = shot(4.0);
        let mut rec = Recording::new(&s.sim);
        let mut sim = s.sim.clone();
        let mut recorder = Recorder::new(&sim, 0);
        let mut truth = Vec::new();
        for n in 0..4000 {
            let mut b = Batch::default();
            if n % 200 == 0 {
                recorder.finish(&sim, &mut b);
                truth.push((rec.frames.len(), sim.clone()));
            } else {
                recorder.observe(&sim, &mut b);
            }
            rec.extend(b);
            sim.step();
        }
        let check = |scene: &mut Scene, (f, sim): &(usize, Sim)| {
            scene.show(&rec, *f, 0.0);
            let g = &sim.grid;
            assert_eq!(scene.time, sim.time);
            for (i, j) in (0..g.h).flat_map(|j| (0..g.w).map(move |i| (i, j))) {
                let (k, s) = (g.idx(i, j), scene.cell(i, j));
                assert_eq!(scene.ij(s), (i, j));
                assert!(scene.look(s) == CellLook::of(g, k), "cell {k}, frame {f}");
                if g.mat[k] != AIR {
                    assert_eq!(scene.stress(s), stress_code(g.p[k]), "stress, frame {f}");
                    assert_eq!(scene.heat(s), heat_code(g.temp[k]), "heat, frame {f}");
                }
            }
            let live: Vec<&Body> = sim.bodies.iter().filter(|b| b.alive && !b.exited).collect();
            assert_eq!(scene.bodies.len(), live.len());
            for (a, b) in scene.bodies.iter().zip(live) {
                assert_eq!((a.id, a.pos, a.angle), (b.id, b.pos, b.angle));
                let alive = |b: &Body| b.cells.iter().map(|c| c.alive).collect::<Vec<_>>();
                assert_eq!(alive(a), alive(b));
                let heat = |b: &Body| {
                    b.cells
                        .iter()
                        .map(|c| heat_code(c.temp))
                        .collect::<Vec<_>>()
                };
                let heat_b: Vec<u8> = heat(b)
                    .into_iter()
                    .zip(alive(b))
                    .map(|(h, a)| if a { h } else { 0 })
                    .collect();
                assert_eq!(heat(a), heat_b);
            }
            let live: Vec<_> = sim.debris.iter().filter(|d| d.alive).collect();
            assert_eq!(scene.debris().count(), live.len());
            for ((s, at), d) in scene.debris().zip(live) {
                assert_eq!((at, s.mat, s.kind), ((d.x, d.y), d.mat, d.kind));
                assert_eq!(s.heat, heat_code(d.temp));
                let v = if d.resting { (0.0, 0.0) } else { (d.vx, d.vy) };
                assert_eq!((s.vx, s.vy), v);
            }
            assert_eq!(scene.crew.len(), sim.crew.dummies.len());
            for (k, f) in scene.crew.iter().enumerate() {
                assert_eq!(f.places, sim.crew.places(k));
                assert_eq!(*f.look, sim.crew.dummies[k].look(&sim.crew.def, None));
            }
        };
        let mut scene = Scene::default();
        scene.switch(&rec);
        for t in truth
            .iter()
            .chain(truth.iter().rev())
            .chain(truth.iter().step_by(7))
        {
            check(&mut scene, t);
        }
    }

    #[test]
    fn codes_keep_what_is_seen() {
        for mpa in [1.5f32, 30.0, 900.0, 20000.0] {
            for s in [mpa, -mpa] {
                assert!((stress_mpa(stress_code(s)) / s - 1.0).abs() < 0.05);
            }
        }
        for t in [300.0f32, 500.0, 900.0, 1500.0, 3000.0] {
            assert!((heat_kelvin(heat_code(t)) - t).abs() < 10.0);
        }
    }

    /// The ramp up takes `RAMP_S` on screen from 1/1000 to normal speed, the same in one go as in
    /// many small steps; the ease before contact goes from 1/250 to 1/1000 and only down.
    #[test]
    fn the_rates_are_smooth() {
        // Sim time the whole ramp covers.
        let n = 100_000;
        let h = RAMP_S / n as f64;
        let covered: f64 = (0..n)
            .map(|k| ramp_rate(SLOW, (k as f64 + 0.5) * h) * h)
            .sum();
        let (mut a, mut b) = (0.0, 0.0);
        let whole = ramp_time(SLOW, &mut a, covered);
        let parts: f64 = (0..1000)
            .map(|_| ramp_time(SLOW, &mut b, covered / 1000.0))
            .sum();
        assert!((whole - RAMP_S).abs() < 1e-3, "{whole}");
        assert!((whole - parts).abs() < 1e-3 && (a - b).abs() < 1e-3);
        assert!((ramp_rate(SLOW, RAMP_S) - SETTLING).abs() < 1e-12);
        assert_eq!(ramp_rate(SLOW, 0.0), SLOW);
        // Past its end, normal speed.
        let mut c = RAMP_S;
        assert!((ramp_time(SLOW, &mut c, 0.25) - 0.25 / SETTLING).abs() < 1e-12);
        assert_eq!((approach_rate(0.0), approach_rate(EASE_S)), (SLOW, FLIGHT));
        let mut last = SLOW;
        for k in 1..=100 {
            let r = approach_rate(EASE_S * k as f64 / 100.0);
            assert!(r >= last && r < 1.2 * last, "a jump at {k}%");
            last = r;
        }
    }

    /// The display is slow from firing until the shell has gone through, stopped or glanced off
    /// and is out of the range; then it speeds up once and stays fast, whatever still hits or
    /// falls. The next shot slows it down again.
    #[test]
    fn the_display_speeds_up_once_a_shot() {
        for (mm, angle) in [(40.0, 0.0), (200.0, 0.0), (40.0, 75.0)] {
            let mut s = shot(4.0);
            let mut plate = s.sim.plates[0].clone();
            (plate.thickness_mm, plate.angle_deg) = (mm, angle);
            s.sim.set_plate(0, Some(plate));
            let mut rec = Recording::new(&s.sim);
            let mut recorder = Recorder::new(&s.sim, 0);
            let cmd = FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(400.0, 450.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            };
            for shot in 0..2 {
                let from = rec.frames.len();
                let mut gone = None;
                let mut late = 0.0f64;
                while late < 0.4 {
                    let mut b = Batch::default();
                    recorder.observe(&s.sim, &mut b);
                    rec.extend(b);
                    s.sim.step();
                    let shell = s.sim.bodies.iter().find(|b| b.primary);
                    let live = |b: &Body| b.alive && !b.exited && !b.asleep && b.speed() > 50.0;
                    if gone.is_none() && !shell.is_some_and(live) {
                        gone = Some(s.sim.time);
                    }
                    late = gone.map_or(0.0, |t| s.sim.time - t);
                }
                let gone = gone.unwrap();
                let at = format!("{mm} mm at {angle}, shot {shot}");
                let frames = &rec.frames[from..];
                let crew_hit = |e: &SimEvent| matches!(e.kind, EventKind::CrewHit { .. });
                let hits = rec.events.iter().filter(|e| crew_hit(e) && e.time > gone);
                println!("{at}: {} hits on the crew after the shell", hits.count());
                for w in frames.windows(2) {
                    let (a, b) = (&w[0], &w[1]);
                    if b.time < gone {
                        assert!(b.slow && b.rate <= FLIGHT, "{at}: fast at {}", b.time);
                    } else {
                        assert!(b.rate >= a.rate, "{at}: slower again at {}", b.time);
                        // (No faster than the ramp's steepest part over the time between the
                        // two frames, which a long step of the sim makes longer.)
                        let steepest = 1.5 * (SETTLING / SLOW).ln() / RAMP_S;
                        let most = (steepest * (b.screen_s - a.screen_s)).exp().max(1.5);
                        assert!(b.rate < most * a.rate.max(0.05), "{at}: a jump");
                    }
                    // The clock goes by the rate (which only falls while the shell comes in).
                    let took = b.screen_s - a.screen_s;
                    let (lo, hi) = (took * a.rate.min(b.rate), took * a.rate.max(b.rate));
                    let dt = b.time - a.time;
                    assert!(dt > 0.99 * lo, "{at}: {dt} s in {took} s at {}", a.time);
                    if took < LONGEST_WAIT_S * 0.99 {
                        assert!(dt < 1.01 * hi + 1e-12, "{at}: {dt} s in {took} s");
                    }
                }
                assert_eq!(frames.last().unwrap().rate, SETTLING, "{at}");
                s.fire(&cmd);
            }
        }
    }

    /// A shot plays at 1/250 while the shell flies freely, eases down to 1/1000 just before it
    /// first touches the plate, stays there until it is through and away, then speeds up to normal
    /// speed in one smooth ramp of about half a second on screen, and never slows down again.
    #[test]
    fn playback_follows_the_shot() {
        for cell_mm in [2.0f32, 4.0] {
            let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 40.0, 0.0);
            // (Three metres of free flight before it.)
            setup.plates[0].center = V2::new(3400.0, 450.0);
            let mut s = Session::new(&GameData::embedded(), SimParams::test_range(), &setup, 7);
            s.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(400.0, 450.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            });
            let mut rec = Recording::new(&s.sim);
            let mut recorder = Recorder::new(&s.sim, 0);
            let (mut met, mut gone) = (None, None);
            let mut away = BTreeSet::new();
            while gone.is_none_or(|t| s.sim.time < t + 0.3) {
                let mut b = Batch::default();
                recorder.observe(&s.sim, &mut b);
                rec.extend(b);
                s.sim.step();
                if met.is_none() && s.sim.report.first_contact_s.is_some() {
                    met = Some(s.sim.time);
                }
                // (The shell, and what it has turned into.)
                let flies = under_way(&s.sim, recorder.last)
                    || marked_flies(&s.sim, recorder.last, &mut away);
                if gone.is_none() && !flies {
                    gone = Some(s.sim.time);
                }
            }
            let (met, gone) = (met.unwrap(), gone.unwrap());
            let at = |f: &Frame| format!("{cell_mm} mm at {:.6} s", f.time);
            let frames = &rec.frames;
            assert_eq!(frames[1].rate, FLIGHT, "free flight");
            // (When the ramp starts; the last frame still short of normal speed, and the first at it:
            // the sim may take a long step once nothing moves any more, so the crossing lies somewhere
            // between them.)
            let mut ramp = (None, None);
            let mut short = None;
            for w in frames.windows(2) {
                let (a, b) = (&w[0], &w[1]);
                if b.time < met {
                    assert!(
                        b.rate <= a.rate && b.rate >= SLOW,
                        "{}: not easing down",
                        at(b)
                    );
                } else if b.slow {
                    assert!(b.time < gone + 1e-9, "{}: slow after the shot", at(b));
                    assert_eq!(b.rate, SLOW, "{}", at(b));
                } else {
                    assert!(b.rate >= a.rate, "{}: slower again", at(b));
                    assert!(b.rate < 1.2 * a.rate, "{}: a jump", at(b));
                    ramp.0 = ramp.0.or(Some(a.screen_s));
                    if b.rate >= 0.999 * SETTLING {
                        ramp.1 = ramp.1.or(Some(b.screen_s));
                    } else {
                        short = Some(b.screen_s);
                    }
                }
            }
            // Right before it touches, it is (nearly) at 1/1000 already.
            let before = frames.iter().rfind(|f| f.time < met).unwrap();
            assert!(before.rate < 1.5 * SLOW, "{}: {}", at(before), before.rate);
            let start = ramp.0.unwrap();
            let took = (short.unwrap_or(start) - start, ramp.1.unwrap() - start);
            assert!(
                took.0 <= 0.55 && took.1 >= 0.4,
                "{cell_mm} mm: ramp of {took:?} s"
            );
            assert_eq!(frames.last().unwrap().rate, SETTLING);
            let ease = frames.iter().filter(|f| f.time < met && f.rate < FLIGHT);
            let ease: Vec<f64> = ease.map(|f| f.screen_s).collect();
            let ease_s = ease[ease.len() - 1] - ease[0];
            println!(
                "{cell_mm} mm: eases for {ease_s:.3} s, ramps for {:.3}-{:.3} s on screen",
                took.0, took.1
            );
        }
    }

    /// Everything the fired shell turns into is marked, and slow playback lasts until all of it has
    /// stopped or left: the shell's pieces, the spall it knocks loose, APHE's burst, HEAT's jet,
    /// HESH's scab. Checked against what is still flying near the plate when it ends, for every
    /// kind of shell.
    #[test]
    fn slow_playback_lasts_while_anything_of_the_shot_flies() {
        use crate::debris::DebrisKind;
        use crate::scenario::ScenarioSpec;
        let data = GameData::embedded();
        // (Shell, plate: each where its own way of working shows.)
        let cases = [
            ("ap", 50.0),
            ("apcr", 60.0),
            ("aphe", 40.0),
            ("heat_105", 150.0),
            ("hesh_105", 100.0),
            ("apfsds_120", 200.0),
        ];
        for res in crate::testing::presets() {
            for (shell, mm) in cases {
                let v = data.shell(shell).unwrap().muzzle_velocity;
                let spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, shell, v);
                let mut sim = Sim::new(&data, SimParams::test_range(), &spec.setup, spec.seed);
                sim.fire(&spec.fire_command());
                let plate = spec.setup.plates[0].center;
                let mut recorder = Recorder::new(&sim, 0);
                let (mut shell_done, mut ended) = (None, None);
                let mut marked = (0usize, 0usize, 0usize);
                // (What still flies of the shot, as the playback rule says: not slowed down, and not
                // yet that far from where it came from.)
                let near = |p: V2| (p - plate).len() < GONE_MM;
                let flying = |s: &Sim| {
                    let b = s
                        .bodies
                        .iter()
                        .filter(|b| b.alive && !b.exited && !b.asleep && s.marks.body(b.id));
                    let b = b.filter(|b| b.speed() > SLOWED_M_S && near(b.pos)).count();
                    let d = s.debris.iter().filter(|d| {
                        let at = V2::new(d.x as f64, d.y as f64);
                        let from = V2::new(d.ox as f64, d.oy as f64);
                        let near = (at - from).len() < GONE_MM;
                        d.alive && !d.resting && s.marks.particle(d.id) && near
                    });
                    b + d.filter(|d| d.speed() as f64 > SLOWED_M_S).count()
                };
                while ended.is_none() && sim.time < 0.5 {
                    sim.step();
                    recorder.observe(&sim, &mut Batch::default());
                    if shell_done.is_none() && !under_way(&sim, recorder.last) {
                        shell_done = Some(sim.time);
                    }
                    let m = &sim.marks;
                    marked.0 = marked.0.max(m.bodies.len());
                    let kinds = |k: DebrisKind| {
                        let d = sim
                            .debris
                            .iter()
                            .filter(|d| d.kind == k && m.particle(d.id));
                        d.count()
                    };
                    marked.1 = marked
                        .1
                        .max(kinds(DebrisKind::ShellFragment) + kinds(DebrisKind::Jet));
                    marked.2 = marked.2.max(m.debris.len());
                    if !recorder.slow {
                        ended = Some(sim.time);
                        let left = flying(&sim);
                        assert_eq!(left, 0, "{shell} at {} mm: {left} still fly", res.cell_mm);
                    }
                }
                let (shell_done, ended) = (shell_done.unwrap_or(f64::NAN), ended.unwrap());
                println!(
                    "{shell:>10} into {mm} mm at {} mm: the shell done at {:.2} ms, slow until {:.2} ms; marked: {} pieces, {} fragments or jet, {} particles in all",
                    res.cell_mm,
                    shell_done * 1e3,
                    ended * 1e3,
                    marked.0,
                    marked.1,
                    marked.2
                );
                assert!(marked.2 > 0, "{shell}: nothing marked");
                assert!(ended >= shell_done || shell_done.is_nan());
            }
        }
    }

    /// A dummy or a body at rest is seen coming like a plate: playback has eased down to 1/1000
    /// by the time the shell first touches it.
    #[test]
    fn the_crew_is_seen_coming() {
        for cell_mm in [2.0f32, 4.0] {
            let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 40.0, 0.0);
            setup.plates.clear();
            setup.dummies.push(DummySpec {
                role: "loader".into(),
                pose: "standing".into(),
                cut: Default::default(),
                at: V2::new(3000.0, 0.0),
            });
            let mut s = Session::new(&GameData::embedded(), SimParams::test_range(), &setup, 7);
            s.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(400.0, 1300.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            });
            let mut recorder = Recorder::new(&s.sim, 0);
            let mut rate = FLIGHT;
            let hit = |s: &Session| {
                (s.sim.events.iter()).any(|e| matches!(e.kind, EventKind::CrewHit { .. }))
            };
            while !hit(&s) && s.sim.time < 0.01 {
                let mut b = Batch::default();
                recorder.observe(&s.sim, &mut b);
                if let Some(f) = b.frames.last() {
                    rate = f.rate;
                }
                s.sim.step();
            }
            assert!(hit(&s), "{cell_mm} mm: the dummy was not hit");
            assert!(rate < 1.5 * SLOW, "{cell_mm} mm: {rate} when it touched");
            // And a round lying in the way, by its cells.
            setup.dummies.clear();
            let data = GameData::embedded();
            let mut s = Session::new(&data, SimParams::test_range(), &setup, 7);
            let at = V2::new(3000.0, 1300.0);
            let shell = data.shell("ap").unwrap();
            let lying = Body::new(shell, &data, cell_mm as f64, at, V2::ZERO, 0.5);
            s.sim.bodies.push(lying);
            s.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(400.0, 1300.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            });
            let mut recorder = Recorder::new(&s.sim, 0);
            let mut rate = FLIGHT;
            while s.sim.report.first_contact_s.is_none() && s.sim.time < 0.01 {
                let mut b = Batch::default();
                recorder.observe(&s.sim, &mut b);
                if let Some(f) = b.frames.last() {
                    rate = f.rate;
                }
                s.sim.step();
            }
            assert!(
                s.sim.report.first_contact_s.is_some(),
                "{cell_mm} mm: not met"
            );
            assert!(
                rate < 1.5 * SLOW,
                "{cell_mm} mm: {rate} when it met the round"
            );
        }
    }

    /// Fires and explosions are second to the shot: they never slow the display down again.
    #[test]
    fn a_cook_off_plays_at_settling_speed() {
        use crate::tank::{Facing, ModuleKind, TankSpec};
        let data = GameData::embedded();
        let section = &data.tank("hartmann").unwrap().front;
        let mut racks = section.modules.iter();
        let rack = racks.find(|m| m.kind == ModuleKind::AmmoRack).unwrap();
        let (lo, _) = rack.shape.bbox();
        let at = V2::new(3000.0, 8.0);
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: 4.0 },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: vec![TankSpec {
                tank: "hartmann".into(),
                facing: Facing::Front,
                at,
                crew: Vec::new(),
            }],
        };
        let mut s = Session::new(&data, SimParams::test_range(), &setup, 3);
        s.fire(&FireCommand {
            shell: "ap".into(),
            // (Into the lower rounds, under the gearbox in the nose: the middle of this rack is
            // between two rows of them.)
            pos_mm: V2::new(2500.0, lo.y + 100.0 + at.y),
            vel: V2::new(1500.0, 0.0),
            yaw_deg: 0.0,
        });
        let mut rec = Recording::new(&s.sim);
        let mut recorder = Recorder::new(&s.sim, 0);
        while s.sim.time < 0.5 {
            let mut b = Batch::default();
            recorder.observe(&s.sim, &mut b);
            rec.extend(b);
            s.sim.step();
        }
        // (The powder cooks off; the shells' filler takes seconds of fire, longer than this.)
        let cook = rec.events.iter();
        let cook = cook.filter(|e| matches!(e.kind, EventKind::CookOff { .. }));
        assert!(s.sim.cooked_off(0) && cook.count() > 0);
        // (Once the shell is done.)
        for w in rec.frames.windows(2).filter(|w| !w[0].slow) {
            assert!(w[1].rate >= w[0].rate, "slower again at {} s", w[1].time);
        }
        assert_eq!(rec.frames.last().unwrap().rate, SETTLING);
        // What the recording tells about the modules is what the sim says.
        let mut b = Batch::default();
        recorder.finish(&s.sim, &mut b);
        rec.extend(b);
        let mut scene = Scene::default();
        scene.switch(&rec);
        scene.show(&rec, rec.frames.len() - 1, 0.0);
        let state = scene.tank_state(&data.modules, 0);
        assert_eq!(state, s.sim.tank_state(0));
        // (Hit and burning, not all gone: the rounds burn one by one, from their broken cases.)
        let rack = state
            .modules
            .iter()
            .find(|m| m.kind == ModuleKind::AmmoRack)
            .unwrap();
        assert!(rack.lost > 0.0);
        for (n, m) in state.modules.iter().enumerate() {
            let card = scene.module_card(&data.modules, 0, n).unwrap();
            assert_eq!((card.condition, card.lost), (m.condition, m.lost));
            assert!(!card.meaning.is_empty());
        }
    }

    /// Frames come at a steady pace on the display's own clock.
    #[test]
    fn frames_are_close_enough_for_slow_motion() {
        let (rec, _) = record(shot(4.0));
        let mut worst = 0.0f64;
        for w in rec.frames.windows(2) {
            assert!(w[1].screen_s >= w[0].screen_s);
            worst = worst.max(w[1].screen_s - w[0].screen_s);
        }
        assert!(
            worst <= LONGEST_WAIT_S + 1e-9,
            "longest gap {worst} s at 1x"
        );
    }
}
