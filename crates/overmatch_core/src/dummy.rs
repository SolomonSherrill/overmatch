//! Crew dummies: what they are made of now, what that means for them, and how they fall.
//!
//! A dummy holds its pose where it was placed until something hits it; then it goes limp and
//! falls (`ragdoll`). It is a list of pieces, each a lattice of cells (`crew::Anatomy`) that is as
//! solid as a plate: what meets them is in `flesh`. At first there is one piece to every part of
//! the body, hung from each other by the cells that lie together at the joints.
//!
//! Only cells hold it together. After every hit, what no longer hangs together in a part becomes
//! pieces of its own, as chunks of a plate do, and a piece stays on the one it hangs from only as
//! long as cells of both still touch there.
//!
//! There are no hit points. A part, and with it the dummy, is as its cells are: an organ fails once
//! enough of it is gone; a limb is broken where its bone is through, and is off where it is cut
//! through. Cells do not heal, so nothing of that is taken back.

use crate::crew::{
    Anatomy, BodyDef, BodyPart, CrewDef, DummySpec, ORGANS, Organ, PARTS, PartCells, PartKind,
    Place, Side, TORSO,
};
use crate::data::AIR;
use crate::events::EventKind;
use crate::geom::V2;
use crate::grid::Grid;
use crate::hash::Fnv;
use crate::outcome::ShotReport;
use crate::pack::{pack_sparse, unpack};
use crate::ragdoll::{Lump, Motion, Push, Ragdolls, STEP_S, Wanted};
use crate::sim::Sim;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// A limp dummy lies still once nothing on it moves faster than this, m/s, for this long, s.
const STILL_M_S: f64 = 0.12;
const STILL_S: f64 = 0.2;
/// ...and is stopped after this long in any case, s.
const FALL_S: f64 = 5.0;
/// Losing less than this of a part is not worth mentioning, mm^2.
const SCRATCH_MM2: f64 = 30.0;
/// What is smaller than this does not stay together as a piece of its own, mm^2; nor does more than
/// this many pieces of one dummy.
const CRUMB_MM2: f64 = 200.0;
const MOST_PIECES: usize = 60;
/// A part is cut through when more than this share of it has come off in pieces.
const CUT_SHARE: f64 = 0.1;
/// A push as hard as this makes one that holds its pose let go, N s. (It weighs about 14 kg.)
pub(crate) const KNOCK_NS: f64 = 1.5;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Condition {
    Fine,
    Wounded,
    /// The bone is through, or an organ in it has failed: it no longer works.
    Broken,
    /// Off the body.
    Severed,
}

impl Condition {
    pub fn label(self) -> &'static str {
        match self {
            Condition::Fine => "fine",
            Condition::Wounded => "wounded",
            Condition::Broken => "broken",
            Condition::Severed => "severed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CrewState {
    Fine,
    Wounded,
    Incapacitated,
}

impl CrewState {
    pub fn label(self) -> &'static str {
        match self {
            CrewState::Fine => "fine",
            CrewState::Wounded => "wounded",
            CrewState::Incapacitated => "incapacitated",
        }
    }
}

/// What a shot did to one dummy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewResult {
    /// Dummy number, 1-based.
    pub dummy: u16,
    /// Fragments, chunks and shells that went in.
    pub hits: u32,
    /// Energy they left there, J.
    pub energy_j: f64,
    /// The parts this shot hit, and how they are now.
    pub parts: Vec<(BodyPart, Condition)>,
    pub state: CrewState,
}

/// How much is left of each cell of a piece, 0 to 1. (None of those that other pieces have.) Shared until it changes, as most copies of a
/// dummy are only looked at.
#[derive(Clone, PartialEq)]
pub struct Cells(Arc<Vec<f32>>);

impl Cells {
    pub fn get(&self, q: usize) -> f32 {
        self.0[q]
    }
}

/// What the state hash sees of them.
impl std::fmt::Debug for Cells {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut h = Fnv::default();
        self.0.iter().for_each(|v| h.f32(*v));
        write!(f, "{:016x}", h.finish())
    }
}

/// What a part has lost, mm^2, summed up as it happens: all that is destroyed; and of its organs and
/// its bone also what has come off with other pieces.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lost {
    pub all: f64,
    pub organs: [f64; ORGANS],
    bone: f64,
}

impl Lost {
    fn vital(&mut self, c: &PartCells, q: usize, share: f32) {
        let area = share as f64 * c.cell_mm2();
        if c.organ[q] > 0 {
            self.organs[c.organ[q] as usize - 1] += area;
        }
        if c.bone[q] {
            self.bone += area;
        }
    }
}

/// A piece of a dummy. The first `PARTS` are what each part of the body is at heart: what still
/// hangs from its joint, or the largest piece. (Those that the cut does not have are empty.)
#[derive(Clone, Debug)]
pub struct Part {
    /// The part of the body it is a piece of.
    pub of: usize,
    pub cells: Arc<PartCells>,
    /// Number in `Bodies::bodies` of the body those are from.
    body: usize,
    /// How it moves, and where it is at the end of the ragdolls' step that is under way; and where
    /// it was at its start.
    pub motion: Motion,
    was: Place,
    pub left: Cells,
    /// The piece it hangs from.
    pub on: Option<usize>,
    pub lost: Lost,
    /// What has come off it in pieces, mm^2.
    pub cut_mm2: f64,
    /// Its bone is through, or an organ in it has failed.
    pub broken: bool,
    /// Bone it had lost when that was last looked at, mm^2.
    looked: f64,
    /// Goes up with every cell that is hurt, and with every one that goes.
    version: u32,
    shape: u32,
    /// Its `shape` when it was last looked whether it hangs together, and the cells gone since.
    whole_at: Option<u32>,
    gone: Vec<u32>,
    /// Box round what is left, in its frame (none if nothing is; may be too large once it is hurt),
    /// its area, mm^2, and its outermost cells, in order.
    pub(crate) span: Option<(V2, V2)>,
    area_mm2: f64,
    pub(crate) rim: Vec<u32>,
    /// Is there anything of it in or next to each cell, and in or next to each tile of `TILE` by
    /// `TILE` cells?
    near: Vec<bool>,
    near_tile: Vec<bool>,
    /// The corners of what is left of it, going round, in its frame, mm: all of it is between those.
    pub(crate) hull: Arc<Vec<V2>>,
    /// How far any of it gets in the ragdolls' step that is under way, mm.
    way_mm: f64,
    /// How far it may have got since it was last looked whether it is in anything, mm.
    pub(crate) strayed_mm: f64,
}

/// Cells to the side of a tile of those that are looked at together.
pub(crate) const TILE: usize = 8;

/// What a map `w` by `h` says about a point of it: that in the outermost square also for what lies
/// up to one square further out.
fn near(map: &[bool], (w, h): (usize, usize), at: V2) -> bool {
    let (x, y) = (at.x.floor() as i64, at.y.floor() as i64);
    if x < -1 || y < -1 || x > w as i64 || y > h as i64 {
        return false;
    }
    let x = x.clamp(0, w as i64 - 1) as usize;
    let y = y.clamp(0, h as i64 - 1) as usize;
    map[y * w + x]
}

impl Part {
    fn new(of: usize, body: usize, cells: Arc<PartCells>, place: Place) -> Self {
        let there = |m: &u8| if *m == AIR { 0.0 } else { 1.0 };
        let mut p = Part {
            of,
            body,
            motion: Motion {
                place,
                ..Default::default()
            },
            was: place,
            left: Cells(Arc::new(cells.mat.iter().map(there).collect())),
            cells,
            on: None,
            lost: Lost::default(),
            cut_mm2: 0.0,
            broken: false,
            looked: 0.0,
            version: 0,
            shape: 0,
            whole_at: None,
            gone: Vec::new(),
            span: None,
            area_mm2: 0.0,
            rim: Vec::new(),
            near: Vec::new(),
            near_tile: Vec::new(),
            hull: Default::default(),
            way_mm: 0.0,
            strayed_mm: 0.0,
        };
        p.measure();
        p
    }

    /// Is cell `q` there?
    pub fn has(&self, q: usize) -> bool {
        self.left.get(q) > 0.0
    }

    /// The cell at a point of its frame, if it is there.
    pub fn cell_at(&self, p: V2) -> Option<usize> {
        self.cells.at(p).filter(|&q| self.has(q))
    }

    /// Is anything of it within a cell of this point of its frame?
    pub(crate) fn near_cell(&self, p: V2) -> bool {
        let c = &self.cells;
        near(&self.near, (c.w, c.h), (p - c.lo) * (1.0 / c.cell_mm))
    }

    /// Is anything of it within a tile of this point of its frame?
    pub(crate) fn near_tile(&self, p: V2) -> bool {
        let c = &self.cells;
        let tiles = (c.w.div_ceil(TILE), c.h.div_ceil(TILE));
        let at = (p - c.lo) * (1.0 / (c.cell_mm * TILE as f64));
        near(&self.near_tile, tiles, at)
    }

    /// The tile of its lattice that cell `q` is in: its number, and its middle.
    pub(crate) fn tile(&self, q: usize) -> (usize, V2) {
        let c = &self.cells;
        let (i, j) = (q % c.w / TILE, q / c.w / TILE);
        let mid = V2::new(i as f64 + 0.5, j as f64 + 0.5) * (TILE as f64 * c.cell_mm);
        (j * c.w.div_ceil(TILE) + i, c.lo + mid)
    }

    /// How many of those there are.
    pub(crate) fn tiles(&self) -> usize {
        self.near_tile.len()
    }

    /// Where it is `s` seconds into the ragdolls' step.
    fn place(&self, s: f64) -> Place {
        let (a, b) = (self.was, self.motion.place);
        if a == b {
            return b;
        }
        let turn = b.angle - a.angle;
        let turn = turn - std::f64::consts::TAU * (turn / std::f64::consts::TAU).round();
        let t = (s / STEP_S).clamp(0.0, 1.0);
        Place {
            pos: a.pos + (b.pos - a.pos) * t,
            angle: a.angle + turn * t,
        }
    }

    /// Velocity of the point of it that is at `w`, m/s.
    pub(crate) fn point_vel(&self, w: V2) -> V2 {
        self.motion.vel + ((w - self.motion.place.pos) * 1e-3).perp() * self.motion.spin
    }

    /// Destroy `share` of cell `q`: no more than there is, and the last crumbs go with the rest.
    /// Returns how much went.
    pub(crate) fn take(&mut self, q: usize, share: f32) -> f32 {
        let left = &mut Arc::make_mut(&mut self.left.0)[q];
        let share = if *left - share < 0.02 { *left } else { share };
        if share <= 0.0 {
            return 0.0;
        }
        *left -= share;
        if *left <= 0.0 {
            self.shape += 1;
            self.gone.push(q as u32);
        }
        self.version += 1;
        self.lost.all += share as f64 * self.cells.cell_mm2();
        self.lost.vital(&self.cells, q, share);
        share
    }

    /// Were all the cells that have gone since it was last looked taken from its edges, each without
    /// parting the cells around it? Then it surely still hangs together.
    fn surely_whole(&self) -> bool {
        // (More than that are looked at sooner all together.)
        const MOST: usize = 100;
        let c = &self.cells;
        let gone = &self.gone;
        if self.whole_at.is_none() || gone.len() > MOST {
            return false;
        }
        // One after the other: those that went later are still there.
        gone.iter().enumerate().all(|(n, &q)| {
            let (x, y) = ((q as usize % c.w) as i64, (q as usize / c.w) as i64);
            let round = [
                (1, 0),
                (1, 1),
                (0, 1),
                (-1, 1),
                (-1, 0),
                (-1, -1),
                (0, -1),
                (1, -1),
            ];
            let there = round.map(|(i, j)| {
                let (x, y) = (x + i, y + j);
                let in_ = x >= 0 && y >= 0 && x < c.w as i64 && y < c.h as i64;
                // (In a debug build a place off the edge cannot even be given a number.)
                in_ && {
                    let q = y as usize * c.w + x as usize;
                    self.has(q) || gone[n + 1..].contains(&(q as u32))
                }
            });
            // Going round it, those beside it are all in one row.
            let Some(gap) = there.iter().position(|t| !t) else {
                return true;
            };
            let (mut rows, mut open) = (0, false);
            for k in (gap..gap + 8).map(|k| k % 8) {
                if !there[k] {
                    open = false;
                } else if k % 2 == 0 && !open {
                    (rows, open) = (rows + 1, true);
                }
            }
            rows == 1
        })
    }

    /// Take the cells that have gone out of its outline; those next to them are in it now.
    fn wear_outline(&mut self) {
        let c = self.cells.clone();
        for q in std::mem::take(&mut self.gone) {
            let x = q as usize % c.w;
            let beside = [
                (x > 0).then(|| q as usize - 1),
                (x + 1 < c.w).then_some(q as usize + 1),
                (q as usize).checked_sub(c.w),
                Some(q as usize + c.w).filter(|&n| n < c.mat.len()),
            ];
            for n in beside
                .into_iter()
                .flatten()
                .filter(|&n| self.left.get(n) > 0.0)
            {
                if let Err(at) = self.rim.binary_search(&(n as u32)) {
                    self.rim.insert(at, n as u32);
                }
            }
            if let Ok(at) = self.rim.binary_search(&q) {
                self.rim.remove(at);
            }
            self.area_mm2 -= c.cell_mm2();
        }
    }

    /// Look again at what is left of it.
    fn measure(&mut self) {
        self.gone.clear();
        let c = &self.cells;
        let there = |x: i64, y: i64| {
            x >= 0
                && y >= 0
                && x < c.w as i64
                && y < c.h as i64
                && self.left.get(y as usize * c.w + x as usize) > 0.0
        };
        self.rim.clear();
        self.near.clear();
        self.near.resize(c.mat.len(), false);
        let (across, up) = (c.w.div_ceil(TILE), c.h.div_ceil(TILE));
        self.near_tile.clear();
        self.near_tile.resize(across * up, false);
        let mut tiles = vec![false; across * up];
        self.span = None;
        let mut n = 0;
        for q in (0..c.mat.len()).filter(|&q| self.left.get(q) > 0.0) {
            n += 1;
            let (x, y) = ((q % c.w) as i64, (q / c.w) as i64);
            tiles[y as usize / TILE * across + x as usize / TILE] = true;
            for j in y.max(1) - 1..=(y + 1).min(c.h as i64 - 1) {
                let row = j as usize * c.w;
                let from = (x.max(1) - 1) as usize;
                self.near[row + from..=row + (x as usize + 1).min(c.w - 1)].fill(true);
            }
            if there(x - 1, y) && there(x + 1, y) && there(x, y - 1) && there(x, y + 1) {
                continue;
            }
            self.rim.push(q as u32);
            let a = c.lo + V2::new(x as f64, y as f64) * c.cell_mm;
            let b = a + V2::new(c.cell_mm, c.cell_mm);
            let (lo, hi) = self.span.unwrap_or((a, b));
            self.span = Some((
                V2::new(lo.x.min(a.x), lo.y.min(a.y)),
                V2::new(hi.x.max(b.x), hi.y.max(b.y)),
            ));
        }
        self.area_mm2 = n as f64 * c.cell_mm2();
        for n in (0..tiles.len()).filter(|&n| tiles[n]) {
            let (i, j) = (n % across, n / across);
            for j in j.max(1) - 1..=(j + 1).min(up - 1) {
                let row = j * across;
                self.near_tile[row + i.max(1) - 1..=row + (i + 1).min(across - 1)].fill(true);
            }
        }
        // The outermost cells of every row, and of those only the corners that stick out.
        let mut ends: Vec<(usize, usize, usize)> = Vec::new();
        for &q in &self.rim {
            let (x, y) = (q as usize % c.w, q as usize / c.w);
            match ends.last_mut() {
                Some(e) if e.0 == y => (e.1, e.2) = (e.1.min(x), e.2.max(x + 1)),
                _ => ends.push((y, x, x + 1)),
            }
        }
        let at = |x: usize, y: usize| c.lo + V2::new(x as f64, y as f64) * c.cell_mm;
        let row = |e: &(usize, usize, usize)| (at(e.1, e.0), at(e.2, e.0 + 1));
        let hull = hull(&ends.iter().map(row).collect::<Vec<_>>());
        self.hull = Arc::new(hull);
    }

    /// Outward normal of its surface near cell `q`, in its frame: away from what is around it. Zero
    /// deep inside.
    pub(crate) fn normal(&self, q: usize) -> V2 {
        let (x, y) = ((q % self.cells.w) as i64, (q / self.cells.w) as i64);
        let mut g = V2::ZERO;
        for j in -2i64..=2 {
            for i in -2i64..=2 {
                let (a, b) = (x + i, y + j);
                if a >= 0
                    && b >= 0
                    && a < self.cells.w as i64
                    && b < self.cells.h as i64
                    && self.has(b as usize * self.cells.w + a as usize)
                {
                    g = g - V2::new(i as f64, j as f64);
                }
            }
        }
        g.norm()
    }

    /// How far any point of it gets at most in the ragdolls' step that is under way, mm.
    fn way(&self) -> f64 {
        use std::f64::consts::TAU;
        let (a, b) = (self.was, self.motion.place);
        let turn = b.angle - a.angle;
        let turn = turn - TAU * (turn / TAU).round();
        let reach = self.hull.iter().map(|p| p.len()).fold(0.0, f64::max);
        (b.pos - a.pos).len() + turn.abs() * reach
    }

    /// What is left of it weighs, kg.
    pub(crate) fn kg(&self) -> f64 {
        let each = self.cells.kg.iter().zip(self.left.0.iter());
        each.map(|(kg, left)| (kg * left) as f64)
            .sum::<f64>()
            .max(1e-3)
    }

    fn lump(&self) -> Lump {
        let c = &self.cells;
        let kg = |q: usize| self.has(q).then(|| (c.kg[q] * self.left.get(q)) as f64);
        Lump::new(c.w, c.h, c.lo, c.cell_mm, kg)
    }
}

/// The pieces in which the cells hang together that are there, each in order, in the order of their
/// first cells; and the number of its piece, from 1, for every cell.
fn islands(c: &PartCells, there: impl Fn(usize) -> bool) -> (Vec<Vec<usize>>, Vec<u32>) {
    let mut of = vec![0u32; c.mat.len()];
    let mut all: Vec<Vec<usize>> = Vec::new();
    for start in 0..c.mat.len() {
        if of[start] > 0 || !there(start) {
            continue;
        }
        let id = all.len() as u32 + 1;
        of[start] = id;
        let mut piece = vec![start];
        let mut next = 0;
        while let Some(&q) = piece.get(next) {
            next += 1;
            let i = q % c.w;
            let beside = [
                (i > 0).then(|| q - 1),
                (i + 1 < c.w).then_some(q + 1),
                q.checked_sub(c.w),
                Some(q + c.w).filter(|&n| n < c.mat.len()),
            ];
            for n in beside.into_iter().flatten() {
                if of[n] == 0 && there(n) {
                    of[n] = id;
                    piece.push(n);
                }
            }
        }
        piece.sort_unstable();
        all.push(piece);
    }
    (all, of)
}

#[derive(Clone, Debug)]
pub struct Dummy {
    pub spec: DummySpec,
    /// Number of its body in `Bodies::bodies`.
    body: usize,
    /// Its pieces: at first one to each part, then those that have come off.
    pub parts: Vec<Part>,
    /// Hit, so no longer holding its pose.
    pub limp: bool,
    /// It holds a pose again, but pieces it has lost are still falling.
    pub loose: bool,
    /// What can fall lies still.
    pub still: bool,
    pub state: CrewState,
    /// Goes up with every change of condition or wounds.
    pub version: u32,
    still_s: f64,
    falling_s: f64,
    /// Pieces hit since it was last looked at what that means.
    hurt: Vec<usize>,
    /// What was destroyed because there was no room for it, mm^2.
    pub crushed_mm2: f64,
}

/// The corners that stick out, going round, of rows that lie on top of each other: of each its
/// lower left and upper right corner, from the bottom up.
fn hull(rows: &[(V2, V2)]) -> Vec<V2> {
    let mut hull: Vec<V2> = Vec::new();
    let mut go_round = |points: &mut dyn Iterator<Item = V2>| {
        let from = hull.len();
        for p in points {
            while let [.., a, b] = hull[from..]
                && (b - a).cross(p - b) <= 0.0
            {
                hull.pop();
            }
            hull.push(p);
        }
    };
    let right = |(lo, hi): &(V2, V2)| [V2::new(hi.x, lo.y), *hi];
    let left = |(lo, hi): &(V2, V2)| [V2::new(lo.x, hi.y), *lo];
    go_round(&mut rows.iter().flat_map(right));
    go_round(&mut rows.iter().rev().flat_map(left));
    hull
}

/// Something on its way through a dummy: one hit is all it does from going into a part to coming
/// out of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Passage {
    /// Dummy it is in, 1-based; 0 = none.
    pub(crate) dummy: u16,
    /// Part it is in, 1-based, and what it has lost there, J; and how fast it came in.
    pub(crate) part: u8,
    pub(crate) joules: f64,
    pub(crate) speed: f64,
    /// Has been counted as a hit on this dummy.
    pub(crate) counted: bool,
}

impl Passage {
    /// In a part right now?
    pub(crate) fn inside(&self) -> bool {
        self.part > 0
    }
}

/// How much is gone of each cell of a piece, for the display.
#[derive(Clone, Debug, PartialEq)]
pub struct Wear {
    version: u32,
    len: usize,
    packed: Box<[u8]>,
}

impl Wear {
    /// Of each cell, row by row as in `PartCells`: 0 is whole, 255 gone.
    pub fn gone(&self) -> Vec<u8> {
        unpack(&self.packed, self.len, None)
    }

    fn bytes(&self) -> usize {
        size_of::<Wear>() + self.packed.len()
    }
}

/// A piece of a dummy as the display needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceLook {
    /// The part of the body it is a piece of, and the number in `Bodies::bodies` of the body its
    /// cells are from.
    pub of: usize,
    pub body: usize,
    /// Still on the body.
    pub on: bool,
    /// None if it is whole.
    pub wear: Option<Arc<Wear>>,
    /// The corners of what is left of it, going round, in its frame, mm: all of it is between those.
    pub hull: Arc<Vec<V2>>,
}

/// How a dummy looks and fares, apart from where its pieces are: what the display needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub spec: DummySpec,
    pub state: CrewState,
    /// None for the parts that the cut does not have.
    pub conditions: [Option<Condition>; PARTS],
    pub pieces: Vec<PieceLook>,
    /// It holds its pose where it was placed.
    pub holds: bool,
}

impl Look {
    /// Of a dummy nothing has happened to.
    pub fn untouched(def: &CrewDef, spec: DummySpec) -> Self {
        let (body, number) = (def.body(&spec), def.body_index(&spec));
        let piece = |i: usize| PieceLook {
            of: i,
            body: number,
            on: true,
            wear: None,
            hull: Arc::new(body.part(i).map_or(Vec::new(), |p| hull(&p.row_boxes()))),
        };
        Look {
            state: CrewState::Fine,
            conditions: std::array::from_fn(|i| body.part(i).map(|_| Condition::Fine)),
            pieces: (0..PARTS).map(piece).collect(),
            holds: true,
            spec,
        }
    }

    /// Box round its pieces at `places` (or only those that are still `on`).
    pub fn bounds(&self, places: &[Place], on: bool) -> (V2, V2) {
        let pieces = self.pieces.iter().zip(places);
        let pieces = pieces.filter(|(p, _)| p.on || !on);
        bounds(pieces.map(|(p, at)| (&p.hull[..], *at)))
    }

    /// The point a dummy is picked up by: where it was placed, if it still holds its pose there,
    /// or else the lowest level of it, below its middle. Only what is still on it counts.
    pub fn foot(&self, places: &[Place]) -> V2 {
        if self.holds {
            return self.spec.at;
        }
        let (lo, hi) = self.bounds(places, true);
        V2::new(0.5 * (lo.x + hi.x), lo.y)
    }

    /// Its pieces once it is moved with its `foot` to `to`. What has come off stays where it is.
    pub fn moved(&self, places: &[Place], to: V2) -> Vec<Place> {
        let by = to - self.foot(places);
        let shift = |(p, at): (&PieceLook, &Place)| Place {
            pos: if p.on { at.pos + by } else { at.pos },
            angle: at.angle,
        };
        self.pieces.iter().zip(places).map(shift).collect()
    }

    /// What it takes to keep, next to `last`.
    pub(crate) fn bytes(&self, last: Option<&Look>) -> usize {
        let new = |(i, p): (usize, &PieceLook)| {
            let w = p.wear.as_ref()?;
            let same = last.and_then(|l| l.pieces.get(i)?.wear.as_ref());
            (!same.is_some_and(|s| Arc::ptr_eq(s, w))).then(|| w.bytes())
        };
        size_of::<Look>()
            + size_of_val(&self.pieces[..])
            + self
                .pieces
                .iter()
                .enumerate()
                .filter_map(new)
                .sum::<usize>()
    }
}

/// Box round shapes that are at `Place`s.
fn bounds<'a>(shapes: impl Iterator<Item = (&'a [V2], Place)>) -> (V2, V2) {
    let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
    for (corners, at) in shapes {
        for &p in corners {
            let p = at.world(p);
            lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
    }
    (lo, hi)
}

#[derive(Clone, Debug)]
pub struct Crew {
    pub def: Arc<CrewDef>,
    pub dummies: Vec<Dummy>,
    pub(crate) dolls: Ragdolls,
    /// Size of the cells, mm, and the bodies in such cells, as far as they have been needed.
    pub(crate) cell_mm: f64,
    pub(crate) anatomies: Vec<Option<Arc<Anatomy>>>,
    /// Time since the ragdolls were last stepped, s.
    pub(crate) acc: f64,
    /// Pushes to be given at the next step, and to which dummy.
    pub(crate) pushes: Vec<(usize, Push)>,
    /// Somebody or something has been put on the range since it was last looked whether everyone has
    /// room (see `Sim::seat_crew`).
    pub(crate) unseated: bool,
    /// Plate has moved to where some of them are: those pieces have `strayed_mm` without end.
    pub(crate) pressed: bool,
    /// Where everyone's pieces are now.
    pub(crate) stances: Arc<Vec<Stance>>,
}

/// Where one piece is now: its frame, and a box round it.
#[derive(Clone, Debug)]
pub(crate) struct Spot {
    pub n: usize,
    pub pos: V2,
    pub x: V2,
    pub lo: V2,
    pub hi: V2,
}

impl Spot {
    pub fn local(&self, w: V2) -> V2 {
        let v = w - self.pos;
        V2::new(v.dot(self.x), v.dot(self.x.perp()))
    }
    pub fn turn(&self, v: V2) -> V2 {
        self.x * v.x + self.x.perp() * v.y
    }
    pub fn world(&self, p: V2) -> V2 {
        self.pos + self.turn(p)
    }
    /// Does a box come near?
    pub fn near(&self, (lo, hi): (V2, V2)) -> bool {
        lo.x < self.hi.x && hi.x > self.lo.x && lo.y < self.hi.y && hi.y > self.lo.y
    }
}

/// The pieces of one dummy at one moment, and a box round them all.
#[derive(Clone, Debug)]
pub(crate) struct Stance {
    pub spots: Vec<Spot>,
    pub lo: V2,
    pub hi: V2,
}

impl Stance {
    pub fn near(&self, (lo, hi): (V2, V2)) -> bool {
        lo.x < self.hi.x && hi.x > self.lo.x && lo.y < self.hi.y && hi.y > self.lo.y
    }
}

/// Box round a circle, or round a path and what is within `r` of it.
pub(crate) fn around(a: V2, b: V2, r: f64) -> (V2, V2) {
    (
        V2::new(a.x.min(b.x) - r, a.y.min(b.y) - r),
        V2::new(a.x.max(b.x) + r, a.y.max(b.y) + r),
    )
}

impl Dummy {
    fn new(def: &CrewDef, cells: &Anatomy, spec: DummySpec) -> Self {
        let (places, body) = (def.posture(&spec), def.body_index(&spec));
        let none = Arc::new(PartCells::default());
        let piece = |i: usize| {
            let c = cells.parts[i].clone().unwrap_or_else(|| none.clone());
            Part::new(i, body, c, places[i])
        };
        let mut d = Dummy {
            body,
            parts: (0..PARTS).map(piece).collect(),
            spec,
            limp: false,
            loose: false,
            still: false,
            state: CrewState::Fine,
            version: 0,
            still_s: 0.0,
            falling_s: 0.0,
            hurt: Vec::new(),
            crushed_mm2: 0.0,
        };
        for i in 0..PARTS {
            d.parts[i].on = d.body(def).parent(i);
        }
        d
    }

    pub fn body<'a>(&self, def: &'a CrewDef) -> &'a BodyDef {
        &def.bodies.bodies[self.body]
    }

    /// Which pieces are still connected to one that is a `base`.
    fn hangs(&self, base: impl Fn(usize) -> bool) -> Vec<bool> {
        let up = |n: usize| {
            let chain = std::iter::successors(Some(n), |&n| self.parts[n].on);
            chain.take(PARTS).any(&base)
        };
        (0..self.parts.len()).map(up).collect()
    }

    /// Which pieces are still connected to what there is of the torso at heart.
    pub fn connected(&self) -> Vec<bool> {
        self.hangs(|n| n == TORSO)
    }

    /// Which parts the cut has are off the body, or cut through.
    pub fn severed(&self, def: &CrewDef) -> [bool; PARTS] {
        // (A torso in two halves is two bodies: what hangs from one of them is not off.)
        let torso = self.parts[TORSO].cells.area_mm2;
        let on = self.hangs(|n| {
            let p = &self.parts[n];
            p.of == TORSO && (n == TORSO || p.area_mm2 > CUT_SHARE * torso)
        });
        std::array::from_fn(|i| {
            let (p, limb) = (&self.parts[i], i != TORSO && i != PartKind::HEAD);
            let through = p.cut_mm2 > CUT_SHARE * p.cells.area_mm2;
            self.body(def).part(i).is_some() && (!on[i] || p.span.is_none() || (limb && through))
        })
    }

    /// How part `i` is, if the cut has it.
    pub fn condition(&self, def: &CrewDef, i: usize) -> Option<Condition> {
        self.body(def).part(i)?;
        let p = &self.parts[i];
        Some(if self.severed(def)[i] {
            Condition::Severed
        } else if p.broken {
            Condition::Broken
        } else if p.lost.all + p.cut_mm2 > SCRATCH_MM2 {
            Condition::Wounded
        } else {
            Condition::Fine
        })
    }

    /// Can it still do its job? Nobody can with two limbs gone, wherever those came off.
    pub fn overall(&self, def: &CrewDef) -> CrewState {
        use PartKind::*;
        let off = self.severed(def);
        let body = self.body(def);
        let works = |kind, side| {
            let i = BodyPart { kind, side }.index();
            body.part(i).is_some() && !off[i] && !self.parts[i].broken
        };
        let sides = || [Side::Left, Side::Right].into_iter();
        let gone = |side| {
            let ends = [LowerArm, LowerLeg].map(|kind| BodyPart { kind, side }.index());
            ends.into_iter().filter(|&i| off[i]).count()
        };
        let lost: usize = sides().map(gone).sum();
        let limbs = |a, b| sides().filter(|&s| works(a, s) && works(b, s)).count();
        let role = def.role(&self.spec.role);
        let (arms, legs) = role.map_or((0, 0), |r| (r.arms, r.legs));
        if !works(Head, Side::Middle)
            || !works(Torso, Side::Middle)
            || limbs(UpperArm, LowerArm) < arms
            || limbs(UpperLeg, LowerLeg) < legs
            || lost >= 2
        {
            CrewState::Incapacitated
        } else if (0..PARTS).any(|i| self.condition(def, i).is_some_and(|c| c != Condition::Fine)) {
            CrewState::Wounded
        } else {
            CrewState::Fine
        }
    }

    /// Where the joint of piece `n` is on the one it hangs from, mm, and how far it turns, rad.
    fn joint(&self, def: &CrewDef, n: usize) -> Option<(V2, [f64; 2])> {
        let p = &self.parts[n];
        let part = def.bodies.bodies[p.body].part(p.of)?;
        let j = part.joint.as_ref()?;
        Some((part.hinge, [j.min_deg, j.max_deg].map(f64::to_radians)))
    }

    /// By how many cells piece `n` is joined to piece `on`, if only those of `n` count that are
    /// `there`, and of `on` those that are `there_on`.
    fn ties(
        &self,
        (n, there): (usize, &dyn Fn(usize) -> bool),
        (on, there_on): (usize, &dyn Fn(usize) -> bool),
    ) -> usize {
        let (a, b) = (&self.parts[n], &self.parts[on]);
        let (pa, pb) = (a.motion.place, b.motion.place);
        let place = Place {
            pos: pb.local(pa.pos),
            angle: pa.angle - pb.angle,
        };
        b.cells.ties(there_on, (&a.cells, place), there)
    }

    /// Cells of piece `n` are gone: see what still hangs together, in it and with it.
    fn part_ways(&mut self, n: usize) {
        let p = &mut self.parts[n];
        if p.span.is_none() || p.whole_at == Some(p.shape) {
            return;
        }
        if p.surely_whole() {
            let gone = p.gone.len() as f64 * p.cells.cell_mm2();
            if p.area_mm2 - gone >= CRUMB_MM2 {
                p.wear_outline();
                p.whole_at = Some(p.shape);
                for c in 0..self.parts.len() {
                    if c == n || self.parts[c].on == Some(n) {
                        let on = self.parts[c].on;
                        self.parts[c].on = on.and_then(|on| self.best_hold(c, &[on]));
                    }
                }
                return;
            }
        }
        let p = &self.parts[n];
        let cells = p.cells.clone();
        let (all, of) = islands(&cells, |q| p.has(q));
        // What hangs on the joint is what stays this piece, or else the largest.
        let hold = |x: usize| {
            let mine = |q: usize| of[q] == x as u32 + 1;
            let on =
                p.on.map(|on| self.ties((n, &mine), (on, &|q| self.parts[on].has(q))));
            (on.unwrap_or(0), all[x].len())
        };
        let best = (0..all.len()).max_by_key(|&x| (hold(x), std::cmp::Reverse(x)));
        let held = best.map_or(0, |x| hold(x).0);
        let children: Vec<usize> = (0..self.parts.len())
            .filter(|&c| self.parts[c].on == Some(n))
            .collect();
        let mut now: Vec<usize> = vec![n];
        for (x, piece) in all.iter().enumerate() {
            let small = (piece.len() as f64) * cells.cell_mm2() < CRUMB_MM2;
            if small || (Some(x) != best && self.parts.len() >= MOST_PIECES) {
                for &q in piece {
                    self.parts[n].take(q, 1.0);
                }
            } else if Some(x) != best {
                now.push(self.parts.len());
                let p = &mut self.parts[n];
                let mut left = vec![0.0; cells.mat.len()];
                let from = Arc::make_mut(&mut p.left.0);
                for &q in piece {
                    left[q] = std::mem::take(&mut from[q]);
                    p.lost.vital(&cells, q, left[q]);
                }
                p.cut_mm2 += piece.len() as f64 * cells.cell_mm2();
                p.shape += 1;
                p.version += 1;
                let mut off = Part {
                    on: None,
                    left: Cells(Arc::new(left)),
                    lost: Lost::default(),
                    cut_mm2: 0.0,
                    ..p.clone()
                };
                off.measure();
                self.parts.push(off);
                // (Split lengthwise, both halves can still be joined to what it hangs from.)
                if let Some(on) = self.parts[n].on {
                    let new = self.parts.len() - 1;
                    self.parts[new].on = self.best_hold(new, &[on]);
                }
            }
        }
        self.parts[n].measure();
        if held == 0 || self.parts[n].span.is_none() {
            self.parts[n].on = None;
        }
        for c in children {
            self.parts[c].on = self.best_hold(c, &now);
        }
        self.parts[n].whole_at = Some(self.parts[n].shape);
    }

    /// (For tests: does what is kept up to date as cells go agree with looking at all of it?)
    #[doc(hidden)]
    pub fn outline_fits(&self) -> bool {
        self.parts.iter().all(|p| {
            let mut fresh = p.clone();
            fresh.measure();
            let one = p.span.is_none() || islands(&p.cells, |q| p.has(q)).0.len() == 1;
            let area = (fresh.area_mm2 - p.area_mm2).abs() < 1e-3;
            let covers = |a: &[bool], b: &[bool]| a.iter().zip(b).all(|(a, b)| *a || !b);
            let near = covers(&p.near, &fresh.near) && covers(&p.near_tile, &fresh.near_tile);
            one && area && near && p.rim == fresh.rim
        })
    }

    /// The one of the pieces `of` that holds piece `c`, if any does.
    fn best_hold(&self, c: usize, of: &[usize]) -> Option<usize> {
        let own = |q: usize| self.parts[c].has(q);
        let ties = |&on: &usize| self.ties((c, &own), (on, &|q| self.parts[on].has(q)));
        let best = of.iter().map(|on| (ties(on), *on));
        let best = best.max_by_key(|&(n, on)| (n, std::cmp::Reverse(on)));
        best.filter(|b| b.0 > 0).map(|b| b.1)
    }

    /// See what the cells that are gone mean, for how it hangs together and for what it can do.
    /// Returns the parts that have come off, or are cut through (not those that hang from them).
    fn settle(&mut self, def: &CrewDef) -> Vec<usize> {
        let mut hurt = std::mem::take(&mut self.hurt);
        hurt.sort_unstable();
        hurt.dedup();
        if hurt.is_empty() {
            return Vec::new();
        }
        let was = self.severed(def);
        for &n in &hurt {
            self.part_ways(n);
        }
        // (What hangs from it was looked at with it; what it hangs from as well.)
        for &i in hurt.iter().filter(|&&i| i < PARTS) {
            self.judge(def, i);
        }
        self.version += 1;
        self.state = self.overall(def);
        let now = self.severed(def);
        let body = self.body(def);
        let new = |i: usize| now[i] && !was[i];
        let top = |i: &usize| new(*i) && !body.parent(*i).is_some_and(new);
        (0..PARTS).filter(top).collect()
    }

    /// Does part `i` still work, going by what it has lost?
    fn judge(&mut self, def: &CrewDef, i: usize) {
        let Some(part) = self.body(def).part(i) else {
            return;
        };
        let p = &mut self.parts[i];
        let c = &p.cells;
        // (Seen at a slant an organ is smaller.)
        let fails = |(o, lost): (Organ, &f64)| *lost >= def.bodies.fails_mm2(o) * part.squash;
        p.broken |= match part.kind {
            PartKind::Torso | PartKind::Head => {
                let through = p.cut_mm2 > CUT_SHARE * c.area_mm2 || p.span.is_none();
                through || Organ::ALL.into_iter().zip(&p.lost.organs).any(fails)
            }
            _ if p.broken || p.lost.bone <= p.looked => false,
            _ => {
                p.looked = p.lost.bone;
                let (left, bodies) = (&p.left, &def.bodies);
                let apart = c.bone_apart(|q| left.get(q), bodies.crack_mm) - c.apart_mm2;
                let may_lose = 1.0 - bodies.joint_holds;
                apart > bodies.splinter_mm2 || p.lost.bone > may_lose * c.bone_mm2
            }
        };
    }

    /// Destroy the cells of piece `n` that are `within` (asked about places in its frame), as
    /// something passing through would. Returns the parts that came off. For tests and tools.
    pub fn destroy(&mut self, def: &CrewDef, n: usize, within: impl Fn(V2) -> bool) -> Vec<usize> {
        let p = &mut self.parts[n];
        let c = p.cells.clone();
        for q in (0..c.mat.len()).filter(|&q| within(c.center(q))) {
            p.take(q, 1.0);
        }
        self.hurt.push(n);
        self.settle(def)
    }

    /// Take the body for another pose, in which parts of it may be seen otherwise. The wounds go
    /// along: each cell is as whole as what was in the same place of the part. They are drawn
    /// longer or shorter by that, but count for as much as they did: of every organ the same share
    /// is gone as before, so that nobody is better or worse off for sitting down. What has come off
    /// stays as it is.
    fn wear_body(&mut self, def: &CrewDef, b: usize, new: &Anatomy) {
        let on = self.connected();
        let squash = [self.body, b].map(|b| {
            let body = &def.bodies.bodies[b];
            move |i: usize| body.part(i).map_or(1.0, |p| p.squash)
        });
        self.body = b;
        for i in (0..PARTS).filter(|&i| on[i]) {
            let (Some(new), p) = (&new.parts[i], &mut self.parts[i]) else {
                continue;
            };
            p.body = b;
            let old = std::mem::replace(&mut p.cells, new.clone());
            if old == *new {
                continue;
            }
            let part = |a: f64, of: f64, now: f64| if of > 0.0 { a / of * now } else { 0.0 };
            p.lost.organs = (p.lost.organs).map(|a| part(a, squash[0](i), squash[1](i)));
            p.lost.bone = part(p.lost.bone, old.bone_mm2, new.bone_mm2);
            p.cut_mm2 = part(p.cut_mm2, old.area_mm2, new.area_mm2);
            p.looked = p.lost.bone;
            p.version += 1;
            p.shape += 1;
            let fresh = Part::new(i, b, new.clone(), p.motion.place);
            let left = std::mem::replace(&mut p.left, fresh.left);
            if p.lost.all + p.cut_mm2 <= 0.0 {
                p.measure();
                continue;
            }
            // (Each new cell has lost what the old ones under it have, on average.)
            let under = |n: usize, of: usize, all: usize| {
                let scale = all as f32 / of as f32;
                let (a, b) = (n as f32 * scale, (n + 1) as f32 * scale);
                let share = move |k: usize| b.min((k + 1) as f32) - a.max(k as f32);
                (a as usize..all.min(b.ceil() as usize)).map(move |k| (k, share(k).max(0.0)))
            };
            let cells = Arc::make_mut(&mut p.left.0);
            for q in (0..new.mat.len()).filter(|&q| new.mat[q] != AIR) {
                let (mut has, mut all) = (0.0, 0.0);
                for (j, high) in under(q / new.w, new.h, old.h) {
                    for (i, wide) in under(q % new.w, new.w, old.w) {
                        let from = j * old.w + i;
                        if old.mat[from] != AIR {
                            has += high * wide * left.get(from);
                            all += high * wide;
                        }
                    }
                }
                if all > 0.0 {
                    // (A cell is there or it is not.)
                    cells[q] = if has < 0.5 * all {
                        0.0
                    } else {
                        (has / all).min(1.0)
                    };
                }
            }
            // (Scraps that this has cut off do not stay.)
            let (all, _) = islands(&p.cells, |q| p.left.get(q) > 0.0);
            let most = all.iter().map(|x| x.len()).max().unwrap_or(0);
            let keep = all.iter().position(|x| x.len() == most);
            let cells = Arc::make_mut(&mut p.left.0);
            for (x, piece) in all.iter().enumerate() {
                if Some(x) != keep {
                    piece.iter().for_each(|&q| cells[q] = 0.0);
                }
            }
            p.measure();
        }
    }

    pub fn moving(&self) -> bool {
        (self.limp || self.loose) && !self.still
    }

    /// Something has changed about what it lies on or how it is held.
    fn stir(&mut self) {
        self.still = false;
        self.still_s = 0.0;
        self.falling_s = 0.0;
    }

    /// How it looks now; what is still as it was in `last` is shared with that.
    pub fn look(&self, def: &CrewDef, last: Option<&Look>) -> Look {
        let on = self.connected();
        let piece = |(n, p): (usize, &Part)| {
            let wear = || {
                if p.version == 0 {
                    return None;
                }
                if let Some(w) = last.and_then(|l| l.pieces.get(n)?.wear.as_ref())
                    && w.version == p.version
                    && w.len == p.cells.mat.len()
                {
                    return Some(w.clone());
                }
                let gone = |v: &f32| ((1.0 - v) * 255.0).round() as u8;
                let gone: Vec<u8> = p.left.0.iter().map(gone).collect();
                Some(Arc::new(Wear {
                    version: p.version,
                    len: gone.len(),
                    packed: pack_sparse(&gone),
                }))
            };
            PieceLook {
                of: p.of,
                body: p.body,
                on: on[n],
                wear: wear(),
                hull: p.hull.clone(),
            }
        };
        Look {
            spec: self.spec.clone(),
            state: self.state,
            conditions: std::array::from_fn(|i| self.condition(def, i)),
            pieces: self.parts.iter().enumerate().map(piece).collect(),
            holds: !self.limp,
        }
    }
}

impl Crew {
    /// Kinetic energy of the dummies' pieces, J (for the energy ledger).
    pub fn kinetic_energy_j(&self) -> f64 {
        self.dolls.kinetic_energy_j()
    }

    /// For a range `width_mm` wide with cells of `cell_mm`.
    pub fn new(def: &CrewDef, width_mm: f64, cell_mm: f64) -> Self {
        Crew {
            def: Arc::new(def.clone()),
            dummies: Vec::new(),
            dolls: Ragdolls::new(width_mm),
            cell_mm,
            anatomies: vec![None; def.bodies.bodies.len()],
            acc: 0.0,
            pushes: Vec::new(),
            unseated: false,
            pressed: false,
            stances: Default::default(),
        }
    }

    fn anatomy(&mut self, b: usize) -> Arc<Anatomy> {
        let (def, cell) = (&self.def, self.cell_mm);
        let new = || Arc::new(def.bodies.anatomy(b, cell));
        self.anatomies[b].get_or_insert_with(new).clone()
    }

    /// Put a dummy in place of number `k` (or at the end), untouched; or take it away.
    pub fn set(&mut self, k: usize, spec: Option<DummySpec>) {
        self.unseated = true;
        self.pushes.retain(|p| p.0 != k);
        match spec {
            Some(spec) => {
                let cells = self.anatomy(self.def.body_index(&spec));
                let mut d = Dummy::new(&self.def, &cells, spec);
                d.stand_on_its_feet();
                if k < self.dummies.len() {
                    self.dolls.remove(k);
                    self.dummies[k] = d;
                } else {
                    self.dummies.push(d);
                }
            }
            None if k < self.dummies.len() => {
                self.dolls.delete(k);
                self.dummies.remove(k);
                for p in self.pushes.iter_mut().filter(|p| p.0 > k) {
                    p.0 -= 1;
                }
            }
            None => {}
        }
        self.look_round();
    }

    /// Give dummy `k` another role and pose. It keeps its wounds. In a new pose it stands (or
    /// sits) again where it was placed, less the limbs it has lost: those stay where they lie.
    fn change(&mut self, k: usize, role: String, pose: String) {
        let def = self.def.clone();
        let Some(d) = self.dummies.get_mut(k) else {
            return;
        };
        let posed = d.spec.pose != pose;
        (d.spec.role, d.spec.pose) = (role, pose);
        let (was, b) = (d.body, def.body_index(&d.spec));
        if b != was {
            let cells = self.anatomy(b);
            self.dummies[k].wear_body(&def, b, &cells);
        }
        let d = &mut self.dummies[k];
        d.version += 1;
        d.state = d.overall(&def);
        if !posed {
            return;
        }
        let posture = def.posture(&d.spec);
        self.put(k, &posture, false);
        self.dummies[k].stand_on_its_feet();
        self.look_round();
    }

    /// Move dummy `k` with its `foot` to `to`, wounds and all, less the limbs it has lost. One that
    /// was knocked out stays limp, and falls from there.
    fn carry(&mut self, k: usize, to: V2) {
        let def = self.def.clone();
        let places = self.places(k);
        let Some(d) = self.dummies.get_mut(k) else {
            return;
        };
        let new = d.look(&def, None).moved(&places, to);
        d.spec.at = to;
        d.version += 1;
        let limp = d.limp;
        self.put(k, &new, limp);
    }

    /// Put what is left of dummy `k` at `places`, at rest: limp, or holding that.
    fn put(&mut self, k: usize, places: &[Place], limp: bool) {
        let d = &mut self.dummies[k];
        self.pushes.retain(|p| p.0 != k);
        let on = d.connected();
        for n in (0..d.parts.len()).filter(|&n| on[n]) {
            if let Some(&place) = places.get(n) {
                d.parts[n].set_down(place);
            }
        }
        self.unseated = true;
        d.stir();
        d.limp = limp;
        d.loose = !limp && (0..on.len()).any(|n| !on[n] && d.parts[n].span.is_some());
        self.dolls.remove(k);
        self.look_round();
    }

    /// The plates have changed, or may have: what lay still next to one may fall again.
    pub(crate) fn fit_plates(&mut self, g: &Grid) {
        if !self.dummies.iter().any(|d| d.limp || d.loose) {
            return;
        }
        let near = 2.0 * g.cell_mm as f64;
        for (lo, hi) in self.dolls.fit_plates(g) {
            let by = around(lo, hi, near);
            for (d, at) in self.dummies.iter_mut().zip(self.stances.iter()) {
                if d.still && at.near(by) {
                    d.stir();
                }
            }
        }
    }

    /// A cell of plate has moved to `at`. Flesh does not hold it up: what is in its way is
    /// crushed.
    pub(crate) fn press(&mut self, at: V2) {
        let by = around(at, at, self.cell_mm);
        for (d, st) in self.dummies.iter_mut().zip(self.stances.iter()) {
            for s in st.spots.iter().filter(|s| st.near(by) && s.near(by)) {
                d.parts[s.n].strayed_mm = f64::MAX;
                self.pressed = true;
            }
        }
    }

    pub fn moving(&self) -> bool {
        self.dummies.iter().any(|d| d.moving())
    }

    /// Is any piece somewhere else at the end of the ragdolls' step than at its start?
    fn under_way(&self) -> bool {
        let parts = self.dummies.iter().flat_map(|d| &d.parts);
        self.moving() || parts.into_iter().any(|p| p.was != p.motion.place)
    }

    /// Move what is left of dummy `k` by so much.
    pub(crate) fn shift(&mut self, k: usize, by: V2) {
        let d = &mut self.dummies[k];
        d.spec.at = d.spec.at + by;
        let moved = |p: &Part| Place {
            pos: p.motion.place.pos + by,
            ..p.motion.place
        };
        let places: Vec<Place> = d.parts.iter().map(moved).collect();
        let limp = d.limp;
        self.put(k, &places, limp);
    }

    /// Where the pieces of dummy `k` are now.
    pub fn places(&self, k: usize) -> Vec<Place> {
        let pieces = self.dummies.get(k).map_or(&[][..], |d| &d.parts);
        pieces.iter().map(|p| p.place(self.acc)).collect()
    }

    /// Box round all that is left of dummy `k`.
    pub fn bounds(&self, k: usize) -> (V2, V2) {
        (self.stances[k].lo, self.stances[k].hi)
    }

    /// Something has moved: see where everything is now.
    pub(crate) fn look_round(&mut self) {
        self.look_ahead(self.acc);
    }

    /// See where everything is at that time of the ragdolls' step.
    pub(crate) fn look_ahead(&mut self, when: f64) {
        let stance = |d: &Dummy| {
            let spot = |(n, p): (usize, &Part)| {
                p.span?;
                let at = p.place(when);
                let (lo, hi) = bounds(std::iter::once((&p.hull[..], at)));
                Some(Spot {
                    n,
                    pos: at.pos,
                    x: V2::from_angle(at.angle),
                    lo,
                    hi,
                })
            };
            let spots: Vec<Spot> = d.parts.iter().enumerate().filter_map(spot).collect();
            let edge = |f: fn(f64, f64) -> f64, of: fn(&Spot) -> V2, from: f64| {
                let each = || spots.iter().map(of);
                V2::new(
                    each().map(|p| p.x).fold(from, f),
                    each().map(|p| p.y).fold(from, f),
                )
            };
            Stance {
                lo: edge(f64::min, |s| s.lo, f64::MAX),
                hi: edge(f64::max, |s| s.hi, f64::MIN),
                spots,
            }
        };
        self.stances = Arc::new(self.dummies.iter().map(stance).collect());
    }

    /// The cell of a dummy at a point: which dummy, which piece, which cell.
    pub fn at(&self, w: V2) -> Option<(usize, usize, usize)> {
        self.stances.iter().enumerate().find_map(|(k, st)| {
            if !st.near((w, w)) {
                return None;
            }
            st.spots.iter().find_map(|s| {
                let near = s.near((w, w)).then(|| s.local(w))?;
                Some((k, s.n, self.dummies[k].parts[s.n].cell_at(near)?))
            })
        })
    }

    /// Bring the ragdolls in line with what there is.
    fn suit(&mut self, k: usize) {
        let d = &self.dummies[k];
        let on = d.connected();
        let lumps: Vec<_> = d.parts.iter().map(|p| move || p.lump()).collect();
        let wanted = |(n, p): (usize, &Part)| {
            p.span?;
            Some(Wanted {
                motion: p.motion,
                shape: p.shape,
                lump: &lumps[n],
                held: !d.limp && on[n],
                hinge: (p.on.zip(d.joint(&self.def, n))).map(|(on, (at, turn))| (on, at, turn)),
            })
        };
        let wanted: Vec<_> = d.parts.iter().enumerate().map(wanted).collect();
        self.dolls.suit(k, &wanted);
    }

    /// Take the ragdolls one step further, if any of them moves.
    fn tick(&mut self, near: impl FnOnce(&Crew) -> Vec<(u32, usize, Motion, bool, Lump)>) {
        for p in self.dummies.iter_mut().flat_map(|d| &mut d.parts) {
            p.was = p.motion.place;
            p.way_mm = 0.0;
        }
        if !self.moving() {
            return;
        }
        (0..self.dummies.len()).for_each(|k| self.suit(k));
        let near = near(self);
        self.dolls.meet(near);
        for (k, p) in self.pushes.drain(..) {
            self.dolls.push(k, &p);
        }
        self.dolls.step();
        for (k, d) in self.dummies.iter_mut().enumerate() {
            let on = d.connected();
            if !(d.limp || d.loose) {
                if self.dolls.knock(k) >= KNOCK_NS {
                    d.limp = true;
                    d.version += 1;
                    d.stir();
                }
                continue;
            }
            let mut top = 0.0f64;
            for (n, p) in d.parts.iter_mut().enumerate() {
                if let Some(m) = self.dolls.motion(k, n).filter(|_| d.limp || !on[n]) {
                    p.motion = m;
                    p.way_mm = p.way();
                    top = top.max(m.vel.len() + 0.25 * m.spin.abs());
                }
            }
            d.falling_s += STEP_S;
            // (Patience runs out: what still twitches after seconds is no longer falling.)
            d.still_s = if top < STILL_M_S * (1.0 + d.falling_s) {
                d.still_s + STEP_S
            } else {
                0.0
            };
            // (One that lies still is moved again only by a hit or by something that falls on it.)
            let was = d.still;
            d.still = d.still_s >= STILL_S || d.falling_s >= FALL_S || (was && top < 0.5);
            if d.still {
                self.dolls.halt(k);
                for p in &mut d.parts {
                    p.motion.vel = V2::ZERO;
                    p.motion.spin = 0.0;
                }
            } else if was {
                (d.still_s, d.falling_s) = (0.0, 0.0);
            }
        }
    }
}

#[doc(hidden)]
impl Crew {
    /// Push piece `n` of dummy `k` in its middle, N s.
    pub fn pushes_for_tests(&mut self, k: usize, n: usize, push: V2) {
        let p = &self.dummies[k].parts[n];
        let (lo, hi) = p.span.expect("it is there");
        let at = p.motion.place.world((lo + hi) * 0.5);
        let push = Push {
            piece: n,
            at,
            impulse: push,
            speed: f64::MAX,
        };
        self.pushes.push((k, push));
    }
}

impl Part {
    /// Put it at `place`, at rest.
    fn set_down(&mut self, place: Place) {
        self.was = place;
        self.motion = Motion {
            place,
            ..Default::default()
        };
    }
}

impl Dummy {
    /// Its cells may reach a little lower than its drawing: raise it by that.
    fn stand_on_its_feet(&mut self) {
        let on = self.connected();
        let mut low = f64::MAX;
        for p in self.parts.iter().zip(&on).filter(|p| *p.1).map(|p| p.0) {
            let half = 0.5 * p.cells.cell_mm;
            for &q in &p.rim {
                let c = p.cells.center(q as usize);
                for (x, y) in [(-half, -half), (half, -half), (-half, half), (half, half)] {
                    low = low.min(p.motion.place.world(c + V2::new(x, y)).y);
                }
            }
        }
        let by = (self.spec.at.y - low).max(0.0);
        if low == f64::MAX || by == 0.0 {
            return;
        }
        for (p, _) in self.parts.iter_mut().zip(&on).filter(|p| *p.1) {
            let at = p.motion.place;
            p.set_down(Place {
                pos: at.pos + V2::new(0.0, by),
                ..at
            });
        }
    }
}

impl Sim {
    /// Place, replace or (with none) take away dummy `k`; see `set_plate`.
    pub fn set_dummy(&mut self, k: usize, spec: Option<DummySpec>) {
        let gone = k as u16 + 1;
        let shift = spec.is_none() && k < self.crew.dummies.len();
        self.crew.set(k, spec);
        // What the last shot did was done to who was there before.
        self.report.crew.retain(|r| r.dummy != gone);
        for r in self
            .report
            .crew
            .iter_mut()
            .filter(|r| shift && r.dummy > gone)
        {
            r.dummy -= 1;
        }
        let fix = |p: &mut Passage| {
            if p.dummy == gone {
                *p = Passage::default();
            } else if shift && p.dummy > gone {
                p.dummy -= 1;
            }
        };
        self.passages().for_each(fix);
    }

    /// Give dummy `k` another role and pose; unlike `set_dummy` this heals nothing.
    pub fn change_dummy(&mut self, k: usize, role: String, pose: String) {
        let Some(d) = self.crew.dummies.get(k) else {
            return;
        };
        let (was, posed) = (d.state, d.spec.pose != pose);
        self.crew.change(k, role, pose);
        let (state, dummy) = (self.crew.dummies[k].state, k as u16 + 1);
        if state != was {
            let at = self.crew.places(k)[TORSO].pos;
            self.emit(at, EventKind::CrewState { dummy, state });
        }
        if let Some(r) = self.report.crew.iter_mut().find(|r| r.dummy == dummy) {
            r.state = state;
        }
        if posed {
            self.end_passages(dummy);
            // (In another pose other cells of a damaged joint lie against each other, or none.)
            self.check_joints(k);
        }
    }

    /// Move dummy `k` to `to` (where its setup would have it), wounds and all.
    pub fn move_dummy(&mut self, k: usize, to: V2) {
        self.crew.carry(k, to);
        self.end_passages(k as u16 + 1);
    }

    /// Nothing is inside `dummy` any more.
    fn end_passages(&mut self, dummy: u16) {
        let out = |p: &mut Passage| {
            if p.dummy == dummy {
                *p = Passage::default();
            }
        };
        self.passages().for_each(out);
    }

    fn passages(&mut self) -> impl Iterator<Item = &mut Passage> {
        let debris = self.debris.iter_mut().map(|d| &mut d.passage);
        debris.chain(self.bodies.iter_mut().map(|b| &mut b.passage))
    }

    /// Dummy `k` no longer holds its pose.
    pub(crate) fn let_go(&mut self, k: usize) {
        let d = &mut self.crew.dummies[k];
        if !d.limp {
            (d.limp, d.loose) = (true, false);
            d.version += 1;
        }
        d.stir();
    }

    /// Something has hurt piece `n` of dummy `k`.
    pub(crate) fn hurt(&mut self, k: usize, n: usize) {
        self.crew.dummies[k].hurt.push(n);
    }

    /// The hits of this step are over: those that were hit go limp, come apart where they are cut
    /// through, and may be out of action.
    pub(crate) fn after_hits(&mut self) {
        let def = self.crew.def.clone();
        let mut any = false;
        for k in 0..self.crew.dummies.len() {
            let mut hurt = self.crew.dummies[k].hurt.clone();
            if hurt.is_empty() {
                continue;
            }
            any = true;
            // (What has come off it can be hit without that moving the rest.)
            let on = self.crew.dummies[k].connected();
            if hurt.iter().any(|&n| on[n]) {
                self.let_go(k);
            }
            let d = &mut self.crew.dummies[k];
            d.stir();
            let was = d.state;
            let off = d.settle(&def);
            let (state, dummy) = (d.state, k as u16 + 1);
            let places = self.crew.places(k);
            for i in off {
                let part = BodyPart::ALL[i];
                self.emit(places[i].pos, EventKind::CrewSevered { dummy, part });
            }
            if state != was {
                self.emit(places[TORSO].pos, EventKind::CrewState { dummy, state });
            }
            // The report lists what this shot hit; conditions are those now.
            let d = &self.crew.dummies[k];
            hurt.iter_mut().for_each(|n| *n = d.parts[*n].of);
            let r = self.report.crew_result(dummy);
            r.state = state;
            for (i, part) in BodyPart::ALL.into_iter().enumerate() {
                if hurt.contains(&i) && r.parts.iter().all(|p| p.0 != part) {
                    r.parts.push((part, Condition::Fine));
                }
            }
            r.parts.sort_by_key(|p| p.0.index());
            for (p, c) in &mut r.parts {
                *c = d.condition(&def, p.index()).unwrap_or(*c);
            }
        }
        if any {
            self.crew.look_round();
        }
    }

    /// Move the limp dummies on.
    pub(crate) fn step_crew(&mut self, dt: f64) {
        // Where a plate has bulged into somebody who holds their pose.
        if std::mem::take(&mut self.crew.pressed) {
            self.crush_all(f64::MAX, false);
        }
        if !self.crew.dummies.iter().any(|d| d.limp || d.loose) {
            self.crew.acc = 0.0;
            self.crew.pushes.clear();
            return;
        }
        self.crew.acc += dt;
        let moving = self.crew.under_way();
        let mut ticks = 0;
        while self.crew.acc >= STEP_S {
            ticks += 1;
            self.crew.acc -= STEP_S;
            self.crew.fit_plates(&self.grid);
            let (bodies, cell) = (&self.bodies, self.cell_mm);
            self.crew
                .tick(|crew| crate::flesh::bodies_near(crew, bodies, cell));
            for (id, v, spin) in self.crew.dolls.pushed() {
                if let Some(b) = self.bodies.iter_mut().find(|b| b.id == id) {
                    (b.vel, b.omega, b.touching) = (b.vel + v, b.omega + spin, true);
                }
            }
            self.hold_on();
        }
        if !moving && !self.crew.under_way() {
            return;
        }
        if ticks > 0 {
            // Is there room for all of them where they are going?
            let pieces = self.crew.dummies.iter_mut().flat_map(|d| &mut d.parts);
            pieces.for_each(|p| p.strayed_mm += p.way_mm);
            self.crush_all(0.05 * self.cell_mm, true);
        }
        self.crew.look_round();
        self.make_room_for_crew();
        // (In between, only what is fast gets far enough to get into anything.)
        let pieces = self.crew.dummies.iter_mut().flat_map(|d| &mut d.parts);
        for p in pieces.filter(|p| p.way_mm > self.cell_mm) {
            p.strayed_mm += p.way_mm * dt / STEP_S;
        }
        self.crush_all(0.1 * self.cell_mm, false);
    }

    /// A damaged joint may turn until nothing holds it any more.
    fn hold_on(&mut self) {
        for k in 0..self.crew.dummies.len() {
            if self.crew.dummies[k].moving() {
                self.check_joints(k);
            }
        }
    }

    fn check_joints(&mut self, k: usize) {
        let d = &mut self.crew.dummies[k];
        for n in 0..d.parts.len() {
            let Some(on) = d.parts[n].on else { continue };
            let hurt = d.parts[n].version > 0 || d.parts[on].version > 0;
            if hurt && d.best_hold(n, &[on]).is_none() {
                d.parts[n].whole_at = None;
                d.hurt.push(n);
            }
        }
        if !self.crew.dummies[k].hurt.is_empty() {
            self.after_hits();
        }
    }

    /// The largest step that shows limp dummies falling smoothly, s.
    pub(crate) fn crew_dt(&self) -> f64 {
        if self.crew.moving() { 2e-3 } else { f64::MAX }
    }
}

impl ShotReport {
    /// What the shot did to this dummy (nothing yet, if it is asked for the first time).
    pub(crate) fn crew_result(&mut self, dummy: u16) -> &mut CrewResult {
        let at = self.crew.partition_point(|r| r.dummy < dummy);
        if self.crew.get(at).is_none_or(|r| r.dummy != dummy) {
            let new = CrewResult {
                dummy,
                hits: 0,
                energy_j: 0.0,
                parts: Vec::new(),
                state: CrewState::Fine,
            };
            self.crew.insert(at, new);
        }
        &mut self.crew[at]
    }
}
