//! What has become of a tank's modules, and what that does to the tank.
//!
//! A module is the cells that were rasterized from its shape. Its condition is the share of them
//! that is gone or broken, and nothing else: there are no hit points. This is the only place that
//! works it out, for the hover cards, the Damage view, objectives and the prediction alike. It
//! looks at cells through a function, so it works on the running sim and on a recording.

use crate::data::{AIR, GameData, MatId};
use crate::geom::{Shape, V2};
use crate::grid::Grid;
use crate::tank::{ModuleKind, Section, TankSpec, owner};
use serde::{Deserialize, Serialize};

/// modules.ron
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleRules {
    /// Shares of its cells lost from which a module is damaged and destroyed.
    pub damaged: f64,
    pub destroyed: f64,
    /// How much of a cell has to be whole still; with less it counts as broken.
    pub broken_below: f32,
    pub rounds: Rounds,
    pub means: Vec<Meaning>,
    /// What it means that the barrel is cut through, however much of it is left.
    pub barrel_cut: String,
}

/// How rounds lie in an ammo rack.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rounds {
    /// Material of the filler.
    pub filler: String,
    /// From one to the next, mm.
    pub pitch: (f64, f64),
    /// Of the filler of each, mm.
    pub size: (f64, f64),
}

/// What the condition of a module means for the tank.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meaning {
    pub kind: ModuleKind,
    pub intact: String,
    pub damaged: String,
    pub destroyed: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModuleCondition {
    Intact,
    Damaged,
    Destroyed,
}

impl ModuleCondition {
    pub fn label(self) -> &'static str {
        match self {
            ModuleCondition::Intact => "intact",
            ModuleCondition::Damaged => "damaged",
            ModuleCondition::Destroyed => "destroyed",
        }
    }
}

impl ModuleRules {
    /// The condition of a module that has lost this share of its cells.
    pub fn condition(&self, lost: f64) -> ModuleCondition {
        match lost {
            x if x >= self.destroyed => ModuleCondition::Destroyed,
            x if x >= self.damaged => ModuleCondition::Damaged,
            _ => ModuleCondition::Intact,
        }
    }

    /// What that means for the tank, in a few words.
    pub fn meaning(&self, kind: ModuleKind, c: ModuleCondition) -> &str {
        let Some(m) = self.means.iter().find(|m| m.kind == kind) else {
            return "";
        };
        match c {
            ModuleCondition::Intact => &m.intact,
            ModuleCondition::Damaged => &m.damaged,
            ModuleCondition::Destroyed => &m.destroyed,
        }
    }

    pub(crate) fn validate(&self, data: &GameData) -> Result<(), String> {
        if !(0.0 < self.damaged && self.damaged <= self.destroyed && self.destroyed <= 1.0) {
            return Err("modules.ron: damaged must come before destroyed".into());
        }
        let r = &self.rounds;
        if data.material_id(&r.filler).is_none() {
            return Err(format!("modules.ron: unknown material {}", r.filler));
        }
        if !(r.pitch.0 > 0.0 && r.pitch.1 > 0.0) {
            return Err("modules.ron: rounds need room".into());
        }
        match ModuleKind::ALL
            .iter()
            .find(|k| !self.means.iter().any(|m| m.kind == **k))
        {
            Some(k) => Err(format!("modules.ron: nothing says what {k:?} means")),
            None => Ok(()),
        }
    }
}

impl Rounds {
    /// Where the filler is in a rack of this shape. The same places whatever the cell size.
    pub fn fillers(&self, rack: &Shape) -> Vec<(V2, V2)> {
        let (lo, hi) = rack.bbox();
        let size = hi - lo;
        let count = |mm: f64, pitch: f64| (mm / pitch).round().max(1.0);
        let (nx, ny) = (count(size.x, self.pitch.0), count(size.y, self.pitch.1));
        let half = V2::new(self.size.0, self.size.1) * 0.5;
        let mut out = Vec::new();
        for y in 0..ny as usize {
            for x in 0..nx as usize {
                let share = V2::new((x as f64 + 0.5) / nx, (y as f64 + 0.5) / ny);
                let mid = lo + V2::new(size.x * share.x, size.y * share.y);
                out.push((mid - half, mid + half));
            }
        }
        out
    }
}

/// Put the filler into the rounds of every ammo rack of a section that is on the grid. `owner`
/// gives the number of each solid's cells. (They stay the rack's: only the material changes.)
pub(crate) fn fill_racks(
    grid: &mut Grid,
    data: &GameData,
    section: &Section,
    at: V2,
    owner: impl Fn(usize) -> u16,
) {
    let rounds = &data.modules.rounds;
    let Some(filler) = data.material_id(&rounds.filler) else {
        return;
    };
    for (n, s) in section.solids(data).iter().enumerate() {
        let crate::tank::Origin::Module(m) = s.from else {
            continue;
        };
        if section.modules[m].kind != ModuleKind::AmmoRack {
            continue;
        }
        for (lo, hi) in rounds.fillers(&s.shape) {
            let (lo, hi) = (lo + at, hi + at);
            grid.refill(owner(n), s.material, lo, hi, filler);
        }
    }
}

/// The cells a module was made of when it was placed.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleCells {
    pub kind: ModuleKind,
    /// Which of the section's modules.
    pub index: usize,
    /// Owner number of its cells.
    pub owner: u16,
    /// Box round them, with a cell to spare: first column and row, columns and rows.
    i0: usize,
    j0: usize,
    w: usize,
    h: usize,
    /// How many there were.
    total: usize,
    /// Which places in the box count: those it was made of and the ones next to them (a plate that
    /// bulges moves its cells along).
    near: Vec<bool>,
    /// The box in mm.
    lo: V2,
    hi: V2,
}

/// The modules of one tank on the range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TankModules {
    pub modules: Vec<ModuleCells>,
}

/// What is in a cell: its owner and how sound it is. None for air.
pub type CellSeen = Option<(u16, f32)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModuleState {
    pub kind: ModuleKind,
    pub index: usize,
    /// Share of its cells that is gone or broken.
    pub lost: f64,
    pub condition: ModuleCondition,
}

/// One module as its hover card tells about it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleCard {
    pub name: &'static str,
    pub condition: ModuleCondition,
    /// Share of its cells that is gone or broken.
    pub lost: f64,
    pub meaning: String,
}

/// What has become of a tank's modules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TankState {
    pub modules: Vec<ModuleState>,
    /// The barrel is no longer in one piece from the breech to the muzzle.
    pub barrel_cut: bool,
}

impl TankState {
    /// Is any module of this kind destroyed?
    pub fn destroyed(&self, kind: ModuleKind) -> bool {
        let mut all = self.modules.iter();
        all.any(|m| m.kind == kind && m.condition == ModuleCondition::Destroyed)
    }

    /// The tank cannot move.
    pub fn engine_disabled(&self) -> bool {
        self.destroyed(ModuleKind::Engine) || self.destroyed(ModuleKind::Transmission)
    }

    /// The tank cannot fire, or not aim.
    pub fn gun_disabled(&self) -> bool {
        self.destroyed(ModuleKind::Breech)
            || self.destroyed(ModuleKind::TurretRing)
            || self.barrel_cut
    }
}

impl Grid {
    /// How whole a cell is, as it is drawn: 255 = undamaged, 0 = all crushed or eaten away.
    pub(crate) fn sound_code(&self, k: usize) -> u8 {
        let whole = (self.integ[k] - self.crush[k]).clamp(0.0, 1.0);
        (whole * (1.0 - self.eat[k].clamp(0.0, 1.0)) * 255.0).round() as u8
    }

    /// What is in a cell, as module states are worked out from. (Just as it is recorded, so that
    /// the sim and what is on screen never disagree.)
    pub fn seen(&self, i: usize, j: usize) -> CellSeen {
        let k = self.idx(i, j);
        (self.mat[k] != AIR).then(|| (self.owner[k], self.sound_code(k) as f32 / 255.0))
    }

    /// Cells of `owner` made of `from` with their middle in a box become `to`.
    pub(crate) fn refill(&mut self, owner: u16, from: MatId, lo: V2, hi: V2, to: MatId) {
        let c = self.cell_mm as f64;
        let range = |a: f64, b: f64, n: usize| {
            let first = (a / c - 0.5).ceil().max(0.0) as usize;
            let last = (b / c - 0.5).ceil().max(0.0) as usize;
            first..last.min(n)
        };
        for j in range(lo.y, hi.y, self.h) {
            for i in range(lo.x, hi.x, self.w) {
                let k = self.idx(i, j);
                if self.owner[k] == owner && self.mat[k] == from {
                    self.set_mat(k, to);
                }
            }
        }
    }
}

impl ModuleCells {
    /// The cells of `owner` on the grid. None if there are none (it may all be under armor).
    fn find(
        grid: &Grid,
        kind: ModuleKind,
        index: usize,
        owner: u16,
        shape: &Shape,
    ) -> Option<Self> {
        let c = grid.cell_mm as f64;
        let (lo, hi) = shape.bbox();
        let first = |a: f64| ((a / c).floor() - 2.0).max(0.0) as usize;
        let (i0, j0) = (first(lo.x), first(lo.y));
        let last = |a: f64, n: usize| ((a / c).ceil() as usize + 2).min(n);
        let (i1, j1) = (last(hi.x.max(0.0), grid.w), last(hi.y.max(0.0), grid.h));
        let (w, h) = (i1.saturating_sub(i0), j1.saturating_sub(j0));
        let mut near = vec![false; w * h];
        let mut total = 0;
        for j in 0..h {
            for i in 0..w {
                if grid.seen(i0 + i, j0 + j).is_none_or(|s| s.0 != owner) {
                    continue;
                }
                total += 1;
                for y in j.saturating_sub(1)..(j + 2).min(h) {
                    for x in i.saturating_sub(1)..(i + 2).min(w) {
                        near[y * w + x] = true;
                    }
                }
            }
        }
        let mm = |i: usize, j: usize| V2::new(i as f64, j as f64) * c;
        (total > 0).then(|| ModuleCells {
            kind,
            index,
            owner,
            i0,
            j0,
            w,
            h,
            total,
            near,
            lo: mm(i0, j0),
            hi: mm(i1, j1),
        })
    }

    /// Share of its cells that is gone or broken.
    fn lost(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> f64 {
        let mut left = 0usize;
        for (q, _) in self.near.iter().enumerate().filter(|n| *n.1) {
            let cell = seen(self.i0 + q % self.w, self.j0 + q / self.w);
            left +=
                cell.is_some_and(|(o, sound)| o == self.owner && sound >= broken_below) as usize;
        }
        1.0 - (left as f64 / self.total as f64).min(1.0)
    }

    fn state(&self, rules: &ModuleRules, seen: &impl Fn(usize, usize) -> CellSeen) -> ModuleState {
        let lost = self.lost(seen, rules.broken_below);
        ModuleState {
            kind: self.kind,
            index: self.index,
            lost,
            condition: rules.condition(lost),
        }
    }

    fn middle(&self) -> V2 {
        (self.lo + self.hi) * 0.5
    }

    /// Is a point (mm) on it, or where it was?
    pub fn holds(&self, i: usize, j: usize) -> bool {
        let (Some(x), Some(y)) = (i.checked_sub(self.i0), j.checked_sub(self.j0)) else {
            return false;
        };
        x < self.w && y < self.h && self.near[y * self.w + x]
    }
}

impl TankModules {
    /// The modules of tank `t`, which has just been put on the grid.
    pub(crate) fn find(grid: &Grid, data: &GameData, t: usize, spec: &TankSpec) -> Self {
        let Some(def) = data.tank(&spec.tank) else {
            return Self::default();
        };
        let section = def.section(spec.facing);
        let mut modules = Vec::new();
        for (n, s) in section.solids(data).iter().enumerate() {
            if let crate::tank::Origin::Module(m) = s.from {
                let shape = crate::tank::shifted(&s.shape, spec.at);
                let (kind, owner) = (section.modules[m].kind, owner::of_tank(t, n));
                modules.extend(ModuleCells::find(grid, kind, m, owner, &shape));
            }
        }
        TankModules { modules }
    }

    /// The tank has moved up in the numbering.
    pub(crate) fn renumber(&mut self, new: impl Fn(u16) -> u16) {
        self.modules.iter_mut().for_each(|m| m.owner = new(m.owner));
    }

    /// The state of every module, going by the cells as they are now.
    pub fn state(&self, rules: &ModuleRules, seen: impl Fn(usize, usize) -> CellSeen) -> TankState {
        let one = |m: &ModuleCells| m.state(rules, &seen);
        TankState {
            modules: self.modules.iter().map(one).collect(),
            barrel_cut: self.barrel_cut(&seen, rules.broken_below),
        }
    }

    /// What there is to say about one of the section's modules. None if it has no cells.
    pub fn card(
        &self,
        index: usize,
        rules: &ModuleRules,
        seen: impl Fn(usize, usize) -> CellSeen,
    ) -> Option<ModuleCard> {
        let m = self.modules.iter().find(|m| m.index == index)?;
        let state = m.state(rules, &seen);
        let cut = m.kind == ModuleKind::Barrel && self.barrel_cut(&seen, rules.broken_below);
        Some(ModuleCard {
            name: m.kind.label(),
            condition: state.condition,
            lost: state.lost,
            meaning: if cut {
                rules.barrel_cut.clone()
            } else {
                rules.meaning(m.kind, state.condition).into()
            },
        })
    }

    /// Is there no way left along the barrel, through sound cells, from its breech end to its
    /// muzzle end? (The barrel is hollow: either wall will do. Where it goes through the mantlet
    /// the cells are the mantlet's, so those of the whole tank count. A barrel that has come off
    /// is a loose body, and no longer in the grid.)
    fn barrel_cut(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> bool {
        let of = |kind: ModuleKind| self.modules.iter().filter(move |m| m.kind == kind);
        let Some(first) = of(ModuleKind::Barrel).next() else {
            return false;
        };
        let (mut i0, mut j0, mut i1, mut j1) = (usize::MAX, usize::MAX, 0, 0);
        let (mut lo, mut hi) = (first.lo, first.hi);
        for m in of(ModuleKind::Barrel) {
            (i0, j0) = (i0.min(m.i0), j0.min(m.j0));
            (i1, j1) = (i1.max(m.i0 + m.w), j1.max(m.j0 + m.h));
            lo = V2::new(lo.x.min(m.lo.x), lo.y.min(m.lo.y));
            hi = V2::new(hi.x.max(m.hi.x), hi.y.max(m.hi.y));
        }
        let middle = (lo + hi) * 0.5;
        // Which way it points: away from the breech. (Without one: to the left, where the guns of
        // all tanks point.)
        let breech = of(ModuleKind::Breech).next().map(|m| m.middle());
        let away = breech.map_or(V2::new(-1.0, 0.0), |b| middle - b);
        let long_x = hi.x - lo.x >= hi.y - lo.y;
        let (w, h) = (i1 - i0, j1 - j0);
        let tank = owner::tank(first.owner).map(|t| t.0);
        // Places of the barrel along it, from 0 at the breech.
        let along = |x: usize, y: usize| match (long_x, long_x && away.x < 0.0, away.y < 0.0) {
            (true, true, _) => w - 1 - x,
            (true, false, _) => x,
            (false, _, true) => h - 1 - y,
            (false, _, false) => y,
        };
        let mut ends = (usize::MAX, 0);
        for m in of(ModuleKind::Barrel) {
            for (q, _) in m.near.iter().enumerate().filter(|n| *n.1) {
                let a = along(m.i0 - i0 + q % m.w, m.j0 - j0 + q / m.w);
                ends = (ends.0.min(a), ends.1.max(a));
            }
        }
        // (The outermost place at either end is the one next to the barrel, not of it.)
        let (near, far) = (ends.0 + 2, ends.1.saturating_sub(2));
        let sound = |x: usize, y: usize| {
            seen(i0 + x, j0 + y).is_some_and(|(o, sound)| {
                owner::tank(o).map(|t| t.0) == tank && o != 0 && sound >= broken_below
            })
        };
        let mut been = vec![false; w * h];
        let mut next: Vec<(usize, usize)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if along(x, y) <= near && sound(x, y) {
                    been[y * w + x] = true;
                    next.push((x, y));
                }
            }
        }
        while let Some((x, y)) = next.pop() {
            if along(x, y) >= far {
                return false;
            }
            for b in y.saturating_sub(1)..(y + 2).min(h) {
                for a in x.saturating_sub(1)..(x + 2).min(w) {
                    if !been[b * w + a] && sound(a, b) {
                        been[b * w + a] = true;
                        next.push((a, b));
                    }
                }
            }
        }
        true
    }
}

impl crate::sim::Sim {
    /// What has become of the modules of tank `t`.
    pub fn tank_state(&self, t: usize) -> TankState {
        self.modules.get(t).map_or_else(TankState::default, |m| {
            m.state(&self.data.modules, |i, j| self.grid.seen(i, j))
        })
    }
}
