//! The crew dummies as data: what they are made of, how they are posed, what their roles need.
//!
//! A dummy is a cross-section, like the tanks: each of its parts is a lattice of cells of skin,
//! flesh, bone and organs, made from a drawing (bodies.ron) at the cell size of the sim. There are
//! only the parts that lie in the cut: from the side one arm and one leg, from the front both.
//!
//! This module only describes; `dummy` keeps what has happened to each dummy, and `ragdoll`
//! moves the limp ones.

use crate::data::{AIR, MatId};
use crate::geom::V2;
use crate::tank::Facing;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartKind {
    Torso,
    Head,
    UpperArm,
    LowerArm,
    UpperLeg,
    LowerLeg,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    Middle,
    Left,
    Right,
}

/// One of the ten parts a body can have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BodyPart {
    pub kind: PartKind,
    pub side: Side,
}

pub const PARTS: usize = 10;

/// Index of the torso, from which everything else hangs.
pub const TORSO: usize = 0;

impl BodyPart {
    /// All parts, in the order of their indices. A part comes after the one it hangs from.
    pub const ALL: [BodyPart; PARTS] = {
        use PartKind::*;
        use Side::*;
        const fn p(kind: PartKind, side: Side) -> BodyPart {
            BodyPart { kind, side }
        }
        [
            p(Torso, Middle),
            p(Head, Middle),
            p(UpperArm, Left),
            p(UpperArm, Right),
            p(LowerArm, Left),
            p(LowerArm, Right),
            p(UpperLeg, Left),
            p(UpperLeg, Right),
            p(LowerLeg, Left),
            p(LowerLeg, Right),
        ]
    };

    pub fn index(self) -> usize {
        let at = Self::ALL.iter().position(|p| *p == self);
        at.expect("every part is listed")
    }

    /// The part this one hangs from, given the kind.
    fn on(self, parent: PartKind) -> usize {
        let side = match parent {
            PartKind::Torso | PartKind::Head => Side::Middle,
            _ => self.side,
        };
        BodyPart { kind: parent, side }.index()
    }
}

/// What nobody can do without.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Organ {
    Brain,
    Spine,
    Heart,
    Lungs,
    Artery,
}

pub const ORGANS: usize = 5;

impl Organ {
    pub const ALL: [Organ; ORGANS] = [
        Organ::Brain,
        Organ::Spine,
        Organ::Heart,
        Organ::Lungs,
        Organ::Artery,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Organ::Brain => "brain",
            Organ::Spine => "spine",
            Organ::Heart => "heart",
            Organ::Lungs => "lungs",
            Organ::Artery => "artery",
        }
    }
}

/// Which way the world is cut, and with it what a dummy in it shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cut {
    /// Lengthwise through a tank: its crew from the side, facing the gun. One arm, one leg.
    #[default]
    SideOn,
    /// Across it: its crew from the front, the gun to their right. Both arms, both legs.
    FrontOn,
}

impl Cut {
    /// The cut through a tank that faces the gun like this.
    pub fn of(facing: Facing) -> Cut {
        match facing {
            Facing::Front => Cut::SideOn,
            Facing::Side => Cut::FrontOn,
        }
    }

    fn is_default(&self) -> bool {
        *self == Cut::default()
    }
}

/// A rod with round ends, thicker at one end than at the other: from, to, radii, mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rod(pub (f64, f64), pub (f64, f64), pub f64, pub f64);

impl Rod {
    pub fn ends(&self) -> (V2, V2) {
        (V2::new(self.0.0, self.0.1), V2::new(self.1.0, self.1.1))
    }

    /// How deep `p` is under the surface, mm (negative outside).
    fn depth(&self, p: V2) -> f64 {
        let (a, b) = self.ends();
        let ab = b - a;
        let t = ((p - a).dot(ab) / ab.len2().max(1e-9)).clamp(0.0, 1.0);
        self.2 + (self.3 - self.2) * t - (p - a - ab * t).len()
    }

    /// The same seen at a slant, so that it is only `s` times as high. (It stays as thick, so its
    /// ends move in by more than that.)
    fn squashed(self, s: f64) -> Rod {
        let Rod(a, b, ra, rb) = self;
        let (top, low) = (
            |y: f64, r: f64| s * (y + r) - r,
            |y: f64, r: f64| s * (y - r) + r,
        );
        let (mut ya, mut yb) = if a.1 >= b.1 {
            (top(a.1, ra), low(b.1, rb))
        } else {
            (low(a.1, ra), top(b.1, rb))
        };
        if (ya >= yb) != (a.1 >= b.1) {
            (ya, yb) = (0.5 * (ya + yb), 0.5 * (ya + yb));
        }
        Rod((a.0, ya), (b.0, yb), ra, rb)
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointDef {
    pub parent: PartKind,
    /// Where it is in the parent's frame (as drawn, not squashed), mm.
    pub at: (f64, f64),
    /// How far the part turns against its parent, degrees.
    pub min_deg: f64,
    pub max_deg: f64,
}

/// A part of one body. Its frame has its origin at the joint it hangs from (the torso's at the
/// hips), with y up when the part is upright.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartDef {
    pub kind: PartKind,
    pub side: Side,
    pub drawing: String,
    pub mass_kg: f64,
    /// How high it looks of its full height: less than 1 if it is seen at a slant.
    #[serde(default = "whole")]
    pub squash: f64,
    #[serde(default)]
    pub joint: Option<JointDef>,
    /// Its outline, from the drawing.
    #[serde(skip)]
    pub rods: Vec<Rod>,
    /// Where its joint is in the parent's frame, mm.
    #[serde(skip)]
    pub hinge: V2,
}

fn whole() -> f64 {
    1.0
}

impl PartDef {
    pub fn part(&self) -> BodyPart {
        BodyPart {
            kind: self.kind,
            side: self.side,
        }
    }

    /// How deep `p` (in the part's frame) is under the outline, mm; negative outside.
    pub fn depth(&self, p: V2) -> f64 {
        let each = self.rods.iter().map(|r| r.depth(p));
        each.fold(f64::MIN, f64::max)
    }
}

/// What a cut through somebody in some pose consists of.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyDef {
    pub id: String,
    parts: Vec<PartDef>,
    /// Which of them is part number i.
    #[serde(skip)]
    slots: [Option<usize>; PARTS],
}

impl BodyDef {
    /// Part number `i`, if the cut has it.
    pub fn part(&self, i: usize) -> Option<&PartDef> {
        self.slots[i].map(|n| &self.parts[n])
    }

    /// The parts it has, with their numbers.
    pub fn parts(&self) -> impl Iterator<Item = (usize, &PartDef)> {
        (0..PARTS).filter_map(|i| Some((i, self.part(i)?)))
    }

    /// The part that part `i` hangs from.
    pub fn parent(&self, i: usize) -> Option<usize> {
        let p = self.part(i)?;
        p.joint.as_ref().map(|j| p.part().on(j.parent))
    }

    /// Box round the whole of it.
    pub fn bounds(&self, places: &[Place; PARTS]) -> (V2, V2) {
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for (i, p) in self.parts() {
            for rod in &p.rods {
                let (a, b) = rod.ends();
                for (q, r) in [(places[i].world(a), rod.2), (places[i].world(b), rod.3)] {
                    lo = V2::new(lo.x.min(q.x - r), lo.y.min(q.y - r));
                    hi = V2::new(hi.x.max(q.x + r), hi.y.max(q.y + r));
                }
            }
        }
        (lo, hi)
    }

    /// The part at a point, if any (the one it is deepest in).
    pub fn part_at(&self, places: &[Place; PARTS], w: V2) -> Option<usize> {
        self.parts()
            .map(|(i, p)| (i, p.depth(places[i].local(w))))
            .filter(|x| x.1 > 0.0)
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map(|x| x.0)
    }

    /// Which parts are still connected to the torso, going by which are still on their joints.
    /// (A part that the cut does not have is not.)
    pub fn connected(&self, attached: &[bool; PARTS]) -> [bool; PARTS] {
        let mut on = [false; PARTS];
        for (i, _) in self.parts() {
            on[i] = attached[i] && self.parent(i).is_none_or(|p| on[p]);
        }
        on
    }
}

/// A character of the drawings.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TissueKey {
    pub ch: char,
    pub material: String,
    #[serde(default)]
    pub organ: Option<Organ>,
    /// Number of the material.
    #[serde(skip)]
    pub mat: MatId,
    #[serde(skip)]
    yield_mpa: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrganDef {
    pub organ: Organ,
    /// How much of it has to be destroyed before it fails, mm^2 of the cut.
    pub fails_mm2: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    pub id: String,
    pub size_mm: (f64, f64),
    /// Where the joint is, from the lower left corner.
    pub joint_mm: (f64, f64),
    pub rods: Vec<Rod>,
    /// From the top down.
    pub rows: Vec<String>,
}

/// bodies.ron.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bodies {
    pub legend: Vec<TissueKey>,
    pub organs: Vec<OrganDef>,
    /// The bone of a joint is what lies within this far of it, in both parts.
    pub joint_reach_mm: f64,
    /// Share of a bone that has to be left for it to hold.
    pub joint_holds: f64,
    /// A bone is through where a crack at least this wide, mm, crosses it and cuts off more than a
    /// splinter of this size, mm^2.
    pub crack_mm: f64,
    pub splinter_mm2: f64,
    pub bodies: Vec<BodyDef>,
    pub drawings: Vec<Drawing>,
}

/// How one body is held, in one cut.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stand {
    pub body: String,
    pub torso: f64,
    pub head: f64,
    /// Left, then right if the body has one.
    pub upper_arm: Vec<f64>,
    pub lower_arm: Vec<f64>,
    pub upper_leg: Vec<f64>,
    pub lower_leg: Vec<f64>,
}

impl Stand {
    pub fn angle_deg(&self, p: BodyPart) -> Option<f64> {
        let limb = match p.kind {
            PartKind::Torso => return Some(self.torso),
            PartKind::Head => return Some(self.head),
            PartKind::UpperArm => &self.upper_arm,
            PartKind::LowerArm => &self.lower_arm,
            PartKind::UpperLeg => &self.upper_leg,
            PartKind::LowerLeg => &self.lower_leg,
        };
        limb.get((p.side == Side::Right) as usize).copied()
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PoseDef {
    pub id: String,
    pub name: String,
    pub side_on: Stand,
    pub front_on: Stand,
}

impl PoseDef {
    pub fn stand(&self, cut: Cut) -> &Stand {
        match cut {
            Cut::SideOn => &self.side_on,
            Cut::FrontOn => &self.front_on,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RoleDef {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Working arms and legs it takes.
    pub arms: usize,
    pub legs: usize,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartName {
    pub kind: PartKind,
    pub name: String,
}

/// crew.ron, and bodies.ron with it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewDef {
    pub parts: Vec<PartName>,
    pub poses: Vec<PoseDef>,
    pub roles: Vec<RoleDef>,
    #[serde(skip)]
    pub bodies: Bodies,
}

/// A dummy as placed on the range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DummySpec {
    pub role: String,
    pub pose: String,
    /// What is seen of it.
    #[serde(default, skip_serializing_if = "Cut::is_default")]
    pub cut: Cut,
    /// The middle of the hips (x) and the lowest point of the pose (y), mm. It holds its pose
    /// there, on the ground or not, until it is hit.
    pub at: V2,
}

/// Where a part is: its frame's origin, mm, and its angle, rad.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub pos: V2,
    pub angle: f64,
}

impl Place {
    pub fn world(&self, p: V2) -> V2 {
        self.pos + self.turn(p)
    }
    pub fn turn(&self, v: V2) -> V2 {
        let (s, c) = self.angle.sin_cos();
        V2::new(c * v.x - s * v.y, s * v.x + c * v.y)
    }
    pub fn local(&self, w: V2) -> V2 {
        let (s, c) = self.angle.sin_cos();
        let v = w - self.pos;
        V2::new(c * v.x + s * v.y, -s * v.x + c * v.y)
    }
}

/// The joints a torso has, with its own place in the row first (it has none).
pub const JOINTS: usize = 6;

/// The cells of one part as they are before anything hits it.
#[derive(Clone, Default, PartialEq)]
pub struct PartCells {
    pub w: usize,
    pub h: usize,
    /// Its lower left corner in the part's frame, mm.
    pub lo: V2,
    pub cell_mm: f64,
    /// Row by row from the bottom: material (or `AIR`), how full it is, and the organ it is part
    /// of (its number in `Organ::ALL` plus one, or 0).
    pub mat: Vec<MatId>,
    pub cover: Vec<f32>,
    pub organ: Vec<u8>,
    /// How strong what was drawn there is on average, over the strength of its material: skin is
    /// thinner than a coarse cell, but holds as much there.
    pub(crate) tough: Vec<f32>,
    pub(crate) bone: Vec<bool>,
    /// Bone at joints: bit 0 for the part's own, then those of the parts that hang from it.
    pub(crate) joints: Vec<u8>,
    /// Which parts those are; the part itself first.
    pub(crate) hang: Vec<usize>,
    /// What there is of each, mm^2.
    pub(crate) joint_mm2: [f64; JOINTS],
    pub organ_mm2: [f64; ORGANS],
    /// All of its bone, and what of that does not hang together with the joint as it was drawn.
    pub(crate) bone_mm2: f64,
    pub(crate) apart_mm2: f64,
}

impl PartCells {
    pub fn center(&self, q: usize) -> V2 {
        let (i, j) = ((q % self.w) as f64, (q / self.w) as f64);
        self.lo + V2::new(i + 0.5, j + 0.5) * self.cell_mm
    }

    /// The cell at a point of the part's frame, solid or not.
    pub fn at(&self, p: V2) -> Option<usize> {
        let v = (p - self.lo) * (1.0 / self.cell_mm);
        let inside = v.x >= 0.0 && v.y >= 0.0 && v.x < self.w as f64 && v.y < self.h as f64;
        inside.then(|| v.y as usize * self.w + v.x as usize)
    }

    /// Area of cell `q` that is filled, mm^2.
    pub fn area(&self, q: usize) -> f64 {
        self.cover[q] as f64 * self.cell_mm * self.cell_mm
    }

    /// How much bone, mm^2, no longer hangs together with that at the part's own joint, if there is
    /// `left` of each cell. A cell holds nothing where a crack of `crack_mm` goes through: counted
    /// along the bone over as much to either side, as what a narrow channel takes from a coarse cell
    /// is never all of it.
    pub(crate) fn bone_apart(&self, left: impl Fn(usize) -> f32, crack_mm: f64) -> f64 {
        let reach = (crack_mm / self.cell_mm).round().max(1.0) as usize;
        let holds = |q: usize| {
            let (i, j) = (q % self.w, q / self.w);
            let rows = j.saturating_sub(reach)..(j + reach + 1).min(self.h);
            let near = rows.map(|j| j * self.w + i).filter(|&q| self.bone[q]);
            let gone: f64 = near.map(|q| 1.0 - left(q) as f64).sum();
            gone * self.cell_mm < crack_mm
        };
        let bones = || (0..self.bone.len()).filter(|&q| self.bone[q]);
        let mut open: Vec<bool> = self.bone.clone();
        bones().for_each(|q| open[q] = holds(q));
        let mut next: Vec<usize> = bones()
            .filter(|&q| open[q] && self.joints[q] & 1 != 0)
            .collect();
        next.iter().for_each(|&q| open[q] = false);
        while let Some(q) = next.pop() {
            let i = q % self.w;
            let beside = [
                (i > 0).then(|| q - 1),
                (i + 1 < self.w).then_some(q + 1),
                q.checked_sub(self.w),
                Some(q + self.w).filter(|&q| q < open.len()),
            ];
            for n in beside.into_iter().flatten() {
                if std::mem::take(&mut open[n]) {
                    next.push(n);
                }
            }
        }
        bones()
            .filter(|&q| open[q])
            .map(|q| left(q) as f64 * self.area(q))
            .sum()
    }
}

/// A body in cells of one size.
#[derive(Clone, Default, PartialEq)]
pub struct Anatomy {
    pub body: String,
    pub cell_mm: f64,
    pub parts: [Option<PartCells>; PARTS],
}

/// (It follows from the data and the cell size, so its name says it all.)
impl std::fmt::Debug for Anatomy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {} mm", self.body, self.cell_mm)
    }
}

/// The material that limbs hang by.
const BONE: &str = "bone";

impl Bodies {
    /// Look up what refers to something else. `material` gives the number of a material
    /// and how strong it is.
    pub(crate) fn link(
        &mut self,
        material: impl Fn(&str) -> Option<(MatId, f64)>,
    ) -> Result<(), String> {
        let bad = |what: String| Err(format!("bodies.ron: {what}"));
        for k in &mut self.legend {
            match material(&k.material) {
                Some(m) => (k.mat, k.yield_mpa) = m,
                None => return bad(format!("unknown material {}", k.material)),
            }
        }
        if !self.legend.iter().any(|k| k.material == BONE) {
            return bad(format!("nothing in the legend is {BONE}"));
        }
        for o in Organ::ALL {
            if self.organs.iter().filter(|d| d.organ == o).count() != 1 {
                return bad(format!("{o:?} has to be there once"));
            }
        }
        for d in &self.drawings {
            let wide = d.rows.first().map_or(0, |r| r.chars().count());
            if wide == 0 || d.rods.is_empty() {
                return bad(format!("{} is empty", d.id));
            }
            for row in &d.rows {
                if row.chars().count() != wide {
                    return bad(format!("{}: rows differ in length", d.id));
                }
                let known = |c: char| c == '.' || self.legend.iter().any(|k| k.ch == c);
                if let Some(c) = row.chars().find(|&c| !known(c)) {
                    return bad(format!("{}: '{c}' is not in the legend", d.id));
                }
            }
        }
        for b in &mut self.bodies {
            b.slots = [None; PARTS];
            let squash: Vec<(PartKind, f64)> = b.parts.iter().map(|p| (p.kind, p.squash)).collect();
            for (n, p) in b.parts.iter_mut().enumerate() {
                let at = format!("{}: {:?} {:?}", b.id, p.side, p.kind);
                let Some(d) = self.drawings.iter().find(|d| d.id == p.drawing) else {
                    return bad(format!("{at}: no drawing {}", p.drawing));
                };
                let part = p.part();
                if !BodyPart::ALL.contains(&part) {
                    return bad(format!("{at}: there is no such part"));
                }
                if b.slots[part.index()].replace(n).is_some() {
                    return bad(format!("{at} is there twice"));
                }
                let hangs = match p.kind {
                    PartKind::Torso => None,
                    PartKind::LowerArm => Some(PartKind::UpperArm),
                    PartKind::LowerLeg => Some(PartKind::UpperLeg),
                    _ => Some(PartKind::Torso),
                };
                if p.joint.as_ref().map(|j| j.parent) != hangs {
                    return bad(format!("{at} must hang from {hangs:?}"));
                }
                if p.mass_kg <= 0.0 || !(0.1..=1.0).contains(&p.squash) {
                    return bad(format!("{at}: mass and squash have to make sense"));
                }
                p.rods = d.rods.iter().map(|r| r.squashed(p.squash)).collect();
                if let Some(j) = &p.joint {
                    let on = squash.iter().find(|s| s.0 == j.parent);
                    p.hinge = V2::new(j.at.0, j.at.1 * on.map_or(1.0, |s| s.1));
                }
            }
            for (i, part) in BodyPart::ALL.into_iter().enumerate() {
                let on = b.parent(i);
                let needed = part.side == Side::Middle;
                if b.slots[i].is_none() && needed || on.is_some_and(|on| b.slots[on].is_none()) {
                    return bad(format!("{}: {part:?} has nothing to hang from", b.id));
                }
            }
        }
        Ok(())
    }

    pub fn fails_mm2(&self, o: Organ) -> f64 {
        let mut all = self.organs.iter();
        all.find(|d| d.organ == o).map_or(f64::MAX, |d| d.fails_mm2)
    }

    /// Body number `b` in cells of `cell_mm`.
    pub fn anatomy(&self, b: usize, cell_mm: f64) -> Anatomy {
        let body = &self.bodies[b];
        Anatomy {
            body: body.id.clone(),
            cell_mm,
            parts: std::array::from_fn(|i| Some(self.cells(body, i, body.part(i)?, cell_mm))),
        }
    }

    fn cells(&self, body: &BodyDef, i: usize, p: &PartDef, cell: f64) -> PartCells {
        /// Looks at the drawing per cell, each way.
        const LOOKS: usize = 3;
        let d = self.drawings.iter().find(|d| d.id == p.drawing);
        let d = d.expect("linked");
        let size = V2::new(d.size_mm.0, d.size_mm.1 * p.squash);
        // The key of each character of the drawing, plus one.
        let rows: Vec<Vec<u8>> = (d.rows.iter())
            .map(|r| {
                let key = |c: char| self.legend.iter().position(|k| k.ch == c);
                r.chars()
                    .map(|c| key(c).map_or(0, |n| n as u8 + 1))
                    .collect()
            })
            .collect();
        let (cols, lines) = (rows[0].len() as f64, rows.len() as f64);
        let drawn = |x: f64, y: f64| {
            if x >= size.x || y >= size.y {
                return 0;
            }
            let line = rows.len() - 1 - (y / size.y * lines) as usize;
            rows[line][(x / size.x * cols) as usize]
        };
        let hang: Vec<usize> = std::iter::once(i)
            .chain((0..PARTS).filter(|&c| body.parent(c) == Some(i)))
            .collect();
        let joint = |n: usize| match n {
            0 => p.joint.as_ref().map(|_| V2::ZERO),
            _ => body.part(hang[n]).map(|c| c.hinge),
        };
        let joints: Vec<Option<V2>> = (0..hang.len()).map(joint).collect();
        let (w, h) = ((size.x / cell).ceil(), (size.y / cell).ceil());
        let n = w as usize * h as usize;
        let mut out = PartCells {
            w: w as usize,
            h: h as usize,
            lo: V2::new(-d.joint_mm.0, -d.joint_mm.1 * p.squash),
            cell_mm: cell,
            mat: vec![AIR; n],
            cover: vec![0.0; n],
            organ: vec![0; n],
            tough: vec![1.0; n],
            bone: vec![false; n],
            joints: vec![0; n],
            hang,
            ..Default::default()
        };
        let bone = self
            .legend
            .iter()
            .find(|k| k.material == BONE)
            .map(|k| k.mat);
        let mut votes = vec![0u32; self.legend.len() + 1];
        for q in 0..n {
            votes.fill(0);
            let (x, y) = ((q % out.w) as f64, (q / out.w) as f64);
            for v in 0..LOOKS {
                for u in 0..LOOKS {
                    let at = |c: f64, n: usize| (c + (n as f64 + 0.5) / LOOKS as f64) * cell;
                    votes[drawn(at(x, u), at(y, v)) as usize] += 1;
                }
            }
            let some: u32 = votes[1..].iter().sum();
            if some == 0 {
                continue;
            }
            let most = (1..votes.len())
                .max_by_key(|&k| votes[k])
                .expect("not empty");
            let key = &self.legend[most - 1];
            out.mat[q] = key.mat;
            let strong = votes[1..].iter().zip(&self.legend);
            let strong: f64 = strong.map(|(&v, k)| v as f64 * k.yield_mpa).sum();
            out.tough[q] = (strong / some as f64 / key.yield_mpa) as f32;
            out.cover[q] = some as f32 / (LOOKS * LOOKS) as f32;
            let area = out.area(q);
            if let Some(o) = key.organ {
                let o = Organ::ALL.iter().position(|a| *a == o).expect("listed");
                out.organ[q] = o as u8 + 1;
                out.organ_mm2[o] += area;
            }
            if Some(key.mat) == bone {
                out.bone[q] = true;
                out.bone_mm2 += area;
                let at = out.center(q);
                for (n, j) in joints.iter().enumerate() {
                    if j.is_some_and(|j| (at - j).len() <= self.joint_reach_mm) {
                        out.joints[q] |= 1 << n;
                        out.joint_mm2[n] += area;
                    }
                }
            }
        }
        out.apart_mm2 = out.bone_apart(|_| 1.0, self.crack_mm);
        out
    }
}

impl CrewDef {
    pub fn pose(&self, id: &str) -> Option<&PoseDef> {
        self.poses.iter().find(|p| p.id == id)
    }

    pub fn role(&self, id: &str) -> Option<&RoleDef> {
        self.roles.iter().find(|r| r.id == id)
    }

    /// Which body a dummy has. (The first pose's, if it has no pose that there is.)
    pub fn body_index(&self, spec: &DummySpec) -> usize {
        let pose = self.pose(&spec.pose).unwrap_or(&self.poses[0]);
        let id = &pose.stand(spec.cut).body;
        let at = self.bodies.bodies.iter().position(|b| b.id == *id);
        at.expect("validated: every pose has its bodies")
    }

    pub fn body(&self, spec: &DummySpec) -> &BodyDef {
        &self.bodies.bodies[self.body_index(spec)]
    }

    /// Such as "left upper arm", or "upper arm" where there is only one.
    pub fn part_name(&self, spec: &DummySpec, p: BodyPart) -> String {
        let name = self.parts.iter().find(|n| n.kind == p.kind);
        let name = name.map_or(String::new(), |n| n.name.to_lowercase());
        match (p.side, spec.cut) {
            (Side::Left, Cut::FrontOn) => format!("left {name}"),
            (Side::Right, Cut::FrontOn) => format!("right {name}"),
            _ => name,
        }
    }

    /// Where each part of a dummy is while it holds its pose. (One it does not have is where the
    /// torso is.)
    pub fn posture(&self, spec: &DummySpec) -> [Place; PARTS] {
        let mut out = [Place::default(); PARTS];
        let Some(pose) = self.pose(&spec.pose) else {
            return out;
        };
        let (stand, body) = (pose.stand(spec.cut), self.body(spec));
        for (i, p) in body.parts() {
            out[i].angle = stand.angle_deg(p.part()).unwrap_or(0.0).to_radians();
            if let Some(on) = body.parent(i) {
                out[i].pos = out[on].world(p.hinge);
            }
        }
        for i in 0..PARTS {
            if body.part(i).is_none() {
                out[i] = out[TORSO];
            }
        }
        let low = body.bounds(&out).0.y;
        for p in &mut out {
            p.pos = p.pos + V2::new(spec.at.x, spec.at.y - low);
        }
        out
    }

    /// Box round a whole dummy.
    pub fn bounds(&self, spec: &DummySpec, places: &[Place; PARTS]) -> (V2, V2) {
        self.body(spec).bounds(places)
    }

    /// The point a dummy is picked up by: where it was placed, if it still holds its pose there,
    /// or else the lowest level of it, below its middle. Only the parts that are `on` count.
    pub fn foot(&self, spec: &DummySpec, places: &[Place; PARTS], on: &[bool; PARTS]) -> V2 {
        let posture = self.posture(spec);
        if (0..PARTS).all(|i| !on[i] || places[i] == posture[i]) {
            return spec.at;
        }
        // (What is off counts as being where the torso is.)
        let body = std::array::from_fn(|i| if on[i] { places[i] } else { places[TORSO] });
        let (lo, hi) = self.bounds(spec, &body);
        V2::new(0.5 * (lo.x + hi.x), lo.y)
    }

    /// The parts of a dummy once it is moved with its `foot` to `to`. What has come off stays
    /// where it is.
    pub fn moved(
        &self,
        spec: &DummySpec,
        places: &[Place; PARTS],
        on: &[bool; PARTS],
        to: V2,
    ) -> [Place; PARTS] {
        let by = to - self.foot(spec, places, on);
        let posture = self.posture(spec);
        let new = self.posture(&DummySpec {
            at: to,
            ..spec.clone()
        });
        std::array::from_fn(|i| {
            if !on[i] {
                places[i]
            } else if places[i] == posture[i] {
                new[i]
            } else {
                Place {
                    pos: places[i].pos + by,
                    ..places[i]
                }
            }
        })
    }

    /// In 3D: does a straight line through `from`, in the plane of the picture, meet a dummy that
    /// faces the gun? For every mm ahead (+x) it goes `up` and `out` of the picture by so much. (The
    /// sim does not need this: it is what its slice is measured against. What the line sees is the
    /// same dummy from the front.)
    pub fn on_the_line(&self, spec: &DummySpec, from: V2, up: f64, out: f64) -> bool {
        let front = DummySpec {
            cut: Cut::FrontOn,
            at: V2::new(0.0, spec.at.y),
            ..spec.clone()
        };
        let ahead = spec.at.x - from.x;
        let p = V2::new(ahead * out, from.y + ahead * up);
        let body = self.body(&front);
        body.part_at(&self.posture(&front), p).is_some()
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        for p in BodyPart::ALL {
            if self.parts.iter().filter(|d| d.kind == p.kind).count() != 1 {
                return Err(format!("crew.ron: {:?} needs one name", p.kind));
            }
        }
        if self.poses.is_empty() || self.roles.is_empty() {
            return Err("crew.ron: needs at least one pose and one role".into());
        }
        for pose in &self.poses {
            for s in [&pose.side_on, &pose.front_on] {
                let body = self.bodies.bodies.iter().find(|b| b.id == s.body);
                let body =
                    body.ok_or_else(|| format!("crew.ron: {}: no body {}", pose.id, s.body))?;
                if let Some((_, p)) = body.parts().find(|(_, p)| s.angle_deg(p.part()).is_none()) {
                    return Err(format!(
                        "crew.ron: {}: no angle for {:?}",
                        pose.id,
                        p.part()
                    ));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameData;

    const CUTS: [Cut; 2] = [Cut::SideOn, Cut::FrontOn];

    fn spec(pose: &str, cut: Cut) -> DummySpec {
        DummySpec {
            role: "none".into(),
            pose: pose.into(),
            cut,
            at: V2::new(500.0, 0.0),
        }
    }

    #[test]
    fn a_dummy_is_life_size() {
        let crew = GameData::embedded().crew;
        for cut in CUTS {
            let size = |pose: &str| {
                let spec = spec(pose, cut);
                let (lo, hi) = crew.bounds(&spec, &crew.posture(&spec));
                assert!(lo.y.abs() < 1e-9, "{pose} stands at {}", lo.y);
                hi - lo
            };
            let standing = size("standing").y;
            assert!((standing - 1800.0).abs() < 25.0, "{standing} mm tall");
            let seated = size("seated").y;
            assert!((1300.0..1480.0).contains(&seated), "{seated} mm seated");
            let reclined = size("reclined").y;
            assert!(reclined < seated - 200.0, "{reclined} mm reclined");
        }
        // Whoever is seen from the front weighs the same in every pose; from the side the other
        // arm and leg are missing.
        for b in &crew.bodies.bodies {
            let kg: f64 = b.parts().map(|(_, p)| p.mass_kg).sum();
            let other =
                |p: &PartDef| p.side == Side::Left && b.part(p.part().index() + 1).is_none();
            let other: f64 = (b.parts().filter(|(_, p)| other(p)))
                .map(|(_, p)| p.mass_kg)
                .sum();
            assert!((70.0..90.0).contains(&(kg + other)), "{}: {kg} kg", b.id);
        }
    }

    /// Only what lies in the cut exists.
    #[test]
    fn a_cut_shows_one_arm_from_the_side_and_two_from_the_front() {
        let crew = GameData::embedded().crew;
        for pose in &crew.poses {
            for (cut, parts) in [(Cut::SideOn, 6), (Cut::FrontOn, 10)] {
                let body = crew.body(&spec(&pose.id, cut));
                assert_eq!(body.parts().count(), parts, "{} {cut:?}", pose.id);
            }
        }
    }

    /// Every pose can be held by the joints as they are: nothing snaps back when it goes limp.
    #[test]
    fn poses_are_within_the_joints_limits() {
        let crew = GameData::embedded().crew;
        for pose in &crew.poses {
            for cut in CUTS {
                let (stand, body) = (pose.stand(cut), crew.body(&spec(&pose.id, cut)));
                for (i, p) in body.parts() {
                    let (Some(on), Some(j)) = (body.parent(i), &p.joint) else {
                        continue;
                    };
                    let angle = |p: BodyPart| stand.angle_deg(p).unwrap();
                    let a = angle(p.part()) - angle(BodyPart::ALL[on]);
                    let name = format!("{} {cut:?} {:?}", pose.id, p.part());
                    assert!(a >= j.min_deg && a <= j.max_deg, "{name}: {a}");
                }
            }
        }
    }

    #[test]
    fn parts_come_after_what_they_hang_from() {
        let crew = GameData::embedded().crew;
        for i in 0..PARTS {
            assert_eq!(BodyPart::ALL[i].index(), i);
            for b in &crew.bodies.bodies {
                assert!(b.parent(i).is_none_or(|on| on < i));
            }
        }
    }

    /// The cells show what was drawn, at any size: as much of everything as at the finest, and
    /// more of each organ and joint than it takes to destroy it.
    #[test]
    fn cells_hold_what_was_drawn() {
        let data = GameData::embedded();
        let bodies = &data.crew.bodies;
        for b in 0..bodies.bodies.len() {
            let fine = bodies.anatomy(b, 1.0);
            for cell_mm in [2.0, 4.0, 8.0] {
                let a = bodies.anatomy(b, cell_mm);
                for (i, p) in bodies.bodies[b].parts() {
                    let at = format!("{} {:?}, {cell_mm} mm", a.body, p.part());
                    let (c, f) = (
                        a.parts[i].as_ref().unwrap(),
                        fine.parts[i].as_ref().unwrap(),
                    );
                    let area = |c: &PartCells| (0..c.mat.len()).map(|q| c.area(q)).sum::<f64>();
                    let near = |x: f64, y: f64, by: f64| (x - y).abs() <= by * y;
                    assert!(near(area(c), area(f), 0.03), "{at}");
                    for (o, organ) in Organ::ALL.into_iter().enumerate() {
                        let (x, y) = (c.organ_mm2[o], f.organ_mm2[o]);
                        assert!(near(x, y, 0.35), "{at}: {organ:?} {x} of {y}");
                        assert!(
                            y == 0.0 || x > 2.0 * bodies.fails_mm2(organ),
                            "{at}: {organ:?}"
                        );
                    }
                    // Each limb has one bone that a shot can cut, or two side by side.
                    if !matches!(p.kind, PartKind::Torso | PartKind::Head) {
                        let held = 1.0 - c.apart_mm2 / c.bone_mm2;
                        assert!(held > 0.8, "{at}: {held} of the bone hangs together");
                    }
                    for n in (0..c.hang.len()).filter(|n| *n > 0 || p.joint.is_some()) {
                        let (x, y) = (c.joint_mm2[n], f.joint_mm2[n]);
                        assert!(y > 500.0 && near(x, y, 0.35), "{at}: joint {n} {x} of {y}");
                    }
                    // The outline the ragdoll lies on is that of the cells.
                    for q in (0..c.mat.len()).filter(|&q| c.mat[q] != AIR) {
                        let deep = p.depth(c.center(q));
                        let off = 0.75 * cell_mm + 5.0 + 60.0 * (1.0 - p.squash);
                        assert!(deep > -off, "{at}: a cell {deep} mm outside");
                    }
                }
            }
        }
    }
}
