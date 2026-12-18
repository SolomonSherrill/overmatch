//! What has become of a tank's modules, and what that does to the tank.
//!
//! A module is the cells that were rasterized from its shape. Its condition is the share of them
//! that is gone or broken, and nothing else: there are no hit points. This is the only place that
//! works it out, for the hover cards, the Damage view, objectives and the prediction alike. It
//! looks at cells through a function, so it works on the running sim and on a recording.

use crate::data::{AIR, GameData, MatId};
use crate::geom::{Shape, V2};
use crate::grid::Grid;
use crate::tank::{Barrel, ModuleKind, Section, TankSpec, owner};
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
            .chain(&[ModuleKind::Barrel])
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
    /// Owner number of its cells. (A barrel has two walls: the second has the next one.)
    pub owner: u16,
    /// Only for the barrel of a gun: where that is on the range.
    tube: Option<Barrel>,
    cell_mm: f64,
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
    /// Find the cells of this one on the grid, within `lo` to `hi`. None if there are none (it may
    /// all be under armor).
    fn find(mut self, grid: &Grid, (lo, hi): (V2, V2)) -> Option<Self> {
        let c = grid.cell_mm as f64;
        let first = |a: f64| ((a / c).floor() - 2.0).max(0.0) as usize;
        let (i0, j0) = (first(lo.x), first(lo.y));
        let last = |a: f64, n: usize| ((a / c).ceil() as usize + 2).min(n);
        let (i1, j1) = (last(hi.x.max(0.0), grid.w), last(hi.y.max(0.0), grid.h));
        let (w, h) = (i1.saturating_sub(i0), j1.saturating_sub(j0));
        let mut near = vec![false; w * h];
        let mut total = 0;
        for j in 0..h {
            for i in 0..w {
                if grid.seen(i0 + i, j0 + j).is_none_or(|s| !self.has(s.0)) {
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
        (self.i0, self.j0, self.w, self.h) = (i0, j0, w, h);
        (self.total, self.near) = (total, near);
        (total > 0).then_some(self)
    }

    /// Across it, mm: a barrel's outer diameter (anything else is never thinner than its box).
    pub fn width_mm(&self) -> f64 {
        self.tube
            .as_ref()
            .map_or((self.w.min(self.h)) as f64 * self.cell_mm, |b| b.outer)
    }

    /// Where its cells were looked for (they cannot be anywhere else in the grid): first column and
    /// row, columns and rows.
    pub fn place(&self) -> (usize, usize, usize, usize) {
        (self.i0, self.j0, self.w, self.h)
    }

    /// The edges of its cells in the grid as they are now (between one of them and anything else),
    /// mm: so what is gone takes its outline with it. Edges that run on are one line.
    pub fn outline(&self, seen: impl Fn(usize, usize) -> CellSeen) -> Vec<(V2, V2)> {
        let (w, h, c) = (self.w, self.h, self.cell_mm);
        let mut own = vec![false; w * h];
        for (q, o) in own.iter_mut().enumerate() {
            *o = seen(self.i0 + q % w, self.j0 + q / w).is_some_and(|s| self.has(s.0));
        }
        // A barrel is one tube: its bore is inside it where there is wall on both sides.
        if let Some(b) = &self.tube {
            let across = b.dir().perp();
            let walls = own.clone();
            let wall = |p: V2| {
                let (x, y) = (
                    (p.x / c).floor() - self.i0 as f64,
                    (p.y / c).floor() - self.j0 as f64,
                );
                let inside = x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h;
                inside && walls[y as usize * w + x as usize]
            };
            let reach = (b.outer / c).ceil() as usize;
            for (q, o) in own.iter_mut().enumerate().filter(|o| !*o.1) {
                let p = V2::new(
                    (self.i0 + q % w) as f64 + 0.5,
                    (self.j0 + q / w) as f64 + 0.5,
                ) * c;
                let side = |s: f64| (1..=reach).any(|n| wall(p + across * (s * n as f64 * c)));
                *o = side(1.0) && side(-1.0);
            }
        }
        let at = |x: usize, y: usize| V2::new((self.i0 + x) as f64, (self.j0 + y) as f64) * c;
        let mine = |x: isize, y: isize| {
            let inside = x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h;
            inside && own[y as usize * w + x as usize]
        };
        let mut out = Vec::new();
        // Along the rows (an edge below row y), then along the columns (left of column x).
        for y in 0..=h as isize {
            let mut from = None;
            for x in 0..=w as isize {
                let edge = x < w as isize && mine(x, y - 1) != mine(x, y);
                match (edge, from) {
                    (true, None) => from = Some(x),
                    (false, Some(a)) => {
                        out.push((at(a as usize, y as usize), at(x as usize, y as usize)));
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        for x in 0..=w as isize {
            let mut from = None;
            for y in 0..=h as isize {
                let edge = y < h as isize && mine(x - 1, y) != mine(x, y);
                match (edge, from) {
                    (true, None) => from = Some(y),
                    (false, Some(a)) => {
                        out.push((at(x as usize, a as usize), at(x as usize, y as usize)));
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Are the cells of this owner its?
    pub fn has(&self, owner: u16) -> bool {
        owner == self.owner || (self.tube.is_some() && owner == self.owner + 1)
    }

    /// Share of its cells that is gone or broken.
    fn lost(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> f64 {
        let mut left = 0usize;
        for (q, _) in self.near.iter().enumerate().filter(|n| *n.1) {
            let cell = seen(self.i0 + q % self.w, self.j0 + q / self.w);
            left += cell.is_some_and(|(o, sound)| self.has(o) && sound >= broken_below) as usize;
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

    /// If it is a barrel: is there no way left along it, through sound cells, from its breech end to
    /// its muzzle end? (It is hollow: either wall will do, and where it goes through the mantlet
    /// that holds it together too, so the cells of the whole tank count. A barrel that has come off
    /// is a loose body, and no longer in the grid.)
    fn cut(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> bool {
        let Some(b) = &self.tube else {
            return false;
        };
        let (w, h) = (self.w, self.h);
        let dir = b.dir();
        let c = self.cell_mm;
        let sound = |x: usize, y: usize| {
            let cell = seen(self.i0 + x, self.j0 + y);
            cell.is_some_and(|(o, s)| owner::same_tank(o, self.owner) && s >= broken_below)
        };
        // How far along the barrel a cell is, if it is on it, mm.
        let along = |x: usize, y: usize| {
            let p = V2::new((self.i0 + x) as f64 + 0.5, (self.j0 + y) as f64 + 0.5) * c - b.at;
            (p.dot(dir.perp()).abs() <= 0.5 * b.outer + c).then(|| p.dot(dir))
        };
        // (Some of it may stick in the breech, and its ends do not lie on the edges of cells.)
        let (near, far) = (2.0 * c, b.length - 2.0 * c);
        let mut been = vec![false; w * h];
        let mut next: Vec<(usize, usize)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if along(x, y).is_some_and(|a| a <= near) && sound(x, y) {
                    been[y * w + x] = true;
                    next.push((x, y));
                }
            }
        }
        while let Some((x, y)) = next.pop() {
            if along(x, y).is_some_and(|a| a >= far) {
                return false;
            }
            for q in y.saturating_sub(1)..(y + 2).min(h) {
                for p in x.saturating_sub(1)..(x + 2).min(w) {
                    if !been[q * w + p] && along(p, q).is_some() && sound(p, q) {
                        been[q * w + p] = true;
                        next.push((p, q));
                    }
                }
            }
        }
        true
    }

    /// Is this cell its, or was it?
    fn holds(&self, i: usize, j: usize) -> bool {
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
        let solids = section.solids(data);
        let tubes = Section::first_barrel(&solids);
        let mut modules = Vec::new();
        let mut add = |n: usize, m: usize, shape: &Shape, tube: Option<Barrel>| {
            let one = ModuleCells {
                kind: match tube {
                    Some(_) => ModuleKind::Barrel,
                    None => section.modules[m].kind,
                },
                index: m,
                owner: owner::of_tank(t, n),
                tube,
                cell_mm: grid.cell_mm as f64,
                i0: 0,
                j0: 0,
                w: 0,
                h: 0,
                total: 0,
                near: Vec::new(),
            };
            let (lo, hi) = shape.bbox();
            modules.extend(one.find(grid, (lo + spec.at, hi + spec.at)));
        };
        for (n, s) in solids.iter().enumerate() {
            let crate::tank::Origin::Module(m) = s.from else {
                continue;
            };
            if n < tubes {
                add(n, m, &s.shape, None);
            } else if s.material == AIR {
                // (The hole a barrel goes through. Its walls are the next two.)
                let tube = section.modules[m].barrel.as_ref().map(|b| Barrel {
                    at: b.at + spec.at,
                    ..b.clone()
                });
                add(n + 1, m, &s.shape, tube);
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
            barrel_cut: (self.modules.iter()).any(|m| m.cut(&seen, rules.broken_below)),
        }
    }

    /// Which of `modules` is the section's number `index` at this cell: a gun is its breech and its
    /// barrel.
    pub fn at(&self, index: usize, (i, j): (usize, usize)) -> Option<usize> {
        let of = |m: &ModuleCells| m.index == index;
        let here = self.modules.iter().position(|m| of(m) && m.holds(i, j));
        here.or_else(|| self.modules.iter().position(of))
    }

    /// What there is to say about number `n` of `modules`.
    pub fn card(
        &self,
        n: usize,
        rules: &ModuleRules,
        seen: impl Fn(usize, usize) -> CellSeen,
    ) -> Option<ModuleCard> {
        let m = self.modules.get(n)?;
        let state = m.state(rules, &seen);
        let cut = m.cut(&seen, rules.broken_below);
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
}

impl crate::sim::Sim {
    /// What has become of the modules of tank `t`.
    pub fn tank_state(&self, t: usize) -> TankState {
        self.modules.get(t).map_or_else(TankState::default, |m| {
            m.state(&self.data.modules, |i, j| self.grid.seen(i, j))
        })
    }
}
