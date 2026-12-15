//! The simulation world and its deterministic stepping rule.
//!
//! Timestep rule (deterministic, depends only on sim state):
//! - any shell in contact, or any chunk with live stress waves: the CFL-limited fine step
//!   for the stiffest material present (sub-microsecond);
//! - a shell flying through the window: a step that moves it at most half the free
//!   distance to the nearest solid cell ahead (never below the fine step);
//! - only debris in flight: a step that moves the fastest particle a few cells;
//! - only hot cells: a coarse thermal step (milliseconds).
//!
//! Debris and heat are integrated on their own accumulators so they do not run every
//! fine substep. Frames only decide how many whole steps to run, never how big they
//! are, so the step sequence is independent of the frame rate.

use crate::data::{AIR, GameData, MatId};
use crate::debris::{Debris, DebrisKind};
use crate::events::{EventKind, SimEvent};
use crate::geom::{Shape, V2};
use crate::grid::{AMBIENT_K, CHUNK, Grid};
use crate::hash::Fnv;
use crate::outcome::{Interaction, InteractionKind, Outcome, ShotReport};
use crate::params::{Resolution, SimParams};
use crate::range::{PlateSpec, RangeSetup};
use crate::rng::SimRng;
use crate::shell::Body;

/// Derived per-material constants used in hot loops (SI units).
#[derive(Clone, Copy, Debug, Default)]
pub struct MatProps {
    pub rho: f32,
    /// Quasi-static penetration resistance, Pa.
    pub resist_pa: f32,
    /// Flow (yield) strength, Pa.
    pub yield_pa: f32,
    pub hardness: f32,
    pub uts_pa: f32,
    /// Spall threshold, MPa.
    pub spall_mpa: f32,
    pub strain_fail: f32,
    /// Bulk modulus rho c^2, MPa.
    pub bulk_mpa: f32,
    pub c: f32,
    pub cp: f32,
    /// Thermal diffusivity, m^2/s.
    pub alpha: f32,
    /// Extra damping, 1/s.
    pub damping: f32,
    /// 0 = ductile, 1 = shatters.
    pub brittleness: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FireCommand {
    pub shell: String,
    /// Initial centre-of-mass position in window coordinates, mm.
    pub pos_mm: V2,
    /// Velocity, m/s.
    pub vel: V2,
    /// Yaw of the shell axis relative to its velocity, degrees.
    pub yaw_deg: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimPhase {
    /// Nothing moving or hot.
    Idle,
    /// A shell is flying through the window.
    Flight,
    /// Contact or live stress waves: microsecond substeps.
    Impact,
    /// Debris flying and / or hot metal cooling.
    Settling,
}

/// Fine-step accumulators for slow processes.
const DEBRIS_MIN_DT: f64 = 2e-6;
const THERMAL_MIN_DT: f64 = 50e-6;

#[derive(Clone, Debug)]
pub struct Sim {
    pub data: GameData,
    pub params: SimParams,
    pub resolution: Resolution,
    pub cell_mm: f64,
    pub grid: Grid,
    pub bodies: Vec<Body>,
    pub debris: Vec<Debris>,
    pub rng: SimRng,
    pub seed: u64,
    pub time: f64,
    pub steps: u64,
    pub plates: Vec<PlateSpec>,
    pub shapes: Vec<Shape>,
    pub props: Vec<MatProps>,
    pub report: ShotReport,
    pub dt_fine: f64,
    pub last_dt: f64,
    /// Time and place of the last shot fired (for muzzle flash visuals).
    pub last_fire: Option<(f64, V2)>,
    pub(crate) debris_acc: f64,
    pub(crate) thermal_acc: f64,
    pub(crate) removed_since_islands: usize,
    pub(crate) steps_since_islands: u32,
    pub(crate) scratch_f: Vec<f32>,
    pub(crate) scratch_u: Vec<u32>,
    pub(crate) contacts: Vec<(u32, u32)>,
    pub(crate) fired: bool,
    pub(crate) post_decision_steps: u64,
    /// Total cell updates done by the stress solver (benchmarking).
    pub cell_updates: u64,
    /// Diagnostics from the last shell step: (contacts, |force| N, max contact pressure Pa).
    pub diag: (usize, f64, f64),
    /// Where stress is being injected (most recent contact point, mm) and the source
    /// radius (mm), for the 3D spreading correction of the 2D stress field.
    pub stress_source: Option<(V2, f64)>,
    /// Append-only deterministic event stream.
    pub events: Vec<SimEvent>,
    pub(crate) spall_this_step: (u32, V2),
}

impl Sim {
    pub fn new(data: &GameData, params: SimParams, setup: &RangeSetup, seed: u64) -> Self {
        let cell = setup.resolution.cell_mm;
        let w = (params.window_w_mm / cell).ceil() as usize;
        let h = (params.window_h_mm / cell).ceil() as usize;
        let mut props = vec![MatProps::default()];
        for m in &data.materials {
            let rho = m.density;
            props.push(MatProps {
                rho,
                resist_pa: params.resist_k * m.yield_mpa * 1e6,
                yield_pa: m.yield_mpa * 1e6,
                hardness: m.hardness_bhn,
                uts_pa: m.uts_mpa * 1e6,
                spall_mpa: params.spall_factor * m.uts_mpa,
                strain_fail: m.elongation * params.strain_factor,
                bulk_mpa: rho * m.wave_speed * m.wave_speed / 1e6,
                c: m.wave_speed,
                cp: m.heat_capacity,
                alpha: m.conductivity / (rho * m.heat_capacity),
                damping: m.damping * 1e6,
                brittleness: (1.0 - m.elongation / 0.1).clamp(0.0, 1.0),
            });
        }
        let mut sim = Sim {
            data: data.clone(),
            params,
            resolution: setup.resolution,
            cell_mm: cell as f64,
            grid: Grid::new(w, h, cell),
            bodies: Vec::new(),
            debris: Vec::new(),
            rng: SimRng::new(seed),
            seed,
            time: 0.0,
            steps: 0,
            plates: Vec::new(),
            shapes: Vec::new(),
            props,
            report: ShotReport::default(),
            dt_fine: 1e-7,
            last_dt: 0.0,
            last_fire: None,
            debris_acc: 0.0,
            thermal_acc: 0.0,
            removed_since_islands: 0,
            steps_since_islands: 0,
            scratch_f: vec![0.0; w * h],
            scratch_u: vec![0; w * h],
            contacts: Vec::new(),
            fired: false,
            post_decision_steps: 0,
            cell_updates: 0,
            diag: (0, 0.0, 0.0),
            stress_source: None,
            events: Vec::new(),
            spall_this_step: (0, V2::ZERO),
        };
        sim.set_plates(&setup.plates);
        sim
    }

    /// Replace all plates (re-rasterizes from vector data; damage is lost).
    pub fn set_plates(&mut self, plates: &[PlateSpec]) {
        let (w, h, cell) = (self.grid.w, self.grid.h, self.grid.cell_mm);
        self.grid = Grid::new(w, h, cell);
        self.plates = plates.to_vec();
        self.shapes = plates.iter().map(|p| p.shape()).collect();
        let mut raster = Vec::new();
        for (i, p) in plates.iter().enumerate() {
            if let Some(m) = self.data.material_id(&p.material) {
                raster.push((self.shapes[i].clone(), m, (i + 1) as u16));
            }
        }
        self.grid.rasterize(&raster);
        self.update_dt_fine();
    }

    /// Edit one plate without touching the others' damage. `index` < len replaces
    /// plate `index`; `index` == len appends; `spec` = None removes it (later plates
    /// are renumbered). The edited plate's old cells (including its settled pieces) are
    /// cleared and its new shape is rasterized fresh.
    pub fn set_plate(&mut self, index: usize, spec: Option<PlateSpec>) {
        let owner = (index + 1) as u16;
        let (w, h) = (self.grid.w, self.grid.h);
        let mut cleared = Vec::new();
        if index < self.plates.len() {
            for k in 0..w * h {
                if self.grid.mat[k] != AIR && self.grid.owner[k] == owner {
                    self.grid.clear_cell(k % w, k / w);
                    cleared.push(k);
                }
            }
        }
        // Neighbouring plates that lost contact with the cleared cells get new normals.
        for &k in &cleared {
            let (i, j) = (k % w, k / w);
            for dj in -1i32..=1 {
                for di in -1i32..=1 {
                    let (ni, nj) = (i as i32 + di, j as i32 + dj);
                    if ni > 0 && nj > 0 && (ni as usize) < w - 1 && (nj as usize) < h - 1 {
                        let nk = self.grid.idx(ni as usize, nj as usize);
                        if self.grid.mat[nk] != AIR {
                            self.grid.recompute_normals(ni as usize, nj as usize, 0);
                        }
                    }
                }
            }
        }
        match spec {
            Some(spec) => {
                if index < self.plates.len() {
                    self.plates[index] = spec.clone();
                    self.shapes[index] = spec.shape();
                } else {
                    self.plates.push(spec.clone());
                    self.shapes.push(spec.shape());
                }
                if let Some(m) = self.data.material_id(&spec.material) {
                    self.grid.rasterize(&[(spec.shape(), m, owner)]);
                }
            }
            None => {
                if index < self.plates.len() {
                    self.plates.remove(index);
                    self.shapes.remove(index);
                    for o in self.grid.owner.iter_mut() {
                        if *o > owner {
                            *o -= 1;
                        }
                    }
                    for b in self.bodies.iter_mut() {
                        for c in b.cells.iter_mut() {
                            if c.owner > owner {
                                c.owner -= 1;
                            }
                        }
                    }
                }
            }
        }
        for v in self.grid.chunk_version.iter_mut() {
            *v = v.wrapping_add(1);
        }
        self.update_dt_fine();
    }

    pub(crate) fn update_dt_fine(&mut self) {
        let mut c_max: f32 = 1000.0;
        let mut seen = [false; 256];
        for &m in &self.grid.mat {
            seen[m as usize] = true;
        }
        for (i, s) in seen.iter().enumerate() {
            if *s && i != 0 {
                c_max = c_max.max(self.props[i].c);
            }
        }
        let dx = self.cell_mm * 1e-3;
        self.dt_fine = self.params.cfl as f64 * dx / (c_max as f64 * std::f64::consts::SQRT_2);
    }

    #[inline]
    pub fn prop(&self, m: MatId) -> &MatProps {
        &self.props[m as usize]
    }

    /// Fire a shell. Resets the shot report.
    pub fn fire(&mut self, cmd: &FireCommand) -> bool {
        let Some(def) = self.data.shell(&cmd.shell).cloned() else {
            return false;
        };
        let angle = cmd.vel.angle() + cmd.yaw_deg.to_radians();
        let body = Body::new(&def, &self.data, self.cell_mm, cmd.pos_mm, cmd.vel, angle);
        self.bodies.push(body);
        self.report = ShotReport {
            impact_velocity: cmd.vel.len(),
            ..Default::default()
        };
        self.last_fire = Some((self.time, cmd.pos_mm));
        self.fired = true;
        self.stress_source = None;
        self.emit(
            cmd.pos_mm,
            EventKind::Fired {
                shell: cmd.shell.clone(),
                speed: cmd.vel.len(),
            },
        );
        self.post_decision_steps = 0;
        true
    }

    pub(crate) fn emit(&mut self, pos: V2, kind: EventKind) {
        self.events.push(SimEvent {
            time: self.time,
            step: self.steps,
            pos,
            kind,
        });
    }

    pub fn any_mech_active(&self) -> bool {
        self.grid.chunk_active.iter().any(|&a| a)
    }

    pub fn any_shell_moving(&self) -> bool {
        self.bodies
            .iter()
            .any(|s| s.alive && !s.stopped && !s.exited)
    }

    pub fn phase(&self) -> SimPhase {
        if self.any_mech_active()
            || self
                .bodies
                .iter()
                .any(|s| s.alive && s.in_contact && !s.stopped)
        {
            SimPhase::Impact
        } else if self.any_shell_moving() {
            SimPhase::Flight
        } else if self.debris.iter().any(|d| d.alive && !d.resting)
            || self.grid.chunk_hot.iter().any(|&h| h)
        {
            SimPhase::Settling
        } else {
            SimPhase::Idle
        }
    }

    /// Free distance (mm) ahead of a shell before it could touch a solid cell.
    fn free_distance(&self, s: &Body) -> f64 {
        let v = s.vel;
        let sp = v.len();
        if sp < 1e-6 {
            return 0.0;
        }
        let d = v * (1.0 / sp);
        let cell = self.cell_mm;
        let half_len = s
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| (V2::new(c.a, c.b) - s.com).len())
            .fold(0.0, f64::max);
        let com = s.com_world();
        let max = 400.0;
        let mut best = max;
        let perp = d.perp();
        for k in -2..=2 {
            let o = com + perp * (k as f64 * half_len * 0.5);
            let mut t = -half_len;
            while t < best {
                let p = o + d * t;
                if let Some((i, j)) = self.grid.cell_at(p.x, p.y)
                    && self.grid.mat[self.grid.idx(i, j)] != AIR
                {
                    best = best.min((t - half_len).max(0.0));
                    break;
                }
                t += cell * 0.5;
            }
        }
        // The ground (y = 0) is an obstacle too.
        if d.y < -1e-9 {
            let t_ground = ((com.y - half_len - 1.5 * cell) / -d.y).max(0.0);
            best = best.min(t_ground);
        }
        (best - 2.0 * cell).max(0.0)
    }

    #[inline(never)]
    pub fn choose_dt(&self) -> f64 {
        let fine = self.dt_fine;
        let mut dt: f64 = 10e-3;
        if self.grid.chunk_hot.iter().any(|&h| h) {
            dt = dt.min(5e-3);
        }
        let mut vmax: f32 = 0.0;
        for d in &self.debris {
            if d.alive && !d.resting {
                vmax = vmax.max(d.speed());
            }
        }
        if vmax > 0.0 {
            let cell = self.cell_mm as f32;
            dt = dt.min(((4.0 * cell * 1e-3 / vmax) as f64).clamp(2e-6, 2e-3));
        }
        for s in &self.bodies {
            if !s.alive || s.stopped || s.exited {
                continue;
            }
            if s.in_contact {
                return fine;
            }
            let half_len = s
                .cells
                .iter()
                .filter(|c| c.alive)
                .map(|c| (V2::new(c.a, c.b) - s.com).len())
                .fold(0.0, f64::max);
            let vcell = s.speed() + s.omega.abs() * half_len * 1e-3;
            let free = self.free_distance(s);
            let dts = (0.5 * free * 1e-3 / vcell.max(1.0)).clamp(fine, 50e-6);
            // Never move more than 40% of a cell per step near solids.
            let near = 0.4 * self.cell_mm * 1e-3 / vcell.max(1.0);
            dt = dt.min(if free <= 0.0 { near.max(fine) } else { dts });
        }
        if self.any_mech_active() {
            dt = dt.min(fine);
        }
        dt.max(fine * 0.25)
    }

    /// Advance one step. Returns the step size used.
    pub fn step(&mut self) -> f64 {
        let dt = self.choose_dt();
        self.step_bodies(dt);
        self.maintain_bodies(dt);
        self.spall_this_step = (0, V2::ZERO);
        if self.any_mech_active() {
            // The stress solver must respect its CFL limit even if contact began on a
            // coarser step.
            let n = (dt / self.dt_fine - 1e-9).ceil().max(1.0) as usize;
            for _ in 0..n {
                self.step_fields(dt / n as f64);
            }
        }
        self.debris_acc += dt;
        let fine_mode = dt <= self.dt_fine * 1.0001;
        if !fine_mode || self.debris_acc >= DEBRIS_MIN_DT {
            let a = self.debris_acc;
            self.debris_acc = 0.0;
            self.step_debris(a);
        }
        self.thermal_acc += dt;
        if self.thermal_acc >= THERMAL_MIN_DT {
            let a = self.thermal_acc;
            self.thermal_acc = 0.0;
            self.step_thermal(a);
        }
        self.steps_since_islands += 1;
        if self.removed_since_islands > 0 && (self.steps_since_islands >= 64 || !fine_mode) {
            self.detach_islands();
        }
        if self.spall_this_step.0 >= 3 {
            let (n, p) = self.spall_this_step;
            self.emit(p * (1.0 / n as f64), EventKind::SpallBurst { cells: n });
        }
        self.time += dt;
        self.steps += 1;
        self.last_dt = dt;
        self.update_outcome(dt);
        dt
    }

    /// Run whole steps until sim time reaches `target` (or `max_steps` is hit).
    pub fn advance_to(&mut self, target: f64, max_steps: usize) -> usize {
        let mut n = 0;
        while self.time < target && n < max_steps {
            self.step();
            n += 1;
        }
        n
    }

    pub fn spawn_debris(
        &mut self,
        pos: V2,
        vel: V2,
        mass: f32,
        mat: MatId,
        temp: f32,
        kind: DebrisKind,
        ghost: bool,
    ) {
        self.report.debris_spawned += 1;
        let u = self.rng.f32().max(1e-4);
        let leave = self.params.fragment_r0_mm / u;
        if self.debris.len() >= self.params.max_debris {
            // Recycle the oldest resting particle if any, else drop the new one.
            if let Some(i) = self.debris.iter().position(|d| !d.alive || d.resting) {
                self.debris.swap_remove(i);
            } else {
                return;
            }
        }
        self.debris.push(Debris {
            x: pos.x as f32,
            y: pos.y as f32,
            vx: vel.x as f32,
            vy: vel.y as f32,
            mass,
            mat,
            temp,
            kind,
            alive: true,
            resting: false,
            ghost,
            leave_dist: leave,
            ox: pos.x as f32,
            oy: pos.y as f32,
            out_of_slice: false,
            fade: 1.0,
            age: 0.0,
        });
    }

    /// Debris motion, collisions and damage.
    #[inline(never)]
    fn step_debris(&mut self, dt: f64) {
        let cell = self.cell_mm as f32;
        let dtf = dt as f32;
        let g = 9.81f32;
        let mut spawned: Vec<(usize, usize)> = Vec::new();
        let mut left = 0usize;
        let n = self.debris.len();
        for di in 0..n {
            let mut d = self.debris[di].clone();
            if !d.alive {
                continue;
            }
            d.age += dtf;
            // Cooling (small pieces cool fast).
            d.temp = AMBIENT_K + (d.temp - AMBIENT_K) * (-dtf / 0.4).exp();
            if d.resting {
                if d.age > 4.0 {
                    d.alive = false;
                }
                self.debris[di] = d;
                continue;
            }
            d.vy -= g * dtf;
            let dx = d.vx * dtf * 1000.0;
            let dy = d.vy * dtf * 1000.0;
            if d.out_of_slice {
                d.x += dx;
                d.y += dy;
                d.fade -= dtf / 0.004;
                if d.fade <= 0.0
                    || d.x < 0.0
                    || d.y < 0.0
                    || d.x > self.grid.width_mm() as f32
                    || d.y > self.grid.height_mm() as f32
                {
                    d.alive = false;
                }
                self.debris[di] = d;
                continue;
            }
            let dist = (dx * dx + dy * dy).sqrt();
            let nsteps = ((dist / (0.5 * cell)).ceil() as usize).max(1);
            let (sx, sy) = (dx / nsteps as f32, dy / nsteps as f32);
            for _ in 0..nsteps {
                let nx = d.x + sx;
                let ny = d.y + sy;
                if ny < 0.0 {
                    // Ground.
                    d.y = 0.0;
                    d.vy = -d.vy * 0.25;
                    d.vx *= 0.6;
                    if d.speed() < 3.0 {
                        d.resting = true;
                        d.vx = 0.0;
                        d.vy = 0.0;
                    }
                    break;
                }
                let Some((i, j)) = self.grid.cell_at(nx as f64, ny as f64) else {
                    d.alive = false;
                    break;
                };
                let k = self.grid.idx(i, j);
                let m = self.grid.mat[k];
                if m == AIR {
                    d.ghost = false;
                    d.x = nx;
                    d.y = ny;
                    continue;
                }
                if d.ghost {
                    d.x = nx;
                    d.y = ny;
                    continue;
                }
                // Hit a solid cell: Poncelet-style energy to pass through one cell.
                let tp = self.props[m as usize];
                let fp = self.props[d.mat as usize];
                let v2 = d.vx * d.vx + d.vy * d.vy;
                let ke = 0.5 * d.mass * v2;
                let a_f = (d.mass / fp.rho).powf(2.0 / 3.0);
                let f = self.grid.cover[k] * self.grid.integ[k];
                let e_pass = (tp.resist_pa * f
                    + self.params.dyn_coeff * 0.5 * tp.rho * v2 * self.grid.cover[k])
                    * a_f
                    * cell
                    * 1e-3;
                // Damage: share of the cell's 3D slab volume the fragment punches through.
                let slab = cell * 1e-3 * 0.05;
                let dmg = (a_f / slab).min(1.0) * (e_pass.min(ke) / (e_pass + 1e-9));
                self.grid.integ[k] -= dmg;
                let heat = e_pass.min(ke) * 0.3;
                let cell_mass = tp.rho * self.grid.cover[k] * (cell * 1e-3).powi(2) * 0.02;
                self.grid.temp[k] += heat / (cell_mass * tp.cp);
                self.grid.heat_flag(i, j);
                self.grid.touch(i, j);
                if self.grid.integ[k] <= 0.0 {
                    spawned.push((i, j));
                }
                if ke > e_pass {
                    let s = (1.0 - e_pass / ke).sqrt();
                    d.vx *= s;
                    d.vy *= s;
                    d.x = nx;
                    d.y = ny;
                    continue;
                }
                // Stopped by this cell: embed if fast, else bounce.
                let sp = v2.sqrt();
                if sp > 120.0 {
                    d.resting = true;
                    d.vx = 0.0;
                    d.vy = 0.0;
                } else {
                    let (mut nnx, mut nny) = (self.grid.nx[k], self.grid.ny[k]);
                    if nnx == 0.0 && nny == 0.0 {
                        nnx = -d.vx / sp.max(1e-6);
                        nny = -d.vy / sp.max(1e-6);
                    }
                    let vn = d.vx * nnx + d.vy * nny;
                    if vn < 0.0 {
                        let (tx, ty) = (d.vx - vn * nnx, d.vy - vn * nny);
                        d.vx = tx * 0.6 - vn * nnx * 0.3;
                        d.vy = ty * 0.6 - vn * nny * 0.3;
                    }
                    if d.speed() < 3.0 {
                        d.resting = true;
                        d.vx = 0.0;
                        d.vy = 0.0;
                    }
                }
                break;
            }
            // Leaving the slice (3D cone thinning): chance grows with distance from spawn.
            let ddx = d.x - d.ox;
            let ddy = d.y - d.oy;
            if !d.resting && ddx * ddx + ddy * ddy > d.leave_dist * d.leave_dist {
                d.out_of_slice = true;
                left += 1;
            }
            self.debris[di] = d;
        }
        self.report.debris_left_slice += left;
        for (i, j) in spawned {
            self.break_cell(i, j, V2::ZERO);
        }
        // Compact dead particles occasionally (order-preserving, deterministic).
        if self.debris.len() > 256
            && self.debris.iter().filter(|d| !d.alive).count() * 2 > self.debris.len()
        {
            self.debris.retain(|d| d.alive);
        }
    }

    /// Debris depth: out-of-plane extent of material represented by one broken cell, mm.
    pub const DEBRIS_DEPTH_MM: f32 = 40.0;

    /// Turn a cell into a debris particle and clear it.
    pub(crate) fn break_cell(&mut self, i: usize, j: usize, extra_vel: V2) {
        let k = self.grid.idx(i, j);
        let m = self.grid.mat[k];
        if m == AIR {
            return;
        }
        let cell = self.cell_mm as f32;
        let (ux, uy) = self.grid.cell_vel(i, j);
        let mass = self.props[m as usize].rho
            * self.grid.cover[k]
            * (cell * 1e-3).powi(2)
            * Self::DEBRIS_DEPTH_MM
            * 1e-3;
        let temp = self.grid.temp[k];
        let c = self.grid.center_mm(i, j);
        let jitter = V2::new(self.rng.normal() as f64, self.rng.normal() as f64) * 5.0;
        let vel = V2::new(ux as f64, uy as f64) + extra_vel + jitter;
        self.grid.clear_cell(i, j);
        self.grid.recompute_normals(i, j, 2);
        self.removed_since_islands += 1;
        self.report.cells_destroyed += 1;
        self.spall_this_step.0 += 1;
        self.spall_this_step.1 = self.spall_this_step.1 + c;
        self.spawn_debris(c, vel, mass, m, temp, DebrisKind::Spall, false);
    }

    /// Small pieces of plate cut off from everything else become debris.
    #[inline(never)]
    fn detach_islands(&mut self) {
        self.removed_since_islands = 0;
        self.steps_since_islands = 0;
        let (w, h) = (self.grid.w, self.grid.h);
        let labels = &mut self.scratch_u;
        labels.iter_mut().for_each(|l| *l = 0);
        let mut sizes: Vec<u32> = vec![0];
        let mut stack: Vec<usize> = Vec::new();
        let mut next = 1u32;
        for k in 0..w * h {
            if self.grid.mat[k] == AIR || labels[k] != 0 {
                continue;
            }
            let mut count = 0u32;
            labels[k] = next;
            stack.push(k);
            while let Some(q) = stack.pop() {
                count += 1;
                for nb in [q - 1, q + 1, q - w, q + w] {
                    if self.grid.mat[nb] != AIR && labels[nb] == 0 {
                        labels[nb] = next;
                        stack.push(nb);
                    }
                }
            }
            sizes.push(count);
            next += 1;
        }
        let cell2 = (self.cell_mm * self.cell_mm) as f32;
        let min_cells = ((600.0 / cell2).ceil() as u32).max(2);
        // Group small islands by label (in scan order, deterministic).
        let mut groups: Vec<(u32, Vec<usize>)> = Vec::new();
        for k in 0..w * h {
            let l = self.scratch_u[k];
            if l != 0 && sizes[l as usize] < min_cells {
                match groups.iter_mut().find(|g| g.0 == l) {
                    Some(g) => g.1.push(k),
                    None => groups.push((l, vec![k])),
                }
            }
        }
        for (_, cells) in groups {
            let n = cells.len();
            let alive_chunks = self
                .bodies
                .iter()
                .filter(|b| b.alive && b.kind == crate::shell::BodyKind::Chunk)
                .count();
            if n >= 2 && alive_chunks < self.params.max_chunks {
                let c = self.grid.center_mm(cells[0] % w, cells[0] / w);
                self.cells_to_chunk(&cells, None, V2::ZERO);
                self.emit(c, EventKind::PlateFracture { cells: n as u32 });
            } else {
                for k in cells {
                    self.break_cell(k % w, k / w, V2::ZERO);
                }
            }
        }
        self.removed_since_islands = 0;
    }

    /// Outcome bookkeeping for shells after each step.
    #[inline(never)]
    fn update_outcome(&mut self, dt: f64) {
        let cell = self.cell_mm;
        let n = self.bodies.len();
        for si in 0..n {
            let s = &self.bodies[si];
            if !s.alive || s.exited {
                continue;
            }
            // Leaving the window.
            let c = s.com_world();
            let r = s.radius();
            let any_inside = c.x + r >= 0.0
                && c.y + r >= 0.0
                && c.x - r < self.grid.width_mm()
                && c.y - r < self.grid.height_mm();
            if !any_inside {
                self.bodies[si].exited = true;
            }
        }
        // Primary body drives the report.
        let Some(pi) = self.bodies.iter().position(|s| s.primary) else {
            return;
        };
        if self.report.outcome.is_some() {
            self.post_decision_steps += 1;
            return;
        }
        let s = &self.bodies[pi];
        if s.initial_pen_mass > 0.0 {
            self.report.penetrator_mass_frac = if s.alive {
                s.pen_mass / s.initial_pen_mass
            } else {
                0.0
            };
        }
        let was = self.report.shattered;
        self.report.shattered = self.report.penetrator_mass_frac < 0.5;
        if self.report.shattered && !was {
            let p = self.bodies[pi].com_world();
            let f = self.report.penetrator_mass_frac;
            self.emit(p, EventKind::Shatter { penetrator_frac: f });
        }
        self.report.path_mm = self.bodies[pi].path_mm;
        if self.report.first_contact_s.is_some() {
            self.report.impact_substeps += 1;
        }
        let _ = dt;
        let s = &self.bodies[pi];
        let decided_free = !s.in_contact && s.ever_contact && {
            // Nothing solid ahead along the flight path?
            let d = s.vel.norm();
            let mut clear = true;
            let start = s.nose_world();
            let mut t = 0.0;
            while t < 1600.0 {
                let p = start + d * t;
                match self.grid.cell_at(p.x, p.y) {
                    Some((i, j)) => {
                        if self.grid.mat[self.grid.idx(i, j)] != AIR {
                            clear = false;
                            break;
                        }
                    }
                    None => break,
                }
                t += cell * 0.5;
            }
            clear
        };
        let finished = !s.alive || s.stopped || s.exited || decided_free;
        let timeout = self
            .report
            .first_contact_s
            .is_some_and(|t0| self.time - t0 > 0.02);
        if !(finished || timeout) {
            return;
        }
        if !s.ever_contact && s.alive && !s.exited && !timeout {
            return;
        }
        let last = self.report.interactions.last().map(|i| i.kind);
        let outcome = if !s.ever_contact {
            Outcome::Miss
        } else if s.alive
            && !s.stopped
            && (last == Some(InteractionKind::Perforated)
                || (last.is_none()
                    && self.is_behind(s.contact_owner, s.nose_world(), s.contact_dir)))
        {
            Outcome::Penetrated
        } else if self.report.shattered {
            Outcome::Shattered
        } else if s.alive && !s.stopped {
            // Free and moving after contact without perforating: it glanced off.
            Outcome::Ricochet
        } else {
            Outcome::Stopped
        };
        if outcome == Outcome::Penetrated {
            self.report.residual_velocity = s.speed();
        }
        self.report.outcome = Some(outcome);
        self.report.decided_at_s = Some(self.time);
        let p = self.bodies[pi].com_world();
        self.emit(p, EventKind::Outcome { outcome });
    }

    /// Is `p` behind plate `owner` as seen along `dir` (the plate lies back along -dir)?
    pub(crate) fn is_behind(&self, owner: u16, p: V2, dir: V2) -> bool {
        owner > 0
            && (owner as usize) <= self.shapes.len()
            && self.shapes[owner as usize - 1].ray_hit(p, -dir).is_some()
    }

    /// Record the end of a contact episode for a body (called from contact code).
    pub(crate) fn end_contact(&mut self, si: usize) {
        let s = &self.bodies[si];
        let owner = s.contact_owner;
        let perforated = self.is_behind(owner, s.nose_world(), s.contact_dir);
        // Not behind the plate: it only counts as a ricochet if it is moving away from the
        // surface it hit; otherwise it is still approaching (e.g. a hollow windscreen
        // crumpled) and the contact episode simply continues later.
        let away = owner > 0
            && (owner as usize) <= self.shapes.len()
            && s.vel
                .dot(self.shapes[owner as usize - 1].outward_normal_near(s.contact_entry))
                > 0.0;
        if !perforated && !away {
            self.bodies[si].in_contact = false;
            return;
        }
        let kind = if perforated {
            InteractionKind::Perforated
        } else {
            InteractionKind::Ricochet
        };
        if s.primary {
            self.report.interactions.push(Interaction {
                owner,
                kind,
                entry: s.contact_entry,
                entry_speed: s.contact_speed,
                exit_speed: s.speed(),
                path_mm: s.path_mm,
            });
        }
        let (p, sp) = (s.com_world(), s.speed());
        if s.kind == crate::shell::BodyKind::Shell {
            let ev = if perforated {
                EventKind::Perforation {
                    owner,
                    exit_speed: sp,
                }
            } else {
                EventKind::Ricochet { owner, speed: sp }
            };
            self.emit(p, ev);
        }
        if perforated {
            self.release_pool(si);
        } else {
            let s = &mut self.bodies[si];
            s.pool_mass = 0.0;
            s.pool_count = 0;
        }
        self.bodies[si].in_contact = false;
    }

    /// Plate material pushed ahead of the shell leaves as behind-armor debris.
    fn release_pool(&mut self, si: usize) {
        let (mass, count, temp, nose, vel, dir, cal) = {
            let s = &self.bodies[si];
            (
                s.pool_mass,
                s.pool_count,
                s.pool_temp,
                s.nose_world(),
                s.vel,
                s.dir(),
                s.caliber_mm,
            )
        };
        if mass <= 0.0 || count == 0 {
            return;
        }
        let n = count.min(160) as usize;
        let mat = self.plate_material_near(nose);
        for _ in 0..n {
            let lat = (self.rng.f64() - 0.5) * cal;
            let spread = self.rng.normal() as f64 * 0.25;
            let speed = vel.len() * (0.55 + 0.45 * self.rng.f64());
            let v = vel.norm().rotate(spread) * speed;
            let p = nose + dir.perp() * lat;
            self.spawn_debris(
                p,
                v,
                (mass / n as f64) as f32,
                mat,
                temp,
                DebrisKind::Spall,
                true,
            );
        }
        let s = &mut self.bodies[si];
        s.pool_mass = 0.0;
        s.pool_count = 0;
    }

    fn plate_material_near(&self, p: V2) -> MatId {
        let r = (3.0 * self.cell_mm.max(8.0) / self.cell_mm) as isize;
        if let Some((ci, cj)) = self.grid.cell_at(p.x, p.y) {
            for rr in 0..=r * 4 {
                for dj in -rr..=rr {
                    for di in -rr..=rr {
                        let i = ci as isize + di;
                        let j = cj as isize + dj;
                        if i > 0
                            && j > 0
                            && (i as usize) < self.grid.w
                            && (j as usize) < self.grid.h
                        {
                            let m = self.grid.mat[self.grid.idx(i as usize, j as usize)];
                            if m != AIR {
                                return m;
                            }
                        }
                    }
                }
            }
        }
        self.data.material_id("rha").unwrap_or(1)
    }

    /// Hash of the full sim state (for determinism and replay checks).
    pub fn state_hash(&self) -> u64 {
        let g = &self.grid;
        let mut h = Fnv::default();
        h.f64(self.time);
        h.u64(self.steps);
        h.bytes(&g.mat);
        h.f32s(&g.cover);
        h.f32s(&g.integ);
        h.f32s(&g.p);
        h.f32s(&g.vx);
        h.f32s(&g.vy);
        h.f32s(&g.temp);
        h.f32s(&g.disp_x);
        h.f32s(&g.disp_y);
        h.f32s(&g.strain);
        for s in &self.bodies {
            h.f64(s.pos.x);
            h.f64(s.pos.y);
            h.f64(s.vel.x);
            h.f64(s.vel.y);
            h.f64(s.angle);
            h.f64(s.omega);
            for c in &s.cells {
                h.f32(c.integ);
                h.u64(c.alive as u64);
            }
        }
        h.u64(self.debris.len() as u64);
        for d in &self.debris {
            h.f32(d.x);
            h.f32(d.y);
            h.f32(d.vx);
            h.f32(d.vy);
            h.f32(d.temp);
        }
        h.u64(self.rng.clone().u64());
        h.finish()
    }

    /// Chunk index helper for renderers.
    pub fn chunk_size() -> usize {
        CHUNK
    }
}
