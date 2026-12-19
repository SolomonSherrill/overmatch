//! Terrain: ground heaped up on the range or in front of a tank (a berm of soil, a slab of rock),
//! sandbags, and how loose ground moves.
//!
//! Soil and sand are grains (`data::Granular`). Each pass, from the bottom row up:
//! - a grain with nothing under it falls a cell (packed ground that is undercut too, and it
//!   comes down loose);
//! - a loose grain that has a hole beside and below it slides into it (a 2:1 drop or more);
//! - a loose grain on top of a slope that drops more than tan(repose) x `CREEP` cells within
//!   `CREEP` cells to one side moves a cell that way. That makes heaps keep about their angle of
//!   repose: the rule goes by cells, but a slope is a ratio, so heaps come out the same at every
//!   cell size.
//!
//! "Loose" is a grain whose integrity is below `LOOSE_BELOW`: what fell, was spilled or thrown up
//! (rubble lies at half). Ground as it is laid down is packed and keeps its shape. A hit that
//! crushes grains beside a nose, or presses them past `Granular::packs_mpa`, packs them again.
//!
//! Only chunks where something changed take part (`Grid::grains`), a pass at a time as often as
//! the fastest grains fall a cell. Grains never move into a body, a dummy or each other's way,
//! and moving does not start stress waves. None of this runs on a range without grains, so it
//! changes nothing there.

use crate::data::{AIR, GameData, MatId};
use crate::geom::{Shape, V2};
use crate::grid::{AMBIENT_K, CHUNK};
use crate::sim::Sim;
use crate::tank::owner;
use serde::{Deserialize, Serialize};

/// How far to the side a loose grain looks for a slope steeper than its angle of repose, cells.
pub const CREEP: u8 = 8;

/// How fast crushed brittle material is looked at for coming loose, as if it fell at this many m/s.
const CRUMBLED_FALL_M_S: f64 = 3.0;

/// A grain with less integrity than this lies loose.
pub const LOOSE_BELOW: f32 = 0.75;

/// The material of a sandbag's cloth: part of the bags, never offered as ground of its own.
pub const CLOTH: &str = "burlap";

/// The materials of a hedgerow bank besides its soil: part of the bank, never offered alone.
pub const ROOTS: &str = "roots";
pub const BRUSH: &str = "brush";
/// Terrain materials that are only ever part of something else, never offered as ground alone.
pub const PART_ONLY: [&str; 3] = [CLOTH, ROOTS, BRUSH];
/// How deep the roots of a hedgerow reach into its bank at most, mm.
pub const ROOTS_MM: f64 = 700.0;

/// Size of one sandbag in the picture, mm: filled, lying flat, seen from its end or its side.
pub const BAG_MM: (f64, f64) = (450.0, 150.0);
/// Its cloth, mm. (Thicker than it is, so that it is a cell at least; the material is weaker
/// to make up for it.)
pub const CLOTH_MM: f64 = 4.0;

/// A piece of terrain, by where it is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Terrain {
    /// Any outline of one material, as packed as it comes: a berm of soil, a heap of sand, a slab
    /// of rock.
    Berm { material: String, points: Vec<V2> },
    /// Sandbags laid like bricks from `at` (the lower left corner): `across` bags in the bottom
    /// row, one fewer in each row above, each set half a bag in.
    Sandbags { at: V2, across: u32, high: u32 },
    /// A hedgerow as in Normandy: a bank of packed soil (the outline) held together by roots in
    /// its upper part, with brush up to `brush_mm` high along its top. The roots and the brush
    /// come from the outline, the same every time.
    Hedgerow { points: Vec<V2>, brush_mm: f64 },
}

/// A number from 0 to 1 for `n` (splitmix64): the same every time.
fn hashed(n: u64) -> f64 {
    let mut z = n.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    (z >> 11) as f64 / (1u64 << 53) as f64
}

/// Parts a piece of terrain can have: owner numbers go by piece (see `owner`).
pub const MAX_SOLIDS: usize = owner::PER_TERRAIN as usize;

impl Terrain {
    /// A berm of soil with a flat top, from `x0` to `x1` along the ground, `high` mm high and
    /// `top` mm wide on top, in the middle.
    pub fn berm(material: &str, x0: f64, x1: f64, high: f64, top: f64) -> Terrain {
        let mid = 0.5 * (x0 + x1);
        let half = 0.5 * top.min(x1 - x0);
        Terrain::Berm {
            material: material.into(),
            points: vec![
                V2::new(x0, 0.0),
                V2::new(x1, 0.0),
                V2::new(mid + half, high),
                V2::new(mid - half, high),
            ],
        }
    }

    /// The edges of a hedgerow's bank that face up (its top), each from one end to the other, and
    /// how high the bank is.
    fn tops(&self) -> (Vec<(V2, V2)>, f64) {
        let Terrain::Hedgerow { points, .. } = self else {
            return (Vec::new(), 0.0);
        };
        let n = points.len();
        let area: f64 = (0..n)
            .map(|i| points[i].cross(points[(i + 1) % n]))
            .sum::<f64>();
        let ccw = if area >= 0.0 { 1.0 } else { -1.0 };
        let mut tops = Vec::new();
        for i in 0..n {
            let (a, b) = (points[i], points[(i + 1) % n]);
            let d = b - a;
            // Outward: to the right of the way round a counter-clockwise outline.
            let out = V2::new(d.y, -d.x) * ccw;
            if d.len() > 1.0 && out.y > 0.7 * out.len() {
                tops.push((a, b));
            }
        }
        let lo = points.iter().fold(f64::INFINITY, |m, p| m.min(p.y));
        let hi = points.iter().fold(f64::NEG_INFINITY, |m, p| m.max(p.y));
        (tops, hi - lo)
    }

    /// A hedgerow's roots: strands from its top down into the bank, some with a branch.
    fn roots(&self) -> Vec<Shape> {
        let (tops, high) = self.tops();
        let deep = ROOTS_MM.min(0.6 * high);
        let bank = match self {
            Terrain::Hedgerow { points, .. } => Shape::Polygon {
                points: points.clone(),
            },
            _ => return Vec::new(),
        };
        let strand = |from: V2, deg: f64, len: f64, wide: f64| {
            let dir = V2::new(deg.to_radians().sin(), -deg.to_radians().cos());
            let side = V2::new(-dir.y, dir.x);
            let to = from + dir * len;
            let points = vec![
                from - side * (0.5 * wide),
                from + side * (0.5 * wide),
                to + side * (0.15 * wide),
                to - side * (0.15 * wide),
            ];
            (to, Shape::Polygon { points })
        };
        let mut out = Vec::new();
        for (e, (a, b)) in tops.iter().enumerate() {
            let len = (*b - *a).len();
            let n = (len / 150.0).floor().max(1.0) as usize;
            for i in 0..n {
                let h = |k: u64| hashed(((e as u64) << 40) ^ ((i as u64) << 8) ^ k);
                let t = (i as f64 + 0.5 + 0.6 * (h(1) - 0.5)) / n as f64;
                let deg = 70.0 * (h(2) - 0.5);
                let long = deep * (0.35 + 0.65 * h(3));
                let wide = 12.0 + 18.0 * h(4);
                // (A little under the top, so that no corner of a slanted strand sticks out.)
                let from = *a + (*b - *a) * t - V2::new(0.0, 0.5 * wide);
                let (to, s) = strand(from, deg, long, wide);
                if !bank.contains(to) {
                    continue;
                }
                out.push(s);
                if h(5) < 0.5 {
                    let mid = from + (to - from) * (0.3 + 0.3 * h(6));
                    let turn = if deg > 0.0 { -1.0 } else { 1.0 };
                    let (end, s) = strand(
                        mid,
                        deg + turn * (30.0 + 30.0 * h(7)),
                        0.5 * long,
                        0.6 * wide,
                    );
                    if bank.contains(end) {
                        out.push(s);
                    }
                }
            }
        }
        out
    }

    /// A hedgerow's brush along its top: one jagged outline per top edge.
    fn brush(&self) -> Vec<Vec<V2>> {
        let Terrain::Hedgerow { brush_mm, .. } = self else {
            return Vec::new();
        };
        if *brush_mm <= 0.0 {
            return Vec::new();
        }
        let (tops, _) = self.tops();
        let mut out = Vec::new();
        for (e, (a, b)) in tops.iter().enumerate() {
            let d = *b - *a;
            let len = d.len();
            let up = V2::new(-d.y, d.x) * (1.0 / len);
            let up = if up.y < 0.0 { up * -1.0 } else { up };
            let n = (len / 90.0).floor().max(2.0) as usize;
            let mut points = vec![*a];
            for i in 0..=n {
                let h = hashed(((e as u64) << 40) ^ ((i as u64) << 8) ^ 0xB5);
                // Taller and lower in turn, for twigs; lower at the ends.
                let tall = if i % 2 == 0 {
                    0.6 + 0.4 * h
                } else {
                    0.25 + 0.3 * h
                };
                let ends = (i.min(n - i) as f64 / 2.0).min(1.0);
                let at = *a + d * (i as f64 / n as f64);
                points.push(at + up * (brush_mm * tall * (0.4 + 0.6 * ends)));
            }
            points.push(*b);
            out.push(points);
        }
        out
    }

    /// Every bag, by its outline.
    fn bags(&self) -> Vec<Vec<V2>> {
        let Terrain::Sandbags { at, across, high } = self else {
            return Vec::new();
        };
        let (w, h) = BAG_MM;
        let c = 0.25 * h;
        let mut out = Vec::new();
        for row in 0..*high {
            let n = across.saturating_sub(row);
            for b in 0..n {
                let x = at.x + (b as f64 + 0.5 * row as f64) * w;
                let y = at.y + row as f64 * h;
                out.push(vec![
                    V2::new(x + c, y),
                    V2::new(x + w - c, y),
                    V2::new(x + w, y + c),
                    V2::new(x + w, y + h - c),
                    V2::new(x + w - c, y + h),
                    V2::new(x + c, y + h),
                    V2::new(x, y + h - c),
                    V2::new(x, y + c),
                ]);
            }
        }
        out
    }

    /// Its parts by their outlines: one for a berm, one for each bag.
    pub fn outlines(&self) -> Vec<Shape> {
        match self {
            Terrain::Berm { points, .. } => vec![Shape::Polygon {
                points: points.clone(),
            }],
            Terrain::Sandbags { .. } => {
                let bags = self.bags().into_iter();
                bags.map(|points| Shape::Polygon { points }).collect()
            }
            Terrain::Hedgerow { points, .. } => {
                let brush = self
                    .brush()
                    .into_iter()
                    .map(|points| Shape::Polygon { points });
                std::iter::once(Shape::Polygon {
                    points: points.clone(),
                })
                .chain(brush)
                .collect()
            }
        }
    }

    /// Its shapes with the material of each and the part each is of, in the order they go onto the
    /// grid. What the data does not know is left out.
    pub fn solids(&self, data: &GameData) -> Vec<(Shape, MatId, usize)> {
        match self {
            Terrain::Berm { material, .. } => data
                .material_id(material)
                .map(|m| self.outlines().into_iter().map(|s| (s, m, 0)).collect())
                .unwrap_or_default(),
            Terrain::Sandbags { .. } => {
                let (Some(cloth), Some(sand)) = (data.material_id(CLOTH), data.material_id("sand"))
                else {
                    return Vec::new();
                };
                let mut out = Vec::new();
                for (n, bag) in self.bags().into_iter().enumerate() {
                    // The cloth as a strip along each side (a cell that is all cloth stays cloth,
                    // whatever is put on it), then the sand inside.
                    for (a, b) in bag.iter().zip(bag.iter().cycle().skip(1)) {
                        let into = crate::tank::into(*b, *a);
                        let side = vec![*a, *b, *b + into * CLOTH_MM, *a + into * CLOTH_MM];
                        out.push((Shape::Polygon { points: side }, cloth, n));
                    }
                    let mid = bag.iter().fold(V2::ZERO, |s, &p| s + p) * (1.0 / bag.len() as f64);
                    let (w, h) = BAG_MM;
                    let inset = |p: V2| {
                        let d = p - mid;
                        let sx = 1.0 - 2.0 * CLOTH_MM / w;
                        let sy = 1.0 - 2.0 * CLOTH_MM / h;
                        mid + V2::new(d.x * sx, d.y * sy)
                    };
                    let inner = bag.iter().map(|&p| inset(p)).collect();
                    out.push((Shape::Polygon { points: inner }, sand, n));
                }
                out
            }
            Terrain::Hedgerow { points, .. } => {
                let ids = (
                    data.material_id("soil"),
                    data.material_id(ROOTS),
                    data.material_id(BRUSH),
                );
                let (Some(soil), Some(roots), Some(brush)) = ids else {
                    return Vec::new();
                };
                // The roots first: a cell that is all root stays root when the soil is put
                // round it.
                let mut out: Vec<(Shape, MatId, usize)> =
                    self.roots().into_iter().map(|s| (s, roots, 0)).collect();
                for points in self.brush() {
                    out.push((Shape::Polygon { points }, brush, 0));
                }
                let bank = Shape::Polygon {
                    points: points.clone(),
                };
                out.push((bank, soil, 0));
                out
            }
        }
    }

    /// Moved by `by`.
    pub fn shifted(&self, by: V2) -> Terrain {
        match self {
            Terrain::Berm { material, points } => Terrain::Berm {
                material: material.clone(),
                points: points.iter().map(|&p| p + by).collect(),
            },
            Terrain::Sandbags { at, across, high } => Terrain::Sandbags {
                at: *at + by,
                across: *across,
                high: *high,
            },
            Terrain::Hedgerow { points, brush_mm } => Terrain::Hedgerow {
                points: points.iter().map(|&p| p + by).collect(),
                brush_mm: *brush_mm,
            },
        }
    }

    /// Box round it.
    pub fn bounds(&self) -> Option<(V2, V2)> {
        let points: Vec<V2> = match self {
            Terrain::Berm { points, .. } => points.clone(),
            Terrain::Sandbags { .. } => self.bags().concat(),
            Terrain::Hedgerow { points, .. } => points
                .iter()
                .copied()
                .chain(self.brush().concat())
                .collect(),
        };
        points.iter().fold(None, |b, &p| {
            let (lo, hi) = b.unwrap_or((p, p));
            Some((
                V2::new(lo.x.min(p.x), lo.y.min(p.y)),
                V2::new(hi.x.max(p.x), hi.y.max(p.y)),
            ))
        })
    }

    pub fn contains(&self, p: V2) -> bool {
        match self {
            Terrain::Berm { points, .. } => Shape::Polygon {
                points: points.clone(),
            }
            .contains(p),
            Terrain::Sandbags { .. } => self
                .bags()
                .into_iter()
                .any(|points| Shape::Polygon { points }.contains(p)),
            Terrain::Hedgerow { .. } => self.outlines().iter().any(|s| s.contains(p)),
        }
    }

    /// The material it is shown and named by.
    pub fn material(&self) -> &str {
        match self {
            Terrain::Berm { material, .. } => material,
            Terrain::Sandbags { .. } => "sand",
            Terrain::Hedgerow { .. } => "soil",
        }
    }

    pub fn validate(&self, data: &GameData) -> Result<(), String> {
        match self {
            Terrain::Berm { material, points } => {
                if data.material_id(material).is_none() {
                    return Err(format!("unknown material {material}"));
                }
                if points.len() < 3 {
                    return Err("a berm needs three corners at least".into());
                }
            }
            Terrain::Hedgerow { points, brush_mm } => {
                for m in ["soil", ROOTS, BRUSH] {
                    if data.material_id(m).is_none() {
                        return Err(format!("unknown material {m}"));
                    }
                }
                if points.len() < 3 {
                    return Err("a hedgerow bank needs three corners at least".into());
                }
                if !brush_mm.is_finite() || *brush_mm < 0.0 {
                    return Err("a hedgerow's brush cannot be lower than its bank".into());
                }
                if self.tops().0.is_empty() {
                    return Err("a hedgerow bank needs a top".into());
                }
            }
            Terrain::Sandbags { across, high, .. } => {
                if *across == 0 || *high == 0 {
                    return Err("sandbags: there are none".into());
                }
                if self.bags().len() > MAX_SOLIDS {
                    return Err(format!("sandbags: {MAX_SOLIDS} bags at most"));
                }
            }
        }
        Ok(())
    }
}

/// How a granular material moves: `MatProps::grain`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GrainRule {
    /// Integrity it lies at once it has fallen.
    pub loose: f32,
    /// Pressure that packs it, MPa.
    pub packs_mpa: f32,
    /// A drop of this many cells within `CREEP` cells to one side moves a loose grain on top that
    /// way; 0 if a heap of it stands at 45 degrees or more anyway (one cell per cell).
    pub creep: u8,
    /// How fast it falls, m/s.
    pub fall_m_s: f32,
    /// Gap packed grains still bridge, mm.
    pub span_mm: f32,
}

impl GrainRule {
    pub fn of(g: &crate::data::Granular) -> GrainRule {
        let tan = g.repose_deg.to_radians().tan().max(0.05);
        let creep = if tan >= 1.0 {
            0
        } else {
            (tan * CREEP as f32).round() as u8 + 1
        };
        GrainRule {
            loose: g.loose,
            packs_mpa: g.packs_mpa,
            creep,
            fall_m_s: g.fall_m_s,
            span_mm: g.span_mm,
        }
    }
}

/// Where the grains are in their passes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Grains {
    /// Time since the last pass, s.
    pub acc: f64,
    /// Passes so far.
    pub pass: u64,
    /// Grains moved so far.
    pub moved: u64,
    /// Crushed brittle cells, boxed in so far, when each was crushed (s), and whether it is debris
    /// that settled there (crushed, whatever its integrity says): each comes loose as grains of what
    /// it crumbles to (`MaterialDef::crumbles_to`) once open air lies beside it
    /// (`Sim::crumble_rubble`).
    pub rubble: std::collections::BTreeMap<usize, (f64, bool)>,
    /// Time since rubble was last looked at, s.
    pub crumble_acc: f64,
}

impl Grains {
    /// Nothing has happened to any grain: a range without them.
    pub fn is_none(&self) -> bool {
        *self == Grains::default()
    }
}

impl Sim {
    /// Is there anything that can fall as grains?
    pub(crate) fn grains_here(&self) -> bool {
        self.grain_mats.iter().any(|&m| self.grid.has(m))
    }

    /// Time between passes, s: the fastest grains fall a cell per pass.
    fn grain_every(&self) -> f64 {
        self.cell_mm * 1e-3 / self.fastest_grains() as f64
    }

    /// Speed of the fastest grains there are, m/s.
    fn fastest_grains(&self) -> f32 {
        let here = self.grain_mats.iter().filter(|&&m| self.grid.has(m));
        let fastest = here.map(|&m| self.props[m as usize].grain.map_or(0.0, |g| g.fall_m_s));
        fastest.fold(0.0f32, f32::max).max(0.1)
    }

    /// Is any grain on the move (or may it be)?
    pub(crate) fn grains_moving(&self) -> bool {
        self.grid.grains.any() && self.grains_here()
    }

    /// Longest step while grains move, s.
    pub(crate) fn grain_dt(&self) -> f64 {
        if self.grains_moving() {
            self.grain_every()
        } else {
            f64::MAX
        }
    }

    /// Let grains fall and slide for `dt`.
    pub(crate) fn step_grains(&mut self, dt: f64) {
        if !self.grains.rubble.is_empty() || self.crumbly_here() {
            // (As often as what it crumbles to falls a cell.)
            self.grains.crumble_acc += dt;
            if self.grains.crumble_acc >= self.cell_mm * 1e-3 / CRUMBLED_FALL_M_S {
                self.grains.crumble_acc = 0.0;
                self.crumble_rubble();
            }
        }
        if !self.grains_here() {
            return;
        }
        self.grains.acc += dt;
        let every = self.grain_every();
        let mut n = 0;
        while self.grains.acc >= every && n < 8 {
            self.grains.acc -= every;
            n += 1;
            self.grain_pass();
        }
        if self.grains.acc >= every {
            // (Behind: what is left waits for the next step.)
            self.grains.acc = every;
        }
    }

    /// Is there brittle material that can crumble?
    fn crumbly_here(&self) -> bool {
        let crumbly = |m: usize| self.props[m].crumbles != AIR;
        (1..self.props.len()).any(|m| crumbly(m) && self.grid.has(m as MatId))
    }

    /// Note a crushed brittle cell, if it can come loose.
    pub(crate) fn crushed(&mut self, k: usize) {
        let m = self.grid.mat[k];
        if m != AIR && self.props[m as usize].crumbles != AIR {
            self.grains.rubble.entry(k).or_insert((self.time, false));
        }
    }

    /// Note brittle debris that has settled in cell `k`: crushed already, it comes loose as the rest
    /// does.
    pub(crate) fn settled_crushed(&mut self, k: usize) {
        self.grains.rubble.insert(k, (self.time, true));
    }

    /// Crushed brittle material resists only while it is boxed in. Each cell of it with open air
    /// beside it (air no body fills), and that nothing presses harder than it takes to pack it,
    /// becomes loose grains of what it crumbles to: as heavy, as warm, as much of the cell. Grains
    /// fall and pour from there (`grain_pass`), and the layer behind them is next. (Not before it
    /// could have fallen a cell since it was crushed: grains pour in milliseconds, a shot is
    /// through in a fraction of one.)
    fn crumble_rubble(&mut self) {
        // Crushed cells where anything has just happened (waves still running, grains moving):
        // however they were crushed, by the nose, by cracks, by fragments or by a blast.
        let g = &self.grid;
        let near: Vec<usize> = g.chunk_active.iter().chain(g.grains.iter()).collect();
        let cw = g.chunks_w;
        for c in near {
            let (x0, y0) = ((c % cw) * CHUNK, (c / cw) * CHUNK);
            for j in y0.max(1)..(y0 + CHUNK).min(self.grid.h - 1) {
                for i in x0.max(1)..(x0 + CHUNK).min(self.grid.w - 1) {
                    let k = self.grid.idx(i, j);
                    if self.grid.integ[k] <= crate::sim::RUBBLE_INTEG + 0.05 {
                        self.crushed(k);
                    }
                }
            }
        }
        let mut loose = Vec::new();
        let settled = self.cell_mm * 1e-3 / CRUMBLED_FALL_M_S;
        let all: Vec<(usize, (f64, bool))> =
            self.grains.rubble.iter().map(|(&k, &t)| (k, t)).collect();
        for (k, (since, settled_here)) in all {
            let m = self.grid.mat[k];
            let to = if m == AIR {
                AIR
            } else {
                self.props[m as usize].crumbles
            };
            if to == AIR || !settled_here && self.grid.integ[k] > crate::sim::RUBBLE_INTEG + 0.05 {
                self.grains.rubble.remove(&k);
                continue;
            }
            let (i, j) = self.grid.ij(k);
            let (i, j) = (i as isize, j as isize);
            let open = [(i - 1, j), (i + 1, j), (i, j - 1), (i, j + 1)]
                .into_iter()
                .any(|(a, b)| self.open_for_grain(a, b));
            let Some(rule) = self.props[to as usize].grain else {
                continue;
            };
            if open && self.grid.p[k].abs() <= rule.packs_mpa && self.time - since >= settled {
                loose.push((k, to, rule.loose));
            }
        }
        for (k, to, integ) in loose {
            self.grains.rubble.remove(&k);
            let (i, j) = self.grid.ij(k);
            self.grid.set_mat(k, to);
            self.grid.integ.put(k, integ);
            self.grid.touch(i, j);
            self.wake_grains(i, j);
        }
    }

    /// Can a grain go into cell (i, j)?
    fn open_for_grain(&self, i: isize, j: isize) -> bool {
        let g = &self.grid;
        if i < 1 || j < 1 || i as usize + 1 >= g.w || j as usize + 1 >= g.h {
            return false;
        }
        let (i, j) = (i as usize, j as usize);
        g.mat[g.idx(i, j)] == AIR && self.free_of_bodies(i, j)
    }

    /// Flag the chunks around cell (i, j) for the next pass.
    pub(crate) fn wake_grains(&mut self, i: usize, j: usize) {
        let g = &mut self.grid;
        let (i0, j0) = (i.saturating_sub(1), j.saturating_sub(1));
        let (i1, j1) = ((i + 1).min(g.w - 1), (j + 1).min(g.h - 1));
        for (x, y) in [(i0, j0), (i1, j0), (i0, j1), (i1, j1)] {
            let c = g.chunk_of(x, y);
            g.grains.set(c, true);
        }
    }

    /// Move the grain in cell `from` to `to` (which is air).
    fn move_grain(&mut self, from: usize, to: usize, loose: f32) {
        let g = &mut self.grid;
        let m = g.mat[from];
        g.set_mat(to, m);
        g.owner.put(to, g.owner[from]);
        g.cover.put(to, g.cover[from]);
        g.integ.put(to, g.integ[from].min(loose));
        let temp = g.temp[from];
        g.temp.put(to, temp);
        let (fi, fj) = g.ij(from);
        let (ti, tj) = g.ij(to);
        g.clear_cell(fi, fj);
        g.touch(ti, tj);
        if temp > AMBIENT_K + 1.0 {
            g.heat_flag(ti, tj);
        }
        g.recompute_normals(fi, fj, 1);
        g.recompute_normals(ti, tj, 1);
        self.seen[to] = 1;
        self.grains.moved += 1;
        self.wake_grains(fi, fj);
        self.wake_grains(ti, tj);
        self.removed_since_islands += 1;
    }

    /// Is the packed grain in cell (i, j) held up by what it is joined to along its row?
    fn bridged(&self, i: usize, j: usize, span_mm: f32) -> bool {
        let g = &self.grid;
        let reach = (span_mm as f64 / self.cell_mm).floor() as isize;
        [1isize, -1].into_iter().any(|s| {
            for m in 1..=reach {
                let x = i as isize + s * m;
                if x < 1 || x as usize + 1 >= g.w || g.mat[g.idx(x as usize, j)] == AIR {
                    return false;
                }
                if g.mat[g.idx(x as usize, j - 1)] != AIR {
                    return true;
                }
            }
            false
        })
    }

    /// One pass over the flagged chunks, from the bottom row up.
    fn grain_pass(&mut self) {
        let pass = self.grains.pass;
        self.grains.pass += 1;
        let chunks: Vec<usize> = self.grid.grains.iter().collect();
        for &c in &chunks {
            self.grid.grains.set(c, false);
        }
        let cw = self.grid.chunks_w;
        let fastest = self.fastest_grains();
        let up = self.grid.stride() as isize;
        let mut moved_to: Vec<usize> = Vec::new();
        let mut band = 0;
        while band < chunks.len() {
            let cy = chunks[band] / cw;
            let end = band + chunks[band..].iter().take_while(|&&c| c / cw == cy).count();
            let row = &chunks[band..end];
            let (j0, j1) = (cy * CHUNK, ((cy + 1) * CHUNK).min(self.grid.h - 1));
            for j in j0.max(1)..j1 {
                let rightward = (pass + j as u64).is_multiple_of(2);
                for n in 0..row.len() {
                    let c = if rightward {
                        row[n]
                    } else {
                        row[row.len() - 1 - n]
                    };
                    let x0 = (c % cw) * CHUNK;
                    let x1 = (x0 + CHUNK).min(self.grid.w - 1);
                    for x in 0..x1.saturating_sub(x0.max(1)) {
                        let i = if rightward { x0.max(1) + x } else { x1 - 1 - x };
                        let k = self.grid.idx(i, j);
                        let m = self.grid.mat[k];
                        if m == AIR || self.seen[k] != 0 {
                            continue;
                        }
                        let Some(rule) = self.props[m as usize].grain else {
                            continue;
                        };
                        // A loose grain packed by a hit? (Packed grains that a hit has damaged
                        // stay as weak as it left them.)
                        let integ = self.grid.integ[k];
                        if integ < LOOSE_BELOW
                            && (self.grid.crush[k] > 0.05 || self.grid.p[k].abs() > rule.packs_mpa)
                        {
                            self.grid.integ.put(k, 1.0);
                            continue;
                        }
                        // (Slower grains skip some passes.)
                        let share = (rule.fall_m_s / fastest) as f64;
                        if ((pass + 1) as f64 * share).floor() <= (pass as f64 * share).floor() {
                            self.grid.grains.set(c, true);
                            continue;
                        }
                        let (ii, jj) = (i as isize, j as isize);
                        let to = |di: isize, dj: isize| (k as isize + di + dj * up) as usize;
                        if self.open_for_grain(ii, jj - 1)
                            && !(integ >= LOOSE_BELOW && self.bridged(i, j, rule.span_mm))
                        {
                            self.move_grain(k, to(0, -1), rule.loose);
                            moved_to.push(to(0, -1));
                            continue;
                        }
                        if integ >= LOOSE_BELOW {
                            continue;
                        }
                        let s0: isize = if (i + j + pass as usize).is_multiple_of(2) {
                            1
                        } else {
                            -1
                        };
                        let mut done = false;
                        for s in [s0, -s0] {
                            if self.open_for_grain(ii + s, jj)
                                && self.open_for_grain(ii + s, jj - 1)
                            {
                                self.move_grain(k, to(s, -1), rule.loose);
                                moved_to.push(to(s, -1));
                                done = true;
                                break;
                            }
                        }
                        let (d, drop) = (CREEP as isize, rule.creep as isize);
                        if done || drop == 0 || self.grid.mat[k + up as usize] != AIR {
                            continue;
                        }
                        for s in [s0, -s0] {
                            let steep = self.open_for_grain(ii + s * d, jj + 1 - drop)
                                && (1..=d).all(|n| self.open_for_grain(ii + s * n, jj));
                            if steep && !self.open_for_grain(ii + s, jj - 1) {
                                self.move_grain(k, to(s, 0), rule.loose);
                                moved_to.push(to(s, 0));
                                break;
                            }
                        }
                    }
                }
            }
            band = end;
        }
        for k in moved_to {
            self.seen[k] = 0;
        }
    }
}
