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

use crate::contact::{Punch, punch};
use crate::data::{AIR, Burns, GameData, MatId};
use crate::debris::{Debris, DebrisKind, Shed, scatter};
use crate::dummy::Crew;
use crate::events::{EventKind, SimEvent};
use crate::fire::{Fire, Striker};
use crate::geom::{Shape, V2};
use crate::grid::{AMBIENT_K, CHUNK, Grid, INSIDE_COOLS};
use crate::modules::{self, TankModules};
use crate::outcome::{Interaction, InteractionKind, Ledger, Outcome, ShotReport};
use crate::params::{Resolution, SLICE_MM, SimParams};
use crate::probe::{NoProbe, Part, Probe};
use crate::range::{PlateSpec, RangeSetup};
use crate::rng::SimRng;
use crate::shell::Body;
use crate::tank::{self, Section, TankSpec, owner};
use crate::terrain::{GrainRule, Grains, Terrain};
use serde::{Deserialize, Serialize};

/// Derived per-material constants used in hot loops (SI units).
#[derive(Clone, Copy, Debug, Default)]
pub struct MatProps {
    pub rho: f32,
    /// Quasi-static penetration resistance, Pa.
    pub resist_pa: f32,
    /// What it resists a shell's nose with, Pa: rigid shot, and a long rod that wears away
    /// (`SimParams::shot_k`, `SimParams::rod_k`).
    pub shot_pa: f32,
    pub rod_pa: f32,
    /// Flow (yield) strength, Pa.
    pub yield_pa: f32,
    pub hardness: f32,
    pub uts_pa: f32,
    /// Spall threshold, MPa.
    pub spall_mpa: f32,
    pub strain_fail: f32,
    /// See `MaterialDef::woven`.
    pub woven: bool,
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
    /// See `data::MaterialDef::jet_defeat`.
    pub jet_defeat: f32,
    /// What its crushed rubble comes loose as (`MaterialDef::crumbles_to`); AIR if it does not.
    pub crumbles: MatId,
    /// See `data::Flow` (0 and 0: the same at any rate and temperature).
    pub rate_c: f32,
    pub soften_m: f32,
    /// Melting point, K.
    pub melt_k: f32,
    /// Heat of fusion, J/kg.
    pub fusion_j: f32,
    /// Hottest it gets: its melting point, or its flame if it burns, K.
    pub hottest_k: f32,
    /// Hottest that a blow makes it, K. (What no blow sets alight stays just short of it.)
    pub blow_k: f32,
    /// For what burns or goes off (see `data::Burns` and `data::Detonates`), else 0.
    pub ignite_k: f32,
    pub ignite_j: f32,
    pub pilot_j: f32,
    pub flame_k: f32,
    pub burn_s: f32,
    /// What its gas can push with, J/kg.
    pub burn_push_j: f32,
    /// Goes off, also after a while next to a fire.
    pub beside_fire: bool,
    /// For grains (soil, sand): how they fall and slide.
    pub grain: Option<GrainRule>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
const FIRE_THERMAL_DT: f64 = 1e-3;

/// A shell that has only run into another body and is slower than this has been stopped, m/s.
const SPENT_M_S: f64 = 20.0;

/// Integrity left in crushed brittle material (comminuted but confined).
pub const RUBBLE_INTEG: f32 = 0.15;

#[derive(Clone, Debug)]
pub struct Sim {
    /// Cells broken by debris during the current debris step (scratch).
    pub(crate) fresh_holes: Vec<usize>,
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
    pub tanks: Vec<TankSpec>,
    /// The shapes of each tank's solids (see `tank::owner`).
    pub tank_shapes: Vec<Vec<Shape>>,
    pub terrain: Vec<Terrain>,
    /// The shapes of each piece of terrain (see `tank::owner`).
    pub terrain_shapes: Vec<Vec<Shape>>,
    /// Materials that are grains.
    pub(crate) grain_mats: Vec<MatId>,
    pub grains: Grains,
    pub(crate) interiors: Vec<Interior>,
    /// Which cells each tank's modules were made of.
    pub modules: Vec<TankModules>,
    pub props: Vec<MatProps>,
    pub report: ShotReport,
    /// Chemical energy set free, for the energy ledger.
    pub ledger: Ledger,
    pub dt_fine: f64,
    pub last_dt: f64,
    /// Time and place of the last shot fired (for muzzle flash visuals).
    pub last_fire: Option<(f64, V2)>,
    pub(crate) debris_acc: f64,
    pub(crate) thermal_acc: f64,
    pub(crate) removed_since_islands: usize,
    pub(crate) steps_since_islands: u32,
    pub(crate) coef: crate::wave::Coef,
    /// Scratch: pieces found by `loose_islands`; all 0 between calls.
    pub(crate) seen: crate::plane::Plane<u32>,
    /// Waves have run since the grid was last packed.
    pub(crate) unpacked: bool,
    pub(crate) contacts: Vec<(u32, u32, f32)>,
    /// Bodies known to hold no filler (none ever comes back): see `Sim::blow_loose`.
    pub(crate) no_filler: std::collections::BTreeSet<u32>,
    pub(crate) fired: bool,
    pub(crate) post_decision_steps: u64,
    /// Total cell updates done by the stress solver (benchmarking).
    pub cell_updates: u64,
    /// Of these, in the last step of the stress solver.
    pub(crate) stepped: u64,
    /// Diagnostics from the last shell step: (contacts, |force| N, max contact pressure Pa).
    pub diag: (usize, f64, f64),
    /// Where stress is being injected (most recent contact point, mm) and the source
    /// radius (mm), for the 3D spreading correction of the 2D stress field.
    pub stress_source: Option<(V2, f64)>,
    /// Append-only deterministic event stream.
    pub events: Vec<SimEvent>,
    pub(crate) spall_this_step: (u32, V2),
    /// Material broken off but not yet thrown as a particle (see `shed`).
    pub(crate) shed: Vec<Shed>,
    /// Id for the next body that comes into the world.
    pub(crate) next_body: u32,
    pub crew: Crew,
    pub fire: Fire,
    pub fuzes: crate::fuze::Fuzes,
    /// What the fired shell has turned into (see `marks`): read by playback only.
    pub marks: crate::marks::Marks,
    /// Jets of shaped charges in flight.
    pub jets: crate::jet::Jets,
    /// Filler in loose pieces: what has struck it and how long it has been beside a fire.
    pub loose: crate::loose::Loose,
}

impl MatProps {
    /// Stress at which the material yields or, if brittle, fails in tension, Pa.
    pub fn flow_pa(&self) -> f64 {
        let b = self.brittleness as f64;
        // Brittle materials fail in tension long before they flow.
        (1.0 - b) * self.yield_pa as f64 + b * self.uts_pa as f64
    }
}

/// What tells the inside of a tank from the outside.
#[derive(Clone, Debug, Default)]
pub(crate) struct Interior {
    /// Outlines of its armor, gaps between layers and all.
    armor: Vec<Shape>,
    /// The middle of everyone and everything that is in there.
    contents: Vec<V2>,
    /// Its barrels with their bores: in there a shell is not in the tank yet.
    barrels: Vec<Shape>,
    /// The first of the tank's solids that is a barrel (the rest are too).
    first_barrel: usize,
}

impl Interior {
    /// Is `p` a place in there? Not in the armor; with armor whichever way one looks (but for a
    /// slit or two: between a skirt and the hull one can mostly look out); and with a crew member
    /// or a module in sight, which there is not in the gap between a mantlet and the turret.
    fn holds(&self, p: V2) -> bool {
        const RAYS: usize = 32;
        const OPEN: usize = 2;
        let hit = |dir: V2, within: f64| {
            let mut all = self.armor.iter().filter_map(|s| s.ray_hit(p, dir));
            all.any(|d| d < within)
        };
        let mut open = 0;
        !self
            .armor
            .iter()
            .chain(&self.barrels)
            .any(|s| s.contains(p))
            && self
                .contents
                .iter()
                .any(|&c| !hit((c - p).norm(), (c - p).len()))
            && (0..RAYS).all(|n| {
                let dir = V2::from_angle(n as f64 * std::f64::consts::TAU / RAYS as f64);
                open += !hit(dir, f64::MAX) as usize;
                open <= OPEN
            })
    }
}

impl MatProps {
    /// Its strength deformed `rate` times a second at `temp` K, as a share of the strength in the
    /// data (`data::Flow`). Never less than a twentieth: what is that hot has melted.
    pub fn flow(&self, rate: f64, temp: f32) -> f64 {
        let fast = 1.0 + self.rate_c as f64 * rate.max(1.0).ln();
        let hot = if self.soften_m > 0.0 {
            let t = ((temp - crate::grid::AMBIENT_K) / (self.melt_k - crate::grid::AMBIENT_K))
                .clamp(0.0, 1.0);
            1.0 - (t as f64).powf(self.soften_m as f64)
        } else {
            1.0
        };
        (fast * hot).max(0.05)
    }
}

impl Sim {
    pub fn new(data: &GameData, params: SimParams, setup: &RangeSetup, seed: u64) -> Self {
        let cell = setup.resolution.cell_mm;
        let w = (params.window_w_mm / cell).ceil() as usize;
        let h = (params.window_h_mm / cell).ceil() as usize;
        let grid = Grid::new(w, h, cell);
        let mut props = vec![MatProps::default()];
        for m in &data.materials {
            let rho = m.density;
            let (burns, goes_off) = (m.burns.as_ref(), m.detonates.as_ref());
            let burn = |f: fn(&Burns) -> f32| burns.map_or(0.0, f);
            let by_blow = burns.is_none_or(|b| b.ignition_j.is_some());
            props.push(MatProps {
                hottest_k: m.melt_k.max(burn(|b| b.flame_k)),
                blow_k: if by_blow {
                    m.melt_k
                } else {
                    m.melt_k.min(burn(|b| b.ignition_k) - 5.0)
                },
                ignite_k: goes_off.map_or(burn(|b| b.ignition_k), |d| d.ignition_k),
                ignite_j: goes_off.map_or(burn(|b| b.ignition_j.unwrap_or(0.0)), |d| d.ignition_j),
                pilot_j: burn(|b| b.pilot_j),
                flame_k: burn(|b| b.flame_k),
                burn_s: burn(|b| b.burn_s),
                burn_push_j: burn(|b| b.push_share * b.energy_mj_kg * 1e6),
                beside_fire: goes_off.is_some(),
                grain: m.granular.as_ref().map(GrainRule::of),
                rho,
                resist_pa: params.resist_k * m.yield_mpa * 1e6,
                shot_pa: m.flow.map_or(params.resist_k, |_| params.shot_k) * m.yield_mpa * 1e6,
                rod_pa: m.flow.map_or(params.resist_k, |_| params.rod_k) * m.yield_mpa * 1e6,
                yield_pa: m.yield_mpa * 1e6,
                hardness: m.hardness_bhn,
                uts_pa: m.uts_mpa * 1e6,
                spall_mpa: params.spall_factor * m.uts_mpa,
                woven: m.woven,
                strain_fail: m.elongation * params.strain_factor,
                bulk_mpa: rho * m.wave_speed * m.wave_speed / 1e6,
                c: m.wave_speed,
                cp: m.heat_capacity,
                alpha: m.conductivity / (rho * m.heat_capacity),
                damping: m.damping * 1e6,
                brittleness: (1.0 - m.elongation / 0.1).clamp(0.0, 1.0),
                jet_defeat: m.jet_defeat.unwrap_or(1.0),
                crumbles: m
                    .crumbles_to
                    .as_deref()
                    .and_then(|t| data.material_id(t))
                    .unwrap_or(AIR),
                rate_c: m.flow.map_or(0.0, |f| f.rate_c),
                soften_m: m.flow.map_or(0.0, |f| f.soften_m),
                melt_k: m.melt_k,
                fusion_j: m.fusion_kj_kg * 1e3,
            });
        }
        let window_mm = params.window_w_mm as f64;
        let grain_mats = (1..props.len())
            .filter(|&m| props[m].grain.is_some())
            .map(|m| m as MatId)
            .collect();
        let mut sim = Sim {
            data: data.clone(),
            params,
            resolution: setup.resolution,
            cell_mm: cell as f64,
            coef: crate::wave::Coef::new(&grid),
            seen: crate::plane::Plane::new(grid.shift, h + 1, 0, 0),
            unpacked: false,
            grid,
            bodies: Vec::new(),
            debris: Vec::new(),
            rng: SimRng::new(seed),
            seed,
            time: 0.0,
            steps: 0,
            plates: Vec::new(),
            shapes: Vec::new(),
            tanks: Vec::new(),
            tank_shapes: Vec::new(),
            terrain: Vec::new(),
            terrain_shapes: Vec::new(),
            grain_mats,
            grains: Grains::default(),
            interiors: Vec::new(),
            modules: Vec::new(),
            props,
            report: ShotReport::default(),
            ledger: Ledger::default(),
            dt_fine: 1e-7,
            last_dt: 0.0,
            last_fire: None,
            debris_acc: 0.0,
            thermal_acc: 0.0,
            removed_since_islands: 0,
            fresh_holes: Vec::new(),
            steps_since_islands: 0,
            contacts: Vec::new(),
            no_filler: Default::default(),
            fired: false,
            post_decision_steps: 0,
            cell_updates: 0,
            stepped: 0,
            diag: (0, 0.0, 0.0),
            stress_source: None,
            events: Vec::new(),
            spall_this_step: (0, V2::ZERO),
            shed: Vec::new(),
            next_body: 1,
            crew: Crew::new(&data.crew, window_mm, cell as f64),
            fire: Fire::default(),
            fuzes: Default::default(),
            marks: Default::default(),
            jets: Default::default(),
            loose: Default::default(),
        };
        sim.set_armor(&setup.terrain, &setup.plates, &setup.tanks);
        for (k, d) in setup.dummies.iter().enumerate() {
            sim.set_dummy(k, Some(d.clone()));
        }
        sim.seat_crew();
        sim
    }

    /// The shape that cells with this owner number were made from.
    pub(crate) fn shape_of(&self, owner: u16) -> Option<&Shape> {
        if let Some((t, n)) = owner::terrain(owner) {
            return self.terrain_shapes.get(t)?.get(n);
        }
        match owner::tank(owner) {
            Some((t, n)) => self.tank_shapes.get(t)?.get(n),
            None => self.shapes.get(owner::plate(owner)?),
        }
    }

    /// The solids of tank `t` on the range, as the grid takes them.
    fn tank_raster(&self, t: usize, spec: &TankSpec) -> Vec<(Shape, MatId, u16)> {
        let Some(def) = self.data.tank(&spec.tank) else {
            return Vec::new();
        };
        let mut solids = def.section(spec.facing).solids(&self.data);
        solids.truncate(tank::MAX_SOLIDS);
        tank::raster(&solids, spec.at, |n| owner::of_tank(t, n))
    }

    /// Graded armor in plate `i` gets its layers.
    fn grade_plate(&mut self, i: usize) {
        let p = &self.plates[i];
        if let Some(m) = self.data.material_id(&p.material) {
            let layers = self.data.grades(m);
            self.grid.grade(owner::of_plate(i), m, &p.depth(), &layers);
        }
    }

    /// The same for tank `t`.
    fn grade_tank(&mut self, t: usize) {
        let spec = &self.tanks[t];
        let Some(def) = self.data.tank(&spec.tank) else {
            return;
        };
        let solids = def.section(spec.facing).solids(&self.data);
        for (n, s) in solids.iter().take(tank::MAX_SOLIDS).enumerate() {
            let Some(d) = s.depth else { continue };
            let layers = self.data.grades(s.material);
            if !layers.is_empty() {
                let at = d.shifted(spec.at);
                self.grid
                    .grade(owner::of_tank(t, n), s.material, &at, &layers);
            }
        }
    }

    /// Tank `t` has been put on the grid: load its ammo racks and note which cells its modules are.
    fn fit_out(&mut self, t: usize) -> TankModules {
        let spec = &self.tanks[t];
        if let Some(def) = self.data.tank(&spec.tank) {
            let section = def.section(spec.facing);
            let number = |n| owner::of_tank(t, n);
            let calibre = def.calibre().unwrap_or(self.data.modules.rounds.calibre_mm);
            modules::fill_racks(
                &mut self.grid,
                &self.data,
                section,
                spec.at,
                number,
                calibre,
            );
        }
        TankModules::find(&self.grid, &self.data, t, spec)
    }

    fn interior(&self, spec: &TankSpec) -> Interior {
        let Some(def) = self.data.tank(&spec.tank) else {
            return Interior::default();
        };
        let section = def.section(spec.facing);
        let outlines = section.armor.iter().map(|p| p.outline.shape());
        let middle = |(a, b): (V2, V2)| (a + b) * 0.5;
        let barrels = section.modules.iter().filter_map(|m| m.barrel.as_ref());
        let modules = section.modules.iter();
        let modules = modules.map(|m| middle(m.shape.bbox()) + spec.at);
        let crew = &self.data.crew;
        let seats = section.dummies(spec.facing, spec.at).into_iter();
        let seats = seats.map(|d| middle(crew.bounds(&d, &crew.posture(&d))));
        Interior {
            armor: outlines.map(|s| tank::shifted(&s, spec.at)).collect(),
            contents: seats.chain(modules).collect(),
            barrels: barrels
                .map(|b| tank::shifted(&b.outline(), spec.at))
                .collect(),
            first_barrel: Section::first_barrel(&section.solids(&self.data)),
        }
    }

    /// The solids of piece `t` of terrain, as the grid takes them.
    fn terrain_raster(&self, t: usize, piece: &Terrain) -> Vec<(Shape, MatId, u16)> {
        let solids = piece.solids(&self.data).into_iter();
        let mine = solids.filter(|s| s.2 < crate::terrain::MAX_SOLIDS);
        mine.map(|(s, m, n)| (s, m, owner::of_terrain(t, n)))
            .collect()
    }

    /// Grains in what was just put down that have nothing under them fall.
    fn wake_terrain(&mut self, raster: &[(Shape, MatId, u16)]) {
        let cell = self.cell_mm;
        for (s, _, _) in raster {
            let (lo, hi) = s.bbox();
            let at = |mm: f64, n: usize| ((mm / cell).max(0.0) as usize).min(n - 1);
            let (w, h) = (self.grid.w, self.grid.h);
            for j in (at(lo.y, h)..=at(hi.y, h)).step_by(CHUNK) {
                for i in (at(lo.x, w)..=at(hi.x, w)).step_by(CHUNK) {
                    self.wake_grains(i, j);
                }
            }
            let (i, j) = (at(hi.x, w), at(hi.y, h));
            self.wake_grains(i, j);
        }
    }

    /// Put terrain, plates and tanks on an empty range.
    fn set_armor(&mut self, terrain: &[Terrain], plates: &[PlateSpec], tanks: &[TankSpec]) {
        let (w, h, cell) = (self.grid.w, self.grid.h, self.grid.cell_mm);
        self.grid = Grid::new(w, h, cell);
        self.plates = plates.to_vec();
        self.shapes = plates.iter().map(|p| p.shape()).collect();
        self.terrain = terrain.iter().take(owner::MAX_TERRAIN).cloned().collect();
        self.terrain_shapes = Vec::new();
        let mut raster = Vec::new();
        for (i, p) in plates.iter().enumerate() {
            if let Some(m) = self.data.material_id(&p.material) {
                raster.push((self.shapes[i].clone(), m, (i + 1) as u16));
            }
        }
        self.tanks = tanks.iter().take(owner::MAX_TANKS).cloned().collect();
        self.tank_shapes = Vec::new();
        self.interiors = Vec::new();
        for (t, spec) in self.tanks.iter().enumerate() {
            let all = self.tank_raster(t, spec);
            let shapes = all.iter().map(|s| s.0.clone()).collect();
            self.tank_shapes.push(shapes);
            self.interiors.push(self.interior(spec));
            raster.extend(all);
        }
        // (Terrain last: where a plate or a tank stands in it, that keeps its cells. Put down
        // later, armor takes them too: see `Grid::cover_cell`.)
        let grounds = raster.len();
        for (t, piece) in self.terrain.iter().enumerate() {
            self.terrain_shapes.push(piece.outlines());
            raster.extend(self.terrain_raster(t, piece));
        }
        self.grid.rasterize(&raster);
        if grounds < raster.len() {
            self.wake_terrain(&raster[grounds..]);
        }
        (0..self.plates.len()).for_each(|i| self.grade_plate(i));
        self.modules = Vec::new();
        for t in 0..self.tanks.len() {
            self.grade_tank(t);
            let modules = self.fit_out(t);
            self.modules.push(modules);
        }
        self.grid.pack();
        self.update_dt_fine();
    }

    /// Edit one plate without touching the others' damage. `index` < len replaces
    /// plate `index`; `index` == len appends; `spec` = None removes it (later plates
    /// are renumbered). The edited plate's old cells (including its settled pieces) are
    /// cleared and its new shape is rasterized fresh.
    pub fn set_plate(&mut self, index: usize, spec: Option<PlateSpec>) {
        let owner = owner::of_plate(index);
        if index < self.plates.len() {
            self.clear_owned(|o| o == owner);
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
                    self.grade_plate(index.min(self.plates.len() - 1));
                }
            }
            None => {
                if index < self.plates.len() {
                    self.plates.remove(index);
                    self.shapes.remove(index);
                    self.renumber(|o| owner::without_plate(o, index));
                }
            }
        }
        self.armor_changed();
    }

    /// The same for a tank.
    pub fn set_tank(&mut self, index: usize, spec: Option<TankSpec>) {
        if index < self.tanks.len() {
            self.clear_owned(|o| owner::tank(o).is_some_and(|t| t.0 == index));
        }
        match spec {
            Some(_) if index >= owner::MAX_TANKS => {}
            Some(spec) => {
                let all = self.tank_raster(index, &spec);
                let shapes = all.iter().map(|s| s.0.clone()).collect();
                let interior = self.interior(&spec);
                if index < self.tanks.len() {
                    self.tanks[index] = spec;
                    self.tank_shapes[index] = shapes;
                    self.interiors[index] = interior;
                } else {
                    self.tanks.push(spec);
                    self.tank_shapes.push(shapes);
                    self.interiors.push(interior);
                    self.modules.push(TankModules::default());
                }
                self.grid.rasterize(&all);
                let t = index.min(self.tanks.len() - 1);
                self.grade_tank(t);
                self.modules[t] = self.fit_out(t);
                self.grid.pack();
                // (It may bring the first of a material with a faster wave.)
                self.update_dt_fine();
            }
            None => {
                if index < self.tanks.len() {
                    self.tanks.remove(index);
                    self.tank_shapes.remove(index);
                    self.interiors.remove(index);
                    self.modules.remove(index);
                    for m in &mut self.modules {
                        m.renumber(|o| owner::without_tank(o, index));
                    }
                    self.renumber(|o| owner::without_tank(o, index));
                }
            }
        }
        self.armor_changed();
    }

    /// The same for a piece of terrain.
    pub fn set_terrain(&mut self, index: usize, spec: Option<Terrain>) {
        if index < self.terrain.len() {
            self.clear_owned(|o| owner::terrain(o).is_some_and(|t| t.0 == index));
        }
        match spec {
            // (One past the end appends; further than that would number its cells wrongly.)
            Some(_) if index >= owner::MAX_TERRAIN || index > self.terrain.len() => {}
            Some(spec) => {
                let all = self.terrain_raster(index, &spec);
                let shapes = spec.outlines();
                if index < self.terrain.len() {
                    self.terrain[index] = spec;
                    self.terrain_shapes[index] = shapes;
                } else {
                    self.terrain.push(spec);
                    self.terrain_shapes.push(shapes);
                }
                self.grid.rasterize(&all);
                self.wake_terrain(&all);
                self.update_dt_fine();
            }
            None => {
                if index < self.terrain.len() {
                    self.terrain.remove(index);
                    self.terrain_shapes.remove(index);
                    self.renumber(|o| owner::without_terrain(o, index));
                }
            }
        }
        self.armor_changed();
    }

    /// Give cells, on the grid and in bodies, new owner numbers.
    fn renumber(&mut self, new: impl Fn(u16) -> u16) {
        self.grid.renumber(&new);
        self.fire.renumber(&new);
        for c in self.bodies.iter_mut().flat_map(|b| &mut b.cells) {
            c.owner = new(c.owner);
        }
        for b in &mut self.bodies {
            b.contact_owner = new(b.contact_owner);
            b.met.iter_mut().for_each(|m| m.owner = new(m.owner));
        }
    }

    /// Clear the cells of whatever is taken away.
    fn clear_owned(&mut self, mine: impl Fn(u16) -> bool) {
        let (w, h) = (self.grid.w, self.grid.h);
        let cells = self.grid.solid_cells();
        let cleared: Vec<usize> = cells.filter(|&k| mine(self.grid.owner[k])).collect();
        for &k in &cleared {
            let (i, j) = self.grid.ij(k);
            self.grid.clear_cell(i, j);
        }
        self.fire.taken_away(&cleared, &mine);
        self.removed_since_islands += cleared.len();
        // Neighbouring plates that lost contact with the cleared cells get new normals.
        for &k in &cleared {
            let (i, j) = self.grid.ij(k);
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
    }

    /// Cells were added or taken away from outside.
    fn armor_changed(&mut self) {
        for v in self.grid.chunk_version.iter_mut() {
            *v = v.wrapping_add(1);
        }
        self.crew.fit_plates(&self.grid);
        self.crew.unseated = true;
        // Rubble that clung to it comes loose with it.
        self.wake_unsupported();
        self.update_dt_fine();
        self.unpacked = true;
    }

    /// Give back memory that the last shot took and that holds nothing any more. Goes by itself
    /// once the waves have died down; changes nothing the sim does.
    pub fn pack(&mut self) {
        if !self.any_mech_active() {
            self.coef.reset();
            self.grid.pack();
            self.seen.pack();
            self.unpacked = false;
        }
    }

    /// Memory taken by cells and by the stress solver, bytes.
    pub fn grid_bytes(&self) -> usize {
        self.grid.bytes() + self.coef.bytes() + self.seen.bytes()
    }

    pub(crate) fn update_dt_fine(&mut self) {
        let mut c_max: f32 = 1000.0;
        for (m, p) in self.props.iter().enumerate().skip(1) {
            if self.grid.has(m as MatId) {
                c_max = c_max.max(p.c);
            }
        }
        let dx = self.cell_mm * 1e-3;
        self.dt_fine = self.params.cfl as f64 * dx / (c_max as f64 * std::f64::consts::SQRT_2);
    }

    #[inline]
    pub fn prop(&self, m: MatId) -> &MatProps {
        &self.props[m as usize]
    }

    /// Put a body into the world under an id of its own.
    pub(crate) fn add_body(&mut self, mut body: Body) {
        body.id = self.next_body;
        self.next_body += 1;
        if self.marks.on {
            self.marks.bodies.insert(body.id);
        }
        self.bodies.push(body);
    }

    /// Fire a shell. Resets the shot report.
    pub fn fire(&mut self, cmd: &FireCommand) -> bool {
        let Some(def) = self.data.shell(&cmd.shell).cloned() else {
            return false;
        };
        let angle = cmd.vel.angle() + cmd.yaw_deg.to_radians();
        let body = Body::new(&def, &self.data, self.cell_mm, cmd.pos_mm, cmd.vel, angle);
        // Earlier shots still lying about are no longer the one being judged.
        for b in &mut self.bodies {
            b.primary = false;
        }
        self.add_body(body);
        self.marks.new_shot(self.bodies.last().unwrap().id);
        let ke_fired_j = {
            let b = self.bodies.last().unwrap();
            0.5 * b.mass * b.vel.len2() + 0.5 * b.inertia * b.omega * b.omega
        };
        self.report = ShotReport {
            impact_velocity: cmd.vel.len(),
            ke_fired_j,
            ..Default::default()
        };
        self.last_fire = Some((self.time, cmd.pos_mm));
        self.fire.new_shot();
        self.loose.new_shot();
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
        self.grid.chunk_active.any()
    }

    pub fn any_shell_moving(&self) -> bool {
        self.bodies
            .iter()
            .any(|s| s.alive && !s.asleep && !s.exited)
    }

    /// Anything still cooling: grid cells or bodies.
    fn any_heat(&self) -> bool {
        self.grid.chunk_hot.any() || self.bodies.iter().any(|b| b.alive && !b.exited && b.hot)
    }

    /// Is anything still hot enough to set something alight? Heat only flows from hot to cold,
    /// and once nothing burns nothing makes more, so a cell can only light what lies within the
    /// reach of its heat and catches fire below its temperature. Heat that cannot do that any more
    /// only cools, which takes a minute or more and is nothing to wait for. A loose piece only
    /// keeps its own heat.
    fn heat_can_light(&self) -> bool {
        let g = &self.grid;
        let props = &self.props;
        let lights = |m: MatId| props[m as usize].ignite_k;
        let lowest = (1..props.len())
            .filter(|&m| lights(m as MatId) > 0.0 && g.has(m as MatId))
            .map(|m| lights(m as MatId))
            .fold(f32::INFINITY, f32::min);
        // How far heat gets before it has cooled: the diffusion length over the time a cell inside
        // a wall takes to cool, sqrt(4 alpha t), for the material it spreads fastest through.
        let alpha = (1..props.len())
            .map(|m| props[m].alpha)
            .fold(0.0f32, f32::max) as f64;
        let reach_mm = (4.0 * alpha * INSIDE_COOLS * self.params.cool_time_s as f64).sqrt() * 1e3;
        let r = (reach_mm / self.cell_mm).ceil() as isize;
        let chunks = lowest.is_finite()
            && g.chunk_hot.iter().any(|c| {
                let tile = g.tile(c);
                if g.mat.uniform(tile) == Some(AIR) {
                    return false;
                }
                let (mats, temps) = (g.mat.page(tile), g.temp.page(tile));
                let (cx, cy) = (c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
                mats.iter().zip(temps).enumerate().any(|(q, (&m, &t))| {
                    if m == AIR || t < lowest {
                        return false;
                    }
                    let (i, j) = ((cx + q % CHUNK) as isize, (cy + q / CHUNK) as isize);
                    (j - r..=j + r).any(|y| {
                        (i - r..=i + r).any(|x| {
                            let inside =
                                x >= 0 && y >= 0 && (x as usize) < g.w && (y as usize) < g.h;
                            inside && {
                                let m = g.mat[g.idx(x as usize, y as usize)];
                                lights(m) > 0.0 && lights(m) <= t
                            }
                        })
                    })
                })
            });
        chunks
            || self.bodies.iter().any(|b| {
                let cells = || b.cells.iter().filter(|c| c.alive);
                let peak = cells().fold(0.0f32, |a, c| a.max(c.temp));
                b.alive
                    && !b.exited
                    && b.hot
                    && cells().any(|c| lights(c.mat) > 0.0 && lights(c.mat) <= peak)
            })
    }

    pub fn phase(&self) -> SimPhase {
        if self.any_mech_active()
            || self
                .bodies
                .iter()
                .any(|s| s.alive && s.in_contact && !s.asleep && !s.exited)
        {
            SimPhase::Impact
        } else if self.any_shell_moving() {
            SimPhase::Flight
        } else if self.debris.iter().any(|d| d.alive && !d.resting)
            || self.removed_since_islands > 0
            || self.crew.moving()
            || self.fire.burning()
            || self.grains_moving()
            || self.heat_can_light()
        {
            SimPhase::Settling
        } else {
            SimPhase::Idle
        }
    }

    /// What keeps the sim from being idle, by name: for tools that look into long runs.
    pub fn busy_with(&self) -> Vec<&'static str> {
        let mut why = Vec::new();
        let mut say = |yes: bool, what| {
            if yes {
                why.push(what)
            }
        };
        say(self.any_mech_active(), "waves");
        let contact = |s: &Body| s.alive && s.in_contact && !s.asleep && !s.exited;
        say(self.bodies.iter().any(contact), "contact");
        say(self.any_shell_moving(), "pieces flying");
        say(
            self.debris.iter().any(|d| d.alive && !d.resting),
            "particles",
        );
        say(self.grid.chunk_hot.any(), "hot cells");
        say(self.heat_can_light(), "heat that can light");
        let hot = |b: &Body| b.alive && !b.exited && b.hot;
        say(self.bodies.iter().any(hot), "hot pieces");
        say(self.removed_since_islands > 0, "islands");
        say(self.crew.moving(), "crew");
        say(self.fire.burning(), "fire");
        say(self.grains_moving(), "grains");
        why
    }

    /// Does any piece, particle or dummy still move, or any wave run? (Heat does not count.)
    pub fn anything_moves(&self) -> bool {
        let awake = |b: &Body| b.alive && !b.asleep && !b.exited;
        self.any_mech_active()
            || self.bodies.iter().any(awake)
            || self.debris.iter().any(|d| d.alive && !d.resting)
            || self.crew.moving()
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
        let half_len = s.radius();
        let com = s.com_world();
        let max = 400.0;
        let mut best = max;
        let perp = d.perp();
        // Five rays across the whole length of the piece (which, on a slope, find the face first),
        // and one along every cell's width across what the piece covers, so that no corner or
        // thin edge slips between them.
        let (lo, hi) = s
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| (s.cell_world(c) - com).dot(perp))
            .fold((0.0f64, 0.0f64), |(lo, hi), x| (lo.min(x), hi.max(x)));
        let (lo, hi) = (lo - 0.5 * cell, hi + 0.5 * cell);
        let across = ((hi - lo) / cell).ceil().max(0.0) as i64;
        let offsets = (-2..=2)
            .map(|k| k as f64 * half_len * 0.5)
            .chain((0..=across).map(|k| (lo + k as f64 * cell).min(hi)));
        // (Each ray is walked from the back of the piece, so it searches as far along as the
        // nearest hit so far: `best` plus the piece's half length, not `best`, or a nearer
        // corner on a later ray goes unseen.)
        for off in offsets {
            let o = com + perp * off;
            let mut t = -half_len;
            while t < best + half_len {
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
        if self.any_mech_active() {
            return fine;
        }
        let mut dt = self
            .crew_dt()
            .min(self.fire_dt())
            .min(self.grain_dt())
            .min(10e-3);
        if self.any_heat() {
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
            if !s.alive || s.asleep || s.exited {
                continue;
            }
            if s.in_contact && !self.drifts(s) {
                return fine;
            }
            let half_len = s.radius();
            let vcell = s.speed() + s.omega.abs() * half_len * 1e-3;
            if self.drifts(s) {
                dt = dt.min((0.4 * self.cell_mm * 1e-3 / vcell.max(1.0)).min(50e-6));
                continue;
            }
            let free = self.free_distance(s);
            let dts = (0.5 * free * 1e-3 / vcell.max(1.0)).clamp(fine, 50e-6);
            // Never move more than 40% of a cell per step near solids.
            let near = 0.4 * self.cell_mm * 1e-3 / vcell.max(1.0);
            dt = dt.min(if free <= 0.0 { near.max(fine) } else { dts });
        }
        dt.min(self.body_pair_dt())
            .min(self.body_crew_dt())
            .min(self.fuze_dt())
            .min(self.pad_dt())
            .max(fine)
    }

    /// Advance one step. Returns the step size used.
    pub fn step(&mut self) -> f64 {
        self.step_probed(&mut NoProbe)
    }

    /// `step`, telling `probe` when each part of it is done.
    pub fn step_probed(&mut self, probe: &mut impl Probe) -> f64 {
        self.seat_crew();
        if !self.any_mech_active() {
            self.marks.waves = false;
        }
        let dt = self.choose_dt();
        probe.lap(Part::ChooseDt);
        self.step_bodies(dt, probe);
        self.collide_bodies(dt);
        self.maintain_bodies(dt);
        self.bodies_meet_crew(dt);
        probe.lap(Part::Bodies);
        self.spall_this_step = (0, V2::ZERO);
        if self.any_mech_active() {
            // A coarser step can only be the one on which contact began, somewhere in its
            // span: the waves start at its end (one step within the solver's CFL limit).
            let (was, n0) = (
                self.marks.begin(self.marks.waves),
                self.removed_since_islands,
            );
            self.step_fields(dt.min(self.dt_fine));
            self.marks.end(was, self.removed_since_islands > n0);
            self.unpacked = true;
        } else if self.unpacked && self.steps.is_multiple_of(256) {
            self.pack();
        }
        probe.lap(Part::Stress);
        self.debris_acc += dt;
        let fine_mode = dt <= self.dt_fine * 1.0001;
        if !fine_mode || self.debris_acc >= DEBRIS_MIN_DT {
            let a = self.debris_acc;
            self.debris_acc = 0.0;
            self.step_debris(a);
        }
        probe.lap(Part::Debris);
        self.thermal_acc += dt;
        // (A fire heats things for seconds: once the shot is over a coarser step will do.)
        let long = self.fire.burning() && self.report.outcome.is_some();
        let every = if long {
            FIRE_THERMAL_DT
        } else {
            THERMAL_MIN_DT
        };
        if self.thermal_acc >= every {
            let a = self.thermal_acc;
            self.thermal_acc = 0.0;
            self.step_thermal(a);
            self.cool_bodies(a);
            self.find_fires();
        }
        self.step_fire(dt);
        self.step_pads(dt);
        self.step_fuzes();
        self.step_loose();
        self.step_grains(dt);
        probe.lap(Part::Heat);
        if self.steps.is_multiple_of(32) {
            self.wake_unsupported();
        }
        probe.lap(Part::Bodies);
        self.steps_since_islands += 1;
        if self.removed_since_islands > 0 && (self.steps_since_islands >= 64 || !fine_mode) {
            self.detach_islands();
        }
        probe.lap(Part::Islands);
        if self.spall_this_step.0 >= 3 {
            let (n, p) = self.spall_this_step;
            self.emit(p * (1.0 / n as f64), EventKind::SpallBurst { cells: n });
        }
        self.throw_shed(!fine_mode);
        self.eject_debris_from_material();
        self.step_crew(dt);
        probe.lap(Part::Debris);
        self.time += dt;
        self.steps += 1;
        self.last_dt = dt;
        self.update_outcome(dt);
        probe.lap(Part::Outcome);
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

    /// Spawn a debris particle from outside the simulation (tests, tools).
    pub fn spawn_debris(
        &mut self,
        pos: V2,
        vel: V2,
        mass: f32,
        mat: MatId,
        temp: f32,
        kind: DebrisKind,
    ) {
        self.throw(pos, vel, vel.len(), mass, mat, temp, kind);
    }

    /// Throw off a debris particle. A particle may not start inside solid material: one
    /// spawned in a solid cell moves to the nearest neighbouring air cell (or is
    /// dropped if there is none), so particles never travel through intact cells.
    ///
    /// `source` is the speed of the fastest thing that threw it, as it was before the event:
    /// the event can supply at most the energy of that mass at that speed. Everything that
    /// throws particles has to respect it; the check here is a guard against bugs, and
    /// trips are counted, reported as events and never happen in the tests.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn throw(
        &mut self,
        pos: V2,
        mut vel: V2,
        source: f64,
        mass: f32,
        mat: MatId,
        temp: f32,
        kind: DebrisKind,
    ) {
        let Some(pos) = self.air_spot_near(pos) else {
            return;
        };
        let speed = vel.len();
        if speed > source * 1.001 + 0.1 {
            self.report.debris_guard_trips += 1;
            self.emit(pos, EventKind::DebrisGuard { speed, source });
            vel = vel * (source / speed);
        }
        self.report.debris_spawned += 1;
        // When full, the new particle takes the slot of the oldest dead or resting one
        // in place (no reordering: step_debris may be iterating over the list).
        let slot = if self.debris.len() >= self.params.max_debris {
            match self.debris.iter().position(|d| !d.alive || d.resting) {
                Some(i) => Some(i),
                None => return,
            }
        } else {
            None
        };
        let id = self.report.debris_spawned as u32;
        if self.marks.on {
            self.marks.debris.insert(id);
        } else {
            self.marks.debris.remove(&id);
        }
        let new = Debris {
            id,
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
            ox: pos.x as f32,
            oy: pos.y as f32,
            age: 0.0,
            source_speed: source as f32,
            passage: Default::default(),
        };
        match slot {
            Some(i) => self.debris[i] = new,
            None => self.debris.push(new),
        }
    }

    /// `pos` if it is in air, else the centre of the nearest of the 8 neighbouring
    /// air cells (scan order breaks ties, so it is deterministic). Only neighbours, so
    /// a particle can never be moved across a solid cell.
    fn air_spot_near(&self, pos: V2) -> Option<V2> {
        let g = &self.grid;
        let (i0, j0) = g.cell_at(pos.x, pos.y)?;
        let free = |p: V2| self.crew.at(p).is_none();
        if g.mat[g.idx(i0, j0)] == AIR && free(pos) {
            return Some(pos);
        }
        let mut best: Option<(f64, V2)> = None;
        for dj in -1i64..=1 {
            for di in -1i64..=1 {
                let (i, j) = (i0 as i64 + di, j0 as i64 + dj);
                if i < 1 || j < 1 || i >= g.w as i64 - 1 || j >= g.h as i64 - 1 {
                    continue;
                }
                let (i, j) = (i as usize, j as usize);
                if g.mat[g.idx(i, j)] != AIR {
                    continue;
                }
                // A diagonal step must not squeeze between two solid cells.
                if di != 0 && dj != 0 && g.mat[g.idx(i, j0)] != AIR && g.mat[g.idx(i0, j)] != AIR {
                    continue;
                }
                let c = g.center_mm(i, j);
                let d2 = (c - pos).len2();
                if best.is_none_or(|b| d2 < b.0) && free(c) {
                    best = Some((d2, c));
                }
            }
        }
        best.map(|b| b.1)
    }

    /// Debris motion, collisions and damage.
    ///
    /// Each particle's path for the step is walked cell by cell (a 2D DDA), so it
    /// can never skip a cell. The first solid cell it reaches either breaks (if the
    /// particle carries enough energy to destroy it outright, and then the particle
    /// carries on through the hole with what is left) or stops it there: the particle
    /// embeds, bounces or slides depending on speed, incidence and the two hardnesses,
    /// and deposits damage and heat in the cell.
    #[inline(never)]
    fn step_debris(&mut self, dt: f64) {
        let mut bodies = self.debris_targets();
        let cell = self.cell_mm as f32;
        let dtf = dt as f32;
        let g = 9.81f32;
        let n = self.debris.len();
        let (w, h) = (self.grid.w as i64, self.grid.h as i64);
        // Cells particles broke this step: rubble does not refill a fresh hole.
        self.fresh_holes.clear();
        let mut took_at = self.removed_since_islands;
        for di in 0..n {
            let mut d = self.debris[di].clone();
            let took = self.removed_since_islands > took_at;
            took_at = self.removed_since_islands;
            self.marks
                .switch(d.alive && self.marks.particle(d.id), took);
            if !d.alive {
                continue;
            }
            d.age += dtf;
            if d.kind == DebrisKind::Jet {
                self.step_jet(&mut d, dt);
                self.debris[di] = d;
                continue;
            }
            // Cooling (small pieces cool fast), unless it burns: then it is at its flame for as
            // long as it burns (see `burn_particles`, which runs while there is a fire).
            let p = &self.props[d.mat as usize];
            if !(p.flame_k > 0.0 && d.temp >= p.ignite_k && self.fire.burning()) {
                d.temp = AMBIENT_K + (d.temp - AMBIENT_K) * (-dtf / 0.4).exp();
            }
            if d.resting {
                // A resting particle stays put only while something holds it: material in
                // its cell or next to it, and no body over it. If the cell it was stuck in
                // has been eaten (say, by the nose that threw it), or a shell is passing
                // over it, it is free again.
                let g = &self.grid;
                let supported = g.cell_at(d.x as f64, d.y as f64).is_some_and(|(i, j)| {
                    [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)]
                        .iter()
                        .any(|&(di, dj)| {
                            let (ni, nj) = (i as isize + di, j as isize + dj);
                            ni >= 0
                                && nj >= 0
                                && (ni as usize) < g.w
                                && (nj as usize) < g.h
                                && g.mat[g.idx(ni as usize, nj as usize)] != AIR
                        })
                });
                let under_body = bodies.iter().any(|o| self.in_target(o, d.x, d.y));
                // ...or lying on a sleeping body.
                let on_body = || {
                    bodies.iter().any(|o| {
                        self.bodies[o.si].asleep
                            && [(cell, 0.0), (-cell, 0.0), (0.0, cell), (0.0, -cell)]
                                .iter()
                                .any(|&(dx, dy)| self.in_target(o, d.x + dx, d.y + dy))
                    })
                };
                if !under_body && (supported || on_body() || self.lies_on_crew(&d)) {
                    if d.age > 4.0 {
                        d.alive = false;
                    }
                    self.debris[di] = d;
                    continue;
                }
                d.resting = false;
            }
            if !self.step_out_of_crew(&mut d) {
                d.alive = false;
                self.debris[di] = d;
                continue;
            }
            if !self.step_out_of_material(&mut d) {
                self.debris[di] = d;
                continue;
            }
            d.vy -= g * dtf;
            let (x0, y0) = (d.x, d.y);
            let dx = d.vx * dtf * 1000.0;
            let dy = d.vy * dtf * 1000.0;
            let mut i = (x0 / cell).floor() as i64;
            let mut j = (y0 / cell).floor() as i64;
            let si: i64 = if dx > 0.0 { 1 } else { -1 };
            let sj: i64 = if dy > 0.0 { 1 } else { -1 };
            let t_dx = if dx != 0.0 {
                cell / dx.abs()
            } else {
                f32::INFINITY
            };
            let t_dy = if dy != 0.0 {
                cell / dy.abs()
            } else {
                f32::INFINITY
            };
            let mut t_mx = if dx > 0.0 {
                ((i + 1) as f32 * cell - x0) / dx
            } else if dx < 0.0 {
                (i as f32 * cell - x0) / dx
            } else {
                f32::INFINITY
            };
            let mut t_my = if dy > 0.0 {
                ((j + 1) as f32 * cell - y0) / dy
            } else if dy < 0.0 {
                (j as f32 * cell - y0) / dy
            } else {
                f32::INFINITY
            };
            let mut moved_all = true;
            loop {
                let (t, x_face) = if t_mx < t_my {
                    (t_mx, true)
                } else {
                    (t_my, false)
                };
                if t > 1.0 {
                    break;
                }
                let (pi, pj) = (i, j);
                if x_face {
                    i += si;
                    t_mx += t_dx;
                } else {
                    j += sj;
                    t_my += t_dy;
                }
                // Where it reaches the face, kept strictly inside the cell it came from
                // (a point exactly on the face would round into the solid cell).
                let eps = 1e-3 * cell;
                let hit = (
                    (x0 + dx * t).clamp(pi as f32 * cell + eps, (pi + 1) as f32 * cell - eps),
                    (y0 + dy * t).clamp(pj as f32 * cell + eps, (pj + 1) as f32 * cell - eps),
                );
                if j < 0 {
                    // Ground.
                    d.x = hit.0;
                    d.y = eps;
                    d.vy = -d.vy * 0.25;
                    d.vx *= 0.6;
                    if d.speed() < 3.0 {
                        d.resting = true;
                        d.vx = 0.0;
                        d.vy = 0.0;
                    }
                    moved_all = false;
                    break;
                }
                if i < 0 || i >= w || j >= h {
                    d.alive = false;
                    moved_all = false;
                    break;
                }
                let (ci, cj) = (i as usize, j as usize);
                let k = self.grid.idx(ci, cj);
                let m = self.grid.mat[k];
                if m == AIR {
                    continue;
                }
                // ---- hit a solid cell ----
                let tp = self.props[m as usize];
                let fp = self.props[d.mat as usize];
                let v2 = d.vx * d.vx + d.vy * d.vy;
                let cover = self.grid.cover[k];
                let integ = self.grid.integ[k].max(0.0);
                // A fragment is a small penetrator.
                let sp_hit = v2.sqrt();
                let dyn_coeff = self.params.dyn_coeff;
                let Punch { eff, press, area } =
                    punch(dyn_coeff, &fp, &tp, d.mass, sp_hit, cover, integ);
                let ke = 0.5 * d.mass * v2 * eff;
                // Poncelet-style energy to punch the fragment's own hole through the
                // cell, and the share of the cell that hole removes.
                let e_pass = press * area * cell * 1e-3;
                let face = cell * SLICE_MM as f32 * 1e-6;
                let dmg_full = (area / face).clamp(1e-3, 1.0);
                // Destroying the whole cell takes as many such holes as there is cell left. Crushed
                // rubble of truly brittle material (ceramic, glass; not a tough fibre such as the
                // aramid liner) has lost its strength, not its mass: all of it is still there to
                // push aside until its integrity falls below the rubble's (`RUBBLE_INTEG`).
                let unit = if tp.brittleness > 0.9 && integ <= RUBBLE_INTEG + 0.05 {
                    RUBBLE_INTEG
                } else {
                    1.0
                };
                let e_destroy = e_pass * (integ / unit).min(1.0) / dmg_full;
                let cell_mass = self.cell_kg(k);
                if ke >= e_destroy {
                    // Breaks clean through: the cell becomes debris, the particle
                    // goes on through the gap with the energy it has left.
                    self.heat_grid_cell(k, (e_destroy * 0.3) as f64, cell_mass, cell_mass);
                    self.break_cell(
                        ci,
                        cj,
                        V2::new(d.vx as f64, d.vy as f64) * 0.3,
                        sp_hit as f64,
                    );
                    self.fresh_holes.push(k);
                    self.strike(Striker::Fragment(d.id), k, m, (e_destroy / eff) as f64);
                    self.touch_hot(k, m, d.mass as f64, d.mat, d.temp);
                    let s = (1.0 - e_destroy / ke).max(0.0).sqrt();
                    d.vx *= s;
                    d.vy *= s;
                    continue;
                }
                // Stopped at this cell's face.
                let used = ke.min(e_pass);
                let all = 0.5 * d.mass as f64 * v2 as f64;
                self.strike(Striker::Fragment(d.id), k, m, all);
                self.touch_hot(k, m, d.mass as f64, d.mat, d.temp);
                self.grid.integ[k] -= unit * dmg_full * used / e_pass.max(1e-9);
                let molten = self.heat_grid_cell(k, (used * 0.3) as f64, cell_mass, cell_mass);
                self.grid.integ[k] -= molten as f32;
                self.grid.heat_flag(ci, cj);
                self.grid.touch(ci, cj);
                if self.grid.integ[k] <= 0.0 {
                    self.break_cell(ci, cj, V2::ZERO, 0.0);
                }
                d.x = hit.0;
                d.y = hit.1;
                moved_all = false;
                let sp = v2.sqrt();
                // Surface normal: the stored one if it faces the particle, else the face crossed.
                let face = if x_face {
                    (-(si as f32), 0.0)
                } else {
                    (0.0, -(sj as f32))
                };
                let (mut nx, mut ny) = (self.grid.nx[k], self.grid.ny[k]);
                if nx * d.vx + ny * d.vy >= 0.0 || nx * nx + ny * ny < 0.25 {
                    (nx, ny) = face;
                }
                let vn = d.vx * nx + d.vy * ny; // < 0: into the surface
                let incidence = (-vn / sp.max(1e-6)).clamp(0.0, 1.0); // 1 = head on
                let h_ratio = fp.hardness / tp.hardness.max(1.0);
                // A hard fragment sticks into a soft plate at lower speed than the reverse.
                let v_embed = 150.0 / h_ratio.clamp(0.33, 2.0);
                if sp > v_embed && incidence > 0.5 {
                    d.resting = true;
                    d.vx = 0.0;
                    d.vy = 0.0;
                } else if incidence < 0.35 {
                    // Grazing: slide along the surface, losing the normal component.
                    d.vx = (d.vx - vn * nx) * 0.8;
                    d.vy = (d.vy - vn * ny) * 0.8;
                } else {
                    let e = 0.1 + 0.25 * h_ratio.min(1.0 / h_ratio.max(1e-3));
                    let (tx, ty) = (d.vx - vn * nx, d.vy - vn * ny);
                    d.vx = tx * 0.7 - vn * nx * e;
                    d.vy = ty * 0.7 - vn * ny * e;
                }
                if d.speed() < 3.0 {
                    d.resting = true;
                    d.vx = 0.0;
                    d.vy = 0.0;
                }
                break;
            }
            if moved_all {
                d.x = x0 + dx;
                d.y = y0 + dy;
            }
            if !self.crew.dummies.is_empty() {
                self.fragment_meets_crew(&mut d, V2::new(x0 as f64, y0 as f64));
            }
            // Bodies are solid too: a particle that runs into a shell or chunk bounces off
            // it and pushes it (see `debris_hits_body`); it cannot pass through.
            if let Some((ti, hx, hy)) = self.first_body_hit(&bodies, &d, x0, y0) {
                let o = &mut bodies[ti];
                if !self.in_target(o, x0, y0) {
                    d.x = hx;
                    d.y = hy;
                    self.debris_hits_body(o, &mut d);
                } else if let Some((at, j)) = self.pushed_clear(o, &mut d) {
                    // In the open, the body's surface pushed it out of the way, and was pushed
                    // back as much where it touched it.
                    self.bodies[o.si].apply_impulse(at, -j);
                    o.frame = self.bodies[o.si].frame();
                } else {
                    let p = V2::new(d.x as f64, d.y as f64);
                    // Was already inside (spawned from the body's own eroded cells, or
                    // the body moved onto it): swept aside to the body's flank, moving
                    // with it plus a little outward. Never left sitting inside it.
                    let rel = p - o.frame.pos;
                    let side = if rel.dot(o.frame.p) >= (o.frame.com - o.frame.pos).dot(o.frame.p) {
                        1.0
                    } else {
                        -1.0
                    };
                    let step = o.frame.p * (side * 0.5 * self.cell_mm);
                    let mut q = p;
                    let width = self.bodies[o.si].shape.width_cells();
                    for _ in 0..(2 * width + 4) {
                        q = q + step;
                        let wall = self
                            .grid
                            .cell_at(q.x, q.y)
                            .is_none_or(|(i, j)| self.grid.mat[self.grid.idx(i, j)] != AIR);
                        if wall || !self.in_target(o, q.x as f32, q.y as f32) {
                            break;
                        }
                    }
                    // Ejecta in the channel stream back out past the body, not ahead
                    // with it: a slow backward drift along the body axis, slightly out.
                    let along = o.frame.vel.dot(o.frame.d).abs();
                    let vb = o.frame.d * (-0.2 * along) + o.frame.p * (side * 20.0);
                    d.source_speed = d.source_speed.max(vb.len() as f32);
                    d.vx = vb.x as f32;
                    d.vy = vb.y as f32;
                    d.x = q.x as f32;
                    d.y = q.y as f32;
                    // No open room beside the body (a tight channel): the bit is
                    // squeezed into the crater wall, so it stops being a particle.
                    let open = self
                        .grid
                        .cell_at(q.x, q.y)
                        .is_some_and(|(i, j)| self.grid.mat[self.grid.idx(i, j)] == AIR);
                    if !open || self.in_target(o, d.x, d.y) {
                        d.alive = false;
                    }
                }
            }
            if d.resting && d.alive {
                self.settle_debris(&mut d);
            }
            self.debris[di] = d;
        }
        self.marks
            .switch(false, self.removed_since_islands > took_at);
        self.after_hits();
        // Compact dead particles occasionally (order-preserving, deterministic).
        if self.debris.len() > 256
            && self.debris.iter().filter(|d| !d.alive).count() * 2 > self.debris.len()
        {
            self.debris.retain(|d| d.alive);
        }
    }

    /// The grid can change under a particle (a chunk or shell settling, a bulging cell
    /// moving into a hole). One found inside material steps out to a neighbouring air
    /// cell, or, if it is buried, embeds where it is. Returns false if it embedded.
    fn step_out_of_material(&self, d: &mut Debris) -> bool {
        let Some((ci, cj)) = self.grid.cell_at(d.x as f64, d.y as f64) else {
            return true;
        };
        if self.grid.mat[self.grid.idx(ci, cj)] == AIR {
            return true;
        }
        match self.air_spot_near(V2::new(d.x as f64, d.y as f64)) {
            Some(p) => {
                d.x = p.x as f32;
                d.y = p.y as f32;
                true
            }
            None => {
                d.resting = true;
                d.vx = 0.0;
                d.vy = 0.0;
                false
            }
        }
    }

    /// End of step: no moving particle is left inside material.
    fn eject_debris_from_material(&mut self) {
        for di in 0..self.debris.len() {
            if !self.debris[di].alive || self.debris[di].resting {
                continue;
            }
            let mut d = self.debris[di].clone();
            self.step_out_of_material(&mut d);
            self.debris[di] = d;
        }
    }

    /// A particle that came to rest against solid material (embedded in a wall, or
    /// lying on a plate or on settled rubble) settles into the grid as rubble of its own
    /// material: as many connected cells as its mass fills, each covered by its share, so
    /// mass is conserved. What finds no room stays a (lighter) resting particle, as does
    /// one resting on open ground.
    fn settle_debris(&mut self, d: &mut Debris) {
        // (What burns is gone before it matters. As a cell it would start to burn all over again.)
        let p = &self.props[d.mat as usize];
        if p.flame_k > 0.0 && d.temp >= p.ignite_k {
            return;
        }
        let Some((i, j)) = self.grid.cell_at(d.x as f64, d.y as f64) else {
            return;
        };
        if !self.open_for_rubble(i, j) {
            return;
        }
        let w = self.grid.stride();
        let k = self.grid.idx(i, j);
        if [k - 1, k + 1, k - w, k + w]
            .iter()
            .all(|&q| self.grid.mat[q] == AIR)
        {
            return;
        }
        let cell_mass = self.props[d.mat as usize].rho
            * (self.cell_mm as f32 * 1e-3).powi(2)
            * SLICE_MM as f32
            * 1e-3;
        let cells = d.mass / cell_mass;
        if cells < 0.25 {
            return;
        }
        // Breadth first from where it lies, downward before sideways before up.
        let want = cells.ceil() as usize;
        let mut spots = vec![(i, j)];
        let mut next = 0;
        while next < spots.len() && spots.len() < want {
            let (ci, cj) = spots[next];
            next += 1;
            for (ni, nj) in [(ci, cj - 1), (ci - 1, cj), (ci + 1, cj), (ci, cj + 1)] {
                if spots.len() < want && !spots.contains(&(ni, nj)) && self.open_for_rubble(ni, nj)
                {
                    spots.push((ni, nj));
                }
            }
        }
        let cover = cells / want as f32;
        let placed = spots.len();
        // (Brittle material that settles is crushed already: it comes loose as the grains it crumbles
        // to by the rule for crushed cells, once it could have fallen a cell and has air beside it,
        // never standing as a block in the open.)
        let crumbly = self.props[d.mat as usize].crumbles != AIR;
        for &(ci, cj) in &spots {
            self.grid.place_rubble(ci, cj, d.mat, cover, d.temp);
            if crumbly {
                let k = self.grid.idx(ci, cj);
                self.settled_crushed(k);
            }
        }
        for (ci, cj) in spots {
            self.grid.recompute_normals(ci, cj, 1);
            if d.temp > 600.0 {
                self.grid.heat_flag(ci, cj);
            }
        }
        if placed == want {
            d.alive = false;
        } else {
            d.mass -= placed as f32 * cover * cell_mass;
        }
    }

    /// Can settling debris fill this cell? Empty, not a hole broken this very step, and
    /// not where a body is.
    fn open_for_rubble(&self, i: usize, j: usize) -> bool {
        let g = &self.grid;
        if i < 1 || j < 1 || i + 1 >= g.w || j + 1 >= g.h {
            return false;
        }
        let k = g.idx(i, j);
        if g.mat[k] != AIR || self.fresh_holes.contains(&k) {
            return false;
        }
        self.free_of_bodies(i, j)
    }

    /// No dummy and no body is in cell (i, j).
    pub(crate) fn free_of_bodies(&self, i: usize, j: usize) -> bool {
        if self.crew_in_cell(i, j) {
            return false;
        }
        let c = self.grid.center_mm(i, j);
        let cell = self.cell_mm;
        !self.bodies.iter().any(|b| {
            let r = b.radius() + cell;
            b.alive
                && !b.exited
                && (b.com_world() - c).len2() <= r * r
                && b.cells
                    .iter()
                    .any(|q| q.alive && (b.cell_world(q) - c).len2() < cell * cell)
        })
    }

    /// Mass of the material in grid cell `k`, kg.
    pub(crate) fn cell_kg(&self, k: usize) -> f64 {
        let rho = self.props[self.grid.mat[k] as usize].rho as f64;
        rho * self.grid.cover[k] as f64 * self.cell_mm.powi(2) * SLICE_MM * 1e-9
    }

    /// Turn a cell into a debris particle and clear it. It leaves with the velocity the
    /// waves gave it plus `extra_vel`, which came from something moving at `pusher` m/s.
    pub(crate) fn break_cell(&mut self, i: usize, j: usize, extra_vel: V2, pusher: f64) {
        let k = self.grid.idx(i, j);
        let m = self.grid.mat[k];
        if m == AIR {
            return;
        }
        if self.burns_up(k) {
            return;
        }
        let (ux, uy) = self.grid.cell_vel(i, j);
        let mass = self.cell_kg(k) as f32;
        let temp = self.grid.temp[k];
        let c = self.grid.center_mm(i, j);
        let jitter = V2::new(self.rng.normal() as f64, self.rng.normal() as f64) * 5.0;
        let wave = V2::new(ux as f64, uy as f64);
        // What can move it: its own motion in the wave, the stress it lets go of (p / rho c,
        // at most what it can bear before it breaks), and whatever pushed it out.
        let mp = &self.props[m as usize];
        let release = self.grid.p[k].abs().min(mp.spall_mpa) as f64 * 1e6 / (mp.rho * mp.c) as f64;
        let source = wave.len() + release + pusher;
        let vel = scatter(wave + extra_vel, jitter, source);
        self.grid.clear_cell(i, j);
        self.grid.recompute_normals(i, j, 2);
        self.removed_since_islands += 1;
        self.report.cells_destroyed += 1;
        self.spall_this_step.0 += 1;
        self.spall_this_step.1 = self.spall_this_step.1 + c;
        self.shed(c, vel, source, mass, m, temp, DebrisKind::Spall);
    }

    /// How fast a piece turns as a whole, given how its cells move in the waves, rad/s.
    fn spin_of(&self, cells: &[usize]) -> f64 {
        let each = || {
            cells
                .iter()
                .map(|&k| (self.grid.center_of(k), self.grid.ij(k)))
        };
        let mid = each().fold(V2::ZERO, |s, c| s + c.0) * (1.0 / cells.len() as f64);
        let (mut turn, mut size) = (0.0, 0.0);
        for (p, (i, j)) in each() {
            let r = (p - mid) * 1e-3;
            let (x, y) = self.grid.cell_vel(i, j);
            turn += r.cross(V2::new(x as f64, y as f64));
            size += r.len2();
        }
        turn / size.max(1e-12)
    }

    /// Small pieces of plate cut off from everything else become debris, and barrels that nothing
    /// holds any more fall, whatever their size.
    #[inline(never)]
    fn detach_islands(&mut self) {
        // (Pieces cut loose by what something of the shot took away are part of the shot.)
        let was = self.marks.begin(self.marks.islands);
        self.marks.islands = false;
        self.detach_islands_now();
        self.marks.end(was, false);
        self.marks.islands = false;
    }

    fn detach_islands_now(&mut self) {
        self.removed_since_islands = 0;
        self.steps_since_islands = 0;
        let cell2 = (self.cell_mm * self.cell_mm) as f32;
        let min_cells = ((600.0 / cell2).ceil() as usize).max(2);
        for cells in self.loose_islands(min_cells) {
            let n = cells.len();
            let alive_chunks = self
                .bodies
                .iter()
                .filter(|b| b.alive && !b.asleep && b.kind == crate::shell::BodyKind::Chunk)
                .count();
            let long = n >= min_cells;
            if long || n >= 2 && alive_chunks < self.params.max_chunks {
                let c = self.grid.center_of(cells[0]);
                let spin = long.then(|| self.spin_of(&cells));
                self.cells_to_chunk(&cells, false, V2::ZERO);
                // (A splinter leaves with a spin of its own; this is too big to be flicked.)
                if let (Some(spin), Some(b)) = (spin, self.bodies.last_mut()) {
                    b.omega = spin;
                }
                self.emit(c, EventKind::PlateFracture { cells: n as u32 });
            } else {
                for k in cells {
                    let (i, j) = self.grid.ij(k);
                    self.break_cell(i, j, V2::ZERO, 0.0);
                }
            }
        }
        self.removed_since_islands = 0;
    }

    /// Pieces of fewer than `min_cells` joined cells that do not lie on the ground (those stay
    /// where they are), each with its cells in order, in the order of their first cells. A gun
    /// barrel is held only by what it is joined to: a piece of one that is joined to nothing but
    /// rubble counts whatever its size.
    ///
    /// None were left after the last look, so a new one has a cell that has changed since, or
    /// one next to it: only those are followed, and no further than it takes to see that a piece
    /// is big enough.
    pub(crate) fn loose_islands(&mut self, min_cells: usize) -> Vec<Vec<usize>> {
        // Where the barrels of each tank start among its solids.
        let barrels: Vec<usize> = self.interiors.iter().map(|i| i.first_barrel).collect();
        // (Grains are never a loose piece: they fall by themselves, see `terrain`.)
        let grains = &self.grain_mats;
        let g = &mut self.grid;
        let has_barrels = (barrels.iter().zip(&self.tank_shapes)).any(|(&b, s)| b < s.len());
        let of_barrel = |o: u16| {
            owner::tank(o).is_some_and(|(t, n)| {
                barrels
                    .get(t)
                    .is_some_and(|&b| n >= b && n != owner::STOWED)
            })
        };
        let up = g.stride();
        let disturbed = std::mem::take(&mut g.disturbed);
        let reshaped = std::mem::take(&mut g.reshaped);
        let mut starts: Vec<usize> = Vec::new();
        if reshaped {
            // (A piece with a longer row than that is big enough.)
            starts = g.short_rows(min_cells);
        }
        if !reshaped || has_barrels {
            let (w, h) = (g.w, g.h);
            let around = |&k: &usize| {
                let (i, j) = g.ij(k);
                let inner = i > 0 && j > 0 && i + 1 < w && j + 1 < h;
                let near = [k, k.wrapping_sub(1), k + 1, k.wrapping_sub(up), k + up];
                near.into_iter().take(if inner { 5 } else { 1 })
            };
            starts.extend(disturbed.iter().flat_map(around));
        }
        starts.sort_unstable();
        starts.dedup();
        const BIG: u32 = 1;
        let seen = &mut self.seen;
        let mut touched: Vec<usize> = Vec::new();
        let mut loose: Vec<Vec<usize>> = Vec::new();
        for (n, &start) in starts.iter().enumerate() {
            if g.mat[start] == AIR || seen[start] != 0 {
                continue;
            }
            let id = n as u32 + 2;
            let mut cells = vec![start];
            seen[start] = id;
            let mut next = 0;
            let mut big = false;
            // Cells of what can hold a barrel up; has a piece of barrel. (Splinters that have
            // settled are still marked as what they came from, so it takes a whole piece's worth.)
            let (mut holds, mut barrel) = (0, false);
            while next < cells.len() && !big {
                let q = cells[next];
                next += 1;
                if has_barrels {
                    let o = g.owner[q];
                    let tube = of_barrel(o);
                    barrel |= tube;
                    holds += usize::from(o != 0 && !tube);
                }
                big = g.ij(q).1 <= 1
                    || grains.contains(&g.mat[q])
                    || holds >= min_cells
                    || !has_barrels && cells.len() >= min_cells;
                for nb in [q - 1, q + 1, q - up, q + up] {
                    if g.mat[nb] == AIR {
                        continue;
                    }
                    match seen[nb] {
                        0 => {
                            seen[nb] = id;
                            cells.push(nb);
                        }
                        // Part of one that is known to be big. (Others are complete: nothing
                        // else touches them.)
                        BIG => big = true,
                        _ => {}
                    }
                }
            }
            big |= !barrel && cells.len() >= min_cells;
            touched.extend_from_slice(&cells);
            if big {
                cells.iter().for_each(|&k| seen[k] = BIG);
            } else {
                cells.sort_unstable();
                loose.push(cells);
            }
        }
        touched.iter().for_each(|&k| seen[k] = 0);
        loose.sort_unstable_by_key(|cells| cells[0]);
        loose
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
            } else if self.fuzes.has_burst(s.id) {
                self.report.penetrator_mass_frac // (It did not break up, it went off.)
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
        self.look_inside(pi);
        let s = &self.bodies[pi];
        // One that has met no armor, only another body (a shell lodged in the plate, say), is done
        // when it has come off that, or hardly moves any more.
        let knocked = s.knocked.filter(|_| !s.ever_contact && !s.touching);
        let spent = knocked.is_some() && s.speed() < SPENT_M_S;
        let decided_free = !s.in_contact
            && (s.ever_contact || knocked.is_some())
            && {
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
            }
            && {
                // ...and out of the plate: behind it, or heading back out of its face. A
                // shell still flying forward inside its own hole has not finished.
                let o = s.contact_owner;
                self.through_plate(pi)
                    || (o > 0 && s.vel.dot(s.face_met()) > 0.0)
                    || knocked.is_some_and(|away| s.vel.dot(away) > 0.0)
            };
        let finished = !s.alive || s.asleep || s.exited || spent || decided_free;
        let timeout = self
            .report
            .first_contact_s
            .is_some_and(|t0| self.time - t0 > 0.02);
        if !(finished || timeout) {
            return;
        }
        let met = s.ever_contact || s.knocked.is_some();
        if !met && s.alive && !s.exited && !s.asleep && !timeout {
            return;
        }
        let last = self.report.interactions.last().map(|i| i.kind);
        let outcome = if !met {
            Outcome::Miss
        } else if s.inside.is_some() {
            // Whatever it glances off or sticks in once it is in there.
            Outcome::Penetrated
        } else if s.alive
            && !s.asleep
            && (last == Some(InteractionKind::Perforated)
                || (last.is_none() && self.through_plate(pi)))
        {
            Outcome::Penetrated
        } else if self.report.shattered {
            Outcome::Shattered
        } else if s.alive && !s.asleep && !spent {
            // Free and moving after contact without perforating: it glanced off.
            Outcome::Ricochet
        } else {
            Outcome::Stopped
        };
        if outcome == Outcome::Penetrated {
            // (Of one that ends up inside a tank: as it got in.)
            self.report.residual_velocity = match s.inside {
                Some(v) if !(decided_free || s.exited) => v,
                _ => s.speed(),
            };
        }
        self.report.outcome = Some(outcome);
        self.report.decided_at_s = Some(self.time);
        let p = self.bodies[pi].com_world();
        self.emit(p, EventKind::Outcome { outcome });
    }

    /// Has body `si` gone through the plate it is in contact with? Judged along the
    /// normal of the face it entered (not its flight direction, which on a grazing
    /// hit points back along the plate's own face): its nose must have the plate
    /// between it and that face.
    pub(crate) fn through_plate(&self, si: usize) -> bool {
        let s = &self.bodies[si];
        let o = s.contact_owner;
        // Judge by the centre of mass, not the nose: a shell that tumbles as it punches
        // through can end the contact with its nose turned back toward the plate.
        self.is_behind(o, s.com_world(), -s.contact_normal)
    }

    /// Is `p` behind plate `owner` as seen along `dir` (the plate lies back along -dir)?
    pub(crate) fn is_behind(&self, owner: u16, p: V2, dir: V2) -> bool {
        self.shape_of(owner)
            .is_some_and(|s| !s.contains(p) && s.ray_hit(p, -dir).is_some())
    }

    /// See whether body `si` has got into a tank, every little way.
    fn look_inside(&mut self, si: usize) {
        const EVERY_MM: f64 = 20.0;
        let b = &self.bodies[si];
        let at = b.com_world();
        if b.inside.is_some() || !b.ever_contact || (at - b.looked_at).len() < EVERY_MM {
            return;
        }
        let inside = self.interiors.iter().any(|t| t.holds(at));
        let b = &mut self.bodies[si];
        b.looked_at = at;
        if inside {
            b.inside = Some(b.speed());
            self.note_gone_through(si);
        }
    }

    /// Record each plate the body that was fired has gone through since the last look. True if
    /// the one it was last in contact with is among them.
    pub(crate) fn note_gone_through(&mut self, si: usize) -> bool {
        let s = &self.bodies[si];
        let (p, exit_speed, path_mm) = (s.com_world(), s.speed(), s.path_mm);
        let main = s.contact_owner;
        let mut all = false;
        for q in 0..if s.primary { s.met.len() } else { 0 } {
            let m = self.bodies[si].met[q].clone();
            if !m.open || !self.is_behind(m.owner, p, -m.face) {
                continue;
            }
            all |= m.owner == main;
            self.bodies[si].met[q].open = false;
            // (It may brush the wall of its hole again on its way out: that is one hole.)
            if let Some(i) = m.through {
                let i = &mut self.report.interactions[i];
                (i.exit_speed, i.path_mm) = (exit_speed, path_mm);
                continue;
            }
            self.bodies[si].met[q].through = Some(self.report.interactions.len());
            let owner = m.owner;
            self.report.interactions.push(Interaction {
                owner,
                kind: InteractionKind::Perforated,
                entry: m.entry,
                entry_speed: m.speed,
                exit_speed,
                path_mm,
            });
            self.emit(p, EventKind::Perforation { owner, exit_speed });
        }
        all
    }

    /// Record the end of a contact episode for a body (called from contact code): what came of
    /// each plate it has touched since the last one, those it has gone through first.
    pub(crate) fn end_contact(&mut self, si: usize) {
        let noted = self.note_gone_through(si);
        let s = &self.bodies[si];
        let (p, speed, owner) = (s.com_world(), s.speed(), s.contact_owner);
        let shell = s.kind == crate::shell::BodyKind::Shell;
        let perforated = self.through_plate(si);
        // Not behind the plate: it only counts as a ricochet if it is moving away from the
        // surface it hit; otherwise it is still approaching (e.g. a hollow windscreen
        // crumpled) and the contact episode simply continues later.
        let away = owner > 0 && s.vel.dot(s.face_met()) > 0.0;
        let s = &mut self.bodies[si];
        s.in_contact = false;
        if !perforated && !away {
            return;
        }
        s.episode_open = false;
        if perforated {
            // (A shell that went through lets go of its rubble as it leaves: `release_pushed`.)
            if shell && !s.primary {
                let exit_speed = speed;
                self.emit(p, EventKind::Perforation { owner, exit_speed });
            }
            return;
        }
        s.drop_rubble();
        if noted {
            return;
        }
        s.met.iter_mut().for_each(|m| m.open &= m.owner != owner);
        if s.primary {
            self.report.interactions.push(Interaction {
                owner,
                kind: InteractionKind::Ricochet,
                entry: s.contact_entry,
                entry_speed: s.contact_speed,
                exit_speed: speed,
                path_mm: s.path_mm,
            });
        }
        if shell {
            self.emit(p, EventKind::Ricochet { owner, speed });
        }
    }

    /// Chunk index helper for renderers.
    pub fn chunk_size() -> usize {
        CHUNK
    }
}

impl Sim {
    /// Kinetic energy of every live body (shell pieces and plate chunks), J.
    pub fn kinetic_energy_j(&self) -> f64 {
        self.bodies
            .iter()
            .filter(|b| b.alive)
            .map(|b| 0.5 * b.mass * b.vel.len2() + 0.5 * b.inertia * b.omega * b.omega)
            .sum()
    }

    /// Adds `q` joules of heat to grid cell `k`, whose heated mass is `m_heat` kg
    /// (`m_cell` is the mass of the whole cell). The cell gets no hotter than its melting
    /// point; heat beyond that melts it. Returns the share of the cell melted (0 if none).
    pub(crate) fn heat_grid_cell(&mut self, k: usize, q: f64, m_heat: f64, m_cell: f64) -> f64 {
        let m = self.grid.mat[k];
        if m == AIR || q <= 0.0 || m_heat <= 0.0 {
            return 0.0;
        }
        let tp = self.props[m as usize];
        self.report.heat_j += q;
        let t = self.grid.temp[k] as f64 + q / (m_heat * tp.cp as f64);
        let melt = tp.blow_k as f64;
        if t <= melt {
            self.grid.temp[k] = t as f32;
            return 0.0;
        }
        // (What burns already is hotter than that.)
        self.grid.temp[k] = self.grid.temp[k].max(tp.blow_k);
        let excess = (t - melt) * m_heat * tp.cp as f64;
        excess / (m_cell.max(1e-12) * tp.fusion_j.max(1.0) as f64)
    }

    /// Adds `q` joules of heat to cell `ci` of body `si`, capped at its melting point.
    /// Heat beyond that melts mass off the cell's surface: the molten film is wiped off
    /// as droplets (molten debris) and the cell gets lighter, keeping its shape until
    /// most of it is gone. True once it has melted through.
    /// `at`: where the film leaves the body (the plate cell it is rubbing on).
    pub(crate) fn heat_body_cell(&mut self, si: usize, ci: usize, q: f64, at: V2) -> bool {
        if q <= 0.0 {
            return false;
        }
        let c = &mut self.bodies[si].cells[ci];
        let tp = self.props[c.mat as usize];
        self.report.heat_j += q;
        let t = c.temp as f64 + q / (c.mass * tp.cp as f64);
        let melt = tp.melt_k as f64;
        if t <= melt {
            c.temp = t as f32;
            self.bodies[si].hot = true;
            return false;
        }
        c.temp = tp.melt_k;
        self.bodies[si].hot = true;
        let c = &mut self.bodies[si].cells[ci];
        let excess = (t - melt) * c.mass * tp.cp as f64;
        let original = c.mass / (1.0 - c.melted as f64).max(1e-6);
        let off = (excess / tp.fusion_j.max(1.0) as f64).min(c.mass);
        c.mass -= off;
        c.melted = (1.0 - c.mass / original) as f32;
        let gone = c.melted >= 0.8;
        if gone {
            c.integ = 0.0;
        }
        let (mat, pos) = (c.mat, at);
        let s = &mut self.bodies[si];
        s.molten_kg += off;
        // Throw the film off as droplets of about a gram (3D). The plate holds the film
        // back, so it leaves backward out of the crater like other ejecta (never ahead of
        // the nose, where it would settle in the shell's path).
        if s.molten_kg >= 1e-3 {
            let m = s.molten_kg;
            s.molten_kg = 0.0;
            let vel = -s.dir() * (0.15 * s.speed());
            s.recompute_mass();
            let source = self.bodies[si].source_speed;
            self.throw(
                pos,
                vel,
                source,
                m as f32,
                mat,
                tp.melt_k,
                crate::debris::DebrisKind::ShellFragment,
            );
        }
        gone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every tank holds its crew. What is in front of it, under it or between two layers of its
    /// armor is not inside.
    #[test]
    fn inside_a_tank_is_where_the_crew_sits() {
        use crate::{Facing, Resolution};
        let data = GameData::embedded();
        let interior = |tank: &str, facing: Facing| {
            let spec = TankSpec {
                tank: tank.into(),
                facing,
                at: V2::ZERO,
                crew: Vec::new(),
            };
            let resolution = Resolution { cell_mm: 4.0 };
            let range = RangeSetup {
                terrain: Vec::new(),
                resolution,
                plates: Vec::new(),
                tanks: Vec::new(),
                dummies: Vec::new(),
            };
            Sim::new(&data, SimParams::test_range(), &range, 1).interior(&spec)
        };
        for t in &data.tanks {
            for f in [Facing::Front, Facing::Side] {
                let s = t.section(f);
                let inside = interior(&t.id, f);
                let (lo, hi) = s.bounds().unwrap();
                for d in s.dummies(f, V2::ZERO) {
                    let (a, b) = data.crew.bounds(&d, &data.crew.posture(&d));
                    assert!(inside.holds((a + b) * 0.5), "{} {f:?} {d:?}", t.id);
                }
                let y = 0.5 * (lo.y + hi.y);
                for p in [
                    V2::new(lo.x - 50.0, y),
                    V2::new(hi.x + 50.0, y),
                    V2::new(0.5 * (lo.x + hi.x), lo.y - 50.0),
                ] {
                    assert!(!inside.holds(p), "{} {f:?} {p:?}", t.id);
                }
            }
        }
        // Between a mantlet and the turret, behind a spaced plate, behind a skirt.
        for (tank, f, x, y) in [
            ("hartmann", Facing::Front, 1440.0..=1540.0, 2060.0),
            ("zorin", Facing::Front, 1350.0..=1430.0, 1900.0),
            ("warden", Facing::Side, 80.0..=100.0, 1300.0),
        ] {
            let inside = interior(tank, f);
            let mut x0 = *x.start();
            while x0 <= *x.end() {
                assert!(!inside.holds(V2::new(x0, y)), "{tank} {f:?}: {x0}, {y}");
                x0 += 5.0;
            }
        }
    }
}
