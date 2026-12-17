//! Crew dummies: what hits them, what it does to them, and how they fall.
//!
//! A dummy holds its pose where it was placed until something hits it; then it goes limp and
//! falls (`ragdoll`). Its parts are lattices of cells (`crew::Anatomy`), and what passes through one
//! does to them what it does to the cells of a plate: each resists with the same pressure (the
//! material's strength, and its inertia at that speed; see `contact::punch`) on the area
//! that meets it, and is destroyed where that area has passed. So everything leaves a channel as wide
//! as it is, pays for exactly what it has destroyed, and flies on with the rest, into whoever or
//! whatever is behind.
//!
//! There are no hit points. A part, and with it the dummy, is as its cells are: an organ fails once
//! enough of it is gone; a limb is broken where its bone is through, and comes off where the bone
//! of its joint is gone. Cells do not heal, so nothing of that is taken back.
//!
//! Where two parts overlap in the cut (an arm hangs in front of the chest) both are there and both
//! are hit.
//!
//! Things slower than `SLOWEST_M_S` fall past a dummy instead of piling up on it.

use crate::contact::punch;
use crate::crew::{
    Anatomy, BodyDef, BodyPart, CrewDef, DummySpec, JOINTS, ORGANS, Organ, PARTS, PartCells,
    PartKind, Place, Side, TORSO,
};
use crate::data::{AIR, MatId};
use crate::debris::Debris;
use crate::events::EventKind;
use crate::geom::V2;
use crate::grid::Grid;
use crate::hash::Fnv;
use crate::outcome::ShotReport;
use crate::pack::{pack_sparse, unpack};
use crate::params::{SLICE_MM, fragment_mm};
use crate::ragdoll::{Motion, Ragdolls, STEP_S};
use crate::shell::Body;
use crate::sim::Sim;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Below this speed nothing hurts, m/s.
const SLOWEST_M_S: f64 = 15.0;
/// Less than this is no hit, J.
const LEAST_HIT_J: f64 = 1.0;
/// Width of the strips the front of a shell or chunk is cut into, mm.
const STRIP_MM: f64 = 8.0;
/// A limp dummy lies still once nothing on it moves faster than this, m/s, for this long, s.
const STILL_M_S: f64 = 0.12;
const STILL_S: f64 = 0.2;
/// ...and is stopped after this long in any case, s.
const FALL_S: f64 = 5.0;
/// Losing less than this of a part is not worth mentioning, mm^2.
const SCRATCH_MM2: f64 = 30.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Condition {
    Fine,
    Wounded,
    /// The bone is through, or an organ in it has failed: it no longer works.
    Broken,
    /// Off the body.
    Severed,
}

impl Condition {
    pub fn label(self) -> &'static str {
        match self {
            Condition::Fine => "fine",
            Condition::Wounded => "wounded",
            Condition::Broken => "broken",
            Condition::Severed => "severed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum CrewState {
    Fine,
    Wounded,
    Incapacitated,
}

impl CrewState {
    pub fn label(self) -> &'static str {
        match self {
            CrewState::Fine => "fine",
            CrewState::Wounded => "wounded",
            CrewState::Incapacitated => "incapacitated",
        }
    }
}

/// What a shot did to one dummy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CrewResult {
    /// Dummy number, 1-based.
    pub dummy: u16,
    /// Fragments, chunks and shells that went in.
    pub hits: u32,
    /// Energy they left there, J.
    pub energy_j: f64,
    /// The parts this shot hit, and how they are now.
    pub parts: Vec<(BodyPart, Condition)>,
    pub state: CrewState,
}

/// How much is left of each cell of a part, 0 to 1. Shared until it changes, as most copies of a
/// dummy are only looked at.
#[derive(Clone, PartialEq)]
pub struct Cells(Arc<Vec<f32>>);

impl Cells {
    pub fn get(&self, q: usize) -> f32 {
        self.0[q]
    }
}

/// What the state hash sees of them.
impl std::fmt::Debug for Cells {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut h = Fnv::default();
        self.0.iter().for_each(|v| h.f32(*v));
        write!(f, "{:016x}", h.finish())
    }
}

/// What a part has lost, mm^2, summed up as it happens.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lost {
    pub all: f64,
    pub organs: [f64; ORGANS],
    joints: [f64; JOINTS],
    bone: f64,
}

impl Lost {
    fn add(&mut self, c: &PartCells, q: usize, share: f32) {
        let area = share as f64 * c.area(q);
        self.all += area;
        if c.organ[q] > 0 {
            self.organs[c.organ[q] as usize - 1] += area;
        }
        for (n, lost) in self.joints.iter_mut().enumerate().take(c.hang.len()) {
            if c.joints[q] & 1 << n != 0 {
                *lost += area;
            }
        }
        if c.bone[q] {
            self.bone += area;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Part {
    pub motion: Motion,
    pub left: Cells,
    pub lost: Lost,
    /// Still on the joint it hangs from.
    pub attached: bool,
    /// Its bone is through, or an organ in it has failed.
    pub broken: bool,
    /// Bone it had lost when that was last looked at, mm^2.
    looked: f64,
    /// Goes up with every cell that is hurt.
    version: u32,
}

impl Part {
    /// How much of cell `q` goes if `share` of it is to be destroyed: no more than there is, and the
    /// last crumbs go with the rest.
    fn going(&self, q: usize, share: f32) -> f32 {
        let left = self.left.get(q);
        if left - share < 0.02 { left } else { share }
    }

    /// Destroy `share` of cell `q`.
    fn take(&mut self, c: &PartCells, q: usize, share: f32) {
        let left = &mut Arc::make_mut(&mut self.left.0)[q];
        let share = share.min(*left);
        *left -= share;
        self.lost.add(c, q, share);
    }
}

#[derive(Clone, Debug)]
pub struct Dummy {
    pub spec: DummySpec,
    /// What its parts are made of, and the number of its body in `Bodies::bodies`.
    pub cells: Arc<Anatomy>,
    body: usize,
    /// (Those that the cut does not have are empty.)
    pub parts: [Part; PARTS],
    /// Hit, so no longer holding its pose.
    pub limp: bool,
    /// It holds a pose again, but limbs it has lost are still falling.
    pub loose: bool,
    /// What can fall lies still.
    pub still: bool,
    pub state: CrewState,
    /// Goes up with every change of condition or wounds.
    pub version: u32,
    still_s: f64,
    falling_s: f64,
}

/// Something on its way through a dummy: one hit is all it does from going into a part to coming
/// out of it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Passage {
    /// Dummy it is in, 1-based; 0 = none.
    dummy: u16,
    /// Part it is in, 1-based, and what it has lost there, J; and how fast it came in.
    part: u8,
    joules: f64,
    speed: f64,
    /// Has been counted as a hit on this dummy.
    counted: bool,
}

impl Passage {
    /// In a part right now?
    pub(crate) fn inside(&self) -> bool {
        self.part > 0
    }
}

/// The dummies something is in at the moment: two at most, where they overlap. (In a third it is
/// counted anew whenever it has been in both of the others.)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Passages([Passage; 2]);

impl Passages {
    /// In a part of anyone right now?
    pub(crate) fn inside(&self) -> bool {
        self.0.iter().any(|p| p.inside())
    }

    /// That through `dummy` (1-based), if it is on its way through it.
    fn take(&mut self, dummy: u16) -> Option<Passage> {
        let mut all = self.0.iter_mut();
        all.find(|p| p.dummy == dummy).map(std::mem::take)
    }

    /// Keep one. Returns another that had to make room.
    fn keep(&mut self, p: Passage) -> Option<Passage> {
        if p.dummy == 0 {
            return None;
        }
        let free = self.0.iter().position(|o| o.dummy == 0);
        let free = free.or_else(|| self.0.iter().position(|o| !o.inside()));
        Some(std::mem::replace(&mut self.0[free.unwrap_or(0)], p)).filter(|o| o.inside())
    }
}

/// How much is gone of each cell of a part, for the display.
#[derive(Clone, Debug, PartialEq)]
pub struct Wear {
    version: u32,
    len: usize,
    packed: Box<[u8]>,
}

impl Wear {
    /// Of each cell, row by row as in `PartCells`: 0 is whole, 255 gone.
    pub fn gone(&self) -> Vec<u8> {
        unpack(&self.packed, self.len, None)
    }

    fn bytes(&self) -> usize {
        size_of::<Wear>() + self.packed.len()
    }
}

/// How a dummy looks and fares, apart from where its parts are: what the display needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub spec: DummySpec,
    pub state: CrewState,
    /// None for the parts that the cut does not have.
    pub conditions: [Option<Condition>; PARTS],
    /// Still on the joint it hangs from.
    pub attached: [bool; PARTS],
    /// None for the parts that are whole.
    pub wear: [Option<Arc<Wear>>; PARTS],
}

impl Look {
    /// Of a dummy nothing has happened to.
    pub fn untouched(def: &CrewDef, spec: DummySpec) -> Self {
        let body = def.body(&spec);
        Look {
            state: CrewState::Fine,
            conditions: std::array::from_fn(|i| body.part(i).map(|_| Condition::Fine)),
            attached: [true; PARTS],
            wear: Default::default(),
            spec,
        }
    }

    /// What it takes to keep, next to `last`.
    pub(crate) fn bytes(&self, last: Option<&Look>) -> usize {
        let new = |(i, w): (usize, &Option<Arc<Wear>>)| {
            let w = w.as_ref()?;
            let same = last.and_then(|l| l.wear[i].as_ref());
            (!same.is_some_and(|s| Arc::ptr_eq(s, w))).then(|| w.bytes())
        };
        size_of::<Look>() + self.wear.iter().enumerate().filter_map(new).sum::<usize>()
    }
}

#[derive(Clone, Debug)]
pub struct Crew {
    pub def: Arc<CrewDef>,
    pub dummies: Vec<Dummy>,
    pub(crate) dolls: Ragdolls,
    /// Size of the cells, mm, and the bodies in such cells, as far as they have been needed.
    pub(crate) cell_mm: f64,
    pub(crate) anatomies: Vec<Option<Arc<Anatomy>>>,
    /// Time since the ragdolls were last stepped, s.
    pub(crate) acc: f64,
    /// Pushes to be given at the next step: dummy, part, where, how much.
    pub(crate) pushes: Vec<(usize, usize, V2, V2)>,
    /// Parts hurt since the last `after_hits`, a bit each.
    pub(crate) touched: u16,
}

/// The parts of one dummy at one moment.
pub(crate) struct Stance {
    places: [(V2, V2); PARTS],
    lo: V2,
    hi: V2,
}

impl Stance {
    fn local(&self, i: usize, w: V2) -> V2 {
        let (pos, x) = self.places[i];
        let v = w - pos;
        V2::new(v.dot(x), v.dot(x.perp()))
    }
    /// Does a box round a path come near?
    fn near(&self, a: V2, b: V2, r: f64) -> bool {
        a.x.min(b.x) - r < self.hi.x
            && a.x.max(b.x) + r > self.lo.x
            && a.y.min(b.y) - r < self.hi.y
            && a.y.max(b.y) + r > self.lo.y
    }
}

impl Dummy {
    fn new(def: &CrewDef, cells: Arc<Anatomy>, spec: DummySpec) -> Self {
        let places = def.posture(&spec);
        let part = |i: usize| {
            let c = cells.parts[i].as_ref();
            Part {
                motion: Motion {
                    place: places[i],
                    ..Default::default()
                },
                left: Cells(Arc::new(vec![1.0; c.map_or(0, |c| c.mat.len())])),
                lost: Lost::default(),
                attached: true,
                broken: false,
                looked: 0.0,
                version: 0,
            }
        };
        Dummy {
            body: def.body_index(&spec),
            parts: std::array::from_fn(part),
            cells,
            spec,
            limp: false,
            loose: false,
            still: false,
            state: CrewState::Fine,
            version: 0,
            still_s: 0.0,
            falling_s: 0.0,
        }
    }

    pub fn body<'a>(&self, def: &'a CrewDef) -> &'a BodyDef {
        &def.bodies.bodies[self.body]
    }

    fn attached(&self) -> [bool; PARTS] {
        std::array::from_fn(|i| self.parts[i].attached)
    }

    /// Which parts are still connected to the torso.
    pub fn connected(&self, def: &CrewDef) -> [bool; PARTS] {
        self.body(def).connected(&self.attached())
    }

    /// How part `i` is, if the cut has it.
    pub fn condition(&self, def: &CrewDef, i: usize) -> Option<Condition> {
        self.body(def).part(i)?;
        let p = &self.parts[i];
        Some(if !self.connected(def)[i] {
            Condition::Severed
        } else if p.broken {
            Condition::Broken
        } else if p.lost.all > SCRATCH_MM2 {
            Condition::Wounded
        } else {
            Condition::Fine
        })
    }

    /// Can it still do its job? Nobody can with two limbs gone, wherever those came off.
    pub fn overall(&self, def: &CrewDef) -> CrewState {
        use PartKind::*;
        let (body, on) = (self.body(def), self.connected(def));
        let works = |kind, side| {
            let i = BodyPart { kind, side }.index();
            on[i] && !self.parts[i].broken
        };
        let sides = || [Side::Left, Side::Right].into_iter();
        let gone = |side| {
            let ends = [LowerArm, LowerLeg].map(|kind| BodyPart { kind, side }.index());
            ends.into_iter()
                .filter(|&i| body.part(i).is_some() && !on[i])
                .count()
        };
        let lost: usize = sides().map(gone).sum();
        let limbs = |a, b| sides().filter(|&s| works(a, s) && works(b, s)).count();
        let role = def.role(&self.spec.role);
        let (arms, legs) = role.map_or((0, 0), |r| (r.arms, r.legs));
        if !works(Head, Side::Middle)
            || !works(Torso, Side::Middle)
            || limbs(UpperArm, LowerArm) < arms
            || limbs(UpperLeg, LowerLeg) < legs
            || lost >= 2
        {
            CrewState::Incapacitated
        } else if (0..PARTS).any(|i| self.condition(def, i).is_some_and(|c| c != Condition::Fine)) {
            CrewState::Wounded
        } else {
            CrewState::Fine
        }
    }

    /// See what the cells that part `i` has lost mean. Returns the parts that have come off.
    fn judge(&mut self, def: &CrewDef, i: usize) -> Vec<usize> {
        let cells = self.cells.clone();
        let (Some(c), Some(part)) = (&cells.parts[i], self.body(def).part(i)) else {
            return Vec::new();
        };
        let may_lose = 1.0 - def.bodies.joint_holds;
        let p = &mut self.parts[i];
        // (Seen at a slant an organ is smaller.)
        let fails = |(o, lost): (Organ, &f64)| *lost >= def.bodies.fails_mm2(o) * part.squash;
        p.broken |= match part.kind {
            PartKind::Torso | PartKind::Head => {
                Organ::ALL.into_iter().zip(&p.lost.organs).any(fails)
            }
            _ if p.broken || p.lost.bone <= p.looked => false,
            _ => {
                p.looked = p.lost.bone;
                let (left, bodies) = (&p.left, &def.bodies);
                let apart = c.bone_apart(|q| left.get(q), bodies.crack_mm) - c.apart_mm2;
                apart > bodies.splinter_mm2 || p.lost.bone > may_lose * c.bone_mm2
            }
        };
        let mut off = Vec::new();
        for (n, &at) in c.hang.iter().enumerate() {
            let (had, lost) = (c.joint_mm2[n], self.parts[i].lost.joints[n]);
            if had > 0.0 && lost > may_lose * had && self.parts[at].attached {
                self.parts[at].attached = false;
                off.push(at);
            }
        }
        off
    }

    /// Destroy the cells of part `i` that are `within` (asked about places in the part's frame), as
    /// something passing through would. Returns the parts that came off. For tests and tools.
    pub fn destroy(&mut self, def: &CrewDef, i: usize, within: impl Fn(V2) -> bool) -> Vec<usize> {
        let cells = self.cells.clone();
        let Some(c) = &cells.parts[i] else {
            return Vec::new();
        };
        for q in (0..c.mat.len()).filter(|&q| c.mat[q] != AIR && within(c.center(q))) {
            self.parts[i].take(c, q, 1.0);
        }
        self.parts[i].version += 1;
        self.version += 1;
        let off = self.judge(def, i);
        self.state = self.overall(def);
        off
    }

    /// Take the body for another pose, in which parts of it may be seen otherwise. The wounds go
    /// along: each cell is as whole as what was in the same place of the part. They are drawn
    /// longer or shorter by that, but count for as much as they did: of every joint and organ the
    /// same share is gone as before, so that nobody is better or worse off for sitting down.
    fn wear_body(&mut self, def: &CrewDef, b: usize, cells: Arc<Anatomy>) {
        let squash = [self.body, b].map(|b| {
            let body = &def.bodies.bodies[b];
            move |i: usize| body.part(i).map_or(1.0, |p| p.squash)
        });
        self.body = b;
        let was = std::mem::replace(&mut self.cells, cells);
        for (i, p) in self.parts.iter_mut().enumerate() {
            let (Some(old), Some(new)) = (&was.parts[i], &self.cells.parts[i]) else {
                continue;
            };
            if old == new {
                continue;
            }
            let part = |a: f64, of: f64, now: f64| if of > 0.0 { a / of * now } else { 0.0 };
            let lost = p.lost.clone();
            p.lost.organs = lost.organs.map(|a| part(a, squash[0](i), squash[1](i)));
            p.lost.joints = std::array::from_fn(|n| {
                let at = new
                    .hang
                    .get(n)
                    .and_then(|on| old.hang.iter().position(|o| o == on));
                at.map_or(0.0, |o| {
                    part(lost.joints[o], old.joint_mm2[o], new.joint_mm2[n])
                })
            });
            p.lost.bone = part(lost.bone, old.bone_mm2, new.bone_mm2);
            p.looked = p.lost.bone;
            p.version += 1;
            let left = std::mem::replace(&mut p.left, Cells(Arc::new(vec![1.0; new.mat.len()])));
            if lost.all <= 0.0 {
                continue;
            }
            // (Each new cell has lost what the old ones under it have, on average.)
            let under = |n: usize, of: usize, all: usize| {
                let scale = all as f32 / of as f32;
                let (a, b) = (n as f32 * scale, (n + 1) as f32 * scale);
                let share = move |k: usize| b.min((k + 1) as f32) - a.max(k as f32);
                (a as usize..all.min(b.ceil() as usize)).map(move |k| (k, share(k).max(0.0)))
            };
            let cells = Arc::make_mut(&mut p.left.0);
            for q in (0..new.mat.len()).filter(|&q| new.mat[q] != AIR) {
                let (mut has, mut all) = (0.0, 0.0);
                for (j, high) in under(q / new.w, new.h, old.h) {
                    for (i, wide) in under(q % new.w, new.w, old.w) {
                        let from = j * old.w + i;
                        let area = high * wide * old.cover[from];
                        has += area * left.get(from);
                        all += area;
                    }
                }
                if all > 0.0 {
                    cells[q] = (has / all).min(1.0);
                }
            }
        }
    }

    pub fn moving(&self) -> bool {
        (self.limp || self.loose) && !self.still
    }

    /// Something has changed about what it lies on or how it is held.
    fn stir(&mut self) {
        self.still = false;
        self.still_s = 0.0;
        self.falling_s = 0.0;
    }

    /// How it looks now; what is still as it was in `last` is shared with that.
    pub fn look(&self, def: &CrewDef, last: Option<&Look>) -> Look {
        let wear = |i: usize| {
            let (p, c) = (&self.parts[i], self.cells.parts[i].as_ref()?);
            if p.lost.all <= 0.0 {
                return None;
            }
            if let Some(w) = last.and_then(|l| l.wear[i].as_ref())
                && w.version == p.version
                && w.len == c.mat.len()
            {
                return Some(w.clone());
            }
            let gone = |v: &f32| ((1.0 - v) * 255.0).round() as u8;
            let gone: Vec<u8> = p.left.0.iter().map(gone).collect();
            Some(Arc::new(Wear {
                version: p.version,
                len: gone.len(),
                packed: pack_sparse(&gone),
            }))
        };
        Look {
            spec: self.spec.clone(),
            state: self.state,
            conditions: std::array::from_fn(|i| self.condition(def, i)),
            attached: self.attached(),
            wear: std::array::from_fn(wear),
        }
    }
}

impl Crew {
    /// For a range `width_mm` wide with cells of `cell_mm`.
    pub fn new(def: &CrewDef, width_mm: f64, cell_mm: f64) -> Self {
        Crew {
            def: Arc::new(def.clone()),
            dummies: Vec::new(),
            dolls: Ragdolls::new(width_mm),
            cell_mm,
            anatomies: vec![None; def.bodies.bodies.len()],
            acc: 0.0,
            pushes: Vec::new(),
            touched: 0,
        }
    }

    fn anatomy(&mut self, b: usize) -> Arc<Anatomy> {
        let (def, cell) = (&self.def, self.cell_mm);
        let new = || Arc::new(def.bodies.anatomy(b, cell));
        self.anatomies[b].get_or_insert_with(new).clone()
    }

    /// Put a dummy in place of number `k` (or at the end), untouched; or take it away.
    pub fn set(&mut self, k: usize, spec: Option<DummySpec>) {
        self.pushes.retain(|p| p.0 != k);
        match spec {
            Some(spec) => {
                let cells = self.anatomy(self.def.body_index(&spec));
                let d = Dummy::new(&self.def, cells, spec);
                if k < self.dummies.len() {
                    self.dolls.remove(k);
                    self.dummies[k] = d;
                } else {
                    self.dummies.push(d);
                }
            }
            None if k < self.dummies.len() => {
                self.dolls.delete(k);
                self.dummies.remove(k);
                for p in self.pushes.iter_mut().filter(|p| p.0 > k) {
                    p.0 -= 1;
                }
            }
            None => {}
        }
    }

    /// Give dummy `k` another role and pose. It keeps its wounds. In a new pose it stands (or
    /// sits) again where it was placed, less the limbs it has lost: those stay where they lie.
    fn change(&mut self, k: usize, role: String, pose: String) {
        let def = self.def.clone();
        let Some(d) = self.dummies.get_mut(k) else {
            return;
        };
        let posed = d.spec.pose != pose;
        (d.spec.role, d.spec.pose) = (role, pose);
        let (was, b) = (d.body, def.body_index(&d.spec));
        if b != was {
            let cells = self.anatomy(b);
            self.dummies[k].wear_body(&def, b, cells);
        }
        let d = &mut self.dummies[k];
        d.version += 1;
        d.state = d.overall(&def);
        if !posed {
            return;
        }
        let posture = def.posture(&d.spec);
        self.put(k, &posture, false);
    }

    /// Move dummy `k` with its `foot` to `to`, wounds and all, less the limbs it has lost. One that
    /// was knocked out stays limp, and falls from there.
    fn carry(&mut self, k: usize, to: V2) {
        let def = self.def.clone();
        let Some(d) = self.dummies.get_mut(k) else {
            return;
        };
        let places: [Place; PARTS] = std::array::from_fn(|i| d.parts[i].motion.place);
        let on = d.connected(&def);
        let new = def.moved(&d.spec, &places, &on, to);
        d.spec.at = to;
        d.version += 1;
        let limp = d.limp;
        self.put(k, &new, limp);
    }

    /// Put what is left of dummy `k` at `places`, at rest: limp, or holding that.
    fn put(&mut self, k: usize, places: &[Place; PARTS], limp: bool) {
        let def = self.def.clone();
        let d = &mut self.dummies[k];
        self.pushes.retain(|p| p.0 != k);
        let (on, has) = (d.connected(&def), d.body(&def));
        for i in (0..PARTS).filter(|&i| on[i]) {
            d.parts[i].motion = Motion {
                place: places[i],
                ..Default::default()
            };
        }
        d.stir();
        d.limp = limp;
        d.loose = !limp && has.parts().any(|(i, _)| !on[i]);
        if !d.limp && !d.loose {
            self.dolls.remove(k);
            return;
        }
        let now = std::array::from_fn(|i| d.parts[i].motion.place);
        let attached = d.attached();
        self.dolls.add(k, has, &now, &attached, &d.cells.masses());
        for i in (0..PARTS).filter(|&i| on[i]) {
            match limp {
                true => self.dolls.stop(k, i),
                false => self.dolls.hold(k, i),
            }
        }
    }

    /// The plates have changed, or may have: what lay still next to one may fall again.
    pub(crate) fn fit_plates(&mut self, g: &Grid) {
        if !self.dolls.any() {
            return;
        }
        let near = 2.0 * g.cell_mm as f64;
        for (lo, hi) in self.dolls.fit_plates(g) {
            for k in 0..self.dummies.len() {
                if !self.dummies[k].still {
                    continue;
                }
                let body = self.dummies[k].body(&self.def);
                let (a, b) = body.bounds(&self.places(k));
                if a.x - near < hi.x && b.x + near > lo.x && a.y - near < hi.y && b.y + near > lo.y
                {
                    self.dummies[k].stir();
                }
            }
        }
    }

    pub fn moving(&self) -> bool {
        self.dummies.iter().any(|d| d.moving())
    }

    /// Where the parts of dummy `k` are now.
    pub fn places(&self, k: usize) -> [Place; PARTS] {
        std::array::from_fn(|i| self.dummies[k].parts[i].motion.after(self.acc))
    }

    pub(crate) fn stances(&self) -> Vec<Stance> {
        (0..self.dummies.len())
            .map(|k| {
                let now = self.places(k);
                let (lo, hi) = self.dummies[k].body(&self.def).bounds(&now);
                Stance {
                    places: now.map(|p| (p.pos, V2::from_angle(p.angle))),
                    lo,
                    hi,
                }
            })
            .collect()
    }
}

/// A straight piece of the way of something, and what it is.
struct Swath {
    from: V2,
    dir: V2,
    /// How long and how wide the channel is that it cuts, mm.
    path: f64,
    width: f64,
    /// What pushes through there, m^2, and the speed at which its surface sinks in over its
    /// own (1 if it is blunt).
    area: f64,
    face: f64,
    mat: MatId,
    mass: f64,
    /// How much stronger material is against something this small.
    size: f32,
}

/// What a swath did: energy left in each part, J, and the speed left.
struct Cutting {
    joules: [f64; PARTS],
    speed: f64,
}

impl Cutting {
    fn total(&self) -> f64 {
        self.joules.iter().sum()
    }
}

impl Sim {
    /// Place, replace or (with none) take away dummy `k`; see `set_plate`.
    pub fn set_dummy(&mut self, k: usize, spec: Option<DummySpec>) {
        let gone = k as u16 + 1;
        let shift = spec.is_none() && k < self.crew.dummies.len();
        self.crew.set(k, spec);
        let fix = |p: &mut Passage| {
            if p.dummy == gone {
                *p = Passage::default();
            } else if shift && p.dummy > gone {
                p.dummy -= 1;
            }
        };
        self.passages().for_each(fix);
    }

    /// Give dummy `k` another role and pose; unlike `set_dummy` this heals nothing.
    pub fn change_dummy(&mut self, k: usize, role: String, pose: String) {
        let Some(d) = self.crew.dummies.get(k) else {
            return;
        };
        let (was, posed) = (d.state, d.spec.pose != pose);
        self.crew.change(k, role, pose);
        let (state, dummy) = (self.crew.dummies[k].state, k as u16 + 1);
        if state != was {
            let at = self.crew.places(k)[TORSO].pos;
            self.emit(at, EventKind::CrewState { dummy, state });
        }
        if let Some(r) = self.report.crew.iter_mut().find(|r| r.dummy == dummy) {
            r.state = state;
        }
        if posed {
            self.end_passages(dummy);
        }
    }

    /// Move dummy `k` to `to` (where its setup would have it), wounds and all.
    pub fn move_dummy(&mut self, k: usize, to: V2) {
        self.crew.carry(k, to);
        self.end_passages(k as u16 + 1);
    }

    /// Nothing is inside `dummy` any more.
    fn end_passages(&mut self, dummy: u16) {
        let out = |p: &mut Passage| {
            if p.dummy == dummy {
                *p = Passage::default();
            }
        };
        self.passages().for_each(out);
    }

    fn passages(&mut self) -> impl Iterator<Item = &mut Passage> {
        let debris = self.debris.iter_mut().map(|d| &mut d.passages);
        let bodies = self.bodies.iter_mut().map(|b| &mut b.passages);
        debris.chain(bodies).flat_map(|p| &mut p.0)
    }

    /// Cut a channel through dummy `k`, coming in at `speed`. Destroys every cell as far as the
    /// channel covers it, and takes what that costs from the energy of what cuts it.
    fn cut(&mut self, k: usize, st: &Stance, s: &Swath, speed: f64) -> Cutting {
        let cell = self.cell_mm;
        let mut out = Cutting {
            joules: [0.0; PARTS],
            speed,
        };
        // The channel in little pieces, each of which takes its area from the cell it lies in. (Along
        // the way they are short at any cell size, or some cells would get one more than others.)
        let pieces = |x: f64, grain: f64| (x / grain).ceil().max(1.0);
        let n = pieces(s.path, 1.0);
        let m = pieces(s.width, (0.5 * cell).clamp(1.0, 3.0));
        let (ds, dw) = (s.path / n, s.width / m);
        let share = (ds * dw / (cell * cell)) as f32;
        let d = &mut self.crew.dummies[k];
        let anatomy = d.cells.clone();
        // The parts it may meet, with where it starts and which way it goes in their frames.
        let reach = 0.5 * (s.path + s.width) + cell;
        let near = |i: usize| {
            let c = anatomy.parts[i].as_ref()?;
            let from = st.local(i, s.from);
            let dir = st.local(i, s.from + s.dir) - from;
            let half = V2::new(c.w as f64, c.h as f64) * (0.5 * cell);
            let off = from + dir * (0.5 * s.path) - (c.lo + half);
            let close = off.x.abs() < half.x + reach && off.y.abs() < half.y + reach;
            close.then_some((i, c, from, dir))
        };
        let near: Vec<_> = (0..PARTS).filter_map(near).collect();
        if near.is_empty() {
            return out;
        }
        let own = self.props[s.mat as usize];
        let mut met: Vec<(MatId, f32, f64, f64)> = Vec::new();
        // What is in the way: part, cell, how much of it, what its square millimetre costs, and how
        // much of that the tissue round it has to hold against.
        let mut way: Vec<(usize, usize, f32, f64, f64)> = Vec::new();
        let mut held = [0.0; PARTS];
        for q in 0..n as usize {
            let v = out.speed;
            let ke = 0.5 * s.mass * v * v;
            met.clear();
            way.clear();
            for &(i, c, from, dir) in &near {
                let mid = from + dir * ((q as f64 + 0.5) * ds);
                for u in 0..m as usize {
                    let p = mid + dir.perp() * ((u as f64 + 0.5) * dw - 0.5 * s.width);
                    let Some(x) = c.at(p).filter(|&x| c.mat[x] != AIR) else {
                        continue;
                    };
                    if d.parts[i].left.get(x) <= 0.0 {
                        continue;
                    }
                    if let Some(w) = way.last_mut().filter(|w| (w.0, w.1) == (i, x)) {
                        w.2 += share;
                        continue;
                    }
                    // What it costs to go 1 mm through solid tissue of this kind, J.
                    let (mat, tough) = (c.mat[x], c.tough[x]);
                    let (cost, hold) = match met.iter().find(|w| (w.0, w.1) == (mat, tough)) {
                        Some(w) => (w.2, w.3),
                        None => {
                            let mut tissue = self.props[mat as usize];
                            tissue.resist_pa *= s.size * tough;
                            let (mass, v) = (s.mass as f32, (v * s.face) as f32);
                            let dyn_coeff = self.params.dyn_coeff;
                            let p = punch(dyn_coeff, &own, &tissue, mass, v, 1.0, 1.0);
                            let cost = p.press as f64 * s.area * 1e-3 / p.eff.max(1e-3) as f64;
                            let hold = (tissue.resist_pa / p.press).min(1.0) as f64;
                            met.push((mat, tough, cost, hold));
                            (cost, hold)
                        }
                    };
                    way.push((i, x, share, cost / s.width, hold));
                }
            }
            let cells = |i: usize| anatomy.parts[i].as_ref().expect("it is near");
            let mut all = 0.0;
            for (i, x, share, cost, _) in &mut way {
                *share = d.parts[*i].going(*x, *share);
                *cost *= *share as f64 * cells(*i).area(*x);
                all += *cost;
            }
            // (It destroys no more than it can pay for: then it stops.)
            let paid = if all > ke { ke / all } else { 1.0 };
            for &(i, x, share, cost, hold) in &way {
                d.parts[i].take(cells(i), x, share * paid as f32);
                out.joules[i] += cost * paid;
                held[i] += cost * paid * hold;
            }
            out.speed = v * (1.0 - all * paid / ke.max(1e-12)).max(0.0).sqrt();
            if out.speed < 1.0 {
                break;
            }
        }
        for i in (0..PARTS).filter(|&i| out.joules[i] > 0.0) {
            d.parts[i].version += 1;
            d.version += 1;
            self.crew.touched |= 1 << i;
            // It is pushed by what its strength took. (The rest of the push went into the tissue that
            // was flung out of the way.)
            let push = s.mass * (speed - out.speed) * held[i] / out.total();
            let at = s.from + s.dir * (0.5 * s.path);
            self.crew.pushes.push((k, i, at, s.dir * push));
        }
        out
    }

    /// Hits on dummy `k` are over for this step: it goes limp, and its state may change.
    fn after_hits(&mut self, k: usize) {
        let def = self.crew.def.clone();
        let middle = self.crew.places(k)[TORSO].pos;
        let d = &mut self.crew.dummies[k];
        if !d.limp {
            (d.limp, d.loose) = (true, false);
            let held: [Place; PARTS] = std::array::from_fn(|i| d.parts[i].motion.place);
            let kg = d.cells.masses();
            self.crew
                .dolls
                .add(k, d.body(&def), &held, &d.attached(), &kg);
        }
        let touched = std::mem::take(&mut self.crew.touched);
        for i in (0..PARTS).filter(|i| touched & 1 << i != 0) {
            for off in self.crew.dummies[k].judge(&def, i) {
                self.crew.dolls.sever(k, off);
                let at = self.crew.places(k)[off].pos;
                let (dummy, part) = (k as u16 + 1, BodyPart::ALL[off]);
                self.emit(at, EventKind::CrewSevered { dummy, part });
            }
        }
        let d = &mut self.crew.dummies[k];
        d.stir();
        let state = d.overall(&def);
        if state != d.state {
            d.state = state;
            let dummy = k as u16 + 1;
            self.emit(middle, EventKind::CrewState { dummy, state });
        }
        // The report lists what this shot hit; conditions are those now.
        let d = &self.crew.dummies[k];
        let r = self.report.crew_result(k as u16 + 1);
        r.state = state;
        for (i, part) in BodyPart::ALL.into_iter().enumerate() {
            if touched & 1 << i != 0 && r.parts.iter().all(|p| p.0 != part) {
                r.parts.push((part, Condition::Fine));
            }
        }
        r.parts.sort_by_key(|p| p.0.index());
        for (p, c) in &mut r.parts {
            *c = d.condition(&def, p.index()).expect("it was hit there");
        }
    }

    /// Something has left a part (or got stuck in it): that was one hit.
    fn end_hit(&mut self, p: &mut Passage, at: V2, dir: V2) {
        let (part, joules) = (p.part, p.joules);
        p.part = 0;
        p.joules = 0.0;
        if part == 0 || joules < LEAST_HIT_J {
            return;
        }
        let (dummy, part) = (p.dummy, BodyPart::ALL[part as usize - 1]);
        let state = self.crew.dummies[dummy as usize - 1].state;
        let first = !std::mem::replace(&mut p.counted, true);
        let r = self.report.crew_result(dummy);
        r.hits += first as u32;
        r.state = state;
        let speed = p.speed;
        self.emit(
            at,
            EventKind::CrewHit {
                dummy,
                part,
                speed,
                energy_j: joules,
                dir,
            },
        );
    }

    /// Something that came in at `speed` has left `joules` in the parts of dummy `k`, on a piece of
    /// its way that begins at `at`.
    fn pass(
        &mut self,
        k: usize,
        p: &mut Passage,
        joules: &[f64; PARTS],
        speed: f64,
        (at, dir): (V2, V2),
    ) {
        let total: f64 = joules.iter().sum();
        if p.dummy != k as u16 + 1 {
            if total <= 0.0 {
                return;
            }
            self.end_hit(p, at, dir);
            *p = Passage {
                dummy: k as u16 + 1,
                ..Default::default()
            };
        }
        // (Where parts overlap it is in the one it came into first.)
        if p.part == 0 || joules[p.part as usize - 1] <= 0.0 {
            self.end_hit(p, at, dir);
            if total <= 0.0 {
                return;
            }
            let most = (0..PARTS).max_by(|&a, &b| joules[a].total_cmp(&joules[b]).then(b.cmp(&a)));
            p.part = most.expect("there are parts") as u8 + 1;
            p.speed = speed;
        }
        p.joules += total;
        self.report.crew_result(k as u16 + 1).energy_j += total;
    }

    /// A fragment that moved from `from` to where it is now: it cuts through whatever of a dummy
    /// lies on the way. One that is stopped stays in the body.
    pub(crate) fn fragment_meets_crew(&mut self, d: &mut Debris, from: V2, stances: &[Stance]) {
        let to = V2::new(d.x as f64, d.y as f64);
        let v = V2::new(d.vx as f64, d.vy as f64);
        let mut speed = v.len();
        let way = to - from;
        let (dir, path) = (way.norm(), way.len());
        if path <= 0.0 || (speed < SLOWEST_M_S && !d.passages.inside()) {
            return;
        }
        let width = fragment_mm(d.mass as f64, self.props[d.mat as usize].rho as f64);
        let area = width * SLICE_MM * 1e-6;
        for (k, st) in stances.iter().enumerate() {
            let known = d.passages.take(k as u16 + 1);
            if !st.near(from, to, 0.5 * width + self.cell_mm) {
                if let Some(mut p) = known {
                    self.end_hit(&mut p, from, dir);
                }
                continue;
            }
            let mut passage = known.unwrap_or_default();
            let swath = Swath {
                from,
                dir,
                path,
                width,
                area,
                face: 1.0,
                mat: d.mat,
                mass: d.mass as f64,
                size: 1.0,
            };
            let cut = self.cut(k, st, &swath, speed);
            self.pass(k, &mut passage, &cut.joules, speed, (from, dir));
            if cut.total() > 0.0 {
                if cut.speed < 1.0 {
                    self.end_hit(&mut passage, to, dir);
                    d.alive = false;
                }
                let slower = (cut.speed / speed) as f32;
                d.vx *= slower;
                d.vy *= slower;
                speed = cut.speed;
                self.after_hits(k);
            }
            if let Some(mut p) = d.passages.keep(passage) {
                self.end_hit(&mut p, from, dir);
            }
            if !d.alive {
                for p in &mut d.passages.0 {
                    self.end_hit(p, to, dir);
                }
                return;
            }
        }
    }

    /// Shells and chunks that have just moved by `dt`: their fronts cut through the dummies in
    /// their way. (They are not worn by it: no tissue is as strong as what they are made of.)
    pub(crate) fn bodies_meet_crew(&mut self, dt: f64) {
        let fast = |b: &Body| b.alive && !b.exited && !b.asleep && b.speed() >= SLOWEST_M_S;
        if self.crew.dummies.is_empty() {
            return;
        }
        // (One that got stuck, or left, has done what it does.)
        for si in 0..self.bodies.len() {
            let b = &mut self.bodies[si];
            if b.passages.inside() && !fast(b) {
                let (mut all, at) = (std::mem::take(&mut b.passages), b.com_world());
                let dir = b.vel.norm();
                all.0.iter_mut().for_each(|p| self.end_hit(p, at, dir));
            }
        }
        if !self.bodies.iter().any(fast) {
            return;
        }
        let stances = self.crew.stances();
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            if !fast(b) {
                continue;
            }
            let (com, r, path) = (b.com_world(), b.radius(), b.vel.len() * dt * 1e3);
            let dir = b.vel.norm();
            let back = com - dir * path;
            for (k, st) in stances.iter().enumerate() {
                if st.near(back, com, r) {
                    self.body_meets_dummy(si, k, st, dir, path);
                } else if let Some(mut p) = self.bodies[si].passages.take(k as u16 + 1) {
                    self.end_hit(&mut p, com, dir);
                }
            }
        }
    }

    fn body_meets_dummy(&mut self, si: usize, k: usize, st: &Stance, dir: V2, path: f64) {
        self.bodies[si].fresh_shape();
        let b = &self.bodies[si];
        let fr = b.frame();
        // Its front, in strips across the way it goes: how far each reaches ahead of the
        // centre of mass.
        let side = dir.perp();
        let reach = b.radius() + self.cell_mm;
        let count = (2.0 * reach / STRIP_MM).ceil() as usize;
        let mut front = vec![f64::MIN; count];
        let half = 0.5 * self.cell_mm;
        for &ci in &b.shape.rim {
            let w = fr.world(&b.cells[ci as usize]) - fr.com;
            let (s, a) = (w.dot(side), w.dot(dir) + half);
            // (A coarse cell covers more than one strip.)
            let at = |s: f64| (((s + reach) / STRIP_MM).max(0.0) as usize).min(count - 1);
            for f in &mut front[at(s - half * 0.99)..=at(s + half * 0.99)] {
                *f = f.max(a);
            }
        }
        let area = STRIP_MM * b.depth_mm() * 1e-6;
        let caliber = 2.0 * b.penetrator_radius();
        let size = self.params.size_ref_mm as f64 / caliber.max(1.0);
        let size = size.powf(self.params.size_exponent as f64) as f32;
        let (mass, mat) = (b.mass, b.extent.pen_mat.unwrap_or(b.extent.mat));
        let speed = b.vel.len();
        let mut v = speed;
        let mut joules = [0.0; PARTS];
        let (mut mid, mut given) = (V2::ZERO, 0.0);
        for (s, &f) in front.iter().enumerate() {
            if f == f64::MIN || v < 1.0 {
                continue;
            }
            // How steep it is there: a slanting front parts what it meets at less than its own
            // speed.
            let next = |n: Option<usize>| {
                let f = n.and_then(|n| front.get(n)).copied();
                f.filter(|f| *f != f64::MIN)
            };
            let (a, b) = (next(s.checked_sub(1)), next(Some(s + 1)));
            let wide = (a.is_some() as u8 + b.is_some() as u8) as f64 * STRIP_MM;
            let slope = (b.unwrap_or(f) - a.unwrap_or(f)) / wide.max(STRIP_MM);
            let across = (s as f64 + 0.5) * STRIP_MM - reach;
            let swath = Swath {
                from: fr.com + side * across + dir * (f - path),
                dir,
                path,
                width: STRIP_MM,
                area,
                face: 1.0 / (1.0 + slope * slope).sqrt(),
                mat,
                mass,
                size,
            };
            let cut = self.cut(k, st, &swath, v);
            let push = mass * (v - cut.speed);
            mid = mid + (swath.from + dir * (0.5 * path)) * push;
            given += push;
            v = cut.speed;
            for (sum, j) in joules.iter_mut().zip(cut.joules) {
                *sum += j;
            }
        }
        let known = self.bodies[si].passages.take(k as u16 + 1);
        let mut passage = known.unwrap_or_default();
        self.pass(k, &mut passage, &joules, speed, (fr.com, dir));
        if let Some(mut p) = self.bodies[si].passages.keep(passage) {
            self.end_hit(&mut p, fr.com, dir);
        }
        if given > 0.0 {
            self.bodies[si].apply_impulse(mid * (1.0 / given), dir * -given);
            self.after_hits(k);
        }
    }

    /// Move the limp dummies on.
    pub(crate) fn step_crew(&mut self, dt: f64) {
        let crew = &mut self.crew;
        if !crew.dolls.any() {
            crew.acc = 0.0;
            crew.pushes.clear();
            return;
        }
        crew.acc += dt;
        while crew.acc >= STEP_S {
            crew.acc -= STEP_S;
            crew.fit_plates(&self.grid);
            if !crew.moving() {
                continue;
            }
            crew.dolls.step();
            // (Pushes come after the step, not before: until now every part has been taken to
            // move on as it did, and so it has.)
            for (k, i, at, push) in crew.pushes.drain(..) {
                crew.dolls.push(k, i, at, push);
            }
            let falls = |d: &(usize, &mut Dummy)| d.1.limp || d.1.loose;
            for (k, d) in crew.dummies.iter_mut().enumerate().filter(falls) {
                let mut top = 0.0f64;
                let on = d.connected(&crew.def);
                let falls: [bool; PARTS] = std::array::from_fn(|i| d.limp || !on[i]);
                for (i, p) in d.parts.iter_mut().enumerate() {
                    if let Some(m) = crew.dolls.motion(k, i).filter(|_| falls[i]) {
                        p.motion = m;
                        top = top.max(m.vel.len() + 0.25 * m.spin.abs());
                    }
                }
                d.falling_s += STEP_S;
                // (Patience runs out: what still twitches after seconds is no longer falling.)
                d.still_s = if top < STILL_M_S * (1.0 + d.falling_s) {
                    d.still_s + STEP_S
                } else {
                    0.0
                };
                // (One that lies still is moved again only by a hit or by something that
                // falls on it.)
                let was = d.still;
                d.still = d.still_s >= STILL_S || d.falling_s >= FALL_S || (was && top < 0.5);
                if d.still {
                    crew.dolls.halt(k);
                    for p in &mut d.parts {
                        p.motion.vel = V2::ZERO;
                        p.motion.spin = 0.0;
                    }
                } else if was {
                    (d.still_s, d.falling_s) = (0.0, 0.0);
                }
            }
        }
    }

    /// The largest step that shows limp dummies falling smoothly, s.
    pub(crate) fn crew_dt(&self) -> f64 {
        if self.crew.moving() { 2e-3 } else { f64::MAX }
    }
}

impl ShotReport {
    /// What the shot did to this dummy (nothing yet, if it is asked for the first time).
    fn crew_result(&mut self, dummy: u16) -> &mut CrewResult {
        let at = self.crew.partition_point(|r| r.dummy < dummy);
        if self.crew.get(at).is_none_or(|r| r.dummy != dummy) {
            let new = CrewResult {
                dummy,
                hits: 0,
                energy_j: 0.0,
                parts: Vec::new(),
                state: CrewState::Fine,
            };
            self.crew.insert(at, new);
        }
        &mut self.crew[at]
    }
}
