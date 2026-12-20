//! Shaped charges: the copper liner of a HEAT round becomes a jet.
//!
//! When the charge goes off, each ring of the liner is thrown in at the speed the explosive behind
//! it gives it (Gurney), collapses onto the axis at an angle set by the cone and the sweep of the
//! detonation (Taylor), and splits into a fast thin jet and a slow heavy slug (Birkhoff, Pugh,
//! Eichelberger and Rostoker): jet speed V0 csc(b/2) cos(a - b/2), jet mass sin^2(b/2) of the ring.
//! Rings near the apex have the most explosive behind them and make the tip; rings near the base
//! the slow tail. So the jet stretches as it flies: each part of it is as long as the speeds of its
//! neighbours have drawn it out since it formed, until it breaks up into particles, which then
//! drift a little sideways.
//!
//! A jet goes into armor as a fluid (hydrodynamic penetration): its tip meets the bottom of the hole
//! at the speed u where its pressure and the target's (with the target's strength) balance,
//! 1/2 rho_j (v - u)^2 = 1/2 rho_t u^2 + R_t, and a length L of jet makes a hole L u / (v - u) deep.
//! The hole is as wide as the jet's energy opens against that strength. A jet that has stretched
//! longer goes deeper, up to where it breaks up and its particles start to miss the hole: the best
//! stand-off comes out of that, not out of a number.

use crate::data::{AIR, MatId};
use crate::debris::{Debris, DebrisKind};
use crate::geom::V2;
use crate::grid::AMBIENT_K;
use crate::sim::Sim;
use std::collections::{BTreeMap, BTreeSet};

/// A jet glows white-hot as it forms, K. (Placeholder: copper jets are near melting.)
const JET_K: f32 = 1300.0;
/// ...and the slug behind it, K.
const SLUG_K: f32 = 780.0;

/// The share of the heat of making a hole that stays in its walls (the rest leaves with the metal
/// thrown out). (Placeholder.)
const WALL_SHARE: f64 = 0.3;

/// How many rings a liner is cut into, from its apex to its base.
const RINGS: usize = 32;

/// One part of a jet (a particle of it, by the number of the particle).
#[derive(Clone, Debug, PartialEq)]
pub struct JetBit {
    /// When it formed, s.
    pub born_s: f64,
    /// When it breaks off from the rest, s.
    pub breakup_s: f64,
    /// How fast it is drawn out, m/s (the spread of speeds across it).
    pub stretch_m_s: f64,
    /// How much of its length it has used up, m.
    pub used_m: f64,
    /// The line it was thrown along: where the jet formed, and its way, mm.
    pub line: (V2, V2),
    /// How fast it wanders off sideways once the jet has broken up, m/s (seeded).
    pub scatter_m_s: f64,
    pub scattered: bool,
}

impl JetBit {
    /// How long it is at `t`, m.
    pub fn length_m(&self, t: f64) -> f64 {
        (self.stretch_m_s * (t.min(self.breakup_s) - self.born_s) - self.used_m).max(0.0)
    }
}

/// The jets in flight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Jets {
    pub bits: BTreeMap<u32, JetBit>,
    /// The deepest any jet has dug: from where its particle started, how far along its way, mm.
    pub deepest: Option<(V2, V2)>,
    /// How wide (each side of its line) the last hole a jet opened is, mm.
    pub hole_mm: f64,
    /// How much of the depth of a cell (by number) a jet has dug out so far, while jets fly. (Not
    /// its integrity: a cell that cracks loses strength, not mass, and a jet has to push all of
    /// its mass aside. Crushed ceramic is still there.)
    pub dug: BTreeMap<u32, f32>,
}

impl Jets {
    pub(crate) fn is_none(&self) -> bool {
        self.bits.is_empty() && self.dug.is_empty()
    }
}

/// A ring of the liner, as it collapses.
struct Ring {
    kg: f64,
    jet_m_s: f64,
    jet_kg: f64,
    slug_m_s: f64,
    slug_kg: f64,
}

impl Sim {
    /// Shell `si`'s charge of `filler` is going off: its liner becomes a jet and a slug, and leaves
    /// the shell. What they took of the charge's energy (J, in the shell's own frame), and the
    /// momentum they took forward (N s), which the rest of the shell takes backward. (0, 0): it has
    /// no liner.
    pub(crate) fn form_jet(&mut self, si: usize, filler: MatId) -> (f64, f64) {
        let liner = self.liner_of(si, filler);
        let b = &self.bodies[si];
        let jet_of = |m: MatId| self.data.mat(m).jet;
        let Some(&first) = liner.first() else {
            return (0.0, 0.0);
        };
        let jet = jet_of(b.cells[first].mat).expect("a liner");
        let copper = b.cells[first].mat;
        let Some(det) = self.data.mat(filler).detonates.clone() else {
            return (0.0, 0.0);
        };
        let e = det.energy_mj_kg as f64 * 1e6;
        let gurney = (2.0 * e * det.push_share as f64).sqrt();
        // The detonation front sweeps the liner from the base fuze forward (as in `shock`).
        let det_m_s = (16.0 * e).sqrt();
        // Each ring of the liner (by its place along the shell): its radius (the middle of the liner
        // there) and how far out the explosive around it goes. The cells of a slice do not carry a
        // ring's share of the mass (each holds a slab of the round), so the rings are weighed from
        // their shape: the liner is one thickness, and the charge on a ring is the annulus of
        // explosive outside it.
        let cell = self.cell_mm;
        let mut rings: BTreeMap<i32, (f64, f64, f64)> = BTreeMap::new();
        for &n in &liner {
            let c = &b.cells[n];
            let r = rings.entry(c.ka).or_insert((0.0, f64::MAX, 0.0));
            r.0 += c.mass;
            r.1 = r.1.min(c.b.abs() - 0.5 * cell).max(0.0);
            r.2 = r.2.max(c.b.abs() + 0.5 * cell);
        }
        let mut case_r: BTreeMap<i32, f64> = BTreeMap::new();
        for c in b.cells.iter().filter(|c| c.alive && c.mat == filler) {
            if rings.contains_key(&c.ka) {
                let r = case_r.entry(c.ka).or_default();
                *r = r.max(c.b.abs() + 0.5 * cell);
            }
        }
        // The cone: a straight line fitted through the rows' radii, from the apex to the base, cut
        // into a fixed number of rings (so the rings, and the jet, are the same whatever the size of
        // the cells), and the bore of the case the charge fills.
        let mid = |r: &(f64, f64, f64)| 0.5 * (r.1 + r.2);
        let nr = rings.len() as f64;
        let (sz, sr, szz, szr) = rings.iter().fold((0.0, 0.0, 0.0, 0.0), |s, (&k, r)| {
            let z = k as f64 * cell;
            (s.0 + z, s.1 + mid(r), s.2 + z * z, s.3 + z * mid(r))
        });
        let var = szz - sz * sz / nr;
        let slope = if var > 1e-9 {
            (szr - sz * sr / nr) / var
        } else {
            0.0
        };
        let at0 = (sr - slope * sz) / nr;
        let alpha = slope.abs().atan().max(0.05);
        let z_lo = *rings.keys().next().unwrap() as f64 * cell - 0.5 * cell;
        let z_hi = *rings.keys().last().unwrap() as f64 * cell + 0.5 * cell;
        let bore = case_r.values().copied().fold(0.0, f64::max);
        let radius_at = |z: f64| (at0 + slope * z).clamp(0.0, bore.max(0.0));
        let liner_kg: f64 = rings.values().map(|r| r.0).sum();
        let (rho_c, rho_e) = (
            self.props[copper as usize].rho as f64,
            self.props[filler as usize].rho as f64,
        );
        let step = (z_hi - z_lo) / RINGS as f64;
        let radii: Vec<f64> = (0..RINGS)
            .map(|n| radius_at(z_lo + (n as f64 + 0.5) * step))
            .collect();
        // One thickness for the whole liner, from its mass over the cone's surface, mm.
        let surface: f64 = radii
            .iter()
            .map(|r| 2.0 * std::f64::consts::PI * r * step / alpha.cos())
            .sum();
        let t_mm = liner_kg / (rho_c * 1e-9 * surface.max(1e-9));
        let weight: f64 = radii.iter().sum();
        let rings: Vec<(f64, f64, f64)> = radii
            .iter()
            .map(|&rm| {
                let inner = (rm - 0.5 * t_mm).max(0.0);
                let outer = rm + 0.5 * t_mm;
                let case = bore.max(outer);
                let c_over_m = rho_e * (case * case - outer * outer)
                    / (rho_c * (outer * outer - inner * inner)).max(1e-9);
                let kg = liner_kg * rm / weight.max(1e-9);
                (kg, rm, kg * c_over_m)
            })
            .collect();
        let sweep = det_m_s / alpha.cos();
        // (A ring with next to no explosive beside it is only pushed along by its neighbours: it
        // forms no jet of its own, and goes with the slug.)
        let collapse: Vec<Ring> = rings
            .iter()
            .map(|&(kg, _, charge)| {
                let v0 = gurney / (kg / charge.max(1e-9) + 0.5).sqrt();
                if charge < 0.02 * kg {
                    return Ring {
                        kg,
                        jet_m_s: 0.0,
                        jet_kg: 0.0,
                        slug_m_s: v0,
                        slug_kg: kg,
                    };
                }
                let delta = (v0 / (2.0 * sweep)).min(0.9).asin();
                let beta = alpha + 2.0 * delta;
                let (s, c) = ((0.5 * beta).sin(), (0.5 * beta).cos());
                Ring {
                    kg,
                    jet_m_s: v0 / s * (alpha - 0.5 * beta).cos(),
                    jet_kg: kg * s * s,
                    slug_m_s: v0 / c * (alpha - 0.5 * beta).sin(),
                    slug_kg: kg * c * c,
                }
            })
            .collect();
        // Where it forms, and which way it goes.
        let b = &self.bodies[si];
        let axis = b.dir();
        let ahead = b.vel.dot(axis);
        let apex_a = liner.iter().map(|&n| b.cells[n].a).fold(f64::MAX, f64::min);
        let apex = b.pos + b.body_to_world_vec(V2::new(apex_a, b.com.y));
        let caliber = self.data.shell(&b.shell_id).map_or(0.0, |s| s.caliber_mm);
        let breakup = self.time + jet.breakup_us_per_mm as f64 * caliber * 1e-6;
        let mut spent = 0.0;
        let mut forward = 0.0;
        let jets: Vec<&Ring> = collapse.iter().filter(|r| r.jet_kg > 0.0).collect();
        let stretches = stretches(&jets);
        // (The heat of the liner as it flows is paid from the charge, like its speed.)
        let cp = self.props[copper as usize].cp as f64;
        let heated: f64 = collapse
            .iter()
            .map(|r| {
                (r.jet_kg * (JET_K - AMBIENT_K) as f64 + r.slug_kg * (SLUG_K - AMBIENT_K) as f64)
                    * cp
            })
            .sum();
        self.report.heat_j += heated;
        for (ring, stretch) in jets.iter().zip(stretches) {
            spent += 0.5 * ring.jet_kg * ring.jet_m_s.powi(2)
                + 0.5 * ring.slug_kg * ring.slug_m_s.powi(2)
                + (ring.jet_kg * (JET_K - AMBIENT_K) as f64
                    + ring.slug_kg * (SLUG_K - AMBIENT_K) as f64)
                    * cp;
            forward += ring.jet_kg * ring.jet_m_s + ring.slug_kg * ring.slug_m_s;
            let _ = ring.kg;
            let vel = axis * (ahead + ring.jet_m_s);
            // The liner and the charge are never quite even: each piece of the jet would go a little
            // off the axis, to one side or the other (seeded). While the jet is whole it is one
            // rod being drawn out, and its pieces cannot wander apart: that drift, and the tumble
            // of the particles, take them off the line only once it has broken up.
            let side = if self.rng.normal() < 0.0 { -1.0 } else { 1.0 };
            let scatter = side * jet.drift_m_s as f64
                + self.rng.normal() as f64 * jet.scatter as f64 * ring.jet_m_s;
            let Some(id) = self.spawn_jet(apex, vel, ring.jet_kg, copper) else {
                continue;
            };
            self.jets.bits.insert(
                id,
                JetBit {
                    born_s: self.time,
                    breakup_s: breakup,
                    stretch_m_s: stretch.max(1.0),
                    used_m: 0.0,
                    line: (apex, axis),
                    scatter_m_s: scatter,
                    scattered: false,
                },
            );
        }
        // The slug: one heavy piece, behind.
        let slug_kg: f64 = collapse.iter().map(|r| r.slug_kg).sum();
        let slug_m_s =
            collapse.iter().map(|r| r.slug_kg * r.slug_m_s).sum::<f64>() / slug_kg.max(1e-12);
        let b = &self.bodies[si];
        let base_a = liner.iter().map(|&n| b.cells[n].a).fold(f64::MIN, f64::max);
        let base = b.pos + b.body_to_world_vec(V2::new(0.5 * (apex_a + base_a), b.com.y));
        let vel = axis * (ahead + slug_m_s);
        self.shed(
            base,
            vel,
            vel.len(),
            slug_kg as f32,
            copper,
            SLUG_K,
            DebrisKind::ShellFragment,
        );
        for &n in &liner {
            self.bodies[si].cells[n].alive = false;
        }
        (spent, forward)
    }

    /// The cells of shell `si`'s liner: metal that flows into a jet (`MaterialDef::jet`) lying on
    /// its charge of `filler`, and what of it hangs together with that. (A copper driving band on the
    /// outside of a filled shell is the same metal, but the charge does not lie on it: it is no liner.)
    pub(crate) fn liner_of(&self, si: usize, filler: MatId) -> Vec<usize> {
        let b = &self.bodies[si];
        let flows = |c: &crate::shell::ShellCell| c.alive && self.data.mat(c.mat).jet.is_some();
        let at: BTreeMap<(i32, i32), usize> = (0..b.cells.len())
            .filter(|&n| b.cells[n].alive)
            .map(|n| ((b.cells[n].ka, b.cells[n].kb), n))
            .collect();
        let around = |n: usize| {
            let c = &b.cells[n];
            (-1..=1).flat_map(move |da| (-1..=1).map(move |db| (c.ka + da, c.kb + db)))
        };
        let mut found: BTreeSet<usize> = BTreeSet::new();
        let mut todo: Vec<usize> = (0..b.cells.len())
            .filter(|&n| flows(&b.cells[n]))
            .filter(|&n| around(n).any(|k| at.get(&k).is_some_and(|&m| b.cells[m].mat == filler)))
            .collect();
        while let Some(n) = todo.pop() {
            if !found.insert(n) {
                continue;
            }
            for k in around(n) {
                if let Some(&m) = at.get(&k)
                    && flows(&b.cells[m])
                    && !found.contains(&m)
                {
                    todo.push(m);
                }
            }
        }
        found.into_iter().collect()
    }

    /// A particle of jet, at once (not collected with others as `shed` does). None: there was no
    /// room for it.
    fn spawn_jet(&mut self, at: V2, vel: V2, kg: f64, mat: MatId) -> Option<u32> {
        let before = self.report.debris_spawned;
        self.throw(at, vel, vel.len(), kg as f32, mat, JET_K, DebrisKind::Jet);
        (self.report.debris_spawned > before).then_some(self.report.debris_spawned as u32)
    }

    /// One step of a particle of jet: through the air, into armor as a fluid.
    pub(crate) fn step_jet(&mut self, d: &mut Debris, dt: f64) {
        let Some(mut bit) = self.jets.bits.get(&d.id).cloned() else {
            d.alive = false;
            return;
        };
        let t = self.time;
        if t >= bit.breakup_s && !bit.scattered {
            bit.scattered = true;
            let side = V2::new(d.vx as f64, d.vy as f64).norm().perp() * bit.scatter_m_s;
            d.vx += side.x as f32;
            d.vy += side.y as f32;
        }
        let v = V2::new(d.vx as f64, d.vy as f64);
        let speed = v.len();
        let dir = v.norm();
        let rho_j = self.props[d.mat as usize].rho as f64;
        let cell = self.cell_mm;
        let from = V2::new(d.x as f64, d.y as f64);
        let path = speed * dt * 1e3;
        // Step along in half cells: a jet is thin and fast; it digs only along its own line.
        let steps = (path / (0.5 * cell)).ceil().max(1.0) as usize;
        let mut at = from;
        let mut gone = false;
        // A piece that is off the line by less than the hole is wide still goes down the hole to its
        // bottom; one further off meets the wall. (So whether a piece misses is a matter of
        // millimetres, whatever the cells.)
        let (o, axis) = bit.line;
        let off = (from - o).dot(axis.perp());
        let guide = if off.abs() <= self.jets.hole_mm {
            -axis.perp() * off
        } else {
            V2::new(0.0, 0.0)
        };
        for s in 1..=steps {
            let q = from + dir * (path * s as f64 / steps as f64);
            let p = q + guide;
            let Some((i, j)) = self.grid.cell_at(p.x, p.y) else {
                gone = true;
                break;
            };
            let k = self.grid.idx(i, j);
            let m = self.grid.mat[k];
            if m == AIR {
                at = q;
                continue;
            }
            let tp = self.props[m as usize];
            let left = bit.length_m(t);
            let rho_t = tp.rho as f64;
            let strength = tp.resist_pa as f64 * self.grid.integ[k].max(0.0) as f64;
            let Some(u) = jet_speed_in(speed, rho_j, rho_t, strength) else {
                // Too slow to go in as a fluid: it splashes on the face.
                d.mass = 0.0;
                gone = true;
                break;
            };
            // Jet used up to make the hole through what is left of this cell.
            let dug = self.jets.dug.get(&(k as u32)).copied().unwrap_or(0.0) as f64;
            let deep = cell * 1e-3 * self.grid.cover[k] as f64 * (1.0 - dug);
            let need = deep * (speed - u) / u * tp.jet_defeat as f64;
            if left <= 0.0 {
                gone = true;
                break;
            }
            let share = (left / need.max(1e-12)).min(1.0);
            bit.used_m += need * share;
            let before_kg = d.mass as f64;
            d.mass *= ((left - need * share) / left).max(0.0) as f32;
            // What the jet used up here gives up its motion to the hole: the metal thrown out and
            // the heat of the walls.
            let freed = 0.5 * (before_kg - d.mass as f64) * speed * speed;
            // The hole is as wide as the jet's energy opens against the target's strength.
            let jet_r =
                (d.mass.max(1e-9) as f64 / (std::f64::consts::PI * rho_j * left.max(1e-6))).sqrt();
            let hole = jet_r * (speed - u) * (rho_j / (2.0 * tp.resist_pa.max(1.0) as f64)).sqrt();
            self.open_hole(p, dir, hole * 1e3, share, u, freed);
            self.jets.hole_mm = hole * 1e3;
            let start = V2::new(d.ox as f64, d.oy as f64);
            let far = |p: &(V2, V2)| (p.1 - p.0).len();
            if self
                .jets
                .deepest
                .as_ref()
                .is_none_or(|w| far(&(start, p)) > far(w))
            {
                self.jets.deepest = Some((start, p));
            }
            if share < 1.0 {
                gone = true;
                break;
            }
            at = q;
        }
        self.jets.bits.insert(d.id, bit);
        if gone || d.mass <= 0.0 {
            d.alive = false;
            self.jets.bits.remove(&d.id);
            if self.jets.bits.is_empty() {
                self.jets.dug.clear();
            }
            return;
        }
        d.x = at.x as f32;
        d.y = at.y as f32;
    }

    /// The jet makes a hole `radius_mm` wide (each side) across its path at `at`: the cells there
    /// splash back out (a share `share` of the way through the one on the line), and the walls
    /// beside it are left glowing. All of it paid from `freed_j`, what the jet gave up here: the
    /// splash at most half the speed the hole's bottom moves at `u`, the rest as heat.
    fn open_hole(&mut self, at: V2, dir: V2, radius_mm: f64, share: f64, u: f64, freed_j: f64) {
        let cell = self.cell_mm;
        let side = dir.perp();
        let n = (radius_mm / cell).floor() as i64;
        let g = &self.grid;
        let found: Vec<Option<(usize, usize, usize)>> = (-(n + 1)..=n + 1)
            .map(|s| {
                let q = at + side * (s as f64 * cell);
                g.cell_at(q.x, q.y).map(|(i, j)| (i, j, g.idx(i, j)))
            })
            .collect();
        let cell_of = |s: i64| found[(s + n + 1) as usize];
        let mut out = Vec::new();
        for s in -n..=n {
            let Some((i, j, k)) = cell_of(s) else {
                continue;
            };
            if self.grid.mat[k] == AIR {
                continue;
            }
            if s == 0 && share < 1.0 {
                let dug = self.jets.dug.entry(k as u32).or_insert(0.0);
                *dug += share as f32 * (1.0 - *dug);
                if *dug < 1.0 - 1e-6 {
                    continue;
                }
            }
            self.jets.dug.remove(&(k as u32));
            out.push((i, j, k));
        }
        let walls: Vec<(usize, usize, usize)> = [-(n + 1), n + 1]
            .into_iter()
            .filter_map(cell_of)
            .filter(|&(_, _, k)| self.grid.mat[k] != AIR)
            .collect();
        let kg: f64 = out.iter().map(|&(_, _, k)| self.cell_kg(k)).sum();
        let splash = if kg > 0.0 {
            (0.5 * u).min((freed_j / kg).sqrt())
        } else {
            0.0
        };
        let heat = (freed_j - 0.5 * kg * splash * splash).max(0.0);
        // (Most of the heat stays with what is thrown out; a share is left in the walls.)
        let to_walls = if walls.is_empty() || out.is_empty() {
            0.0
        } else {
            WALL_SHARE
        };
        let warm = |sim: &mut Sim, cells: &[(usize, usize, usize)], j: f64| {
            let cap: f64 = cells
                .iter()
                .map(|&(_, _, k)| sim.cell_kg(k) * sim.props[sim.grid.mat[k] as usize].cp as f64)
                .sum();
            if cap <= 0.0 || j <= 0.0 {
                return 0.0;
            }
            let dt = (j / cap) as f32;
            for &(i, j, k) in cells {
                sim.grid.temp[k] += dt;
                sim.grid.touch(i, j);
            }
            j
        };
        let mut paid = warm(self, &walls, heat * to_walls);
        paid += warm(self, &out, heat * (1.0 - to_walls));
        self.report.heat_j += paid;
        // (Back out along the hole, as the jet's own spent copper does.)
        for (i, j, _) in out {
            self.break_cell(i, j, -dir * splash, splash);
        }
    }
}

/// How fast each ring's piece of jet is drawn out, m/s. Along the jet the pieces lie fastest first;
/// a piece stretches by the difference in speed across its share of the jet's mass, read off the
/// speeds as a smooth curve over the mass (rings that come out at the same speed, as neighbouring
/// rings of one row of the layout do, are one point of it). So how the liner is cut into rings
/// does not change how long the jet grows: the whole jet stretches by its tip's speed less its
/// tail's.
fn stretches(jets: &[&Ring]) -> Vec<f64> {
    let mut order: Vec<usize> = (0..jets.len()).collect();
    order.sort_by(|&a, &b| jets[b].jet_m_s.total_cmp(&jets[a].jet_m_s).then(a.cmp(&b)));
    // Points of the curve: (mass before the middle of a group of equal speeds, its speed).
    let mut points: Vec<(f64, f64)> = Vec::new();
    let mut before = 0.0;
    let mut k = 0;
    while k < order.len() {
        let v = jets[order[k]].jet_m_s;
        let mut m = 0.0;
        while k < order.len() && (jets[order[k]].jet_m_s - v).abs() < 1.0 {
            m += jets[order[k]].jet_kg;
            k += 1;
        }
        points.push((before + 0.5 * m, v));
        before += m;
    }
    let speed_at = |c: f64| -> f64 {
        let first = points[0];
        let last = points[points.len() - 1];
        if c <= first.0 {
            return first.1;
        }
        if c >= last.0 {
            return last.1;
        }
        let i = points.partition_point(|p| p.0 <= c);
        let (a, b) = (points[i - 1], points[i]);
        a.1 + (b.1 - a.1) * (c - a.0) / (b.0 - a.0).max(1e-15)
    };
    let mut out = vec![0.0; jets.len()];
    let mut c = 0.0;
    for &n in &order {
        let next = c + jets[n].jet_kg;
        out[n] = speed_at(c) - speed_at(next);
        c = next;
    }
    out
}

/// How fast a jet at `v` (m/s, density `rho_j`) goes into a target (`rho_t`, strength `r_t` Pa):
/// the u of 1/2 rho_j (v - u)^2 = 1/2 rho_t u^2 + r_t. None: it cannot go in.
pub fn jet_speed_in(v: f64, rho_j: f64, rho_t: f64, r_t: f64) -> Option<f64> {
    if 0.5 * rho_j * v * v <= r_t {
        return None;
    }
    let a = rho_j - rho_t;
    let (b, c) = (-2.0 * rho_j * v, rho_j * v * v - 2.0 * r_t);
    let u = if a.abs() < 1e-9 {
        -c / b
    } else {
        (-b - (b * b - 4.0 * a * c).max(0.0).sqrt()) / (2.0 * a)
    };
    (u > 0.0 && u < v).then_some(u)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A copper jet into steel at 8 km/s goes in at about half its speed, and less into armor
    /// that is stronger; too slow, it does not go in at all.
    #[test]
    fn a_jet_goes_in_as_a_fluid() {
        let u = jet_speed_in(8000.0, 8960.0, 7850.0, 3.6e9).unwrap();
        assert!((3500.0..4500.0).contains(&u), "{u}");
        let weak = jet_speed_in(8000.0, 8960.0, 7850.0, 1e9).unwrap();
        assert!(weak > u);
        assert!(jet_speed_in(800.0, 8960.0, 7850.0, 3.6e9).is_none());
    }
}
