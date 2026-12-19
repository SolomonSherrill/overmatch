//! Fire: propellant and fuel that burn, and filler that goes off.
//!
//! What catches fire, and when, is in the material data. A burning cell is at the temperature of
//! its flame (so it glows, and heats what it touches through the ordinary heat flow), shrinks, and
//! is gone after its time. The fire passes to its neighbours at a set speed, not from step to
//! step, so a rack burns as long with large cells as with small ones. Filler goes off a whole
//! joined block at once.
//!
//! All of it is second to the shot: nothing here has a part in how fast a recording plays.

use crate::blast::{Blast, Gas};
use crate::data::{AIR, MatId};
use crate::debris::DebrisKind;
use crate::events::EventKind;
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK};
use crate::params::SLICE_MM;
use crate::shell::{Body, BodyKind};
use crate::sim::Sim;
use crate::tank::{ModuleKind, owner};
use std::collections::BTreeMap;

/// Fires are looked after this often, s.
const TICK_S: f64 = 1e-3;
/// The gas of a fire pushes in puffs, this many ticks apart.
const PUFF_TICKS: u32 = 4;
/// What "a blow of so many joules" means for a blast, which hits a whole surface: that much on the
/// face of a fragment of this size, m^2. (20 mm of the slice.)
const BLOW_M2: f64 = 20e-3 * SLICE_MM * 1e-3;
/// Hot gas that brushes over something heats a film this thick, m.
const FILM_M: f64 = 2e-4;

/// One burning spot.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Spot {
    /// Time it has left, and had, s.
    left: f32,
    whole: f32,
    /// How full the cell was.
    cover: f32,
    /// Time until it sets its neighbours alight, s, and whether it has.
    passes: f32,
    passed: bool,
    /// Chemical energy it has left to give, J. Its flame and the push of its gas are paid from
    /// this, and once it is spent the cell is no longer kept at its flame's temperature.
    fuel_j: f32,
}

/// Everything that burns or is about to go off. (State: hashed as soon as there is any.)
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Fire {
    /// By cell.
    pub(crate) spots: BTreeMap<u32, Spot>,
    /// How long filler has been next to a flame, and may be, s.
    beside: BTreeMap<u32, (f32, f32)>,
    /// What one fragment or body (first: which) has left in a material so far, J.
    struck: BTreeMap<(u64, MatId), f64>,
    /// Cells of filler that go off in the next step.
    due: Vec<u32>,
    /// Burning loose pieces, by the id of the body: time left, s, and the chemical energy left
    /// to keep their flame, J.
    bodies: BTreeMap<u32, (f32, f64)>,
    /// What has caught fire so far, by owner number.
    lit: Vec<u16>,
    acc: f64,
    ticks: u32,
    /// Gas since the last puff: kg and J.
    gas: (f64, f64),
}

/// Who struck something.
#[derive(Clone, Copy)]
pub(crate) enum Striker {
    Fragment(u32),
    Body(u32),
}

impl Fire {
    /// Is cell `k` on fire?
    pub(crate) fn burns_at(&self, k: usize) -> bool {
        self.spots.contains_key(&(k as u32))
    }

    /// Nothing has ever burnt, or been struck that could.
    pub fn is_none(&self) -> bool {
        *self == Fire::default()
    }

    /// Something burns, or is about to go off.
    pub fn burning(&self) -> bool {
        !(self.spots.is_empty() && self.due.is_empty() && self.bodies.is_empty())
    }

    /// Is this loose piece alight?
    pub(crate) fn burns(&self, body: u32) -> bool {
        self.bodies.contains_key(&body)
    }

    /// A piece (`share` of its mass) has come off a loose piece: if that burns, the piece burns
    /// on for as long, with its share of the fuel.
    pub(crate) fn split_off(&mut self, whole: u32, piece: u32, share: f64) {
        if let Some((left, fuel)) = self.bodies.get(&whole).copied() {
            let share = share.clamp(0.0, 1.0);
            self.bodies.insert(whole, (left, fuel * (1.0 - share)));
            self.bodies.insert(piece, (left, fuel * share));
        }
    }

    /// Forget who struck what: a new shot.
    pub(crate) fn new_shot(&mut self) {
        self.struck.clear();
    }

    /// Cells were taken away from outside, and what they belonged to.
    pub(crate) fn taken_away(&mut self, cells: &[usize], mine: impl Fn(u16) -> bool) {
        for &k in cells {
            self.spots.remove(&(k as u32));
            self.beside.remove(&(k as u32));
        }
        self.lit.retain(|&o| !mine(o));
    }

    pub(crate) fn renumber(&mut self, new: impl Fn(u16) -> u16) {
        self.lit.iter_mut().for_each(|o| *o = new(*o));
    }
}

impl Sim {
    /// Has the ammunition of tank `t` cooked off: is or was there fire in a rack of it, or has a
    /// shell in one gone off?
    pub fn cooked_off(&self, t: usize) -> bool {
        let Some(tank) = self.modules.get(t) else {
            return false;
        };
        let mut racks = tank.modules.iter();
        racks.any(|m| m.kind == ModuleKind::AmmoRack && self.fire.lit.contains(&m.owner))
    }

    /// Any fire still burning.
    pub fn on_fire(&self) -> bool {
        self.fire.burning()
    }

    /// Below which stress, MPa, and speed, m/s, waves have died down. With a fire burning after the
    /// shot, pieces keep dropping and charges going off for seconds: what is left of those waves
    /// when they are far too weak to hurt anything is not worth following.
    pub(crate) fn quiet(&self) -> (f32, f32) {
        if self.fire.burning() && self.report.outcome.is_some() {
            (5.0, 0.2)
        } else {
            (0.5, 0.02)
        }
    }

    /// A fire eats the ground from under loose pieces and blows them about, dozens of them for
    /// seconds. One this slow needs no fine steps for what it touches: it moves by a fraction of
    /// a cell at a time anyway, and makes no waves that could break anything (steel on steel at
    /// 25 m/s: some 500 MPa, half of what it takes).
    pub(crate) fn drifts(&self, b: &Body) -> bool {
        self.fire.burning() && self.is_loose(b) && b.top_speed() < 25.0
    }

    /// A chunk, or a shell that has done what it was fired for.
    fn is_loose(&self, b: &Body) -> bool {
        b.kind == BodyKind::Chunk || self.report.outcome.is_some()
    }

    pub(crate) fn fire_dt(&self) -> f64 {
        if self.fire.burning() {
            TICK_S
        } else {
            f64::MAX
        }
    }

    /// Something caught fire or went off: tell, once for each thing.
    fn report_lit(&mut self, k_at: V2, o: u16, material: MatId) {
        if self.fire.lit.contains(&o) {
            return;
        }
        self.fire.lit.push(o);
        self.emit(k_at, EventKind::Ignited { owner: o, material });
        let Some((t, _)) = owner::tank(o) else { return };
        let modules = self.modules.get(t).map(|m| &m.modules);
        let rack = modules.and_then(|all| {
            let mut racks = all.iter().filter(|m| m.kind == ModuleKind::AmmoRack);
            racks.find(|m| m.owner == o).map(|m| m.index)
        });
        if let Some(module) = rack {
            let (tank, module) = (t as u16, module as u16);
            self.emit(k_at, EventKind::CookOff { tank, module });
        }
    }

    /// Set cell `k` alight, or off. Nothing happens if it cannot burn, or does.
    pub fn ignite(&mut self, k: usize) {
        self.ignite_after(k, 0.0);
    }

    /// `late`: how long ago the fire got here, s. (It is only looked after now and then, and would
    /// be slower the more cells there are to pass through.)
    fn ignite_after(&mut self, k: usize, late: f32) {
        let m = self.grid.mat[k];
        if m == AIR {
            return;
        }
        let def = self.data.mat(m);
        if let Some(b) = def.burns.clone() {
            if self.fire.spots.contains_key(&(k as u32)) {
                return;
            }
            let whole = b.burn_s * (1.0 + b.varies * (2.0 * self.rng.f32() - 1.0));
            let mut spot = Spot {
                left: whole,
                whole,
                cover: self.grid.cover[k],
                passes: self.cell_mm as f32 * 1e-3 / b.spreads_m_s.max(1e-3) - late,
                passed: false,
                fuel_j: (self.cell_kg_at(k) * b.energy_mj_kg as f64 * 1e6) as f32,
            };
            let t = self.pin(k, &mut spot);
            self.fire.spots.insert(k as u32, spot);
            self.flame(k, t);
        } else if def.detonates.is_some() {
            if self.fire.due.contains(&(k as u32)) {
                return;
            }
            self.fire.due.push(k as u32);
        } else {
            return;
        }
        self.report_lit(self.grid.center_of(k), self.grid.owner[k], m);
    }

    fn flame(&mut self, k: usize, kelvin: f32) {
        self.grid.temp[k] = kelvin;
        let (i, j) = self.grid.ij(k);
        self.grid.heat_flag(i, j);
        self.grid.touch(i, j);
    }

    /// Set alight what is left at cell `k` or next to it of `m`: the cell itself may just have been
    /// broken.
    fn ignite_near(&mut self, k: usize, m: MatId) {
        let up = self.grid.stride();
        let around = [
            k,
            k - 1,
            k + 1,
            k - up,
            k + up,
            k - up - 1,
            k - up + 1,
            k + up - 1,
            k + up + 1,
        ];
        if let Some(k) = around.into_iter().find(|&k| self.grid.mat[k] == m) {
            self.ignite(k);
        }
    }

    /// A fragment or a body has left `joules` in cell `k`, which is (or was) of `m`. All it leaves in
    /// the same stuff counts together: a fragment spends itself over several cells, more of them
    /// the smaller they are.
    pub(crate) fn strike(&mut self, by: Striker, k: usize, m: MatId, joules: f64) {
        let most = self.props[m as usize].ignite_j as f64;
        if most <= 0.0 || joules <= 0.0 {
            return;
        }
        let by = match by {
            Striker::Fragment(id) => id as u64,
            Striker::Body(id) => 1 << 32 | id as u64,
        };
        let sum = self.fire.struck.entry((by, m)).or_insert(0.0);
        *sum += joules;
        if *sum > most {
            self.ignite_near(k, m);
        }
    }

    /// A fragment of `kg` at `kelvin` is in cell `k`, of `m`: hot enough, and with enough heat in
    /// it, to set that alight?
    pub(crate) fn touch_hot(&mut self, k: usize, m: MatId, kg: f64, of: MatId, kelvin: f32) {
        let p = &self.props[m as usize];
        // (Filler takes heat right through it, or a hard blow: a touch does not set it off.)
        if p.ignite_k <= 0.0 || kelvin < p.ignite_k || p.beside_fire {
            return;
        }
        let heat = kg * self.props[of as usize].cp as f64 * (kelvin - p.ignite_k) as f64;
        if heat >= p.pilot_j as f64 {
            self.ignite_near(k, m);
        }
    }

    /// The gas of an explosion has washed over cell `k`: `warm` J/m^2 of heat, after a blow of
    /// `kinetic` J/m^2.
    pub(crate) fn scorch(&mut self, k: usize, warm: f64, kinetic: f64) {
        let m = self.grid.mat[k];
        if m == AIR {
            return;
        }
        let p = self.props[m as usize];
        if self.would_light(m, warm, kinetic) {
            self.ignite(k);
            return;
        }
        // (The heat per area goes into the cell over its depth.)
        let rise = warm / (p.rho as f64 * p.cp as f64 * self.cell_mm * 1e-3);
        let t = (self.grid.temp[k] as f64 + rise).min(p.melt_k as f64);
        self.grid.temp[k] = self.grid.temp[k].max(t as f32);
        let (i, j) = self.grid.ij(k);
        self.grid.heat_flag(i, j);
    }

    fn would_light(&self, m: MatId, warm: f64, kinetic: f64) -> bool {
        let p = &self.props[m as usize];
        let film = AMBIENT_K as f64 + warm / (p.rho as f64 * p.cp as f64 * FILM_M);
        // (Filler is not set off by a hot skin: it takes heat right through it, which it gets
        // below, or a hard blow.)
        (p.ignite_k > 0.0 && film >= p.ignite_k as f64 && !p.beside_fire)
            || (p.ignite_j > 0.0 && kinetic * BLOW_M2 > p.ignite_j as f64)
    }

    /// The same for a cell of a loose body.
    pub(crate) fn scorch_body(&mut self, si: usize, ci: usize, warm: f64, kinetic: f64) {
        let c = &self.bodies[si].cells[ci];
        let p = self.props[c.mat as usize];
        let t = if self.would_light(c.mat, warm, kinetic) {
            p.ignite_k
        } else {
            // (Or it warms as a cell of the grid would, which in time may do it.)
            let rise = warm / (p.rho as f64 * p.cp as f64 * self.cell_mm * 1e-3);
            (c.temp as f64 + rise).min(p.melt_k as f64) as f32
        };
        let b = &mut self.bodies[si];
        if t > b.cells[ci].temp {
            b.cells[ci].temp = t;
            b.hot = true;
        }
    }

    /// See what has become hot enough to catch fire. Goes with every step of the heat flow.
    pub(crate) fn find_fires(&mut self) {
        let can = |m: usize| self.props[m].ignite_k > 0.0 && self.grid.has(m as MatId);
        if (1..self.props.len()).any(can) {
            let mut lit = Vec::new();
            let g = &self.grid;
            for c in g.chunk_hot.iter() {
                let tile = g.tile(c);
                if g.mat.uniform(tile) == Some(AIR) {
                    continue;
                }
                let (mats, temps) = (g.mat.page(tile), g.temp.page(tile));
                for (q, (&m, &t)) in mats.iter().zip(temps).enumerate() {
                    let at = self.props[m as usize].ignite_k;
                    if at > 0.0 && t >= at {
                        let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
                        lit.push(g.idx(cx * CHUNK + q % CHUNK, cy * CHUNK + q / CHUNK));
                    }
                }
            }
            lit.retain(|&k| !self.fire.spots.contains_key(&(k as u32)));
            lit.into_iter().for_each(|k| self.ignite(k));
        }
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            if !b.alive || b.exited || !b.hot || self.fire.bodies.contains_key(&b.id) {
                continue;
            }
            let hot = b.cells.iter().find(|c| {
                let at = self.props[c.mat as usize].ignite_k;
                c.alive && at > 0.0 && c.temp >= at
            });
            let Some(c) = hot else { continue };
            let (at, o, m, id) = (b.cell_world(c), c.owner, c.mat, b.id);
            // (It may have burnt for a while as part of something.)
            let (mut full, mut n) = (0.0, 0.0);
            for c in b.cells.iter().filter(|c| c.alive && c.mat == m) {
                (full, n) = (full + c.cover, n + 1.0);
            }
            // (Filler in it goes off at once.)
            let def = self.data.mat(m);
            let burns = def.burns.as_ref();
            let (burn_s, varies) = burns.map_or((0.0, 0.0), |b| (b.burn_s, b.varies));
            let left = burn_s * (full / n) * (1.0 + varies * (2.0 * self.rng.f32() - 1.0));
            self.report_lit(at, o, m);
            if self.is_grain(si) {
                self.scatter_grain(si, burn_s - left);
            } else {
                let fuel = self.bodies[si].cells.iter().filter(|c| c.alive);
                let fuel = fuel.filter_map(|c| {
                    Some(c.mass * self.data.mat(c.mat).burns.as_ref()?.energy_mj_kg as f64 * 1e6)
                });
                self.fire.bodies.insert(id, (left, fuel.sum()));
            }
        }
    }

    /// A small loose piece of nothing but what burns.
    fn is_grain(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let mut cells = b.cells.iter().filter(|c| c.alive);
        !b.keeps_body() && cells.all(|c| self.props[c.mat as usize].flame_k > 0.0)
    }

    /// A grain that burns flies on as a particle: one that is a body would rattle about between
    /// others for as long as it burns, and every touch takes thousands of fine steps.
    fn scatter_grain(&mut self, si: usize, age: f32) {
        let b = &mut self.bodies[si];
        b.alive = false;
        let (at, v, kg) = (b.com_world(), b.vel, b.mass as f32);
        let mat = b.cells.iter().find(|c| c.alive).map_or(AIR, |c| c.mat);
        let p = &self.props[mat as usize];
        let flame = p.flame_k;
        let warmed = b.cells.iter().filter(|c| c.alive);
        let warmed = warmed.map(|c| c.mass * p.cp as f64 * (flame - c.temp).max(0.0) as f64);
        self.ledger.burnt_j += warmed.sum::<f64>();
        let new = self.debris.len();
        self.throw(at, v, v.len(), kg, mat, flame, DebrisKind::Spall);
        self.debris[new..].iter_mut().for_each(|d| d.age = age);
    }

    /// Fires burn on, and what is due goes off.
    pub(crate) fn step_fire(&mut self, dt: f64) {
        if !self.fire.burning() {
            return;
        }
        for k in std::mem::take(&mut self.fire.due) {
            self.detonate(k as usize);
        }
        self.fire.acc += dt;
        while self.fire.acc >= TICK_S * 0.999 {
            self.fire.acc = (self.fire.acc - TICK_S).max(0.0);
            self.burn_cells(TICK_S as f32);
            self.burn_bodies(TICK_S as f32);
            self.loose_beside_fire(TICK_S as f32);
            self.burn_particles();
            self.fire.ticks += 1;
            if self.fire.ticks.is_multiple_of(PUFF_TICKS) {
                self.puff();
            }
        }
    }

    fn burn_cells(&mut self, dt: f32) {
        let up = self.grid.stride();
        // (What is left of them changes in the rhythm of the puffs: whoever lies on burning
        // ground looks at it again each time.)
        let beat = (self.fire.ticks + 1).is_multiple_of(PUFF_TICKS);
        let spots = std::mem::take(&mut self.fire.spots);
        let mut next: Vec<(usize, f32)> = Vec::new();
        let mut beside: Vec<usize> = Vec::new();
        let mut gone: Vec<usize> = Vec::new();
        let m2 = (self.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3;
        let mut keep = BTreeMap::new();
        for (k, mut s) in spots {
            let k = k as usize;
            let m = self.grid.mat[k];
            let p = self.props[m as usize];
            // (Shot away, or moved: if it is still hot it is found again where it went.)
            if m == AIR || p.flame_k <= 0.0 {
                continue;
            }
            let burnt = dt.min(s.left.max(0.0)) / s.whole;
            let kg = p.rho as f64 * m2 * (s.cover * burnt) as f64;
            let push = (kg * p.burn_push_j as f64).min(s.fuel_j.max(0.0) as f64);
            s.fuel_j -= push as f32;
            self.ledger.burnt_j += push;
            self.fire.gas.0 += kg;
            self.fire.gas.1 += push;
            s.left -= dt;
            let around = [k - 1, k + 1, k - up, k + up];
            // (Any flame: burning fuel heats filler as burning powder does.)
            for q in around {
                if self.props[self.grid.mat[q] as usize].beside_fire {
                    beside.push(q);
                }
            }
            if !s.passed {
                s.passes -= dt;
                if s.passes <= 1e-6 {
                    s.passed = true;
                    let burns = |q: &usize| self.props[self.grid.mat[*q] as usize].flame_k > 0.0;
                    let late = (-s.passes).clamp(0.0, dt);
                    next.extend(around.into_iter().filter(burns).map(|q| (q, late)));
                }
            }
            if beat {
                if s.left <= 0.0 {
                    // (What it had not given yet goes up in smoke, out of the sim.)
                    gone.push(k);
                    continue;
                }
                self.grid.cover[k] = (s.cover * s.left / s.whole).max(0.05);
                let t = self.pin(k, &mut s);
                self.flame(k, t);
            } else {
                self.grid.temp[k] = self.pin(k, &mut s);
            }
            keep.insert(k as u32, s);
        }
        self.fire.spots = keep;
        for &k in &gone {
            let (i, j) = self.grid.ij(k);
            self.grid.clear_cell(i, j);
            self.removed_since_islands += 1;
            self.report.cells_destroyed += 1;
        }
        for &k in &gone {
            let (i, j) = self.grid.ij(k);
            self.grid.recompute_normals(i, j, 1);
        }
        // (A flame faster than a cell in a tick gets no further than one: as fast as it goes.)
        for (k, late) in next {
            self.ignite_after(k, late);
        }
        beside.sort_unstable();
        beside.dedup();
        for k in beside {
            let known = self.fire.beside.get(&(k as u32)).copied();
            let (time, most) = known.unwrap_or_else(|| {
                let d = self.data.mat(self.grid.mat[k]).detonates.as_ref();
                let (s, varies) = d.map_or((0.0, 0.0), |d| (d.beside_fire_s, d.varies));
                (0.0, s * (1.0 + varies * (2.0 * self.rng.f32() - 1.0)))
            });
            self.fire.beside.insert(k as u32, (time + dt, most));
            if time + dt >= most {
                self.ignite(k);
            }
        }
    }

    /// A burning cell that is blown or shot apart is grains in a hot gas: they burn up at once
    /// instead of flying about as particles. False if it does not burn.
    pub(crate) fn burns_up(&mut self, k: usize) -> bool {
        let Some(s) = self.fire.spots.remove(&(k as u32)) else {
            return false;
        };
        let p = self.props[self.grid.mat[k] as usize];
        let m2 = (self.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3;
        let kg = p.rho as f64 * m2 * (s.cover * s.left / s.whole) as f64;
        // (What does not push goes up in smoke, out of the sim.)
        let push = (kg * p.burn_push_j as f64).min(s.fuel_j.max(0.0) as f64);
        self.ledger.burnt_j += push;
        self.fire.gas.0 += kg;
        self.fire.gas.1 += push;
        let (i, j) = self.grid.ij(k);
        self.grid.clear_cell(i, j);
        self.grid.recompute_normals(i, j, 2);
        self.removed_since_islands += 1;
        self.report.cells_destroyed += 1;
        // (It flashes over to what is next to it.)
        let up = self.grid.stride();
        for q in [k - 1, k + 1, k - up, k + up] {
            if self.props[self.grid.mat[q] as usize].flame_k > 0.0 {
                self.ignite(q);
            }
        }
        true
    }

    /// Particles of something that burns, if they are hot enough: they glow, and are gone after as
    /// long as a cell would be. (Paid for once, when lit: see `every_flame_holds_less_than_its_fuel`
    /// in tests/ledger.rs.)
    fn burn_particles(&mut self) {
        for d in self.debris.iter_mut().filter(|d| d.alive) {
            let p = &self.props[d.mat as usize];
            if p.flame_k > 0.0 && d.temp >= p.ignite_k {
                // (A burning particle does not cool while there is a fire, so it is warmed to its
                // flame once: that is what its fuel gives the sim.)
                let warmed = (p.flame_k - d.temp).max(0.0) as f64;
                self.ledger.burnt_j += d.mass as f64 * p.cp as f64 * warmed;
                d.temp = p.flame_k;
                d.alive = d.age < p.burn_s;
            }
        }
    }

    /// Mass of what is in cell `k`, kg.
    fn cell_kg_at(&self, k: usize) -> f64 {
        let p = &self.props[self.grid.mat[k] as usize];
        p.rho as f64 * (self.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3 * self.grid.cover[k] as f64
    }

    /// The temperature burning cell `k` is at once warmed back to its flame, as far as what it
    /// has left to burn pays for (counted as set free).
    fn pin(&mut self, k: usize, s: &mut Spot) -> f32 {
        let p = self.props[self.grid.mat[k] as usize];
        let (t, heat_cap) = (self.grid.temp[k], self.cell_kg_at(k) * p.cp as f64);
        let need = heat_cap * (p.flame_k - t).max(0.0) as f64;
        let pay = need.min(s.fuel_j.max(0.0) as f64);
        s.fuel_j -= pay as f32;
        self.ledger.burnt_j += pay;
        if pay >= need {
            p.flame_k.max(t)
        } else {
            t + (pay / heat_cap.max(1e-12)) as f32
        }
    }

    /// A loose piece burns as a whole.
    fn burn_bodies(&mut self, dt: f32) {
        for (id, (left, mut fuel)) in std::mem::take(&mut self.fire.bodies) {
            let Some(si) = self.bodies.iter().position(|b| b.id == id && b.alive) else {
                continue;
            };
            let left = left - dt;
            let filler = self.body_filler(si);
            if left > 0.0 && filler.is_none() {
                // (Kept at its flame while its fuel lasts, as a burning cell is.)
                for c in &mut self.bodies[si].cells {
                    let p = &self.props[c.mat as usize];
                    if c.alive && p.flame_k > 0.0 {
                        let heat_cap = c.mass * p.cp as f64;
                        let pay =
                            (heat_cap * (p.flame_k - c.temp).max(0.0) as f64).min(fuel.max(0.0));
                        fuel -= pay;
                        self.ledger.burnt_j += pay;
                        c.temp += (pay / heat_cap.max(1e-12)) as f32;
                    }
                }
                self.fire.bodies.insert(id, (left, fuel));
                continue;
            }
            let props = &self.props;
            let b = &mut self.bodies[si];
            let mut lost = Vec::new();
            for (ci, c) in b.cells.iter_mut().enumerate() {
                let p = &props[c.mat as usize];
                if c.alive && (p.flame_k > 0.0 || p.beside_fire) {
                    c.alive = false;
                    lost.push(ci);
                }
            }
            if b.alive_cells() == 0 {
                b.alive = false;
            } else {
                b.recompute_after_loss(&lost);
                self.part_body(si);
            }
            self.report.cells_destroyed += lost.len();
            if let Some((at, kg, m)) = filler {
                self.go_off(at, kg, m);
            }
        }
    }

    /// The filler in a loose piece: where, how much and what it is.
    pub(crate) fn body_filler(&self, si: usize) -> Option<(V2, f64, MatId)> {
        let b = &self.bodies[si];
        let filler = b.cells.iter();
        let filler = filler.filter(|c| c.alive && self.props[c.mat as usize].beside_fire);
        let (mut kg, mut sum, mut mat) = (0.0, V2::ZERO, AIR);
        for c in filler {
            kg += c.mass;
            sum = sum + b.cell_world(c) * c.mass;
            mat = c.mat;
        }
        (kg > 0.0).then(|| (sum * (1.0 / kg), kg, mat))
    }

    /// The gas of the last few ticks pushes its way out, from somewhere at the edge of the fire.
    fn puff(&mut self) {
        let (kg, joules) = std::mem::take(&mut self.fire.gas);
        if kg <= 0.0 || joules <= 0.0 || self.fire.spots.is_empty() {
            return;
        }
        let up = self.grid.stride();
        let n = self.fire.spots.len();
        for _ in 0..8 {
            let pick = ((self.rng.f64() * n as f64) as usize).min(n - 1);
            let k = *self
                .fire
                .spots
                .keys()
                .nth(pick)
                .expect("there are that many") as usize;
            let around = [k + up, k - 1, k + 1, k - up];
            let open = around.into_iter().find(|&q| self.grid.mat[q] == AIR);
            if let Some(q) = open {
                let gas = Gas {
                    kg,
                    m_s: (2.0 * joules / kg).sqrt(),
                    heat_j: 0.0,
                    radius_mm: 0.5 * self.cell_mm,
                    waves: false,
                };
                self.blow(self.grid.center_of(q), &gas, &mut Blast::default());
                return;
            }
        }
        // Shut in: it waits for a way out.
        self.fire.gas = (kg, joules);
    }

    /// The whole joined block of filler that cell `k` is part of goes off.
    fn detonate(&mut self, k: usize) {
        let m = self.grid.mat[k];
        if !self.props[m as usize].beside_fire {
            return; // blown away meanwhile
        }
        let up = self.grid.stride();
        let mut cells = vec![k];
        let each =
            self.props[m as usize].rho as f64 * (self.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3;
        let (mut kg, mut sum) = (0.0, V2::ZERO);
        let mut add = |g: &mut crate::grid::Grid, k: usize| {
            let w = each * g.cover[k] as f64;
            kg += w;
            sum = sum + g.center_of(k) * w;
            let (i, j) = g.ij(k);
            g.clear_cell(i, j);
        };
        add(&mut self.grid, k);
        let mut n = 0;
        while n < cells.len() {
            let c = cells[n];
            n += 1;
            for q in [c - 1, c + 1, c - up, c + up] {
                if self.grid.mat[q] == m {
                    add(&mut self.grid, q);
                    cells.push(q);
                }
            }
        }
        for &c in &cells {
            let (i, j) = self.grid.ij(c);
            self.grid.recompute_normals(i, j, 1);
            self.fire.beside.remove(&(c as u32));
        }
        self.removed_since_islands += cells.len();
        self.report.cells_destroyed += cells.len();
        self.go_off(sum * (1.0 / kg), kg, m);
    }

    /// Filler with nothing round it: an explosion, or for a crumb only a flare.
    pub(crate) fn go_off(&mut self, at: V2, kg: f64, m: MatId) {
        let least = self.data.mat(m).detonates.as_ref().map(|d| d.least_kg);
        if kg >= least.unwrap_or(0.0) as f64 {
            self.explode(at, kg, m, &[]);
        }
    }
}
