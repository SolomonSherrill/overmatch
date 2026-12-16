//! Crew dummies: what hits them, what it does to them, and how they fall.
//!
//! A dummy holds its pose where it was placed until something hits it; then it goes limp and
//! falls (`ragdoll`). What passes through a part (a fragment, a chunk or a shell) loses energy
//! to skin, flesh and bone by the pressure they put on its 3D frontal area, and what it loses is
//! the damage. A joint takes the damage done close to it, and whatever a part that is already
//! destroyed cannot take any more; when it has taken all it can, the limb comes off. Nothing
//! else severs anything.
//!
//! The range is a slice, but a body is not: left arm, torso and right arm lie behind each other.
//! Whatever reaches a dummy gets a `Lane`, a place out of the picture, drawn evenly over the
//! parts ahead of it, and meets only the parts there. Fragments that have left the slice (see
//! `Debris::leave_dist`) meet nobody.
//!
//! Things slower than `SLOWEST_M_S` fall past a dummy instead of piling up on it.

use crate::crew::{
    BodyPart, CrewDef, DRAG_BODY, DRAG_FRAGMENT, DummySpec, Layer, Layers, PARTS, Place, Side,
    TORSO,
};
use crate::debris::Debris;
use crate::events::EventKind;
use crate::geom::V2;
use crate::grid::Grid;
use crate::outcome::ShotReport;
use crate::ragdoll::{Motion, Ragdolls, STEP_S};
use crate::rng::SimRng;
use crate::shell::Body;
use crate::sim::Sim;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// Below this speed nothing hurts, m/s.
const SLOWEST_M_S: f64 = 15.0;
/// Less than this is no hit, J.
const LEAST_HIT_J: f64 = 1.0;
/// Farthest apart two looks at the tissue along a path are, mm (a skin is 2 to 3 mm thick).
const LOOK_MM: f64 = 1.0;
/// Width of the strips the front of a shell or chunk is cut into, mm.
const STRIP_MM: f64 = 8.0;
/// A limp dummy lies still once nothing on it moves faster than this, m/s, for this long, s.
const STILL_M_S: f64 = 0.12;
const STILL_S: f64 = 0.2;
/// ...and is stopped after this long in any case, s.
const FALL_S: f64 = 5.0;
/// Wounds closer together than this are one, mm; and how many are kept per part.
const SAME_WOUND_MM: f64 = 10.0;
const MAX_WOUNDS: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Condition {
    Fine,
    Wounded,
    /// The bone is through: it no longer works.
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

/// A mark on a part, in its own frame. Only for drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wound {
    pub x: f32,
    pub y: f32,
    pub r: f32,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub motion: Motion,
    /// Damage each layer can still take, J.
    pub left: Layers<f64>,
    /// ...and the joint it hangs from.
    pub joint_left: f64,
    /// Still on that joint.
    pub attached: bool,
    pub wounds: Vec<Wound>,
}

#[derive(Clone, Debug)]
pub struct Dummy {
    pub spec: DummySpec,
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

/// Where something is, out of the picture, on its way through a dummy.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Lane {
    /// Dummy it is in, 1-based; 0 = none.
    dummy: u16,
    /// Distance from the middle of the body, mm (positive: toward the viewer).
    z: f64,
    /// In line with the bone if below a part's share of bone.
    bone: f64,
    /// Part it is in, 1-based, and what it has lost there, J; and how fast it came in.
    part: u8,
    joules: f64,
    speed: f64,
    /// Has been counted as a hit on this dummy.
    counted: bool,
}

impl Lane {
    /// In a part right now?
    pub(crate) fn inside(&self) -> bool {
        self.part > 0
    }
}

/// How a dummy looks and fares, apart from where its parts are: what the display needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub spec: DummySpec,
    pub state: CrewState,
    pub conditions: [Condition; PARTS],
    /// Still on the joint it hangs from.
    pub attached: [bool; PARTS],
    pub wounds: [Vec<Wound>; PARTS],
}

impl Look {
    /// Of a dummy nothing has happened to.
    pub fn untouched(spec: DummySpec) -> Self {
        Look {
            spec,
            state: CrewState::Fine,
            conditions: [Condition::Fine; PARTS],
            attached: [true; PARTS],
            wounds: Default::default(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Crew {
    pub def: Arc<CrewDef>,
    pub dummies: Vec<Dummy>,
    pub(crate) dolls: Ragdolls,
    /// Its own random numbers, so that a dummy behind a plate does not change how it breaks.
    pub(crate) rng: SimRng,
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

/// Where a part's middle is out of the picture, mm.
fn offset(def: &CrewDef, i: usize) -> f64 {
    let p = BodyPart::ALL[i];
    let off = def.part(p).offset_mm;
    match p.side {
        Side::Middle => 0.0,
        Side::Left => off,
        Side::Right => -off,
    }
}

impl Dummy {
    fn new(def: &CrewDef, spec: DummySpec) -> Self {
        let places = def.posture(&spec);
        let part = |i: usize| {
            let d = def.part(BodyPart::ALL[i]);
            Part {
                motion: Motion {
                    place: places[i],
                    ..Default::default()
                },
                left: d.hp_j,
                joint_left: d.joint.as_ref().map_or(0.0, |j| j.hp_j),
                attached: true,
                wounds: Vec::new(),
            }
        };
        Dummy {
            spec,
            parts: std::array::from_fn(part),
            limp: false,
            loose: false,
            still: false,
            state: CrewState::Fine,
            version: 0,
            still_s: 0.0,
            falling_s: 0.0,
        }
    }

    /// Still connected to the torso.
    pub fn connected(&self, def: &CrewDef, i: usize) -> bool {
        self.parts[i].attached && def.parent(i).is_none_or(|on| self.connected(def, on))
    }

    pub fn condition(&self, def: &CrewDef, i: usize) -> Condition {
        let full = &def.part(BodyPart::ALL[i]).hp_j;
        let left = &self.parts[i].left;
        if !self.connected(def, i) {
            Condition::Severed
        } else if left.bone <= 0.0 {
            Condition::Broken
        } else if left.skin < 0.95 * full.skin
            || left.flesh < 0.98 * full.flesh
            || left.bone < 0.98 * full.bone
        {
            Condition::Wounded
        } else {
            Condition::Fine
        }
    }

    fn works(&self, def: &CrewDef, i: usize) -> bool {
        let left = &self.parts[i].left;
        left.bone > 0.0 && left.flesh > 0.0 && self.connected(def, i)
    }

    /// Can it still do its job? Nobody can with two limbs gone, wherever those came off.
    pub fn overall(&self, def: &CrewDef) -> CrewState {
        use crate::crew::PartKind::*;
        let on = |kind, side| self.connected(def, BodyPart { kind, side }.index());
        let gone = |side| [LowerArm, LowerLeg].map(|end| !on(end, side) as usize);
        let lost: usize = [Side::Left, Side::Right].into_iter().flat_map(gone).sum();
        let works = |kind, side| self.works(def, BodyPart { kind, side }.index());
        let limbs = |a, b| {
            let sides = [Side::Left, Side::Right].into_iter();
            sides.filter(|&s| works(a, s) && works(b, s)).count()
        };
        let role = def.role(&self.spec.role);
        let (arms, legs) = role.map_or((0, 0), |r| (r.arms, r.legs));
        if !works(Head, Side::Middle)
            || !works(Torso, Side::Middle)
            || limbs(UpperArm, LowerArm) < arms
            || limbs(UpperLeg, LowerLeg) < legs
            || lost >= 2
        {
            CrewState::Incapacitated
        } else if (0..PARTS).any(|i| self.condition(def, i) != Condition::Fine) {
            CrewState::Wounded
        } else {
            CrewState::Fine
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

    pub fn look(&self, def: &CrewDef) -> Look {
        Look {
            spec: self.spec.clone(),
            state: self.state,
            conditions: std::array::from_fn(|i| self.condition(def, i)),
            attached: std::array::from_fn(|i| self.parts[i].attached),
            wounds: std::array::from_fn(|i| self.parts[i].wounds.clone()),
        }
    }
}

impl Crew {
    /// For a range `width_mm` wide.
    pub fn new(def: &CrewDef, seed: u64, width_mm: f64) -> Self {
        Crew {
            def: Arc::new(def.clone()),
            dummies: Vec::new(),
            dolls: Ragdolls::new(width_mm),
            rng: SimRng::new(seed ^ 0xC2E3_D011),
            acc: 0.0,
            pushes: Vec::new(),
            touched: 0,
        }
    }

    /// Put a dummy in place of number `k` (or at the end), untouched; or take it away.
    pub fn set(&mut self, k: usize, spec: Option<DummySpec>) {
        self.pushes.retain(|p| p.0 != k);
        match spec {
            Some(spec) => {
                let d = Dummy::new(&self.def, spec);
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
        let on = std::array::from_fn(|i| d.connected(&def, i));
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
        let on: [bool; PARTS] = std::array::from_fn(|i| d.connected(&def, i));
        for i in (0..PARTS).filter(|&i| on[i]) {
            d.parts[i].motion = Motion {
                place: places[i],
                ..Default::default()
            };
        }
        d.stir();
        d.limp = limp;
        d.loose = !limp && on.contains(&false);
        if !d.limp && !d.loose {
            self.dolls.remove(k);
            return;
        }
        let now = std::array::from_fn(|i| d.parts[i].motion.place);
        let attached = std::array::from_fn(|i| d.parts[i].attached);
        self.dolls.add(k, &def, &now, &attached);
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
                let (a, b) = self.def.bounds(&self.places(k));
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

    /// In 3D: does a straight line through `from`, in the plane of the picture, meet dummy `k`?
    /// For every mm ahead (+x) it goes `up` and `out` (toward the viewer) by so much.
    pub fn on_the_line(&self, k: usize, from: V2, up: f64, out: f64) -> bool {
        let st = &self.stances()[k];
        let steps = ((st.hi.x - st.lo.x) / 8.0).ceil() as usize;
        (0..steps).any(|n| {
            let ahead = st.lo.x + (n as f64 + 0.5) * 8.0 - from.x;
            let p = from + V2::new(1.0, up) * ahead;
            (0..PARTS).any(|i| {
                let d = self.def.part(BodyPart::ALL[i]);
                let beside = (ahead * out - offset(&self.def, i)).abs();
                beside <= 0.5 * d.depth_mm && d.depth(st.local(i, p)) > 0.0
            })
        })
    }

    pub(crate) fn stances(&self) -> Vec<Stance> {
        (0..self.dummies.len())
            .map(|k| {
                let now = self.places(k);
                let (lo, hi) = self.def.bounds(&now);
                Stance {
                    places: now.map(|p| (p.pos, V2::from_angle(p.angle))),
                    lo,
                    hi,
                }
            })
            .collect()
    }

    /// A place out of the picture for something at `p` going along `dir`: anywhere some part
    /// lies in its way, each as likely as it is deep.
    fn lane(&mut self, k: usize, st: &Stance, p: V2, dir: V2, speed: f64) -> Lane {
        let def = &self.def;
        let mut spans: Vec<(f64, f64)> = Vec::new();
        for i in 0..PARTS {
            let d = def.part(BodyPart::ALL[i]);
            let ahead = (0..50).map(|n| p + dir * (n as f64 * 8.0));
            if ahead.into_iter().any(|q| d.depth(st.local(i, q)) > 0.0) {
                let (mid, half) = (offset(def, i), 0.5 * d.depth_mm);
                spans.push((mid - half, mid + half));
            }
        }
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut apart: Vec<(f64, f64)> = Vec::new();
        for s in spans {
            match apart.last_mut() {
                Some(l) if s.0 <= l.1 => l.1 = l.1.max(s.1),
                _ => apart.push(s),
            }
        }
        let all: f64 = apart.iter().map(|s| s.1 - s.0).sum();
        let mut at = self.rng.f64() * all;
        let mut z = 0.0;
        for (a, b) in apart {
            z = a + at.min(b - a);
            if at <= b - a {
                break;
            }
            at -= b - a;
        }
        Lane {
            dummy: k as u16 + 1,
            z,
            bone: self.rng.f64(),
            part: 0,
            joules: 0.0,
            speed,
            counted: false,
        }
    }
}

/// One look at what something does to a part.
struct Blow {
    part: usize,
    layer: Layer,
    /// Where, in the part's frame, and out of the picture; mm.
    at: V2,
    z: f64,
    joules: f64,
    /// Half the size of what goes through, mm.
    r: f64,
}

impl Sim {
    /// Place, replace or (with none) take away dummy `k`; see `set_plate`.
    pub fn set_dummy(&mut self, k: usize, spec: Option<DummySpec>) {
        let gone = k as u16 + 1;
        let shift = spec.is_none() && k < self.crew.dummies.len();
        self.crew.set(k, spec);
        let fix = |lane: &mut Lane| {
            if lane.dummy == gone {
                *lane = Lane::default();
            } else if shift && lane.dummy > gone {
                lane.dummy -= 1;
            }
        };
        self.debris.iter_mut().for_each(|d| fix(&mut d.lane));
        self.bodies.iter_mut().for_each(|b| fix(&mut b.lane));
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
            self.clear_lanes(dummy);
        }
    }

    /// Move dummy `k` to `to` (where its setup would have it), wounds and all.
    pub fn move_dummy(&mut self, k: usize, to: V2) {
        self.crew.carry(k, to);
        self.clear_lanes(k as u16 + 1);
    }

    /// Nothing is inside `dummy` any more.
    fn clear_lanes(&mut self, dummy: u16) {
        let out = |lane: &mut Lane| {
            if lane.dummy == dummy {
                *lane = Lane::default();
            }
        };
        self.debris.iter_mut().for_each(|d| out(&mut d.lane));
        self.bodies.iter_mut().for_each(|b| out(&mut b.lane));
    }

    /// The damage of one blow.
    fn hurt(&mut self, k: usize, b: &Blow) {
        let def = self.crew.def.clone();
        let d = &mut self.crew.dummies[k];
        self.report.crew_result(k as u16 + 1).energy_j += b.joules;
        let part = &mut d.parts[b.part];
        let left = part.left.get_mut(b.layer);
        let taken = b.joules.min(*left);
        *left -= taken;
        // What a destroyed layer cannot take tears at the part as a whole.
        let spill = if b.layer == Layer::Skin {
            0.0
        } else {
            b.joules - taken
        };
        let near = |p: V2, off: f64, half: f64| {
            let aside = ((b.z - off).abs() - half).max(0.0);
            let dist = ((b.at - p).len() - b.r).max(0.0).hypot(aside);
            (1.0 - dist / def.joint_reach_mm).max(0.0)
        };
        let mut torn = Vec::new();
        #[allow(clippy::needless_range_loop)]
        for i in 0..PARTS {
            let own = def.part(BodyPart::ALL[i]);
            let Some(j) = &own.joint else { continue };
            let load = if i == b.part {
                (b.joules * near(V2::ZERO, 0.0, f64::MAX)).max(spill)
            } else if def.parent(i) == Some(b.part) {
                let at = V2::new(j.at.0, j.at.1);
                b.joules * near(at, offset(&def, i), 0.5 * own.depth_mm)
            } else {
                0.0
            };
            let p = &mut d.parts[i];
            if load > 0.0 && p.attached {
                p.joint_left -= load;
                if p.joint_left <= 0.0 {
                    p.joint_left = 0.0;
                    p.attached = false;
                    torn.push(i);
                }
            }
        }
        // A mark where it happened.
        let part = &mut d.parts[b.part];
        let close = |w: &&mut Wound| {
            (w.x as f64 - b.at.x).hypot(w.y as f64 - b.at.y) < SAME_WOUND_MM.max(w.r as f64)
        };
        let r = b.r.clamp(3.0, 40.0) as f32;
        if let Some(w) = part.wounds.iter_mut().find(close) {
            w.r = w.r.max(r);
        } else if part.wounds.len() < MAX_WOUNDS {
            part.wounds.push(Wound {
                x: b.at.x as f32,
                y: b.at.y as f32,
                r,
            });
        }
        d.version += 1;
        self.crew.touched |= 1 << b.part;
        for i in torn {
            self.crew.dolls.sever(k, i);
            let at = self.crew.places(k)[i].pos;
            let (dummy, part) = (k as u16 + 1, BodyPart::ALL[i]);
            self.emit(at, EventKind::CrewSevered { dummy, part });
        }
    }

    /// Hits on dummy `k` are over for this step: it goes limp, and its state may change.
    fn after_hits(&mut self, k: usize) {
        let def = self.crew.def.clone();
        let middle = self.crew.places(k)[TORSO].pos;
        let d = &mut self.crew.dummies[k];
        if !d.limp {
            (d.limp, d.loose) = (true, false);
            let attached = std::array::from_fn(|i| d.parts[i].attached);
            let held: [Place; PARTS] = std::array::from_fn(|i| d.parts[i].motion.place);
            self.crew.dolls.add(k, &def, &held, &attached);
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
        let touched = std::mem::take(&mut self.crew.touched);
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
            *c = d.condition(&def, p.index());
        }
    }

    /// Something has left a part (or got stuck in it): that was one hit.
    fn end_hit(&mut self, lane: &mut Lane, at: V2, dir: V2) {
        let (part, joules) = (lane.part, lane.joules);
        lane.part = 0;
        lane.joules = 0.0;
        if part == 0 || joules < LEAST_HIT_J {
            return;
        }
        let (dummy, part) = (lane.dummy, BodyPart::ALL[part as usize - 1]);
        let state = self.crew.dummies[dummy as usize - 1].state;
        let first = !std::mem::replace(&mut lane.counted, true);
        let r = self.report.crew_result(dummy);
        r.hits += first as u32;
        r.state = state;
        let speed = lane.speed;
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

    /// A fragment that moved from `from` to where it is now: whatever of a dummy lies on the
    /// way brakes it and is hurt by it. One that is stopped stays in the body.
    pub(crate) fn fragment_meets_crew(&mut self, d: &mut Debris, from: V2, stances: &[Stance]) {
        let to = V2::new(d.x as f64, d.y as f64);
        let mut v = V2::new(d.vx as f64, d.vy as f64);
        let dir = (to - from).norm();
        let path = (to - from).len();
        if path <= 0.0 || (v.len() < SLOWEST_M_S && d.lane.part == 0) {
            return;
        }
        let def = self.crew.def.clone();
        for (k, st) in stances.iter().enumerate() {
            let mine = d.lane.dummy == k as u16 + 1;
            if !st.near(from, to, 0.0) {
                if mine {
                    let mut lane = d.lane;
                    self.end_hit(&mut lane, from, dir);
                    d.lane = Lane::default();
                }
                continue;
            }
            let rho = self.props[d.mat as usize].rho;
            let area = (d.mass / rho).powf(2.0 / 3.0) as f64;
            let r = 0.5e3 * area.sqrt();
            let n = (path / LOOK_MM).ceil().max(1.0);
            let ds = path / n;
            let mut hurt = false;
            let mut lane = d.lane;
            for q in 0..n as usize {
                let p = from + dir * ((q as f64 + 0.5) * ds);
                let inside = |i: usize| def.part(BodyPart::ALL[i]).depth(st.local(i, p));
                if lane.dummy != k as u16 + 1 {
                    if (0..PARTS).all(|i| inside(i) <= 0.0) {
                        continue;
                    }
                    let mut old = std::mem::take(&mut lane);
                    self.end_hit(&mut old, p, dir);
                    lane = self.crew.lane(k, st, p, dir, v.len());
                }
                let here = (0..PARTS)
                    .filter(|&i| {
                        let half = 0.5 * def.part(BodyPart::ALL[i]).depth_mm;
                        (lane.z - offset(&def, i)).abs() <= half
                    })
                    .map(|i| (i, inside(i)))
                    .filter(|x| x.1 > 0.0)
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                let Some((i, depth)) = here else {
                    self.end_hit(&mut lane, p, dir);
                    continue;
                };
                if lane.part as usize != i + 1 {
                    self.end_hit(&mut lane, p, dir);
                    lane.part = i as u8 + 1;
                    lane.speed = v.len();
                }
                let layer = def.part(BodyPart::ALL[i]).layer(depth, lane.bone);
                let sp = v.len();
                let ke = 0.5 * d.mass as f64 * sp * sp;
                let press = def.tissue.get(layer).pressure(sp, DRAG_FRAGMENT);
                let lost = (press * area * ds * 1e-3).min(ke);
                let after = v * (1.0 - lost / ke.max(1e-12)).max(0.0).sqrt();
                let push = (v - after) * d.mass as f64;
                self.crew.pushes.push((k, i, p, push));
                v = after;
                lane.joules += lost;
                hurt = true;
                self.hurt(
                    k,
                    &Blow {
                        part: i,
                        layer,
                        at: st.local(i, p),
                        z: lane.z,
                        joules: lost,
                        r,
                    },
                );
                if v.len() < 1.0 {
                    self.end_hit(&mut lane, p, dir);
                    d.alive = false;
                    break;
                }
            }
            d.lane = lane;
            d.vx = v.x as f32;
            d.vy = v.y as f32;
            if hurt {
                self.after_hits(k);
            }
            if !d.alive {
                return;
            }
        }
    }

    /// Shells and chunks that have just moved by `dt`: their fronts cut through the dummies in
    /// their way. (They are not worn by it.)
    pub(crate) fn bodies_meet_crew(&mut self, dt: f64) {
        let fast = |b: &Body| b.alive && !b.exited && !b.asleep && b.speed() >= SLOWEST_M_S;
        if self.crew.dummies.is_empty() || !self.bodies.iter().any(fast) {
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
                } else if self.bodies[si].lane.dummy == k as u16 + 1 {
                    let mut lane = std::mem::take(&mut self.bodies[si].lane);
                    self.end_hit(&mut lane, com, dir);
                }
            }
        }
    }

    fn body_meets_dummy(&mut self, si: usize, k: usize, st: &Stance, dir: V2, path: f64) {
        let def = self.crew.def.clone();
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
        let depth = b.depth_mm();
        let area = std::f64::consts::FRAC_PI_4 * STRIP_MM * depth * 1e-6;
        let mass = b.mass;
        let (mut v, mut lane) = (b.vel.len(), b.lane);
        let n = (path / (2.0 * LOOK_MM)).ceil().max(1.0);
        let ds = path / n;
        let (mut mid, mut given) = (V2::ZERO, 0.0);
        'way: for q in 0..n as usize {
            for (s, &f) in front.iter().enumerate() {
                if f == f64::MIN {
                    continue;
                }
                let across = (s as f64 + 0.5) * STRIP_MM - reach;
                let p = fr.com + side * across + dir * (f - path + (q as f64 + 0.5) * ds);
                for i in 0..PARTS {
                    let part = def.part(BodyPart::ALL[i]);
                    let at = st.local(i, p);
                    let deep = part.depth(at);
                    if deep <= 0.0 {
                        continue;
                    }
                    if lane.dummy != k as u16 + 1 {
                        let mut old = std::mem::take(&mut lane);
                        self.end_hit(&mut old, p, dir);
                        lane = self.crew.lane(k, st, p, dir, v);
                    }
                    // The share of its depth that meets this part.
                    let (c, h) = (offset(&def, i), 0.5 * part.depth_mm);
                    let (a, b) = (lane.z - 0.5 * depth, lane.z + 0.5 * depth);
                    let share = ((b.min(c + h) - a.max(c - h)) / depth).clamp(0.0, 1.0);
                    if share <= 0.0 {
                        continue;
                    }
                    if lane.part == 0 {
                        lane.part = i as u8 + 1;
                        lane.speed = v;
                    }
                    let layer = part.layer(deep, lane.bone);
                    let ke = 0.5 * mass * v * v;
                    let press = def.tissue.get(layer).pressure(v, DRAG_BODY);
                    let lost = (press * area * share * ds * 1e-3).min(ke);
                    let after = (v * v - 2.0 * lost / mass).max(0.0).sqrt();
                    let push = mass * (v - after);
                    self.crew.pushes.push((k, i, p, dir * push));
                    mid = mid + p * push;
                    given += push;
                    v = after;
                    lane.joules += lost;
                    let blow = Blow {
                        part: i,
                        layer,
                        at,
                        z: lane.z,
                        joules: lost,
                        r: 0.5 * STRIP_MM,
                    };
                    self.hurt(k, &blow);
                    if v < 1.0 {
                        break 'way;
                    }
                }
            }
        }
        if given > 0.0 {
            let b = &mut self.bodies[si];
            b.apply_impulse(mid * (1.0 / given), dir * -given);
            self.after_hits(k);
        } else if lane.dummy == k as u16 + 1 {
            self.end_hit(&mut lane, fr.com, dir);
        }
        self.bodies[si].lane = lane;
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
                let falls: [bool; PARTS] =
                    std::array::from_fn(|i| d.limp || !d.connected(&crew.def, i));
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
