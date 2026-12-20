//! Shells with a charge in them: the fuze that sets it off, and the case that flies apart.
//!
//! The fuze is in the base. It arms as the shell first touches something (a plate, the ground, someone,
//! another body) and sets the charge off after a delay, wherever it is by then. What is left of the shell becomes the case round the charge:
//! see `blast` for the rest.

use crate::blast::Casing;
use crate::data::{Fuze, MatId};
use crate::geom::V2;
use crate::sim::Sim;
use std::collections::{BTreeMap, BTreeSet};

/// The parts of a pad that go off one by one are about this wide, mm. (Not a number of cells.)
const LUMP_MM: f64 = 24.0;
/// How far round a pad to look for what joins the things it lies on into one piece, mm.
const PIECE_REACH_MM: f64 = 300.0;

/// Part of a pad: where it is, kg, and the cells of the face it lies on.
type Lump = (V2, f64, Vec<usize>);

/// A charge going off: where, kg, what, its case, the cells it lies on (none: in the open) and,
/// on them, how thick it is, mm.
#[derive(Clone)]
struct Charge {
    at: V2,
    kg: f64,
    mat: MatId,
    case: Vec<Casing>,
    on: Vec<usize>,
    thick_mm: f64,
}

/// A bit of a squash head's filler squashed onto the armor: where it is, kg, the point of the
/// face under it, the face's outward normal there, and how fast it flows along the face, m/s.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PadBit {
    pub at: V2,
    pub kg: f64,
    pub on: V2,
    pub n: V2,
    pub vel: V2,
    /// The way it flows out from where it landed: sideways, and away from the face it met.
    pub out: V2,
    pub mat: MatId,
    /// When it landed, s.
    pub since: f64,
}

/// How long a pad's putty flows at most, s. It spreads for a few hundred microseconds as it
/// squashes; then it has stopped, whether its fuze has fired or not (a shell that broke up leaves
/// its pad lying where it is).
const PAD_FLOWS_S: f64 = 5e-4;

/// The fuzes that have armed.
#[derive(Clone, Default, PartialEq)]
pub struct Fuzes {
    /// When each goes off, by the number of its body. (Never: it has been, or the piece
    /// does not have the base with the fuze.)
    armed: BTreeMap<u32, f64>,
    burst: BTreeSet<u32>,
    /// Filler squashed against what a squash head has hit, by the number of the shell.
    pads: BTreeMap<u32, Vec<PadBit>>,
}

// (Written out by hand so that the pads show only where there are some: the state hash of a run
// without a squash head stays what it was before squash heads.)
impl std::fmt::Debug for Fuzes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_struct("Fuzes");
        d.field("armed", &self.armed).field("burst", &self.burst);
        if !self.pads.is_empty() {
            d.field("pads", &self.pads);
        }
        d.finish()
    }
}

impl Fuzes {
    /// No fuze has ever armed.
    pub(crate) fn is_none(&self) -> bool {
        self.armed.is_empty() && self.burst.is_empty() && self.pads.is_empty()
    }

    /// A piece has come off a shell: the fuze goes on running in the one that has the base of it, and
    /// the other has none.
    pub(crate) fn pass_on(&mut self, from: u32, to: u32, with_base: bool) {
        if let Some(&when) = self.armed.get(&from) {
            let (gone, left) = if with_base {
                (when, f64::MAX)
            } else {
                (f64::MAX, when)
            };
            self.armed.insert(to, gone);
            self.armed.insert(from, left);
        }
    }

    /// Where the pads squashed onto armor lie, and what they are (one point per bit, in no set
    /// order of shells).
    pub fn pad_bits(&self) -> impl Iterator<Item = (V2, MatId)> + '_ {
        self.pads.values().flatten().map(|b| (b.at, b.mat))
    }

    /// Did this body go off (and not just break up)?
    pub(crate) fn has_burst(&self, body: u32) -> bool {
        self.burst.contains(&body)
    }
}

/// How wide a pad is across the face, mm, and its kg: the width the middle 90 % of its filler
/// covers (a few stray bits at its rim do not make it wider), and a cell.
pub(crate) fn pad_extent(pad: &[PadBit], cell_mm: f64) -> (f64, f64) {
    let total: f64 = pad.iter().map(|p| p.kg).sum();
    if pad.is_empty() || total <= 0.0 {
        return (0.0, 0.0);
    }
    let mid = pad.iter().fold(V2::ZERO, |s, p| s + p.at * p.kg) * (1.0 / total);
    let n = pad.iter().fold(V2::ZERO, |s, p| s + p.n * p.kg);
    let along = if n.len2() > 1e-12 {
        n.norm().perp()
    } else {
        V2::new(1.0, 0.0)
    };
    let mut s: Vec<(f64, f64)> = pad
        .iter()
        .map(|p| ((p.at - mid).dot(along), p.kg))
        .collect();
    s.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |share: f64| {
        let mut sum = 0.0;
        for &(x, kg) in &s {
            sum += kg;
            if sum >= share * total {
                return x;
            }
        }
        s.last().map_or(0.0, |l| l.0)
    };
    (at(0.95) - at(0.05) + cell_mm, total)
}

impl Fuzes {
    /// Each pad on the armor now: the number of its shell, how wide it is across the face (the
    /// middle 90 % of its filler), mm, and its kg.
    pub fn pads_now(&self, cell_mm: f64) -> Vec<(u32, f64, f64)> {
        let each = self.pads.iter();
        each.map(|(&id, p)| {
            let (w, kg) = pad_extent(p, cell_mm);
            (id, w, kg)
        })
        .collect()
    }
}

impl Sim {
    /// How long until the next fuze, s.
    pub(crate) fn fuze_dt(&self) -> f64 {
        let next = self.fuzes.armed.values().copied();
        next.fold(f64::MAX, f64::min) - self.time
    }

    /// Will body `si`'s own fuze set it off: a shell, or the piece of one with its base, with a fuze
    /// that has not gone yet (or arms as it first touches something)?
    pub(crate) fn fuze_will_go(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let has = !b.shell_id.is_empty()
            && self
                .data
                .shell(&b.shell_id)
                .is_some_and(|s| s.fuze.is_some());
        has && self.fuzes.armed.get(&b.id).is_none_or(|&t| t < f64::MAX)
    }

    /// Body `si` has touched something: arm its fuze, if it has one that has not armed yet.
    pub(crate) fn arm_fuze(&mut self, si: usize) {
        let b = &self.bodies[si];
        if !b.alive || b.shell_id.is_empty() {
            return;
        }
        if let Some(f) = self.data.shell(&b.shell_id).and_then(|s| s.fuze) {
            let when = self.time + f.delay_ms * 1e-3;
            self.fuzes.armed.entry(b.id).or_insert(when);
        }
    }

    /// Arm the fuzes of shells that have touched a plate, and set off what is due. (Those that touch
    /// people, the ground or another body are armed as they do.)
    pub(crate) fn step_fuzes(&mut self) {
        for si in 0..self.bodies.len() {
            if self.bodies[si].ever_contact {
                self.arm_fuze(si);
            }
        }
        let due = |(&id, &t): (&u32, &f64)| (t <= self.time).then_some(id);
        let due: Vec<u32> = self.fuzes.armed.iter().filter_map(due).collect();
        for id in due {
            self.fuzes.armed.insert(id, f64::MAX);
            let here = |b: &crate::shell::Body| b.id == id && b.alive && !b.exited;
            // (A charge of the shot: its blast, jet and fragments are the shot's, as are the waves
            // it starts and what they knock loose.)
            let marked = self.marks.body(id);
            let (was, n0) = (self.marks.begin(marked), self.removed_since_islands);
            self.marks.waves |= marked;
            match self.bodies.iter().position(here) {
                Some(si) => {
                    self.burst(si);
                }
                // (All of it is squashed against the plate: the pad goes off on its own.)
                None => {
                    self.pad_goes_off(id, &[]);
                }
            }
            self.marks.end(was, self.removed_since_islands > n0);
        }
    }

    /// Cell `ci` of shell `si` has failed. True: it is the soft filler of a squash head, and stays
    /// where it is as part of the pad on the armor's face (rather than flying off).
    pub(crate) fn squash(&mut self, si: usize, ci: usize) -> bool {
        let (b, c) = (&self.bodies[si], &self.bodies[si].cells[ci]);
        if b.shell_id.is_empty() || !self.props[c.mat as usize].beside_fire {
            return false;
        }
        let fuze = self.data.shell(&b.shell_id).and_then(|s| s.fuze);
        if !fuze.is_some_and(|f| f.squash) {
            return false;
        }
        // (It goes on the way it was going until it meets the armor, and spreads there.)
        let mut at = b.cell_world(c);
        let v = b.point_vel(at);
        let dir = v.norm();
        let cell = self.cell_mm;
        let reach = self.data.shell(&b.shell_id).map_or(0.0, |s| s.length_mm);
        let mut on = at;
        let mut face = None;
        for n in 0..(reach / cell).ceil() as usize {
            let q = at + dir * (n as f64 * cell);
            let solid = self
                .grid
                .cell_at(q.x, q.y)
                .map(|(i, j)| self.grid.idx(i, j));
            if let Some(k) = solid.filter(|&k| self.grid.mat[k] != crate::data::AIR) {
                at = q - dir * cell;
                on = q;
                face = Some(k);
                break;
            }
        }
        // It meets the face and turns along it, to its own side of the shell's axis, as a soft
        // solid squeezed against a wall does: at the speed it came in, less what its own strength
        // takes (Bernoulli with the strength, v^2 - 2 Y / rho), keeping what it had along the face.
        let n = face
            .map(|k| V2::new(self.grid.nx[k] as f64, self.grid.ny[k] as f64))
            .filter(|n| n.len2() > 0.25)
            .map_or(-dir, |n| n.norm());
        let along = n.perp();
        let lateral = c.b - b.com.y;
        let side = if lateral.abs() > 1e-9 {
            b.body_to_world_vec(V2::new(0.0, lateral))
                .dot(along)
                .signum()
        } else if ci.is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        let mp = &self.props[c.mat as usize];
        let into = -v.dot(n);
        let out = (into * into - 2.0 * mp.yield_pa as f64 / mp.rho as f64)
            .max(0.0)
            .sqrt();
        let vel = match face {
            Some(_) => along * (v.dot(along) + side * out),
            None => V2::ZERO,
        };
        let bit = PadBit {
            at,
            kg: c.mass,
            on,
            n,
            vel,
            out: along * side + n,
            mat: c.mat,
            since: self.time,
        };
        self.fuzes.pads.entry(b.id).or_default().push(bit);
        true
    }

    /// How long until a pad's fastest bit has flowed 40 % of a cell, s.
    pub(crate) fn pad_dt(&self) -> f64 {
        let fastest = self.fuzes.pads.values().flatten();
        let v = fastest.map(|b| b.vel.len()).fold(0.0, f64::max);
        if v > 0.0 {
            0.4 * self.cell_mm * 1e-3 / v
        } else {
            f64::MAX
        }
    }

    /// The pads flow out along the faces they lie on, `dt` s, each bit staying on the surface: down
    /// over a step, up and out of a dent (the crater the case makes), along the way out it was
    /// given (`PadBit::out`). One that comes to the edge of what it lies on, or to something it
    /// cannot climb, stops there.
    pub(crate) fn step_pads(&mut self, dt: f64) {
        if self.fuzes.pads.is_empty() {
            return;
        }
        let cell = self.cell_mm;
        let g = &self.grid;
        let solid = |p: V2| {
            g.cell_at(p.x, p.y)
                .map(|(i, j)| g.idx(i, j))
                .filter(|&k| g.mat[k] != crate::data::AIR)
        };
        // (How far up a wall or down a step it follows the surface in one go, cells.)
        const CLIMB: i32 = 6;
        let now = self.time;
        for bit in self.fuzes.pads.values_mut().flatten() {
            if now - bit.since > PAD_FLOWS_S {
                bit.vel = V2::ZERO;
            }
            if bit.vel.len2() == 0.0 {
                continue;
            }
            let next = bit.at + bit.vel * (dt * 1e3);
            // The surface under it: a solid cell below an open place, the nearest to where it is
            // first (up out of a dent or a wall it ran into, down over a step), so that a bit on a
            // thin sheet never finds the face of a plate behind it.
            let near = (0..=CLIMB).flat_map(|m| [m, -m]).skip(1);
            let seat = near.into_iter().find_map(|m| {
                let p = next + bit.n * (cell * m as f64);
                let below = p - bit.n * cell;
                (solid(p).is_none())
                    .then(|| solid(below).map(|k| (below, k)))
                    .flatten()
            });
            let Some((on, k)) = seat else {
                bit.vel = V2::ZERO;
                continue;
            };
            let n = V2::new(g.nx[k] as f64, g.ny[k] as f64);
            let n = if n.len2() > 0.25 { n.norm() } else { bit.n };
            let speed = bit.vel.len();
            let along = n.perp();
            let along = if along.dot(bit.out) >= 0.0 {
                along
            } else {
                -along
            };
            bit.on = on;
            bit.at = on + n * cell;
            bit.n = n;
            bit.vel = along * speed;
        }
    }

    /// Where the pad that shell `id` squashed onto the armor lies when it goes off, in lumps (where
    /// each is, its kg and the cells of the face under it), and how thick it is, mm.
    ///
    /// The pad lies where its bits have flowed to (`step_pads`): the filler spread out sideways
    /// from where it met the face, so its width and how its charge lies across it are the flow's,
    /// not a set size. Taken as a disc on the face, as wide as the strip it covers in the slice, it
    /// is as thick as its volume over that disc's area. What squashed onto one thing goes off on
    /// that thing only: a head that left part of its filler on a thin plate in front and the rest
    /// on the armor behind has two smaller pads.
    fn spread_pad(&self, pad: &[PadBit], filler: MatId) -> (Vec<Lump>, f64) {
        let label = self.pieces_under(pad);
        let mut parts: BTreeMap<usize, Vec<PadBit>> = BTreeMap::new();
        for (bit, &l) in pad.iter().zip(&label) {
            parts.entry(l).or_default().push(*bit);
        }
        // (What lies on nothing solid any more goes with the biggest part.)
        if let Some(loose) = parts.remove(&usize::MAX) {
            let kg = |p: &Vec<PadBit>| p.iter().map(|q| q.kg).sum::<f64>();
            match parts.values_mut().max_by(|a, b| kg(a).total_cmp(&kg(b))) {
                Some(big) => big.extend(loose),
                None => {
                    parts.insert(usize::MAX, loose);
                }
            }
        }
        let (width_mm, total) = pad_extent(pad, self.cell_mm);
        let rho = self.prop(filler).rho as f64;
        let r_m = 0.5 * width_mm * 1e-3;
        let thick_mm = (1e3 * total / rho / (std::f64::consts::PI * r_m * r_m)).max(self.cell_mm);
        let lumps = parts
            .into_values()
            .flat_map(|part| self.spread_on(&part))
            .collect();
        (lumps, thick_mm)
    }

    /// For each bit of a pad, which solid piece it lies on: the same number for bits on cells that
    /// touch one another (a plate and the rubble on it), different ones across a gap; `usize::MAX`
    /// where there is nothing solid under it.
    fn pieces_under(&self, pad: &[PadBit]) -> Vec<usize> {
        let g = &self.grid;
        let cell = self.cell_mm;
        let solid = |k: usize| g.mat[k] != crate::data::AIR;
        let under: Vec<Option<usize>> = pad
            .iter()
            .map(|&PadBit { on, .. }| {
                let near = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)];
                near.iter().find_map(|&(di, dj)| {
                    let p = on + V2::new(di as f64, dj as f64) * cell;
                    g.cell_at(p.x, p.y)
                        .map(|(i, j)| g.idx(i, j))
                        .filter(|&k| solid(k))
                })
            })
            .collect();
        // Flood each piece within a box round the pad (far enough to join a plate to its rubble).
        let (lo, hi) = under.iter().flatten().fold(
            ((usize::MAX, usize::MAX), (0, 0)),
            |(lo, hi): ((usize, usize), (usize, usize)), &k| {
                let (i, j) = g.ij(k);
                ((lo.0.min(i), lo.1.min(j)), (hi.0.max(i), hi.1.max(j)))
            },
        );
        let pad_cells = (PIECE_REACH_MM / cell).ceil() as usize;
        let (i0, j0) = (
            lo.0.saturating_sub(pad_cells),
            lo.1.saturating_sub(pad_cells),
        );
        let (i1, j1) = (
            (hi.0 + pad_cells).min(g.w - 1),
            (hi.1 + pad_cells).min(g.h - 1),
        );
        let mut piece: BTreeMap<usize, usize> = BTreeMap::new();
        let mut next = 0;
        for &start in under.iter().flatten() {
            if piece.contains_key(&start) {
                continue;
            }
            let mut stack = vec![start];
            piece.insert(start, next);
            while let Some(k) = stack.pop() {
                let (i, j) = g.ij(k);
                let around = [
                    (i > i0).then(|| (i - 1, j)),
                    (i < i1).then(|| (i + 1, j)),
                    (j > j0).then(|| (i, j - 1)),
                    (j < j1).then(|| (i, j + 1)),
                ];
                for (a, b) in around.into_iter().flatten() {
                    let q = g.idx(a, b);
                    if solid(q) && !piece.contains_key(&q) {
                        piece.insert(q, next);
                        stack.push(q);
                    }
                }
            }
            next += 1;
        }
        under
            .iter()
            .map(|u| u.map_or(usize::MAX, |k| piece[&k]))
            .collect()
    }

    /// `spread_pad` for the part of a pad that lies on one piece: lumps about `LUMP_MM` wide
    /// along the face, each with the filler that lies there and the face cells under it.
    fn spread_on(&self, pad: &[PadBit]) -> Vec<Lump> {
        let total: f64 = pad.iter().map(|p| p.kg).sum();
        if total <= 0.0 {
            return Vec::new();
        }
        let mid = pad.iter().fold(V2::ZERO, |s, p| s + p.at * p.kg) * (1.0 / total);
        let n = pad.iter().fold(V2::ZERO, |s, p| s + p.n * p.kg);
        if n.len2() < 1e-12 {
            return Vec::new();
        }
        let n = n.norm();
        let along = n.perp();
        let g = &self.grid;
        let cell = self.cell_mm;
        let solid = |p: V2| {
            g.cell_at(p.x, p.y)
                .map(|(i, j)| g.idx(i, j))
                .filter(|&k| g.mat[k] != crate::data::AIR)
        };
        let s_of = |p: &PadBit| (p.at - mid).dot(along);
        let lo = pad.iter().map(s_of).fold(f64::MAX, f64::min);
        // (kg, sum of where, nearest and furthest along the face)
        let mut lumps: BTreeMap<i64, (f64, V2, f64, f64)> = BTreeMap::new();
        for p in pad {
            let s = s_of(p);
            let l = lumps.entry(((s - lo) / LUMP_MM).floor() as i64).or_insert((
                0.0,
                V2::ZERO,
                f64::MAX,
                f64::MIN,
            ));
            *l = (l.0 + p.kg, l.1 + p.at * p.kg, l.2.min(s), l.3.max(s));
        }
        let depth = (3.0 * LUMP_MM / cell).ceil() as usize + 2;
        lumps
            .into_values()
            .map(|(kg, sum, s0, s1)| {
                // The face under it, every half cell across it.
                let mut on = BTreeSet::new();
                let steps = ((s1 - s0 + cell) / (0.5 * cell)).ceil().max(1.0) as usize;
                for q in 0..=steps {
                    let s = s0 - 0.5 * cell + q as f64 * 0.5 * cell;
                    let start = mid + along * s + n * (2.0 * cell);
                    if let Some(k) = (0..depth).find_map(|m| solid(start - n * (m as f64 * cell))) {
                        on.insert(k);
                    }
                }
                (sum * (1.0 / kg), kg, on.into_iter().collect())
            })
            .collect()
    }

    /// The pad that shell `id` left on the armor goes off, in lumps where it lies; `with` is the
    /// charge still in the shell and its case. False: there was nothing, or too little, to go off.
    fn pad_goes_off(&mut self, id: u32, with: &[Charge]) -> bool {
        let pad = self.fuzes.pads.remove(&id).unwrap_or_default();
        let filler = with
            .first()
            .map(|w| w.mat)
            .or_else(|| pad.first().map(|b| b.mat));
        let Some(filler) = filler else {
            return false;
        };
        let (lumps, thick_mm) = self.spread_pad(&pad, filler);
        let mut charges: Vec<Charge> = with.to_vec();
        charges.extend(lumps.into_iter().map(|(at, kg, on)| Charge {
            at,
            kg,
            mat: filler,
            case: Vec::new(),
            on,
            thick_mm,
        }));
        let kg: f64 = charges.iter().map(|c| c.kg).sum();
        let least = self.data.mat(filler).detonates.as_ref();
        if least.is_none_or(|d| kg < d.least_kg as f64) {
            return false;
        }
        self.fuzes.burst.insert(id);
        for c in charges {
            self.explode_on(c.at, c.kg, filler, &c.case, &c.on, c.thick_mm);
        }
        true
    }

    /// The charge in a shell goes off and takes the shell with it. False: it has no charge that goes
    /// off, or it is not a shell with a fuze.
    pub(crate) fn burst(&mut self, si: usize) -> bool {
        let shell = self.data.shell(&self.bodies[si].shell_id);
        let Some(Fuze { fragment_mm, .. }) = shell.and_then(|s| s.fuze) else {
            return false;
        };
        let id = self.bodies[si].id;
        let Some((at, kg, filler)) = self.body_filler(si) else {
            // (Nothing left inside: what was squashed against the plate goes off all the same.)
            if self.fuzes.pads.contains_key(&id) && self.pad_goes_off(id, &[]) {
                self.note_gone_through(si);
                self.bodies[si].alive = false;
                return true;
            }
            return false;
        };
        let least = self.data.mat(filler).detonates.as_ref();
        let pad_kg: f64 = self
            .fuzes
            .pads
            .get(&id)
            .map_or(0.0, |p| p.iter().map(|b| b.kg).sum());
        if least.is_none_or(|d| kg + pad_kg < d.least_kg as f64) {
            return false;
        }
        self.note_gone_through(si);
        // Where the liner is (along the shell, and how far out it goes), before it goes. The case
        // in front of it, the windscreen and the probe, lies beyond the liner from the charge: the
        // charge throws the liner, not them, and they keep the shell's own motion. (Else a stream of
        // nose pieces runs ahead of the jet at the speed of the case and bores its hole for it.)
        let liner = {
            let b = &self.bodies[si];
            let cells: Vec<_> = (self.liner_of(si, filler).into_iter())
                .map(|n| &b.cells[n])
                .collect();
            (!cells.is_empty()).then(|| {
                let back = cells.iter().map(|c| c.a).fold(f64::MAX, f64::min);
                let out = cells.iter().map(|c| c.b.abs()).fold(0.0, f64::max);
                (back, out)
            })
        };
        // A liner becomes a jet first: what it takes of the charge is not in the blast, and the rest
        // of the shell is pushed back by as much as it takes forward.
        let (jet_j, jet_n_s) = self.form_jet(si, filler);
        let mut kg = kg;
        let mut recoil = V2::ZERO;
        if jet_j > 0.0 {
            let d = self.data.mat(filler).detonates.clone().expect("goes off");
            let case_kg: f64 = self.bodies[si]
                .cells
                .iter()
                .filter(|c| c.alive && c.mat != filler)
                .map(|c| c.mass)
                .sum();
            recoil = -self.bodies[si].dir() * (jet_n_s / case_kg.max(1e-12));
            let used_j =
                (jet_j + 0.5 * jet_n_s * jet_n_s / case_kg.max(1e-12)) / d.push_share as f64;
            self.ledger.blast_j += used_j;
            kg = (kg - used_j / (d.energy_mj_kg as f64 * 1e6)).max(0.0);
        }
        let b = &self.bodies[si];
        let mut pieces: BTreeMap<(i32, i32, MatId), (f64, V2)> = BTreeMap::new();
        let mut ahead: Vec<Casing> = Vec::new();
        for c in b.cells.iter().filter(|c| c.alive && c.mat != filler) {
            if liner.is_some_and(|(back, out)| c.a > back && c.b.abs() < out) {
                let at = b.cell_world(c);
                ahead.push(Casing {
                    at,
                    mat: c.mat,
                    kg: c.mass,
                    vel: b.point_vel(at) + recoil,
                });
                continue;
            }
            let n = |x: f64| (x / fragment_mm).floor() as i32;
            let p = pieces.entry((n(c.a), n(c.b), c.mat)).or_default();
            *p = (p.0 + c.mass, p.1 + b.cell_world(c) * c.mass);
        }
        // (In pieces as the rest of the case is, but not thrown by the charge.)
        let mut nose: BTreeMap<(i32, i32, MatId), (f64, V2, V2)> = BTreeMap::new();
        for c in &ahead {
            let n = |x: f64| (x / fragment_mm).floor() as i32;
            let p = nose
                .entry((n(c.at.x), n(c.at.y), c.mat))
                .or_insert((0.0, V2::ZERO, V2::ZERO));
            *p = (p.0 + c.kg, p.1 + c.at * c.kg, p.2 + c.vel * c.kg);
        }
        // (The gas flies apart from where it is: what the charge had of the shell's motion goes to the case.)
        let case_kg: f64 = pieces.values().map(|p| p.0).sum();
        let passed_on = b.point_vel(at) * (kg / case_kg.max(1e-12));
        let case: Vec<Casing> = pieces
            .into_iter()
            .map(|((_, _, mat), (kg, sum))| {
                let at = sum * (1.0 / kg);
                let vel = b.point_vel(at) + passed_on + recoil;
                Casing { at, mat, kg, vel }
            })
            .collect();
        for ((_, _, mat), (kg, at, mv)) in nose {
            let vel = mv * (1.0 / kg);
            let k = crate::grid::AMBIENT_K;
            self.shed(
                at * (1.0 / kg),
                vel,
                vel.len(),
                kg as f32,
                mat,
                k,
                crate::debris::DebrisKind::ShellFragment,
            );
        }
        if self.fuzes.pads.contains_key(&id) {
            self.bodies[si].alive = false;
            // (What is still in the shell goes off in its case, on the pad.)
            let charge = Charge {
                at,
                kg,
                mat: filler,
                case,
                on: Vec::new(),
                thick_mm: 0.0,
            };
            return self.pad_goes_off(id, &[charge]);
        }
        self.bodies[si].alive = false;
        self.fuzes.burst.insert(id);
        self.explode(at, kg, filler, &case);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A shell that breaks has one fuze still, in the part with the base.
    #[test]
    fn the_fuze_stays_with_the_base() {
        for (with_base, has_it) in [(true, 2), (false, 1)] {
            let mut f = Fuzes::default();
            f.armed.insert(1, 5e-3);
            f.pass_on(1, 2, with_base);
            let live: Vec<_> = f.armed.iter().filter(|a| *a.1 < f64::MAX).collect();
            assert_eq!(live, [(&has_it, &5e-3)]);
        }
    }
}
