//! Explosions: what a charge does to everything round it.
//!
//! The gas of the charge goes out in rays. Each carries its share of the gas, its speed and its
//! heat, and walks through the cells until something stops it, so a solid cell shields what is
//! behind it, and a blast finds its way through a hole. (Spreading the gas over the grid instead
//! would turn corners and fill rooms, but takes hundreds of steps over every cell in reach for one
//! explosion; line of sight costs one walk, at once.)
//!
//! How it falls off with distance: nothing leaves the slice, so the gas spreads over a circle, not
//! a sphere. The share of it that meets a surface of given height goes down as 1/r, which is the
//! falloff of the impulse. What falls faster is its speed and with it the energy: on its way the
//! gas takes along the air before it (its momentum stays the same), and the air in a slice grows
//! as r^2. Both follow from the geometry; there is no exponent to tune.
//!
//! What a ray does when it meets something:
//! - As long as its pressure is above what the material resists with, it ploughs into it: it pays
//!   for the volume it breaks, pushes it along, and so gets slower. Cells that are used up fly off
//!   with the speed the ray has in the end.
//! - Otherwise it stops there. The fixed grid takes it as a pressure pulse into the stress field;
//!   loose bodies and dummies take the momentum.
//!
//! Every push is an inelastic one out of the energy the ray still has, so all that cells, bodies,
//! particles and dummies get can never add up to more than the gas had, and that is only a part
//! of the energy of the charge (the rest is heat and goes up in smoke).

use std::collections::BTreeMap;

use crate::crew::BodyPart;
use crate::data::{AIR, MatId};
use crate::debris::DebrisKind;
use crate::dummy::{KNOCK_NS, around};
use crate::events::EventKind;
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK, Grid};
use crate::params::SLICE_MM;
use crate::plane::Plane;
use crate::ragdoll::Push;
use crate::sim::Sim;
use std::f64::consts::TAU;

/// The one thickness of the slice, m.
const SLICE_M: f64 = SLICE_MM * 1e-3;
const AIR_KG_M3: f64 = 1.2;
/// How far the gas is drawn out on its way: the length of the cloud grows by this much of the
/// distance. (Decides how long its push lasts, and with it the pressure, not the impulse.)
const DRAWN_OUT: f64 = 0.25;
/// Rays are a cell apart at this distance, mm. (Further out a wall is hit in places.)
const RAY_REACH_MM: f64 = 1500.0;
const RAYS: (usize, usize) = (360, 4096);
/// A ray this slow does nothing more, m/s.
const SPENT_M_S: f64 = 15.0;
/// Share of the gas that particles in its way can take; the rest is for what is solid.
const FOR_DEBRIS: f64 = 0.1;
/// The pressure pulse goes this deep into a wall at once, mm. (Not a number of cells, or it would
/// carry more energy on a coarse grid.)
const PULSE_MM: f64 = 24.0;
/// The share of a falling pulse over which it first rises. (A jump of tens of GPa from one cell to
/// the next rings in the wave field, and the ringing pulls the plate apart everywhere instead of at
/// the back face.)
const RISE: f64 = 0.25;
/// How deep a column of material the gas pushes as one, at most, mm. (Deeper than any armor: past
/// that, it does not matter.)
const COLUMN_MM: f64 = 300.0;

/// Gas that stopped against a cell of the grid: its momentum, N s, and its mass, kg.
struct GasPush {
    k: usize,
    momentum: V2,
    gas_kg: f64,
}
/// Share of the gas's heat that stays on what it meets.
const WARMS: f64 = 0.5;

/// A piece of the case round a charge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Casing {
    /// Where it is, mm.
    pub at: V2,
    pub mat: MatId,
    pub kg: f64,
    /// How it moves before that, m/s.
    pub vel: V2,
}

/// What an explosion did.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Blast {
    /// What was in the charge, J.
    pub energy_j: f64,
    /// Motion given to the case, to cells (those that flew off, and the waves in the others), to
    /// loose bodies, particles and dummies, J.
    pub casing_j: f64,
    pub cells_j: f64,
    pub bodies_j: f64,
    pub debris_j: f64,
    pub crew_j: f64,
    /// Cells broken.
    pub broken: usize,
}

impl Blast {
    pub fn motion_j(&self) -> f64 {
        self.casing_j + self.cells_j + self.bodies_j + self.debris_j + self.crew_j
    }
}

/// A cloud of gas about to fly apart.
pub(crate) struct Gas {
    pub kg: f64,
    pub m_s: f64,
    pub heat_j: f64,
    /// Size of what it comes from, mm.
    pub radius_mm: f64,
    /// A blast makes waves in what it hits. A burning charge only pushes.
    pub waves: bool,
}

/// Something in the way that is not a cell of the grid.
#[derive(Clone, Copy)]
enum Thing {
    Body(usize, usize),
    Crew(CrewCell),
}

/// A cell of a dummy: which dummy, which of its pieces, which of that one's cells.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct CrewCell {
    pub dummy: usize,
    pub part: usize,
    pub cell: usize,
}

/// Bodies and dummies drawn onto the grid: the number of the thing in each cell, from 1.
struct Overlay {
    at: Plane<u32>,
    things: Vec<Thing>,
}

/// A walk along a straight line from cell to cell.
struct Walk {
    i: i64,
    j: i64,
    /// Distance along the line to the next column and the next row, and between them, mm.
    next: [f64; 2],
    each: [f64; 2],
    step: [i64; 2],
    /// How far along the current cell starts.
    t: f64,
    from: V2,
    dir: V2,
    cell: f64,
}

impl Walk {
    fn new(from: V2, dir: V2, cell: f64) -> Self {
        let mut w = Walk {
            i: 0,
            j: 0,
            next: [0.0; 2],
            each: [cell / dir.x.abs().max(1e-12), cell / dir.y.abs().max(1e-12)],
            step: [
                if dir.x < 0.0 { -1 } else { 1 },
                if dir.y < 0.0 { -1 } else { 1 },
            ],
            t: 0.0,
            from,
            dir,
            cell,
        };
        w.start(0.0);
        w
    }

    /// Begin at distance `t`.
    fn start(&mut self, t: f64) {
        let p = self.from + self.dir * t;
        self.t = t;
        self.i = (p.x / self.cell).floor() as i64;
        self.j = (p.y / self.cell).floor() as i64;
        let to = |at: i64, step: i64, x0: f64, d: f64| {
            let face = (at + (step > 0) as i64) as f64 * self.cell;
            if d.abs() < 1e-12 {
                f64::MAX
            } else {
                ((face - x0) / d).max(t)
            }
        };
        self.next = [
            to(self.i, self.step[0], self.from.x, self.dir.x),
            to(self.j, self.step[1], self.from.y, self.dir.y),
        ];
    }

    /// The next cell with something in it: its index and where the line goes in and out. None at
    /// the end of the world.
    fn next(&mut self, g: &Grid, o: &Overlay) -> Option<(usize, f64, f64)> {
        loop {
            if self.i < 0 || self.j < 0 || self.i >= g.w as i64 || self.j >= g.h as i64 {
                return None;
            }
            let (i, j) = (self.i as usize, self.j as usize);
            let tile = g.tile(g.chunk_of(i, j));
            if g.mat.is_blank(tile) && o.at.is_blank(tile) {
                // Nothing in the whole chunk: go on where the line leaves it.
                let c = CHUNK as f64 * self.cell;
                let out = |at: usize, step: i64, x0: f64, d: f64| {
                    let face = (at / CHUNK + (step > 0) as usize) as f64 * c;
                    if d.abs() < 1e-12 {
                        f64::MAX
                    } else {
                        (face - x0) / d
                    }
                };
                let t = out(i, self.step[0], self.from.x, self.dir.x).min(out(
                    j,
                    self.step[1],
                    self.from.y,
                    self.dir.y,
                ));
                self.start(t.max(self.t) + 1e-6 * self.cell);
                continue;
            }
            let k = g.idx(i, j);
            let t0 = self.t;
            let axis = (self.next[1] < self.next[0]) as usize;
            let t1 = self.next[axis];
            self.t = t1;
            self.next[axis] += self.each[axis];
            if axis == 0 {
                self.i += self.step[0];
            } else {
                self.j += self.step[1];
            }
            if g.mat[k] != AIR || o.at[k] != 0 {
                return Some((k, t0, t1));
            }
        }
    }
}

/// What has been pushed along out of a cell.
struct Swept {
    k: usize,
    kg: f64,
}

/// A pulse into a wall.
struct Pulse {
    k: usize,
    mpa: f64,
    dir: V2,
}

impl Sim {
    /// Set off `kg` of `explosive` at `at` (mm), in a case of these pieces (none: a bare charge).
    /// The charge and its case are no longer in the world: whoever calls this has taken them out.
    ///
    /// The energy is the mass times what the material's data say. A part of it moves the gas and
    /// the case (shared between them as Gurney has it, so a heavy case is slower and leaves less
    /// for the blast); the rest is heat.
    pub fn explode(&mut self, at: V2, kg: f64, explosive: MatId, casing: &[Casing]) -> Blast {
        self.explode_on(at, kg, explosive, casing, &[], 0.0)
    }

    /// `explode`, for a charge that lies on something: `on` are the cells of the grid it touches,
    /// and it lies `thick_mm` deep on them. Before its gas does anything, the detonation itself runs
    /// into them as a shock.
    pub fn explode_on(
        &mut self,
        at: V2,
        kg: f64,
        explosive: MatId,
        casing: &[Casing],
        on: &[usize],
        thick_mm: f64,
    ) -> Blast {
        let mut out = Blast::default();
        let detonates = (explosive != AIR).then(|| self.data.mat(explosive).detonates.clone());
        let Some(d) = detonates.flatten().filter(|_| kg > 0.0) else {
            return out;
        };
        out.energy_j = kg * d.energy_mj_kg as f64 * 1e6;
        self.ledger.blast_j += out.energy_j;
        let moves = out.energy_j * d.push_share as f64;
        let case_kg: f64 = casing.iter().map(|c| c.kg).sum();
        // Gurney: the case flies at v, the gas behind it at anything from 0 to v.
        let v2 = 2.0 * moves / (case_kg + 0.5 * kg);
        let mut gas_j = 0.25 * kg * v2;
        if !on.is_empty() {
            // (Out of the half of the gas's energy that goes toward what it lies on.)
            let mj_kg = d.energy_mj_kg as f64;
            let shock_j = self.shock(on, at, explosive, mj_kg, thick_mm, 0.5 * gas_j);
            out.cells_j += shock_j;
            gas_j -= shock_j;
        }
        self.emit(
            at,
            EventKind::Explosion {
                kg,
                energy_j: out.energy_j,
            },
        );
        let rho = self.prop(explosive).rho as f64;
        let radius_mm = 1e3 * (kg / (rho * SLICE_M * std::f64::consts::PI)).sqrt();
        // Each piece flies away from the charge. Where there is more of the case on one side, all of it
        // recoils from that: the pieces push each other apart, they do not push the whole along.
        let away: Vec<V2> = casing.iter().map(|c| (c.at - at).norm()).collect();
        let of_case = |f: &dyn Fn(usize) -> f64| {
            let sum: f64 = (0..casing.len()).map(|n| casing[n].kg * f(n)).sum();
            sum / case_kg.max(1e-12)
        };
        let recoil = V2::new(of_case(&|n| away[n].x), of_case(&|n| away[n].y));
        let spread = of_case(&|n| (away[n] - recoil).len2()).sqrt();
        // (As fast as makes up for that, so that the case has its energy. Not if it is all in one place.)
        let v_case = v2.sqrt() / spread.max(0.5);
        // The gas heats the case, out of its own heat: no more than half of it, so a heavy case
        // round a small charge stays far cooler than `case_heat_k`.
        let heat = out.energy_j - moves;
        let case_cp: f64 = casing
            .iter()
            .map(|c| c.kg * self.prop(c.mat).cp as f64)
            .sum();
        let case_k = (d.case_heat_k as f64).min(0.5 * heat / case_cp.max(1e-12));
        let case_heat = case_cp * case_k;
        for (c, away) in casing.iter().zip(away) {
            let push = (away - recoil) * v_case;
            let temp = AMBIENT_K + case_k as f32;
            let kind = DebrisKind::ShellFragment;
            let vel = c.vel + push;
            self.shed(c.at, vel, vel.len(), c.kg as f32, c.mat, temp, kind);
            out.casing_j += 0.5 * c.kg * push.len2();
        }
        let gas = Gas {
            kg,
            m_s: (2.0 * gas_j / kg).sqrt(),
            heat_j: heat - case_heat,
            radius_mm,
            waves: true,
        };
        self.blow(at, &gas, &mut out);
        out
    }

    /// Draw everything loose within `reach` of `from` onto the grid, mm.
    fn overlay(&self, from: V2, reach: f64) -> Overlay {
        let mut o = Overlay {
            at: Plane::new(self.grid.shift, self.grid.h + 1, 0, 0),
            things: Vec::new(),
        };
        // (A turned cell covers parts of several: a few points of each, so that there are no
        // gaps to see through.)
        let q = 0.25 * self.cell_mm;
        let mut draw = |p: V2, x: V2, thing: Thing| {
            o.things.push(thing);
            for (a, b) in [(-q, -q), (q, -q), (-q, q), (q, q)] {
                let p = p + x * a + x.perp() * b;
                if let Some((i, j)) = self.grid.cell_at(p.x, p.y) {
                    let k = self.grid.idx(i, j);
                    if o.at[k] == 0 {
                        o.at.put(k, o.things.len() as u32);
                    }
                }
            }
        };
        for (si, b) in self.bodies.iter().enumerate() {
            let near = (b.com_world() - from).len() < reach + b.radius() + self.cell_mm;
            if b.alive && !b.exited && near {
                let fr = b.frame();
                for (ci, c) in b.cells.iter().enumerate().filter(|c| c.1.alive) {
                    draw(fr.world(c), fr.d, Thing::Body(si, ci));
                }
            }
        }
        let near = around(from, from, reach + self.cell_mm);
        self.crew_cells(near, |at, x, c| draw(at, x, Thing::Crew(c)));
        o
    }

    /// Let a cloud of gas fly apart.
    pub(crate) fn blow(&mut self, at: V2, gas: &Gas, out: &mut Blast) {
        let cell = self.cell_mm;
        let rays = if gas.waves {
            ((TAU * RAY_REACH_MM / cell).ceil() as usize).clamp(RAYS.0, RAYS.1)
        } else {
            RAYS.0 / 2
        };
        let each = TAU / rays as f64;
        let gas_kg = gas.kg / rays as f64;
        let start_m_s = gas.m_s * (1.0 - FOR_DEBRIS).sqrt();
        // (Where the air on its way has slowed it down too far: it is the same for all of them.)
        let slower = (start_m_s / SPENT_M_S - 1.0).max(0.0);
        let reach = (2.0 * gas_kg * slower / (each * SLICE_M * AIR_KG_M3)).sqrt() * 1e3;
        let overlay = self.overlay(at, reach.max(gas.radius_mm));
        let warmth = WARMS * gas.heat_j / rays as f64;
        let cell_m3 = (cell * 1e-3).powi(2) * SLICE_M;
        // The air on the way and the width of a ray at some distance.
        let air = |r: f64| 0.5 * r * r * each * SLICE_M * AIR_KG_M3;
        let radius = gas.radius_mm * 1e-3;
        let bodies_before: f64 = self.kinetic_energy_j();

        let mut open = vec![f64::MAX; rays];
        let mut swept: Vec<(usize, V2)> = Vec::new();
        let mut broken: Vec<usize> = Vec::new();
        let mut pulses: Vec<Pulse> = Vec::new();
        let mut blocked_j = 0.0;
        // Where the gas stopped against the grid.
        let mut pushes: Vec<GasPush> = Vec::new();
        let mut lit: Vec<(usize, f64, f64)> = Vec::new();
        let mut hot_bodies: Vec<(usize, usize, f64, f64)> = Vec::new();
        let mut crew = CrewBlast::default();
        let mut way: Vec<Swept> = Vec::new();
        // (Momentum the gas keeps, for the ledger.)
        let mut kept = V2::ZERO;
        for (n, open) in open.iter_mut().enumerate() {
            let dir = V2::from_angle((n as f64 + 0.5) * each);
            let mut walk = Walk::new(at, dir, cell);
            let (mut kg, mut v) = (gas_kg, start_m_s);
            // How thick a layer of solid material it is pushing, m.
            let mut layer = 0.0;
            let mut met = false;
            way.clear();
            while let Some((k, t0, t1)) = walk.next(&self.grid, &overlay) {
                let r = (t0 * 1e-3).max(radius).max(0.5e-3 * cell);
                let wide = r * each;
                let face = wide * SLICE_M;
                if !met {
                    kg += air(r);
                    v *= gas_kg / kg;
                    *open = t0;
                }
                if v < SPENT_M_S {
                    break;
                }
                let long = radius + DRAWN_OUT * r + layer;
                let thing = match self.grid.mat[k] {
                    AIR => Some(overlay.things[overlay.at[k] as usize - 1]),
                    _ => None,
                };
                let first = !std::mem::replace(&mut met, true);
                let energy = 0.5 * kg * v * v;
                let (warm, kinetic) = (warmth / face, energy / face);
                // At a slant it is only the part of its speed toward the surface that presses.
                let mut square = 1.0;
                if first && thing.is_none() {
                    let normal = V2::new(self.grid.nx[k] as f64, self.grid.ny[k] as f64);
                    if normal.len2() > 0.25 {
                        square = (-normal.dot(dir)).clamp(0.2, 1.0);
                    }
                }
                let press = 2.0 * kg / (face * long) * (v * square).powi(2);
                let through = ((t1 - t0) * 1e-3).max(0.0);
                match thing {
                    None => {
                        let mat = self.grid.mat[k];
                        let p = self.props[mat as usize];
                        if first {
                            lit.push((k, warm, kinetic));
                        }
                        let integ = self.grid.integ[k] as f64;
                        if integ <= 0.0 {
                            continue; // already on its way
                        }
                        let resist = p.resist_pa as f64;
                        if press <= resist * integ.max(0.15) {
                            let v_wave = press / (p.rho as f64 * p.c as f64);
                            let mpa = p.rho as f64 * p.c as f64 * v_wave.min(v) * 1e-6;
                            pulses.push(Pulse { k, mpa, dir });
                            pushes.push(GasPush {
                                k,
                                momentum: dir * (kg * v * square),
                                gas_kg: kg * square,
                            });
                            blocked_j += energy;
                            v = 0.0;
                            break;
                        }
                        let cover = self.grid.cover[k].max(0.05) as f64;
                        let m3 = face * through * cover;
                        let cost = resist * integ * m3;
                        let paid = (energy / cost.max(1e-12)).min(1.0);
                        self.grid.integ[k] -= (paid * m3 / (cell_m3 * cover)) as f32;
                        let (i, j) = self.grid.ij(k);
                        self.grid.touch(i, j);
                        if self.grid.integ[k] <= 0.0 {
                            broken.push(k);
                        }
                        if paid < 1.0 {
                            v = 0.0;
                            break;
                        }
                        let pushed = p.rho as f64 * m3;
                        v = (2.0 * (energy - cost) / kg).sqrt() * kg / (kg + pushed);
                        kg += pushed;
                        layer += through;
                        way.push(Swept { k, kg: pushed });
                    }
                    Some(Thing::Body(si, ci)) => {
                        hot_bodies.push((si, ci, warm, kinetic));
                        let p = at + dir * t0;
                        let b = &self.bodies[si];
                        let closing = v - b.point_vel(p).dot(dir);
                        let moved = 1.0 / (1.0 / kg + b.inv_mass_at(p, dir));
                        let gas = kg - way.iter().map(|s| s.kg).sum::<f64>();
                        kept = kept + dir * (gas * v);
                        if closing > 0.0 {
                            let push = dir * (moved * closing);
                            self.push_body(si, p, push, long / v);
                            kept = kept - push;
                        }
                        v = 0.0;
                        break;
                    }
                    Some(Thing::Crew(c)) => {
                        let (mat, bears, costs, left) = self.crew_tissue(c);
                        if left <= 0.0 {
                            continue;
                        }
                        let rho = self.props[mat as usize].rho as f64;
                        let m3 = face * through;
                        let cost = costs * m3;
                        crew.meet(c, at + dir * t0, v);
                        if press <= bears || energy <= cost {
                            let p = crew.parts.last_mut().expect("just met");
                            if p.kg <= 0.0 {
                                p.kg = self.crew.dummies[c.dummy].parts[c.part].kg();
                            }
                            p.stop(kg, v, dir);
                            v = 0.0;
                            break;
                        }
                        self.tear_crew(c, (m3 / cell_m3) as f32);
                        crew.parts.last_mut().expect("just met").joules += cost;
                        let pushed = rho * m3;
                        v = (2.0 * (energy - cost) / kg).sqrt() * kg / (kg + pushed);
                        kg += pushed;
                        layer += through;
                    }
                }
            }
            if v > 0.0 {
                swept.extend(way.iter().map(|s| (s.k, dir * (s.kg * v))));
                let gas = kg - way.iter().map(|s| s.kg).sum::<f64>();
                kept = kept + dir * (gas * v);
            }
        }

        // Particles in the open.
        let budget = FOR_DEBRIS * 0.5 * gas.kg * gas.m_s * gas.m_s;
        for n in 0..self.debris.len() {
            let d = &self.debris[n];
            if !d.alive || out.debris_j > budget {
                continue;
            }
            let rel = V2::new(d.x as f64, d.y as f64) - at;
            let r = rel.len();
            let ray = (rel.angle().rem_euclid(TAU) / each) as usize % rays;
            if r > open[ray] + 0.5 * cell || r < 1e-6 {
                continue;
            }
            let dir = rel * (1.0 / r);
            let r = (r * 1e-3).max(radius);
            let cloud = gas_kg + air(r);
            let v = start_m_s * gas_kg / cloud;
            let area = (d.mass as f64 / self.props[d.mat as usize].rho as f64).powf(2.0 / 3.0);
            let on_it = cloud * (area / (r * each * SLICE_M)).min(rays as f64 / 8.0);
            let was = V2::new(d.vx as f64, d.vy as f64);
            let closing = v - was.dot(dir);
            if closing <= 0.0 || v < SPENT_M_S {
                continue;
            }
            let m = d.mass as f64;
            let new = was + dir * (closing * on_it / (on_it + m));
            let gain = 0.5 * m * (new.len2() - was.len2());
            if out.debris_j + gain > budget {
                continue;
            }
            out.debris_j += gain.max(0.0);
            kept = kept - (new - was) * m;
            let d = &mut self.debris[n];
            (d.vx, d.vy) = (new.x as f32, new.y as f32);
            d.source_speed = d.source_speed.max(new.len() as f32);
            d.resting = false;
        }
        out.bodies_j += (self.kinetic_energy_j() - bodies_before).max(0.0);
        self.ledger.gas_n_s = self.ledger.gas_n_s + kept;

        // Waves in what stood firm. (The same cell may have been hit by many rays.)
        if gas.waves {
            let pushed_j = self.push_columns(pushes, blocked_j);
            out.cells_j += pushed_j;
            let left = (0.5 * blocked_j).min(blocked_j - pushed_j).max(0.0);
            out.cells_j += self.send_pulses(pulses, left, None);
        }
        // What is hot enough, or was hit hard enough, catches fire or goes off; before the broken
        // cells go, so that their neighbours can take it up.
        let lit_by = |n: &(usize, f64, f64)| (n.1, n.2);
        for n in &lit {
            let (warm, kinetic) = lit_by(n);
            self.scorch(n.0, warm, kinetic);
        }
        for (si, ci, warm, kinetic) in hot_bodies {
            self.scorch_body(si, ci, warm, kinetic);
        }
        // What was broken flies off.
        swept.sort_by_key(|s| s.0);
        for &k in &broken {
            let (i, j) = self.grid.ij(k);
            let mat = self.grid.mat[k];
            if mat == AIR {
                continue;
            }
            let first = swept.partition_point(|s| s.0 < k);
            let all = swept[first..].iter().take_while(|s| s.0 == k);
            let push = all.fold(V2::ZERO, |sum, s| sum + s.1);
            let kg = self.props[mat as usize].rho as f64 * self.grid.cover[k] as f64 * cell_m3;
            let v = push * (1.0 / kg.max(1e-12));
            out.cells_j += 0.5 * kg * v.len2();
            // (What burns is thrown burning: it has no time to burn up first.)
            self.fire.spots.remove(&(k as u32));
            self.break_cell(i, j, v, v.len());
        }
        out.broken += broken.len();
        out.crew_j += self.end_crew_blast(crew);
    }

    /// Push a loose body and note how hard that is on it. `over` is how long the push takes, s.
    fn push_body(&mut self, si: usize, p: V2, push: V2, over: f64) {
        self.wake_body(si);
        let over = over.max(self.transit_time(si));
        let b = &mut self.bodies[si];
        b.apply_impulse(p, push);
        b.source_speed = b.source_speed.max(b.top_speed());
        // (Rays come one by one, but all at the same time.)
        b.load_force = b.load_force + push * (1.0 / over);
        b.load_at = p;
    }

    /// The detonation of a charge lying on cells `on` runs into them as a shock, taking no more than
    /// `most` joules: what it took.
    ///
    /// The pressure is that of the detonation front (Chapman-Jouguet), with the detonation speed of a
    /// condensed explosive from its energy (products with gamma = 3: D^2 = 16 E, P = rho D^2 / 4),
    /// passed into each material by the match of the two impedances: no number of its own.
    ///
    /// Behind the front the products expand and the pressure falls: at the face it is gone by about
    /// the time the detonation takes to cross the charge twice (a charge `thick_mm` deep), so the
    /// pulse in the plate rises to its peak and falls back to nothing over as far as the material's
    /// sound travels in that time. (A square pulse of the full pressure would carry several times the
    /// energy and blow the plate apart.)
    fn shock(
        &mut self,
        on: &[usize],
        at: V2,
        explosive: MatId,
        mj_kg: f64,
        thick_mm: f64,
        most: f64,
    ) -> f64 {
        let rho_e = self.prop(explosive).rho as f64;
        let det = (16.0 * mj_kg * 1e6).sqrt();
        let p_cj = rho_e * det * det / 4.0;
        let z_e = rho_e * det;
        let pulses: Vec<Pulse> = on
            .iter()
            .filter(|&&k| self.grid.mat[k] != AIR)
            .map(|&k| {
                let tp = self.props[self.grid.mat[k] as usize];
                let z = tp.rho as f64 * tp.c as f64;
                let normal = V2::new(self.grid.nx[k] as f64, self.grid.ny[k] as f64);
                let dir = if normal.len2() > 0.25 {
                    -normal.norm()
                } else {
                    (self.grid.center_of(k) - at).norm()
                };
                let mpa = p_cj * 2.0 * z / (z + z_e) * 1e-6;
                Pulse { k, mpa, dir }
            })
            .collect();
        if pulses.is_empty() {
            return 0.0;
        }
        let c = on
            .iter()
            .filter(|&&k| self.grid.mat[k] != AIR)
            .map(|&k| self.props[self.grid.mat[k] as usize].c as f64)
            .fold(0.0, f64::max);
        let long_mm = 2.0 * thick_mm.max(self.cell_mm) * c / det;
        self.send_pulses(pulses, most, Some(long_mm))
    }

    /// The gas stopped against the grid gives what it was moving along to the material it stopped
    /// on: the whole depth of it behind each place it met, down to the first open space, as one
    /// column, pushed along the face's inward normal (an inelastic push: the gas moves on with it).
    /// Its push lasts far longer than sound takes to cross a plate, so a plate takes it as a body,
    /// not as a wave: a thin plate is thrown hard and tears where the pushed part shears past the
    /// rest, and thick armor is hardly moved. Each face of the grid changes once, whatever number of
    /// columns it bounds, and never by more in all than `most` joules. What it gave the cells, J.
    fn push_columns(&mut self, mut pushes: Vec<GasPush>, most: f64) -> f64 {
        if pushes.is_empty() || most <= 0.0 {
            return 0.0;
        }
        pushes.sort_by_key(|p| p.k);
        let cell = self.cell_mm;
        // (Sum each cell's pushes: many rays meet the same cell close to the charge.)
        let mut each: Vec<GasPush> = Vec::new();
        for p in pushes {
            match each.last_mut() {
                Some(last) if last.k == p.k => {
                    last.momentum = last.momentum + p.momentum;
                    last.gas_kg += p.gas_kg;
                }
                _ => each.push(p),
            }
        }
        let up = self.grid.stride();
        // The change of each face, and how many columns asked for it (the mean is taken).
        let mut faces: [BTreeMap<usize, (f64, u32)>; 2] = [BTreeMap::new(), BTreeMap::new()];
        for p in each {
            // Into the face it met: what the gas had along the inward normal there.
            let n = V2::new(self.grid.nx[p.k] as f64, self.grid.ny[p.k] as f64);
            let dir = if n.len2() > 0.25 {
                -n.norm()
            } else if p.momentum.len2() > 0.0 {
                p.momentum.norm()
            } else {
                continue;
            };
            let ns = p.momentum.dot(dir);
            if ns <= 0.0 {
                continue;
            }
            let from = self.grid.center_of(p.k);
            // The column behind it.
            let mut column = Vec::new();
            for m in 0..(COLUMN_MM / cell).ceil() as usize {
                let at = from + dir * (m as f64 * cell);
                let Some((i, j)) = self.grid.cell_at(at.x, at.y) else {
                    break;
                };
                let q = self.grid.idx(i, j);
                if self.grid.mat[q] == AIR || i < 1 || j < 1 {
                    break;
                }
                if column.last() != Some(&q) {
                    column.push(q);
                }
            }
            let kg: f64 = column.iter().map(|&q| self.cell_kg(q)).sum();
            if kg <= 0.0 {
                continue;
            }
            let v = dir * (ns / (kg + p.gas_kg));
            for (axis, (dv, next)) in [(v.x, 1), (v.y, up)].into_iter().enumerate() {
                for &q in &column {
                    for f in [q, q + next] {
                        let e = faces[axis].entry(f).or_insert((0.0, 0));
                        *e = (e.0 + dv, e.1 + 1);
                    }
                }
            }
        }
        // What the cells next to the changed faces gain (each moves at the mean of its two faces).
        let mut touched: BTreeMap<usize, V2> = BTreeMap::new();
        for (axis, next) in [(0, 1), (1, up)] {
            for (&f, &(sum, n)) in &faces[axis] {
                let dv = 0.5 * sum / n as f64;
                for q in [f.wrapping_sub(next), f] {
                    let (i, j) = self.grid.ij(q);
                    if i < self.grid.w && j < self.grid.h && self.grid.mat[q] != AIR {
                        let t = touched.entry(q).or_insert(V2::ZERO);
                        if axis == 0 {
                            t.x += dv;
                        } else {
                            t.y += dv;
                        }
                    }
                }
            }
        }
        let gained: f64 = touched
            .iter()
            .map(|(&q, dv)| 0.5 * self.cell_kg(q) * dv.len2())
            .sum();
        if gained <= 0.0 {
            return 0.0;
        }
        // (Never more than the gas brought.)
        let scale = (most / gained).min(1.0).sqrt();
        for (axis, plane) in [&mut self.grid.vx, &mut self.grid.vy]
            .into_iter()
            .enumerate()
        {
            for (&f, &(sum, n)) in &faces[axis] {
                plane[f] += (scale * sum / n as f64) as f32;
            }
        }
        for &q in touched.keys() {
            let (i, j) = self.grid.ij(q);
            self.grid.activate(i, j);
        }
        gained * scale * scale
    }

    /// Pressure pulses into the stress field, that take no more than `most` joules: as deep as
    /// `PULSE_MM` at the same pressure, or, given `falling_mm`, falling to nothing over that.
    fn send_pulses(&mut self, mut pulses: Vec<Pulse>, most: f64, falling_mm: Option<f64>) -> f64 {
        let cell = self.cell_mm;
        pulses.sort_by(|a, b| a.k.cmp(&b.k).then(b.mpa.total_cmp(&a.mpa)));
        pulses.dedup_by_key(|p| p.k);
        // The cells under each, as far as it goes in.
        let mut all: Vec<Pulse> = Vec::new();
        for p in &pulses {
            let from = self.grid.center_of(p.k);
            let deep = (falling_mm.unwrap_or(PULSE_MM) / cell).round().max(1.0) as usize;
            let mut last = usize::MAX;
            for n in 0..deep {
                let mpa = match falling_mm {
                    Some(l) => {
                        let x = (n as f64 + 0.5) * cell;
                        let rise = RISE * l;
                        p.mpa * (x / rise).min((l - x) / (l - rise)).clamp(0.0, 1.0)
                    }
                    None => p.mpa,
                };
                let at = from + p.dir * (n as f64 * cell);
                let Some((i, j)) = self.grid.cell_at(at.x, at.y) else {
                    break;
                };
                let k = self.grid.idx(i, j);
                if self.grid.mat[k] == AIR || i < 1 || j < 1 {
                    break;
                }
                if k != last {
                    all.push(Pulse { k, mpa, ..*p });
                }
                last = k;
            }
        }
        all.sort_by(|a, b| a.k.cmp(&b.k).then(b.mpa.total_cmp(&a.mpa)));
        all.dedup_by_key(|p| p.k);
        // A wave going one way has as much energy in its motion as in its pressure.
        let m3 = (cell * 1e-3).powi(2) * SLICE_M;
        let energy = |sim: &Sim, p: &Pulse| {
            let bulk = sim.props[sim.grid.mat[p.k] as usize].bulk_mpa as f64;
            p.mpa * p.mpa / bulk * 1e6 * m3 * sim.grid.cover[p.k] as f64
        };
        let total: f64 = all.iter().map(|p| energy(self, p)).sum();
        let share = (most / total.max(1e-12)).min(1.0);
        let scale = share.sqrt();
        let up = self.grid.stride();
        for p in &all {
            let tp = self.props[self.grid.mat[p.k] as usize];
            let mpa = (p.mpa * scale) as f32;
            if mpa <= self.grid.p[p.k] {
                continue;
            }
            self.grid.p[p.k] = mpa;
            let v = p.dir * (mpa as f64 * 1e6 / (tp.rho as f64 * tp.c as f64));
            for (plane, v, next) in [
                (&mut self.grid.vx, v.x as f32, 1),
                (&mut self.grid.vy, v.y as f32, up),
            ] {
                for f in [p.k, p.k + next] {
                    if v.abs() > plane[f].abs() {
                        plane[f] = v;
                    }
                }
            }
            let (i, j) = self.grid.ij(p.k);
            self.grid.activate(i, j);
        }
        total * share
    }
}

/// What a blast does to parts of dummies, summed up over its rays.
#[derive(Default)]
struct CrewBlast {
    parts: Vec<PartBlast>,
}

struct PartBlast {
    dummy: usize,
    part: usize,
    at: V2,
    /// Fastest gas that met it, m/s.
    speed: f64,
    /// What tearing it cost, J.
    joules: f64,
    push: V2,
    /// How fast it is going by now, m/s.
    v: V2,
    kg: f64,
}

impl CrewBlast {
    /// The part that `c` is of, last in the list.
    fn meet(&mut self, c: CrewCell, at: V2, speed: f64) {
        let known = |p: &PartBlast| (p.dummy, p.part) == (c.dummy, c.part);
        match self.parts.iter().position(known) {
            Some(n) => {
                let last = self.parts.len() - 1;
                self.parts.swap(n, last);
                let p = &mut self.parts[last];
                p.speed = p.speed.max(speed);
            }
            None => self.parts.push(PartBlast {
                dummy: c.dummy,
                part: c.part,
                at,
                speed,
                joules: 0.0,
                push: V2::ZERO,
                v: V2::ZERO,
                kg: 0.0,
            }),
        }
    }
}

impl PartBlast {
    /// A ray of `kg` at `v` ends in it.
    fn stop(&mut self, kg: f64, v: f64, dir: V2) {
        let closing = v - self.v.dot(dir);
        if closing > 0.0 {
            let push = dir * (closing / (1.0 / kg + 1.0 / self.kg));
            self.push = self.push + push;
            self.v = self.v + push * (1.0 / self.kg);
        }
    }
}

// ---- how a blast gets at the dummies ----

/// A piece of a dummy that gets less than this, J, was not hit.
const LEAST_HIT_J: f64 = 1.0;

impl Sim {
    /// Every cell that is still there of the pieces of dummies that come near that box: its middle,
    /// which way it is turned, and which it is.
    fn crew_cells(&self, near: (V2, V2), mut each: impl FnMut(V2, V2, CrewCell)) {
        for (dummy, st) in self.crew.stances.iter().enumerate() {
            for s in st.spots.iter().filter(|s| s.near(near)) {
                let (part, p) = (s.n, &self.crew.dummies[dummy].parts[s.n]);
                for cell in (0..p.cells.mat.len()).filter(|&q| p.has(q)) {
                    let at = s.world(p.cells.center(cell));
                    each(at, s.x, CrewCell { dummy, part, cell });
                }
            }
        }
    }

    /// Material of a dummy's cell, the pressure it bears and what it costs to tear, both Pa, and
    /// how much of it is left.
    fn crew_tissue(&self, c: CrewCell) -> (MatId, f64, f64, f32) {
        let p = &self.crew.dummies[c.dummy].parts[c.part];
        let (mat, left) = (p.cells.mat[c.cell], p.left.get(c.cell));
        let inner = self.props[mat as usize].resist_pa * p.cells.tough[c.cell];
        // (The skin is on the outside, and has to go first. Of a coarse cell it is only a part.)
        let skin = (left + p.cells.skin[c.cell] - 1.0).max(0.0);
        let of_skin = self.props[p.cells.skin_mat as usize].resist_pa;
        let bears = if skin > 0.0 {
            inner.max(of_skin)
        } else {
            inner
        };
        let costs = skin * of_skin + (1.0 - skin) * inner;
        (mat, bears as f64, costs as f64, left)
    }

    fn tear_crew(&mut self, c: CrewCell, share: f32) {
        self.crew.dummies[c.dummy].parts[c.part].take(c.cell, share);
        self.hurt(c.dummy, c.part);
    }

    /// The dummies feel it: what was torn counts, and they are thrown. Returns the energy of
    /// that motion, J.
    fn end_crew_blast(&mut self, blast: CrewBlast) -> f64 {
        let mut total = 0.0;
        let mut parts = blast.parts;
        parts.sort_by_key(|p| (p.dummy, p.part));
        for all in parts.chunk_by(|a, b| a.dummy == b.dummy) {
            let k = all[0].dummy;
            // (Hard enough to knock one over that holds its pose?)
            let push: f64 = all.iter().map(|p| p.push.len()).sum();
            if push >= KNOCK_NS {
                self.let_go(k);
            }
            for p in all {
                // (One it only tore at has not been given a mass: nothing pushed it.)
                let thrown = if p.kg > 0.0 {
                    0.5 * p.push.len2() / p.kg
                } else {
                    0.0
                };
                total += thrown;
                self.blast_hits_piece(p, p.joules + thrown);
            }
        }
        self.after_hits();
        total
    }

    /// A blast has thrown a piece of a dummy (and torn at it), and left so much energy there, J.
    fn blast_hits_piece(&mut self, p: &PartBlast, energy_j: f64) {
        let push = Push {
            piece: p.part,
            at: p.at,
            impulse: p.push,
            speed: p.speed,
        };
        self.crew.pushes.push((p.dummy, push));
        let (dummy, d) = (p.dummy as u16 + 1, &self.crew.dummies[p.dummy]);
        let (part, state) = (BodyPart::ALL[d.parts[p.part].of], d.state);
        let r = self.report.crew_result(dummy);
        r.energy_j += energy_j;
        r.state = state;
        if energy_j < LEAST_HIT_J {
            return;
        }
        r.hits += 1;
        self.emit(
            p.at,
            EventKind::CrewHit {
                dummy,
                part,
                speed: p.speed,
                energy_j,
                dir: p.push.norm(),
            },
        );
    }
}
