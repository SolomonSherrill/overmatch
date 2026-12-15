//! Game-side state: the test range (setup + live sim), display settings, the display
//! clock and the replay. The game never computes outcomes: it builds inputs (plates,
//! fire commands), steps the core sim, and reads its state.

use bevy::prelude::*;
use overmatch_core::flight::FlightResult;
use overmatch_core::{
    BodyKind, FireCommand, GameData, Gun, PlateSpec, RangeSetup, Resolution, Sim, SimParams, V2,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Normal,
    Stress,
    Temperature,
    Armor,
}

impl View {
    pub fn label(self) -> &'static str {
        match self {
            View::Normal => "1 Normal",
            View::Stress => "2 Stress",
            View::Temperature => "3 Temperature",
            View::Armor => "4 Effective armor",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Speed {
    X1,
    Quarter,
    Twentieth,
}

impl Speed {
    pub fn factor(self) -> f64 {
        match self {
            Speed::X1 => 1.0,
            Speed::Quarter => 0.25,
            Speed::Twentieth => 0.05,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Speed::X1 => "1x",
            Speed::Quarter => "0.25x",
            Speed::Twentieth => "0.05x",
        }
    }
}

/// How fast sim time runs per display second at 1x, by what is happening.
/// Impacts last microseconds, so they run 1000x slower than settling debris.
pub const RATE_IMPACT: f64 = 1e-3;
pub const RATE_SETTLING: f64 = 0.2;
pub const RATE_IDLE: f64 = 1.0;

/// The display-side reading of the sim's phase (only used to pick a display rate).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DisplayPhase {
    Idle,
    Flight,
    Impact,
    Settling,
}

pub fn display_phase(sim: &Sim) -> DisplayPhase {
    use overmatch_core::SimPhase;
    match sim.phase() {
        SimPhase::Impact => DisplayPhase::Impact,
        SimPhase::Idle => DisplayPhase::Idle,
        _ => {
            let shell_flying = sim.bodies.iter().any(|b| {
                b.kind == BodyKind::Shell && b.alive && !b.exited && !b.asleep && b.speed() > 50.0
            });
            if shell_flying {
                DisplayPhase::Flight
            } else {
                DisplayPhase::Settling
            }
        }
    }
}

pub fn phase_rate(p: DisplayPhase) -> f64 {
    match p {
        DisplayPhase::Impact | DisplayPhase::Flight => RATE_IMPACT,
        DisplayPhase::Settling => RATE_SETTLING,
        DisplayPhase::Idle => RATE_IDLE,
    }
}

/// One shot: the world before it plus the command. Replays re-run the sim from this.
#[derive(Clone)]
pub struct ShotRecord {
    pub start: Sim,
    pub cmd: FireCommand,
}

#[derive(Resource)]
pub struct Range {
    pub data: GameData,
    pub params: SimParams,
    pub setup: RangeSetup,
    pub sim: Sim,
    pub seed: u64,
    pub shell_idx: usize,
    pub gun: Gun,
    pub selected: Option<usize>,
    pub persist_damage: bool,
    pub last_shot: Option<ShotRecord>,
    pub shots: u64,
    /// Index into sim.events already handled by the game-feel/report systems.
    pub events_seen: usize,
    /// Bumped whenever the sim is rebuilt (renderer invalidation).
    pub generation: u64,
}

pub const DEFAULT_SEED: u64 = 0x0E7A_A7C4;

impl Range {
    pub fn new(data: GameData) -> Self {
        let params = SimParams::default();
        let setup = RangeSetup::single_plate(Resolution::DEFAULT, "rha", 80.0, 30.0);
        let sim = Sim::new(&data, params.clone(), &setup, DEFAULT_SEED);
        let shell_idx = data.shells.iter().position(|s| s.id == "ap").unwrap_or(0);
        let mut r = Range {
            data,
            params,
            setup,
            sim,
            seed: DEFAULT_SEED,
            shell_idx,
            gun: Gun {
                range_m: 500.0,
                height_m: 1.2,
                aim_mm: 450.0,
                aim_x_mm: 800.0,
                elevation_deg: 0.0,
            },
            selected: Some(0),
            persist_damage: false,
            last_shot: None,
            shots: 0,
            events_seen: 0,
            generation: 0,
        };
        r.solve_aim();
        r
    }

    pub fn cell_mm(&self) -> f64 {
        self.setup.resolution.cell_mm as f64
    }

    /// Rebuild the sim from the setup (re-rasterizes plates; damage and debris are lost).
    pub fn rebuild(&mut self) {
        self.sim = Sim::new(
            &self.data,
            self.params.clone(),
            &self.setup,
            self.seed.wrapping_add(self.shots),
        );
        self.events_seen = 0;
        self.generation += 1;
    }

    pub fn set_data(&mut self, data: GameData) {
        self.data = data;
        if self.shell_idx >= self.data.shells.len() {
            self.shell_idx = 0;
        }
        for p in &mut self.setup.plates {
            if self.data.material_id(&p.material).is_none() {
                p.material = self
                    .data
                    .armor_materials()
                    .next()
                    .map(|(_, m)| m.id.clone())
                    .unwrap_or_default();
            }
        }
        self.last_shot = None;
        self.rebuild();
        self.solve_aim();
    }

    pub fn shell(&self) -> &overmatch_core::ShellDef {
        &self.data.shells[self.shell_idx]
    }

    pub fn flight(&self) -> FlightResult {
        self.gun.flight(self.shell())
    }

    /// Entry point (window left edge, mm) and velocity of the shell.
    pub fn entry(&self) -> Option<(V2, V2)> {
        self.gun.entry(self.shell(), self.params.window_h_mm as f64)
    }

    /// Choose the elevation that makes the trajectory pass through (aim_x, aim_mm).
    pub fn solve_aim(&mut self) {
        self.gun.solve_aim(&self.data.shells[self.shell_idx]);
    }

    pub fn fire(&mut self) -> Result<(), String> {
        let window_h = self.params.window_h_mm as f64;
        let Some(cmd) = self
            .gun
            .fire_command(self.shell(), window_h, self.cell_mm())
        else {
            return Err(
                "the trajectory misses the window: adjust elevation, height or range".into(),
            );
        };
        if !self.persist_damage {
            self.rebuild();
        }
        self.last_shot = Some(ShotRecord {
            start: self.sim.clone(),
            cmd: cmd.clone(),
        });
        self.sim.fire(&cmd);
        self.shots += 1;
        Ok(())
    }

    /// Plate under a world point (mm), by its vector shape.
    pub fn plate_at(&self, p: V2) -> Option<usize> {
        self.setup
            .plates
            .iter()
            .rposition(|pl| pl.shape().contains(p))
    }

    pub fn shot_dir(&self) -> V2 {
        match self.entry() {
            Some((_, v)) => v * (1.0 / v.len()),
            None => V2::new(1.0, 0.0),
        }
    }

    /// Apply an edit of plate `i` (already changed in the setup) to the live sim,
    /// keeping the damage on every other plate.
    pub fn edit_plate(&mut self, i: usize) {
        if let Some(spec) = self.setup.plates.get(i).cloned() {
            self.sim.set_plate(i, Some(spec));
            self.generation += 1;
        }
    }

    /// Remove plate `i` from the setup and the live sim (other plates keep damage).
    pub fn remove_plate(&mut self, i: usize) {
        if i < self.setup.plates.len() {
            self.setup.plates.remove(i);
            self.sim.set_plate(i, None);
            self.generation += 1;
        }
    }

    pub fn add_plate(&mut self, at: V2) {
        let material = self
            .selected
            .and_then(|i| self.setup.plates.get(i))
            .map(|p| p.material.clone())
            .unwrap_or_else(|| "rha".into());
        self.setup.plates.push(PlateSpec {
            material,
            thickness_mm: 40.0,
            height_mm: 400.0,
            angle_deg: 0.0,
            center: at,
        });
        let i = self.setup.plates.len() - 1;
        self.selected = Some(i);
        self.edit_plate(i);
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PixelSize {
    Auto,
    Fixed(u32),
}

#[derive(Resource)]
pub struct Settings {
    pub view: View,
    pub pixel_size: PixelSize,
    pub snap_chunks: bool,
    pub label_all: bool,
    pub debug_overlay: bool,
    pub perf_overlay: bool,
    pub help: bool,
    pub hit_stop: bool,
    pub shake: bool,
    pub follow: bool,
    pub auto_replay: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            view: View::Normal,
            pixel_size: PixelSize::Auto,
            snap_chunks: false,
            label_all: false,
            debug_overlay: false,
            perf_overlay: true,
            help: true,
            hit_stop: true,
            shake: true,
            follow: false,
            auto_replay: false,
        }
    }
}

/// Wall-clock time the sim may use per display frame, s. Of the 8.3 ms a 120 fps frame
/// has, the rest is for painting, the body mesh and Bevy.
pub const SIM_BUDGET_S: f64 = 0.0065;

/// Display clock: maps frame time to sim time. Never touches the sim's own stepping rule.
#[derive(Resource)]
pub struct Clock {
    pub speed: Speed,
    pub paused: bool,
    pub step_once: bool,
    /// Display seconds owed to the sim.
    pub acc: f64,
    /// Current display rate (sim s per display s at 1x), smoothed when speeding up.
    pub rate: f64,
    pub hitstop: f64,
    /// Wall-clock budget for sim work per frame, s.
    pub budget_s: f64,
    pub budget_hit: bool,
    pub steps_last_frame: u64,
    pub sim_wall_ms: f64,
    pub frame_ms: f64,
}

/// CPU time spent drawing the last frame, ms.
#[derive(Resource, Default)]
pub struct DrawTimes {
    /// Painting and lighting the cell texture.
    pub paint_ms: f64,
    /// Building the body and debris mesh.
    pub mesh_ms: f64,
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            speed: Speed::X1,
            paused: false,
            step_once: false,
            acc: 0.0,
            rate: RATE_IMPACT,
            hitstop: 0.0,
            budget_s: SIM_BUDGET_S,
            budget_hit: false,
            steps_last_frame: 0,
            sim_wall_ms: 0.0,
            frame_ms: 0.0,
        }
    }
}

#[derive(Resource, Default)]
pub struct Replay {
    pub sim: Option<Sim>,
    pub keyframes: Vec<Sim>,
    pub kf_interval: f64,
    pub t_start: f64,
    pub t_end: f64,
    /// Seconds until the automatic replay starts (counts down after a decided shot).
    pub pending: Option<f64>,
    /// Replay ended with the same report as the live run.
    pub verified: Option<bool>,
    pub live_report: Option<overmatch_core::ShotReport>,
    /// Scrub request: sim time to jump to.
    pub seek: Option<f64>,
    /// Where the impact camera looks.
    pub focus: Option<Vec2>,
}

impl Replay {
    pub fn active(&self) -> bool {
        self.sim.is_some()
    }
}

/// Visual-only feedback state (shake, trail, toasts).
#[derive(Resource, Default)]
pub struct Feel {
    pub shake: f32,
    pub trail: Vec<Vec2>,
    pub toast: Option<(String, f64)>,
    pub flash: f32,
}

impl Feel {
    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), 4.0));
    }
}

pub fn v2(p: V2) -> Vec2 {
    Vec2::new(p.x as f32, p.y as f32)
}

pub fn from_v2(p: Vec2) -> V2 {
    V2::new(p.x as f64, p.y as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::SavedSetup;
    use overmatch_core::setup::Fire;

    /// A setup saved from the range, loaded and run headless, is the shot the game fires.
    #[test]
    fn a_saved_setup_is_the_shot_the_range_fires() {
        let mut r = Range::new(GameData::embedded());
        r.setup.resolution = Resolution { cell_mm: 8.0 };
        r.rebuild();
        let saved = SavedSetup {
            name: "range".into(),
            range: r.setup.clone(),
            shell: r.shell().id.clone(),
            fire: Fire::Gun(r.gun.clone()),
            seed: r.sim.seed,
        };
        r.fire().unwrap();
        let mut headless = SavedSetup::from_ron(&saved.to_ron())
            .unwrap()
            .start(&r.data, r.params.clone())
            .unwrap();
        for _ in 0..3000 {
            r.sim.step();
            headless.step();
        }
        assert!(r.sim.report.first_contact_s.is_some());
        assert_eq!(r.sim.state_hash(), headless.state_hash());
    }
}
