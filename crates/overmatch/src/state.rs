//! Game-side state: the test range (what is set up, and how it is fired at), display
//! settings and the display clock. The game never computes outcomes: it builds inputs
//! (plates, fire commands) for the sim and reads what comes out (see `player`).

use crate::player::Player;
use bevy::prelude::*;
use overmatch_core::flight::FlightResult;
use overmatch_core::setup::Fire;
use overmatch_core::tank::{Origin, owner};
use overmatch_core::{
    DummySpec, Facing, FireCommand, GameData, Gun, Input, PlateSpec, RangeSetup, Resolution,
    SavedSetup, Section, Shape, SimParams, TankSpec, Terrain, V2,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum View {
    #[default]
    Normal,
    Stress,
    Temperature,
    Armor,
    Damage,
}

impl View {
    pub const ALL: [View; 5] = [
        View::Normal,
        View::Stress,
        View::Temperature,
        View::Armor,
        View::Damage,
    ];

    pub fn label(self) -> &'static str {
        match self {
            View::Normal => "Normal",
            View::Stress => "Stress",
            View::Temperature => "Heat",
            View::Armor => "Armor",
            View::Damage => "Damage",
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
    pub const ALL: [Speed; 3] = [Speed::X1, Speed::Quarter, Speed::Twentieth];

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

/// Something on the range, by its number.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    Plate(usize),
    Dummy(usize),
    Tank(usize),
    Terrain(usize),
}

/// What the Terrain tab of the parts panel offers.
#[derive(Clone, Debug, PartialEq)]
pub enum Ground {
    /// A block of one material.
    Block(String),
    /// A berm of packed soil.
    Berm,
    Sandbags,
}

impl Ground {
    /// The material its card is about.
    pub fn material(&self) -> &str {
        match self {
            Ground::Block(m) => m,
            Ground::Berm => "soil",
            Ground::Sandbags => "sand",
        }
    }

    pub fn name(&self, data: &GameData) -> String {
        match self {
            Ground::Block(m) => data
                .material_id(m)
                .map_or_else(|| m.clone(), |m| data.mat(m).name.clone()),
            Ground::Berm => "Earth berm".into(),
            Ground::Sandbags => "Sandbags".into(),
        }
    }

    /// One line for the player.
    pub fn description(&self, data: &GameData) -> String {
        match self {
            Ground::Block(m) => data
                .material_id(m)
                .map_or_else(String::new, |m| data.mat(m).description.clone()),
            Ground::Berm => "A bank of packed soil, as a tank digs in behind. Two metres of it stop most shells; it slumps where it is cut into.".into(),
            Ground::Sandbags => "Bags of sand laid like bricks. Cheap cover that spills when the cloth is cut.".into(),
        }
    }

    /// The piece with the middle of its foot at `at`.
    pub fn piece(&self, at: V2) -> Terrain {
        match self {
            Ground::Block(m) => Terrain::Berm {
                material: m.clone(),
                points: vec![
                    V2::new(at.x - 300.0, at.y),
                    V2::new(at.x + 300.0, at.y),
                    V2::new(at.x + 300.0, at.y + 300.0),
                    V2::new(at.x - 300.0, at.y + 300.0),
                ],
            },
            Ground::Berm => {
                let berm = Terrain::berm("soil", -900.0, 900.0, 700.0, 500.0);
                berm.shifted(at)
            }
            Ground::Sandbags => Terrain::Sandbags {
                at: at - V2::new(1.5 * overmatch_core::terrain::BAG_MM.0, 0.0),
                across: 3,
                high: 3,
            },
        }
    }
}

/// Something a shot can be aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Plate(usize),
    /// Of tank `.0`.
    Part(usize, Origin),
}

#[derive(Resource)]
pub struct Range {
    pub data: GameData,
    /// How many of the tanks in `data` came with the game; the player's own follow.
    pub stock_tanks: usize,
    pub params: SimParams,
    pub setup: RangeSetup,
    pub seed: u64,
    pub shell_idx: usize,
    pub gun: Gun,
    pub selected: Option<Pick>,
    pub persist_damage: bool,
    /// Shots fired; each world gets a seed of its own from it.
    pub shots: u64,
}

pub const DEFAULT_SEED: u64 = 0x0E7A_A7C4;

/// Height of the test range's gun over the ground, m, before a shell is chosen: from then on, the
/// muzzle height of the player's tank that fires that shell (guns.ron), as in the levels, and no
/// player control.
pub const GUN_HEIGHT_M: f64 = 2.0;

impl Range {
    pub fn new(data: GameData) -> Self {
        let params = SimParams::test_range();
        let setup = RangeSetup::single_plate(Resolution::DEFAULT, "rha", 80.0, 30.0);
        let shell_idx = data.shells.iter().position(|s| s.id == "ap").unwrap_or(0);
        let mut r = Range {
            stock_tanks: data.tanks.len(),
            data,
            params,
            setup,
            seed: DEFAULT_SEED,
            shell_idx,
            gun: Gun {
                range_m: 500.0,
                height_m: GUN_HEIGHT_M,
                aim_mm: 450.0,
                aim_x_mm: 800.0,
                elevation_deg: 0.0,
            },
            selected: Some(Pick::Plate(0)),
            persist_damage: false,
            shots: 0,
        };
        r.solve_aim();
        r
    }

    /// The selected plate, if it is a plate.
    pub fn plate(&self) -> Option<usize> {
        match self.selected? {
            Pick::Plate(i) if i < self.setup.plates.len() => Some(i),
            _ => None,
        }
    }

    /// The selected dummy, if it is a dummy.
    pub fn dummy(&self) -> Option<usize> {
        match self.selected? {
            Pick::Dummy(k) if k < self.setup.dummies.len() => Some(k),
            _ => None,
        }
    }

    /// The selected piece of terrain, if it is one.
    pub fn terrain(&self) -> Option<usize> {
        match self.selected? {
            Pick::Terrain(t) if t < self.setup.terrain.len() => Some(t),
            _ => None,
        }
    }

    /// The piece of terrain under a world point (mm).
    pub fn terrain_at(&self, p: V2) -> Option<usize> {
        self.setup.terrain.iter().rposition(|t| t.contains(p))
    }

    /// Put piece `t` of terrain, as it is in the setup, on the range anew.
    pub fn edit_terrain(&self, t: usize, player: &mut Player) {
        if let Some(spec) = self.setup.terrain.get(t).cloned() {
            player.input(Input::SetTerrain {
                index: t,
                spec: Some(spec),
            });
        }
    }

    pub fn remove_terrain(&mut self, t: usize, player: &mut Player) {
        if t < self.setup.terrain.len() {
            self.setup.terrain.remove(t);
            player.input(Input::SetTerrain {
                index: t,
                spec: None,
            });
        }
    }

    /// A new piece of terrain with the middle of its foot under `at`: on the floor if it is near.
    pub fn add_terrain(
        &mut self,
        what: &Ground,
        at: V2,
        player: &mut Player,
    ) -> Result<(), String> {
        if self.setup.terrain.len() >= overmatch_core::tank::owner::MAX_TERRAIN {
            return Err("the range is full".into());
        }
        let foot = if at.y < 400.0 { V2::new(at.x, 0.0) } else { at };
        self.setup.terrain.push(what.piece(foot));
        let t = self.setup.terrain.len() - 1;
        self.selected = Some(Pick::Terrain(t));
        self.edit_terrain(t, player);
        Ok(())
    }

    /// The selected tank, if it is a tank.
    pub fn tank(&self) -> Option<usize> {
        match self.selected? {
            Pick::Tank(t) if t < self.setup.tanks.len() => Some(t),
            _ => None,
        }
    }

    /// The cross-section tank `t` shows.
    pub fn section(&self, t: usize) -> Option<&Section> {
        let spec = self.setup.tanks.get(t)?;
        Some(self.data.tank(&spec.tank)?.section(spec.facing))
    }

    pub fn cell_mm(&self) -> f64 {
        self.setup.resolution.cell_mm as f64
    }

    /// Set the range up anew (damage and debris are lost).
    pub fn rebuild(&self, player: &mut Player) {
        self.start(player, Vec::new());
    }

    fn start(&self, player: &mut Player, inputs: Vec<Input>) {
        let seed = self.seed.wrapping_add(self.shots);
        player.fresh(&self.setup, &self.params, seed, inputs);
    }

    /// Set the range up like a saved setup. The next shot is the saved one; if it cannot be quite that
    /// (its cell size is no longer offered), there is a note for the player.
    pub fn load(&mut self, s: &SavedSetup, player: &mut Player) -> Result<Option<String>, String> {
        let (s, note) = s.clone().opened();
        let Fire::Gun(gun) = &s.fire else {
            return Err("it is not fired by a gun".into());
        };
        // (Checks materials, shell and trajectory.)
        s.start(&self.data, self.params.clone())?;
        self.setup = s.range.clone();
        self.gun = gun.clone();
        let shell = self.data.shells.iter().position(|d| d.id == s.shell);
        self.shell_idx = shell.unwrap_or(0);
        self.seed = s.seed;
        self.shots = 0;
        self.selected = None;
        self.rebuild(player);
        Ok(note)
    }

    pub fn set_data(&mut self, data: GameData, player: &mut Player) {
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
        for t in (0..self.setup.tanks.len()).rev() {
            if self.data.tank(&self.setup.tanks[t].tank).is_none() {
                for k in self.crew_of(t) {
                    self.drop_dummy(k);
                }
                self.setup.tanks.remove(t);
                // (Others go by its number now.)
                self.selected = None;
            }
        }
        let crew = &self.data.crew;
        for d in &mut self.setup.dummies {
            if crew.pose(&d.pose).is_none() {
                d.pose = crew.poses[0].id.clone();
            }
            if crew.role(&d.role).is_none() {
                d.role = crew.roles[0].id.clone();
            }
        }
        player.set_data(&self.data);
        self.rebuild(player);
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
        // (From the muzzle of the player's tank whose gun fires this shell: in a level, the
        // level's own.)
        let shell = &self.data.shells[self.shell_idx];
        self.gun.height_m = (self.data).muzzle_height_m(shell.gun_mm.unwrap_or(shell.caliber_mm));
        self.gun.solve_aim(shell);
    }

    /// What firing now sends on its way; none if that misses the window.
    pub fn shot(&self) -> Option<FireCommand> {
        let window_h = self.params.window_h_mm as f64;
        self.gun
            .fire_command(self.shell(), window_h, self.cell_mm())
    }

    /// The plate or part of a tank that is first in the way of a shot fired now, as they were
    /// set up (crew and holes aside).
    pub fn first_in_the_way(&self) -> Option<Target> {
        let (from, vel) = self.entry()?;
        let dir = vel.norm();
        let mut all = Vec::new();
        let mut see = |what, shape: &Shape, at: V2| {
            all.extend(shape.ray_hit(from - at, dir).map(|far| (far, what)));
        };
        for (i, p) in self.setup.plates.iter().enumerate() {
            see(Target::Plate(i), &p.shape(), V2::ZERO);
        }
        for (t, spec) in self.setup.tanks.iter().enumerate() {
            let Some(section) = self.section(t) else {
                continue;
            };
            for (i, p) in section.armor.iter().enumerate() {
                see(
                    Target::Part(t, Origin::Armor(i)),
                    &p.outline.shape(),
                    spec.at,
                );
            }
            for (i, m) in section.modules.iter().enumerate() {
                for shape in m.shapes() {
                    see(Target::Part(t, Origin::Module(i)), &shape, spec.at);
                }
            }
        }
        let first = all.into_iter().min_by(|a, b| a.0.total_cmp(&b.0));
        first.map(|f| f.1)
    }

    /// Fire, `aside` mm across the path from the aim (shot dispersion; 0 without it).
    pub fn fire(&mut self, player: &mut Player, aside: f64) -> Result<(), String> {
        let Some(cmd) = self.shot() else {
            return Err(
                "the trajectory misses the window: adjust elevation, height or range".into(),
            );
        };
        let cmd = overmatch_core::gun::dispersed(&cmd, aside);
        if self.persist_damage {
            player.input(Input::Fire(cmd));
        } else {
            self.start(player, vec![Input::Fire(cmd)]);
        }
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

    /// Apply an edit of plate `i` (already changed in the setup) to the world, keeping the
    /// damage on every other plate.
    pub fn edit_plate(&self, i: usize, player: &mut Player) {
        if let Some(spec) = self.setup.plates.get(i).cloned() {
            player.input(Input::SetPlate {
                index: i,
                spec: Some(spec),
            });
        }
    }

    /// Remove plate `i` from the setup and the world (other plates keep damage).
    pub fn remove_plate(&mut self, i: usize, player: &mut Player) {
        if i < self.setup.plates.len() {
            self.setup.plates.remove(i);
            player.input(Input::SetPlate {
                index: i,
                spec: None,
            });
        }
    }

    /// A new plate (of the selected plate's material if none is given).
    pub fn add_plate(&mut self, at: V2, material: Option<String>, player: &mut Player) {
        let material = material
            .or_else(|| {
                let p = &self.setup.plates[self.plate()?];
                Some(p.material.clone())
            })
            .unwrap_or_else(|| "rha".into());
        self.setup.plates.push(PlateSpec {
            material,
            thickness_mm: 40.0,
            height_mm: 400.0,
            angle_deg: 0.0,
            center: at,
        });
        let i = self.setup.plates.len() - 1;
        self.selected = Some(Pick::Plate(i));
        self.edit_plate(i, player);
    }

    /// Put dummy `k`, as it is in the setup, on the range: unhurt, and holding its pose.
    pub fn edit_dummy(&self, k: usize, player: &mut Player) {
        if let Some(spec) = self.setup.dummies.get(k).cloned() {
            player.input(Input::SetDummy {
                index: k,
                spec: Some(spec),
            });
        }
    }

    /// Dummy `k` has been dragged to where it is in the setup. It keeps its wounds.
    pub fn move_dummy(&self, k: usize, player: &mut Player) {
        if let Some(spec) = self.setup.dummies.get(k) {
            let to = spec.at;
            player.input(Input::MoveDummy { index: k, to });
        }
    }

    /// Whoever had no room where they were put has moved over: that is where they are put now.
    pub fn follow_crew(&mut self, player: &mut Player) {
        let Some(seated) = player.seated.take() else {
            return;
        };
        if player.starting() {
            return; // something newer is on its way
        }
        for (d, is) in self.setup.dummies.iter_mut().zip(seated) {
            let here = DummySpec {
                at: d.at,
                ..is.clone()
            };
            if *d == here {
                d.at = is.at;
            }
        }
    }

    /// Take dummy `k` out of the setup. The crews of tanks keep theirs.
    fn drop_dummy(&mut self, k: usize) {
        self.setup.dummies.remove(k);
        for t in &mut self.setup.tanks {
            t.crew.retain(|&c| c != k);
            t.crew.iter_mut().filter(|c| **c > k).for_each(|c| *c -= 1);
        }
    }

    pub fn remove_dummy(&mut self, k: usize, player: &mut Player) {
        if k < self.setup.dummies.len() {
            self.drop_dummy(k);
            player.input(Input::SetDummy {
                index: k,
                spec: None,
            });
        }
    }

    /// A new dummy with its middle at a point.
    pub fn add_dummy(&mut self, at: V2, player: &mut Player) {
        let crew = &self.data.crew;
        let mut spec = DummySpec {
            role: crew.roles[0].id.clone(),
            pose: crew.poses[0].id.clone(),
            cut: Default::default(),
            at: V2::default(),
        };
        let high = crew.bounds(&spec, &crew.posture(&spec)).1.y;
        spec.at = self.footing(at - V2::new(0.0, 0.5 * high), 300.0);
        self.setup.dummies.push(spec);
        let k = self.setup.dummies.len() - 1;
        self.selected = Some(Pick::Dummy(k));
        self.edit_dummy(k, player);
    }

    /// The tank under a world point (mm), and which of its parts.
    pub fn tank_at(&self, p: V2) -> Option<(usize, Origin)> {
        (0..self.setup.tanks.len()).rev().find_map(|t| {
            let at = p - self.setup.tanks[t].at;
            let solids = self.section(t)?.solids(&self.data);
            let hit = solids.into_iter().find(|s| s.shape.contains(at))?;
            Some((t, hit.from))
        })
    }

    /// Where the origin of a cross-section goes when its middle is let go at `at`: inside the
    /// range as far as it fits, with room for a shell to come in ahead of its gun, and on the
    /// floor if it is no more than `near` mm above it.
    pub fn parking(&self, section: &Section, at: V2, near: f64) -> V2 {
        let (lo, hi) = section.bounds().unwrap_or_default();
        let (w, h) = (
            self.params.window_w_mm as f64,
            self.params.window_h_mm as f64,
        );
        let at = at - (lo + hi) * 0.5;
        let y = if at.y < near {
            0.0
        } else {
            at.y.min((h - hi.y).max(0.0))
        };
        let ahead = (w - 20.0 - (hi.x - lo.x)).clamp(20.0, 600.0);
        V2::new(at.x.min(w - 20.0 - hi.x).max(ahead - lo.x), y)
    }

    /// A tank with its middle at a point and a dummy on every seat.
    pub fn add_tank(
        &mut self,
        id: &str,
        facing: Facing,
        at: V2,
        player: &mut Player,
    ) -> Result<(), String> {
        let tank = self.data.tank(id).ok_or("there is no such tank")?;
        if self.setup.tanks.len() >= owner::MAX_TANKS {
            return Err("the range is full".into());
        }
        let at = self.parking(tank.section(facing), at, 300.0);
        let t = self.setup.tanks.len();
        self.setup.tanks.push(TankSpec {
            tank: id.into(),
            facing,
            at,
            crew: Vec::new(),
        });
        self.selected = Some(Pick::Tank(t));
        self.man(t);
        self.edit_tank(t, player);
        Ok(())
    }

    /// Add a dummy for every seat of tank `t`.
    fn man(&mut self, t: usize) {
        let Some(section) = self.section(t) else {
            return;
        };
        let spec = &self.setup.tanks[t];
        let crew = section.dummies(spec.facing, spec.at);
        let first = self.setup.dummies.len();
        self.setup.tanks[t].crew = (first..first + crew.len()).collect();
        self.setup.dummies.extend(crew);
    }

    /// Put tank `t`, as it is in the setup, on the range: whole, its crew unhurt.
    pub fn edit_tank(&self, t: usize, player: &mut Player) {
        let Some(spec) = self.setup.tanks.get(t).cloned() else {
            return;
        };
        let crew = spec.crew.clone();
        player.input(Input::SetTank {
            index: t,
            spec: Some(spec),
        });
        for k in crew {
            self.edit_dummy(k, player);
        }
    }

    fn dismiss(&mut self, t: usize, player: &mut Player) {
        for k in self.crew_of(t) {
            self.remove_dummy(k, player);
        }
    }

    /// The dummies that came with tank `t`, from the last on: each can be removed without
    /// changing the numbers of those still to come.
    fn crew_of(&self, t: usize) -> Vec<usize> {
        let mut crew = self.setup.tanks[t].crew.clone();
        crew.sort_unstable();
        crew.into_iter().rev().collect()
    }

    /// Is this one of the player's own tanks?
    pub fn is_own(&self, id: &str) -> bool {
        let on_board = id == crate::editor::ON_BOARD;
        let own = self.data.tanks.iter().skip(self.stock_tanks);
        !on_board && own.into_iter().any(|t| t.id == id)
    }

    /// New data in which the tanks `changed` are not what they were (or gone). If one of them
    /// stands on the range, that is set up anew, with the crews where they sit now. False if not.
    pub fn renew_tanks(&mut self, data: GameData, changed: &[String], player: &mut Player) -> bool {
        let standing = |t: &TankSpec| changed.contains(&t.tank);
        if !self.setup.tanks.iter().any(standing) {
            player.set_spare_tanks(&data);
            self.data = data;
            return false;
        }
        for t in (0..self.setup.tanks.len()).rev() {
            if !changed.contains(&self.setup.tanks[t].tank) {
                continue;
            }
            for k in self.crew_of(t) {
                self.drop_dummy(k);
            }
            if data.tank(&self.setup.tanks[t].tank).is_none() {
                self.setup.tanks.remove(t);
            }
        }
        self.selected = None;
        self.data = data.clone();
        for t in 0..self.setup.tanks.len() {
            if changed.contains(&self.setup.tanks[t].tank) {
                self.man(t);
            }
        }
        self.set_data(data, player);
        true
    }

    /// Remove tank `t` and the crew that came with it.
    pub fn remove_tank(&mut self, t: usize, player: &mut Player) {
        if t < self.setup.tanks.len() {
            self.dismiss(t, player);
            self.setup.tanks.remove(t);
            player.input(Input::SetTank {
                index: t,
                spec: None,
            });
        }
    }

    /// The middle of tank `t`.
    pub fn middle(&self, t: usize) -> V2 {
        let bounds = self.section(t).and_then(Section::bounds);
        let (lo, hi) = bounds.unwrap_or_default();
        self.setup.tanks[t].at + (lo + hi) * 0.5
    }

    /// Move tank `t` and its crew in the setup.
    pub fn shift_tank(&mut self, t: usize, to: V2) {
        let by = to - self.setup.tanks[t].at;
        self.setup.tanks[t].at = to;
        for k in self.setup.tanks[t].crew.clone() {
            if let Some(d) = self.setup.dummies.get_mut(k) {
                d.at = d.at + by;
            }
        }
    }

    /// Show tank `t` from another side, or as its data has it now: whole, with a new crew.
    pub fn face_tank(&mut self, t: usize, facing: Facing, player: &mut Player) {
        let at = self.middle(t);
        self.dismiss(t, player);
        self.setup.tanks[t].facing = facing;
        if let Some(section) = self.section(t) {
            self.setup.tanks[t].at = self.parking(section, at, 300.0);
        }
        self.man(t);
        self.edit_tank(t, player);
    }

    /// Where a dummy ends up that is let go at `at`: inside the range, and on the floor if it
    /// is no more than `near` mm above it.
    pub fn footing(&self, at: V2, near: f64) -> V2 {
        let (w, h) = (self.params.window_w_mm, self.params.window_h_mm);
        let y = if at.y < near { 0.0 } else { at.y };
        V2::new(at.x.clamp(100.0, w as f64 - 100.0), y.min(h as f64 - 300.0))
    }
}

/// How hits on the crew are drawn. Never changes what they do.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Gore {
    Off,
    #[default]
    Pixel,
    Full,
}

impl Gore {
    pub const ALL: [Gore; 3] = [Gore::Off, Gore::Pixel, Gore::Full];

    pub fn label(self) -> &'static str {
        match self {
            Gore::Off => "Off",
            Gore::Pixel => "Pixel",
            Gore::Full => "Full",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum PixelSize {
    Auto,
    Fixed(u32),
}

impl PixelSize {
    pub const ALL: [PixelSize; 5] = [
        PixelSize::Auto,
        PixelSize::Fixed(1),
        PixelSize::Fixed(2),
        PixelSize::Fixed(3),
        PixelSize::Fixed(4),
    ];

    pub fn label(self) -> String {
        match self {
            PixelSize::Auto => "Auto".into(),
            PixelSize::Fixed(n) => format!("{n}×"),
        }
    }
}

/// Where the cinematic shot plays (the camera's trip to the firing tank and along the shell). It is
/// only shown: the sim runs ahead underneath either way.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum Cinematic {
    #[default]
    AttackerOnly,
    Everywhere,
    Off,
}

impl Cinematic {
    pub const ALL: [Cinematic; 3] = [
        Cinematic::AttackerOnly,
        Cinematic::Everywhere,
        Cinematic::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Cinematic::AttackerOnly => "Attacker only",
            Cinematic::Everywhere => "Everywhere",
            Cinematic::Off => "Off",
        }
    }
}

/// How fast playback goes once the fired shell is done, as a share of the pace the recording
/// settles to. Only shown: the time controls still slow it down further.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub enum AfterShot {
    #[default]
    Full,
    Half,
    Quarter,
}

impl AfterShot {
    pub const ALL: [AfterShot; 3] = [AfterShot::Full, AfterShot::Half, AfterShot::Quarter];

    pub fn factor(self) -> f64 {
        match self {
            AfterShot::Full => 1.0,
            AfterShot::Half => 0.5,
            AfterShot::Quarter => 0.25,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AfterShot::Full => "1×",
            AfterShot::Half => "0.5×",
            AfterShot::Quarter => "0.25×",
        }
    }
}

/// Every setting the player can make, kept between sessions (see `prefs`). All of them but the
/// cell size, shot dispersion and damage staying only change what is drawn; those three are
/// inputs to the sim and reach it through the range (`Range::setup`, `Range::persist_damage`).
#[derive(Resource, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// (Not kept: a session starts in the Normal view.)
    #[serde(skip)]
    pub view: View,
    pub pixel_size: PixelSize,
    pub snap_chunks: bool,
    pub label_all: bool,
    /// No prediction of what a shot will do.
    pub hardcore: bool,
    pub debug_overlay: bool,
    pub perf_overlay: bool,
    pub shake: bool,
    pub follow: bool,
    pub auto_replay: bool,
    pub gore: Gore,
    pub cinematic: Cinematic,
    /// The test range's backdrop, by scene id; none is plain. (Levels choose their own.)
    pub backdrop: Option<String>,
    /// Shots in the test range land within the gun's spread. (Always so in a level.)
    pub dispersion: bool,
    /// Damage stays between shots in the test range. (Always so in a level.)
    pub damage_stays: bool,
    pub after_shot: AfterShot,
    /// The sim's cell size, mm: one of `Resolution::PRESETS`.
    pub cell_mm: f32,
    /// The palette, by name.
    pub palette: Option<String>,
    /// Frame time measured on this machine during impacts at the finest cell size, ms; none
    /// until it has run here.
    pub fine_impact_ms: Option<f64>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            view: View::Normal,
            pixel_size: PixelSize::Auto,
            snap_chunks: false,
            label_all: false,
            hardcore: false,
            debug_overlay: false,
            perf_overlay: false,
            shake: true,
            follow: false,
            auto_replay: false,
            gore: Gore::default(),
            cinematic: Cinematic::default(),
            backdrop: None,
            dispersion: false,
            damage_stays: false,
            after_shot: AfterShot::default(),
            cell_mm: Resolution::default().cell_mm,
            palette: None,
            fine_impact_ms: None,
        }
    }
}

/// Display clock: how fast the recording is played.
#[derive(Resource)]
pub struct Clock {
    pub speed: Speed,
    /// The speed was picked by hand since the last shot: it holds over "Playback after a shot".
    pub by_hand: bool,
    pub paused: bool,
    pub step_once: bool,
    pub frame_ms: f64,
    /// Normal speed (Solomon): once the shot has hit, 1x (Z or the 1x button) plays it on at 1x
    /// of real time at once, until the next shot or replay, so a long burn or cook-off never has
    /// to be sat through slowly. Playback only.
    pub normal: bool,
    /// Where playback was when normal speed was last seen on: in a replay or not, and its display
    /// time. Going back (a replay starting, scrubbing back) or in or out of a replay ends it.
    pub normal_seen: (bool, f64),
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            speed: Speed::X1,
            by_hand: false,
            normal: false,
            normal_seen: (false, 0.0),
            paused: false,
            step_once: false,
            frame_ms: 0.0,
        }
    }
}

/// CPU time spent drawing the last frame.
#[derive(Resource, Default)]
pub struct DrawTimes {
    /// Painting and lighting the cell texture, ms.
    pub paint_ms: f64,
    /// Building the body and debris mesh, ms.
    pub mesh_ms: f64,
    /// Texture data sent to the GPU, bytes.
    pub sent: usize,
}

/// Frame times measured while something moved, for each resolution preset.
#[derive(Resource, Default)]
pub struct FrameTimes {
    recent: [std::collections::VecDeque<f32>; Resolution::PRESETS.len()],
    /// The impact being shown live: frames, their time, and the display time they asked for and
    /// got, s.
    impact: (usize, f64, f64, f64),
    /// Frame time of the last impact seen at each cell size, as the sim let it go, ms.
    last_impact: [Option<f64>; Resolution::PRESETS.len()],
    /// Time between two refreshes of the display, ms (if known).
    pub refresh_ms: Option<f64>,
}

/// What 120 fps leaves for a frame, ms.
pub const FRAME_BUDGET_MS: f64 = 1000.0 / 120.0;
/// Frames looked back on, and needed for a first statement.
const FRAMES_KEPT: usize = 1200;
const FRAMES_NEEDED: usize = 120;
const IMPACT_FRAMES_NEEDED: usize = 30;

/// What the sim's work for one frame of an impact is expected to take at each cell size
/// (`Resolution::PRESETS`), ms: from `examples/profile` (80 mm RHA at 30° and the Panzer IV's
/// nose, AP) on the development Mac, December 2026, threads on. Shown before the player's own
/// Mac has measured it.
/// (Mean of the two: Fine 19.8 and 37.3, Standard 2.5 and 5.5.)
pub const IMPACT_ESTIMATE_MS: [f64; Resolution::PRESETS.len()] = [28.6, 4.0];

impl FrameTimes {
    fn preset(cell_mm: f32) -> Option<usize> {
        Resolution::PRESETS.iter().position(|p| p.1 == cell_mm)
    }

    pub fn add(&mut self, cell_mm: f32, ms: f64) {
        if let Some(i) = Self::preset(cell_mm) {
            let q = &mut self.recent[i];
            q.push_back(ms as f32);
            if q.len() > FRAMES_KEPT {
                q.pop_front();
            }
        }
    }

    /// A frame shown live: `ms` long, asking for `wanted` s of display time and getting `got`
    /// (less while the sim has not got that far), during an impact or not.
    pub fn add_live(&mut self, cell_mm: f32, impact: bool, ms: f64, (wanted, got): (f64, f64)) {
        let acc = &mut self.impact;
        if impact {
            *acc = (acc.0 + 1, acc.1 + ms, acc.2 + wanted, acc.3 + got);
            return;
        }
        let (n, sum, wanted, got) = std::mem::take(acc);
        if n >= IMPACT_FRAMES_NEEDED
            && wanted > 0.0
            && let Some(i) = Self::preset(cell_mm)
        {
            // As long as a frame would take if each showed as much as was asked for.
            let slower = wanted / got.max(wanted * 1e-3);
            self.last_impact[i] = Some(sum / n as f64 * slower);
        }
    }

    /// Frame time of the last impact seen live at this cell size, as long as frames would be if
    /// the sim kept up with the display, ms.
    pub fn impact_ms(&self, cell_mm: f32) -> Option<f64> {
        self.last_impact[Self::preset(cell_mm)?]
    }

    /// Frames take noticeably longer than 120 fps allows. (A slower display cannot show
    /// that; there, longer than one refresh.)
    pub fn over_budget(&self, ms: f64) -> bool {
        ms > FRAME_BUDGET_MS.max(self.refresh_ms.unwrap_or(0.0)) * 1.2
    }

    /// Typical frame time and that of the slowest twentieth, ms; none until enough has
    /// been seen at this resolution.
    pub fn measured(&self, cell_mm: f32) -> Option<(f64, f64)> {
        let mut v: Vec<f32> = self.recent[Self::preset(cell_mm)?]
            .iter()
            .copied()
            .collect();
        if v.len() < FRAMES_NEEDED {
            return None;
        }
        v.sort_by(f32::total_cmp);
        let at = |q: f64| v[((v.len() - 1) as f64 * q) as usize] as f64;
        Some((at(0.5), at(0.95)))
    }

    /// Frames take noticeably longer than 120 fps allows. (A slower display cannot show
    /// that; there, longer than one refresh.)
    pub fn too_slow(&self, cell_mm: f32) -> bool {
        let allowed = FRAME_BUDGET_MS.max(self.refresh_ms.unwrap_or(0.0)) * 1.2;
        self.measured(cell_mm)
            .is_some_and(|(_, slow)| slow > allowed)
    }

    pub fn note(&self, res: Resolution) -> String {
        let cell = res.cell_mm;
        let name = Self::preset(cell).map_or("custom", |i| Resolution::PRESETS[i].0);
        let head = format!("{name}, {cell} mm cells");
        match self.measured(cell) {
            None => format!("{head}: frame time not measured yet, fire a shot"),
            Some((mid, slow)) => {
                let warn = if self.too_slow(cell) {
                    "  (misses 120 fps)"
                } else {
                    ""
                };
                format!("{head}: {mid:.1} ms per frame, {slow:.1} ms at worst{warn}")
            }
        }
    }
}

/// Visual-only feedback state (shake, trail, toasts).
#[derive(Resource, Default)]
pub struct Feel {
    pub shake: f32,
    pub trail: Vec<Vec2>,
    pub toast: Option<(String, f64)>,
    pub flash: f32,
    /// Where the last shell came in, and which way it was going.
    pub muzzle: Option<(Vec2, Vec2)>,
    /// Seconds since the gun fired.
    pub fired_s: Option<f32>,
    /// Explosions just shown: where, how large (mm), and how bright still (from 1).
    pub blasts: Vec<(Vec2, f32, f32)>,
    /// Seconds until the automatic replay starts.
    pub replay_in: Option<f64>,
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

    #[test]
    fn the_first_thing_in_a_shots_way_is_found() {
        let mut r = Range::new(GameData::embedded());
        let mut second = r.setup.plates[0].clone();
        second.center.x += 400.0;
        r.setup.plates.push(second);
        assert_eq!(r.first_in_the_way(), Some(Target::Plate(0)));
        // Over the first one's top edge.
        r.setup.plates[0].center.y -= 2000.0;
        assert_eq!(r.first_in_the_way(), Some(Target::Plate(1)));
        r.setup.plates.clear();
        assert_eq!(r.first_in_the_way(), None);
        r.setup.tanks.push(TankSpec {
            tank: "sherman".into(),
            facing: Facing::Front,
            at: V2::new(2000.0, -1000.0),
            crew: Vec::new(),
        });
        let hit = r.first_in_the_way();
        assert!(matches!(hit, Some(Target::Part(0, _))), "{hit:?}");
    }

    /// An impact's frame time is as long as frames would be if each showed what it asked for:
    /// frames that got half of it count twice as long. It is known once the impact is over.
    #[test]
    fn an_impact_costs_what_it_held_the_display_back() {
        let mut t = FrameTimes::default();
        let frame = 1000.0 / 120.0;
        for n in 0..60 {
            let got = if n % 2 == 0 { 1.0 } else { 0.5 };
            t.add_live(2.0, true, frame, (1e-5, 1e-5 * got));
            assert_eq!(t.impact_ms(2.0), None);
        }
        t.add_live(2.0, false, frame, (1e-5, 1e-5));
        let ms = t.impact_ms(2.0).unwrap();
        assert!((ms - frame / 0.75).abs() < 1e-6, "{ms}");
        assert!(t.over_budget(ms));
        assert_eq!(t.impact_ms(4.0), None);
        // One that kept up is within the budget; a few frames tell nothing.
        for _ in 0..60 {
            t.add_live(2.0, true, frame, (1e-5, 1e-5));
        }
        t.add_live(2.0, false, frame, (0.0, 0.0));
        assert!(!t.over_budget(t.impact_ms(2.0).unwrap()));
        for _ in 0..5 {
            t.add_live(4.0, true, 50.0, (1e-5, 0.0));
        }
        t.add_live(4.0, false, frame, (0.0, 0.0));
        assert_eq!(t.impact_ms(4.0), None);
    }

    #[test]
    fn the_resolution_warning_goes_by_measured_frames() {
        let mut t = FrameTimes::default();
        assert!(t.measured(2.0).is_none() && !t.too_slow(2.0));
        for i in 0..400 {
            t.add(2.0, if i % 10 == 0 { 14.0 } else { 8.4 });
            t.add(4.0, 8.4);
        }
        assert!(t.too_slow(2.0) && !t.too_slow(4.0));
        // On a 60 Hz display 16.7 ms is as fast as it gets.
        t.refresh_ms = Some(1000.0 / 60.0);
        assert!(!t.too_slow(2.0));
    }
}
