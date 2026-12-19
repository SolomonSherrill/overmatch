//! The crew dummies as data: what they are made of, how they are posed, what their roles need.
//!
//! A dummy is a cross-section, like the tanks: each of its parts is a lattice of cells of skin,
//! flesh, bone and organs, made from a drawing (bodies.ron) at the cell size of the sim. There are
//! only the parts that lie in the cut: from the side one arm and one leg, from the front both.
//!
//! This module only describes; `dummy` keeps what has happened to each dummy, and `ragdoll`
//! moves the limp ones.

use crate::data::{AIR, MatId, MaterialDef};
use crate::geom::V2;
use crate::params::SLICE_MM;
use crate::tank::Facing;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PartKind {
    Torso,
    Head,
    UpperArm,
    LowerArm,
    UpperLeg,
    LowerLeg,
}

impl PartKind {
    /// Index of the head, the other part that is no limb.
    pub const HEAD: usize = 1;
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
    /// How high it looks of its full height: less than 1 if it is seen at a slant.
    #[serde(default = "whole")]
    pub squash: f64,
    #[serde(default)]
    pub joint: Option<JointDef>,
    /// What it covers, from the drawing: from the lowest row up how far each reaches to the left
    /// and to the right, mm; and the bottom of the lowest, and how high a row is.
    #[serde(skip)]
    rows: Vec<(f64, f64)>,
    #[serde(skip)]
    low: f64,
    #[serde(skip)]
    row_mm: f64,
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

    /// Is it drawn at `p` (in its frame)?
    pub fn covers(&self, p: V2) -> bool {
        let row = (p.y - self.low) / self.row_mm;
        let row = self.rows.get(row.max(0.0) as usize).filter(|_| row >= 0.0);
        row.is_some_and(|r| r.0 < p.x && p.x < r.1)
    }

    /// Box round it, in its frame.
    pub fn span(&self) -> (V2, V2) {
        let wide = self
            .rows
            .iter()
            .fold((0.0f64, 0.0f64), |w, r| (w.0.min(r.0), w.1.max(r.1)));
        let top = self.low + self.rows.len() as f64 * self.row_mm;
        (V2::new(wide.0, self.low), V2::new(wide.1, top))
    }

    /// Lower left and upper right corner of each of its rows, from the bottom up.
    pub(crate) fn row_boxes(&self) -> Vec<(V2, V2)> {
        let row = |(n, &(a, b)): (usize, &(f64, f64))| {
            let y = self.low + n as f64 * self.row_mm;
            (V2::new(a, y), V2::new(b, y + self.row_mm))
        };
        self.rows.iter().enumerate().map(row).collect()
    }

    /// Its outline, in its frame: up the right ends of its rows, then down their left ends.
    pub fn outline(&self) -> Vec<V2> {
        let boxes = self.row_boxes();
        let right = boxes
            .iter()
            .flat_map(|(lo, hi)| [V2::new(hi.x, lo.y), V2::new(hi.x, hi.y)]);
        let left = boxes
            .iter()
            .rev()
            .flat_map(|(lo, hi)| [V2::new(lo.x, hi.y), V2::new(lo.x, lo.y)]);
        right.chain(left).collect()
    }

    /// The corners of its rows.
    pub(crate) fn corners(&self) -> impl Iterator<Item = V2> {
        self.rows.iter().enumerate().flat_map(|(n, &(a, b))| {
            let y = self.low + n as f64 * self.row_mm;
            let top = y + self.row_mm;
            [
                V2::new(a, y),
                V2::new(b, y),
                V2::new(a, top),
                V2::new(b, top),
            ]
        })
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
            for q in p.corners().map(|c| places[i].world(c)) {
                lo = V2::new(lo.x.min(q.x), lo.y.min(q.y));
                hi = V2::new(hi.x.max(q.x), hi.y.max(q.y));
            }
        }
        (lo, hi)
    }

    /// The part at a point, if any.
    pub fn part_at(&self, places: &[Place; PARTS], w: V2) -> Option<usize> {
        let mut all = self.parts();
        all.find(|(i, p)| p.covers(places[*i].local(w)))
            .map(|x| x.0)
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
    #[serde(skip)]
    density: f64,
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

/// The cells of one part as they are before anything hits it.
#[derive(Clone, Default, PartialEq)]
pub struct PartCells {
    pub w: usize,
    pub h: usize,
    /// Its lower left corner in the part's frame, mm.
    pub lo: V2,
    pub cell_mm: f64,
    /// Row by row from the bottom: material (or `AIR`), and the organ it is part of (its number in
    /// `Organ::ALL` plus one, or 0). A cell is full or not there.
    pub mat: Vec<MatId>,
    /// Mass of each, kg.
    pub kg: Vec<f32>,
    pub organ: Vec<u8>,
    /// How strong what was drawn there is on average (other than skin), over the strength of its
    /// material.
    pub(crate) tough: Vec<f32>,
    /// Share of it that is skin. (In a coarse cell that is only its outer side.)
    pub(crate) skin: Vec<f32>,
    pub(crate) skin_mat: MatId,
    pub(crate) bone: Vec<bool>,
    /// Bone near the part's own joint.
    pub(crate) root: Vec<bool>,
    /// All of it, mm^2.
    pub(crate) area_mm2: f64,
    /// The cells that lie against the part it hangs from: a limb is held by those.
    pub seat: Vec<u32>,
    /// Radius of its round end, mm.
    ball_mm: f64,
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

    #[doc(hidden)]
    pub fn bone_for_tests(&self, q: usize) -> bool {
        self.bone[q]
    }

    /// Area of a cell, mm^2.
    pub fn cell_mm2(&self) -> f64 {
        self.cell_mm * self.cell_mm
    }

    /// Make the end at its joint round: as wide there as it is level with the joint.
    fn round_off(&mut self) {
        let solid: Vec<usize> = (0..self.mat.len())
            .filter(|&q| self.mat[q] != AIR)
            .collect();
        let axis = solid
            .iter()
            .fold(V2::ZERO, |sum, &q| sum + self.center(q))
            .norm();
        let level = solid
            .iter()
            .map(|&q| self.center(q))
            .filter(|p| p.dot(axis).abs() < self.cell_mm);
        let (lo, hi) = level.fold((0.0f64, 0.0f64), |(lo, hi), p| {
            let x = p.dot(axis.perp());
            (lo.min(x), hi.max(x))
        });
        let r = (-lo).min(hi) + 0.5 * self.cell_mm;
        self.ball_mm = r;
        for q in solid {
            let p = self.center(q);
            if p.dot(axis) < 0.0 && p.len() > r {
                self.clear(q);
            }
        }
        // (Seen at a slant a limb is shorter, but its end is as round: that takes room on top.)
        let more = ((r - self.lo.y) / self.cell_mm).ceil() as usize;
        if axis.y < 0.0 && more > self.h {
            self.h = more;
            let n = self.w * self.h;
            self.mat.resize(n, AIR);
            self.kg.resize(n, 0.0);
            self.organ.resize(n, 0);
            self.tough.resize(n, 1.0);
            self.skin.resize(n, 0.0);
            self.bone.resize(n, false);
            self.root.resize(n, false);
        }
        // (The steps of the drawing are filled up with what is next to them, toward the middle.)
        for q in 0..self.mat.len() {
            let p = self.center(q);
            if self.mat[q] != AIR || p.len() > r {
                continue;
            }
            let inward = (1..20).filter_map(|n| self.at(p * (1.0 - 0.05 * n as f64)));
            let from = inward
                .into_iter()
                .find(|&x| self.mat[x] != AIR && self.organ[x] == 0);
            if let Some(x) = from {
                (self.mat[q], self.kg[q]) = (self.mat[x], self.kg[x]);
                self.tough[q] = self.tough[x];
                self.skin[q] = self.skin[x];
            }
        }
    }

    /// Take away what is in the way of part `c`, hinged at `hinge`, wherever it turns between
    /// the two angles `turn`, with a little play.
    fn make_room(&mut self, c: &PartCells, hinge: V2, turn: [f64; 2]) {
        use std::f64::consts::{PI, TAU};
        // (Two cells that turn against each other touch at most at their corners this far apart.)
        let play = PLAY * self.cell_mm;
        let wrap = |a: f64| a - TAU * ((a + PI) / TAU).floor();
        let solid = || (0..c.mat.len()).filter(|&q| c.mat[q] != AIR);
        let middle = solid().fold(V2::ZERO, |sum, q| sum + c.center(q));
        // Round the hinge, ring by ring: between which angles off its middle there is any of it.
        let ring = 0.5 * self.cell_mm;
        let mut rings: Vec<Option<(f64, f64)>> = Vec::new();
        for p in solid().map(|q| c.center(q)) {
            let (r, at) = (p.len(), wrap(p.angle() - middle.angle()));
            let last = ((r + play) / ring) as usize;
            if rings.len() <= last {
                rings.resize(last + 1, None);
            }
            for (n, seen) in rings.iter_mut().enumerate().take(last + 1) {
                let round = (n as f64 + 0.5) * ring;
                let off = (r - round).abs();
                if off >= play {
                    continue;
                }
                let half = ((play * play - off * off).sqrt() / round).min(PI);
                let (a, b) = seen.unwrap_or((f64::MAX, f64::MIN));
                *seen = Some((a.min(at - half), b.max(at + half)));
            }
        }
        for q in 0..self.mat.len() {
            let p = self.center(q) - hinge;
            let Some(Some((a, b))) = rings.get((p.len() / ring) as usize) else {
                continue;
            };
            let (from, to) = (a + turn[0], b + turn[1]);
            let at = wrap(p.angle() - middle.angle() - 0.5 * (from + to));
            if at.abs() <= 0.5 * (to - from) {
                self.clear(q);
            }
        }
    }

    fn clear(&mut self, q: usize) {
        (self.mat[q], self.kg[q], self.organ[q]) = (AIR, 0.0, 0);
        (self.bone[q], self.root[q]) = (false, false);
    }

    /// Keep only the largest piece of what hangs together: making room can leave scraps.
    fn drop_scraps(&mut self) {
        let mut seen = vec![false; self.mat.len()];
        let mut pieces: Vec<Vec<usize>> = Vec::new();
        for start in 0..self.mat.len() {
            if self.mat[start] == AIR || seen[start] {
                continue;
            }
            seen[start] = true;
            let mut piece = vec![start];
            let mut next = 0;
            while let Some(&q) = piece.get(next) {
                next += 1;
                let i = q % self.w;
                let beside = [
                    (i > 0).then(|| q - 1),
                    (i + 1 < self.w).then_some(q + 1),
                    q.checked_sub(self.w),
                    Some(q + self.w).filter(|&n| n < self.mat.len()),
                ];
                for n in beside.into_iter().flatten() {
                    if self.mat[n] != AIR && !std::mem::replace(&mut seen[n], true) {
                        piece.push(n);
                    }
                }
            }
            pieces.push(piece);
        }
        pieces.sort_by_key(|p| std::cmp::Reverse(p.len()));
        for q in pieces.into_iter().skip(1).flatten() {
            self.clear(q);
        }
    }

    /// The cells by which a part that hangs at `place` (in this one's frame) is joined to it: how
    /// many of its `seat` have one of this part's right beside them, going by which cells are
    /// still `there` in the two.
    pub fn ties(
        &self,
        there: impl Fn(usize) -> bool,
        (c, place): (&PartCells, Place),
        there_c: impl Fn(usize) -> bool,
    ) -> usize {
        let reach = TIE * self.cell_mm;
        let n = TIE.ceil() as i32;
        let joined = |&&q: &&u32| {
            let q = q as usize;
            let p = place.world(c.center(q));
            there_c(q)
                && (-n..=n).any(|j| {
                    (-n..=n).any(|i| {
                        let near = p + V2::new(i as f64, j as f64) * self.cell_mm;
                        let x = self.at(near).filter(|&x| self.mat[x] != AIR && there(x));
                        x.is_some_and(|x| (self.center(x) - p).len() <= reach)
                    })
                })
        };
        c.seat.iter().filter(joined).count()
    }

    /// Find the cells of `c` that lie against this part anywhere between the two angles.
    fn seat(&self, c: &PartCells, hinge: V2, turn: [f64; 2]) -> Vec<u32> {
        const LOOKS: usize = 9;
        let solid = |q: usize| c.mat[q] != AIR;
        let edge = |q: &usize| {
            let (i, j) = (q % c.w, q / c.w);
            let inner = i > 0 && j > 0 && i + 1 < c.w && j + 1 < c.h;
            solid(*q) && !(inner && [q - 1, q + 1, q - c.w, q + c.w].into_iter().all(solid))
        };
        // (Only the ball at its end holds it, not what else of it may hang close by.)
        let ball = |q: &usize| c.center(*q).len() <= c.ball_mm + c.cell_mm;
        let edges: Vec<usize> = (0..c.mat.len()).filter(edge).filter(ball).collect();
        let mut meets = vec![false; c.mat.len()];
        for n in 0..LOOKS {
            let angle = turn[0] + (turn[1] - turn[0]) * n as f64 / (LOOKS - 1) as f64;
            let place = Place { pos: hinge, angle };
            for &q in &edges {
                if !meets[q] {
                    let one = PartCells {
                        seat: vec![q as u32],
                        ..c.frame_only()
                    };
                    meets[q] = self.ties(|_| true, (&one, place), |_| true) > 0;
                }
            }
        }
        edges
            .into_iter()
            .filter(|&q| meets[q])
            .map(|q| q as u32)
            .collect()
    }

    /// The same lattice with nothing in it.
    fn frame_only(&self) -> PartCells {
        PartCells {
            w: self.w,
            h: self.h,
            lo: self.lo,
            cell_mm: self.cell_mm,
            ..Default::default()
        }
    }

    /// Add up what there is of everything.
    fn count(&mut self, crack_mm: f64) {
        for q in (0..self.mat.len()).filter(|&q| self.mat[q] != AIR) {
            let area = self.cell_mm2();
            self.area_mm2 += area;
            if self.organ[q] > 0 {
                self.organ_mm2[self.organ[q] as usize - 1] += area;
            }
            if self.bone[q] {
                self.bone_mm2 += area;
            }
        }
        self.apart_mm2 = self.bone_apart(|_| 1.0, crack_mm);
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
        let mut next: Vec<usize> = bones().filter(|&q| open[q] && self.root[q]).collect();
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
            .map(|q| left(q) as f64 * self.cell_mm2())
            .sum()
    }
}

/// (It follows from the data and the cell size, so that says it all.)
impl std::fmt::Debug for PartCells {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} by {} of {} mm, {} mm2",
            self.w, self.h, self.cell_mm, self.area_mm2
        )
    }
}

/// A body in cells of one size.
#[derive(Clone, Default, PartialEq)]
pub struct Anatomy {
    pub body: String,
    pub cell_mm: f64,
    pub parts: [Option<Arc<PartCells>>; PARTS],
}

/// (It follows from the data and the cell size, so its name says it all.)
impl std::fmt::Debug for Anatomy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} at {} mm", self.body, self.cell_mm)
    }
}

/// Play of a joint, in cells.
const PLAY: f64 = 1.2;

/// Cells of two parts hold together no farther apart than this, in cells: across the play, but not
/// across a row of destroyed ones.
const TIE: f64 = 2.3;

/// The material that limbs hang by.
const BONE: &str = "bone";
/// What covers it all.
const SKIN: &str = "skin";

impl Bodies {
    /// Look up what refers to something else. `material` gives a material and its number.
    pub(crate) fn link<'a>(
        &mut self,
        material: impl Fn(&str) -> Option<(MatId, &'a MaterialDef)>,
    ) -> Result<(), String> {
        let bad = |what: String| Err(format!("bodies.ron: {what}"));
        for k in &mut self.legend {
            match material(&k.material) {
                Some((n, m)) => {
                    k.mat = n;
                    (k.yield_mpa, k.density) = (m.yield_mpa as f64, m.density as f64);
                }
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
            if wide == 0 {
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
                if !(0.1..=1.0).contains(&p.squash) {
                    return bad(format!("{at}: squash has to make sense"));
                }
                let chars = d.rows[0].chars().count() as f64;
                let wide = d.size_mm.0 / chars;
                p.row_mm = d.size_mm.1 * p.squash / d.rows.len() as f64;
                p.low = -d.joint_mm.1 * p.squash;
                let reach = |row: &String| {
                    let full = |c: char| c != '.';
                    let first = row.chars().position(full);
                    let past = row.chars().rev().position(full).map(|n| chars - n as f64);
                    let x = |n: f64| n * wide - d.joint_mm.0;
                    first
                        .zip(past)
                        .map_or((0.0, 0.0), |(a, b)| (x(a as f64), x(b)))
                };
                p.rows = d.rows.iter().rev().map(reach).collect();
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
        let mut parts: [Option<PartCells>; PARTS] =
            std::array::from_fn(|i| Some(self.cells(body.part(i)?, cell_mm)));
        // Every joint is a ball in a socket: what hangs from a part turns in room of its own.
        for c in parts.iter_mut().skip(1).flatten() {
            c.round_off();
        }
        for i in 0..PARTS {
            if let (Some(on), Some(p)) = (body.parent(i), body.part(i))
                && let (Some(c), Some(j)) = (parts[i].clone(), &p.joint)
                && let Some(socket) = &mut parts[on]
            {
                socket.make_room(&c, p.hinge, [j.min_deg, j.max_deg].map(f64::to_radians));
            }
        }
        for c in parts.iter_mut().flatten() {
            c.drop_scraps();
            c.count(self.crack_mm);
        }
        for i in 0..PARTS {
            if let (Some(on), Some(p)) = (body.parent(i), body.part(i))
                && let (Some(c), Some(socket), Some(j)) = (&parts[i], &parts[on], &p.joint)
            {
                let turn = [j.min_deg, j.max_deg].map(f64::to_radians);
                let seat = socket.seat(c, p.hinge, turn);
                parts[i].as_mut().expect("it is there").seat = seat;
            }
        }
        Anatomy {
            body: body.id.clone(),
            cell_mm,
            parts: parts.map(|c| c.map(Arc::new)),
        }
    }

    fn cells(&self, p: &PartDef, cell: f64) -> PartCells {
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
        // (A limb's joint is between two columns, so that left and right come out the same.)
        let aside = match p.side {
            Side::Middle => 0.0,
            _ => (d.joint_mm.0 / cell).ceil() * cell - d.joint_mm.0,
        };
        let drawn = |x: f64, y: f64| {
            let x = x - aside;
            if x < 0.0 || x >= size.x || y >= size.y {
                return 0;
            }
            let line = rows.len() - 1 - (y / size.y * lines) as usize;
            rows[line][(x / size.x * cols) as usize]
        };
        let (w, h) = (((aside + size.x) / cell).ceil(), (size.y / cell).ceil());
        let n = w as usize * h as usize;
        let mut out = PartCells {
            w: w as usize,
            h: h as usize,
            lo: V2::new(-d.joint_mm.0 - aside, -d.joint_mm.1 * p.squash),
            cell_mm: cell,
            mat: vec![AIR; n],
            kg: vec![0.0; n],
            organ: vec![0; n],
            tough: vec![1.0; n],
            skin: vec![0.0; n],
            skin_mat: self
                .legend
                .iter()
                .find(|k| k.material == SKIN)
                .map_or(AIR, |k| k.mat),
            bone: vec![false; n],
            root: vec![false; n],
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
            // (A cell is there or not: in steel what is left over at the edges counts, here it does
            // not.)
            if 2 * some < (LOOKS * LOOKS) as u32 {
                continue;
            }
            let most = (1..votes.len())
                .max_by_key(|&k| votes[k])
                .expect("not empty");
            let key = &self.legend[most - 1];
            out.mat[q] = key.mat;
            let votes = || votes[1..].iter().zip(&self.legend);
            let skin: u32 = votes().filter(|v| v.1.material == SKIN).map(|v| v.0).sum();
            out.skin[q] = skin as f32 / some as f32;
            if some > skin {
                let inner = votes().filter(|v| v.1.material != SKIN);
                let strong: f64 = inner.map(|(&v, k)| v as f64 * k.yield_mpa).sum();
                out.tough[q] = (strong / (some - skin) as f64 / key.yield_mpa) as f32;
            }
            out.kg[q] = (key.density * out.cell_mm2() * SLICE_MM * 1e-9) as f32;
            if let Some(o) = key.organ {
                let o = Organ::ALL.iter().position(|a| *a == o).expect("listed");
                out.organ[q] = o as u8 + 1;
            }
            if Some(key.mat) == bone {
                out.bone[q] = true;
                out.root[q] = p.joint.is_some() && out.center(q).len() <= self.joint_reach_mm;
            }
        }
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

    /// The outline of each of its parts while it holds its pose, in the world.
    pub fn silhouette(&self, spec: &DummySpec) -> Vec<Vec<V2>> {
        let (places, body) = (self.posture(spec), self.body(spec));
        let each = body.parts().map(|(i, p)| {
            let out = p.outline().into_iter();
            out.map(|q| places[i].world(q)).collect::<Vec<_>>()
        });
        each.filter(|o| o.len() >= 3).collect()
    }

    /// Box round a whole dummy.
    pub fn bounds(&self, spec: &DummySpec, places: &[Place; PARTS]) -> (V2, V2) {
        self.body(spec).bounds(places)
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

    /// No limb shares space with the torso or another limb, in any pose, at any cell size.
    #[test]
    fn no_part_overlaps_another_in_any_pose() {
        /// Points looked at per cell, each way, and the share of a cell that may be shared.
        const LOOKS: usize = 5;
        const MOST: f64 = 0.4;
        let crew = GameData::embedded().crew;
        for cell in [2.0, 4.0] {
            for pose in &crew.poses {
                for cut in CUTS {
                    let spec = spec(&pose.id, cut);
                    let a = crew.bodies.anatomy(crew.body_index(&spec), cell);
                    let places = crew.posture(&spec);
                    for i in 0..PARTS {
                        let Some(c) = &a.parts[i] else { continue };
                        for q in (0..c.mat.len()).filter(|&q| c.mat[q] != AIR) {
                            for o in (0..PARTS).filter(|&o| o != i) {
                                let Some(other) = &a.parts[o] else { continue };
                                let inside = |n: &usize| {
                                    let at = |n: usize| (n as f64 + 0.5) / LOOKS as f64 - 0.5;
                                    let off = V2::new(at(n % LOOKS), at(n / LOOKS)) * cell;
                                    let w = places[i].world(c.center(q) + off);
                                    let x = other.at(places[o].local(w));
                                    x.is_some_and(|x| other.mat[x] != AIR)
                                };
                                let n = (0..LOOKS * LOOKS).filter(inside).count();
                                let share = n as f64 / (LOOKS * LOOKS) as f64;
                                let name = format!("{} {cut:?} at {cell} mm", pose.id);
                                assert!(share <= MOST, "{name}: {i} and {o} share {share}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// ...nor does a limb get into what it hangs from however far it turns.
    #[test]
    fn no_limb_turns_into_what_it_hangs_from() {
        const LOOKS: usize = 5;
        let bodies = GameData::embedded().crew.bodies;
        let mut bad = Vec::new();
        for (b, cell) in (0..bodies.bodies.len()).flat_map(|b| [2.0, 4.0].map(|c| (b, c))) {
            let a = bodies.anatomy(b, cell);
            for (i, p) in bodies.bodies[b].parts() {
                let Some(j) = &p.joint else { continue };
                let (c, on) = (
                    a.parts[i].as_ref().unwrap(),
                    bodies.bodies[b].parent(i).unwrap(),
                );
                let other = a.parts[on].as_ref().unwrap();
                let mut worst = (0.0f64, 0.0, 0);
                for n in 0..=20 {
                    let angle = j.min_deg + (j.max_deg - j.min_deg) * n as f64 / 20.0;
                    let place = Place {
                        pos: p.hinge,
                        angle: angle.to_radians(),
                    };
                    let mut cells = 0;
                    for q in (0..c.mat.len()).filter(|&q| c.mat[q] != AIR) {
                        let inside = |n: &usize| {
                            let at = |n: usize| (n as f64 + 0.5) / LOOKS as f64 - 0.5;
                            let off = V2::new(at(n % LOOKS), at(n / LOOKS)) * cell;
                            let x = other.at(place.world(c.center(q) + off));
                            x.is_some_and(|x| other.mat[x] != AIR)
                        };
                        let n = (0..LOOKS * LOOKS).filter(inside).count();
                        let share = n as f64 / (LOOKS * LOOKS) as f64;
                        cells += (share > 0.4) as usize;
                        if share > worst.0 {
                            worst = (share, angle, cells);
                        }
                        worst.2 = worst.2.max(cells);
                    }
                }
                if worst.0 > 0.4 {
                    bad.push(format!("{} {:?} at {cell} mm: {worst:?}", a.body, p.part()));
                }
            }
        }
        assert!(bad.is_empty(), "{bad:#?}");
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
        let mut short = false;
        let data = GameData::embedded();
        let bodies = &data.crew.bodies;
        for b in 0..bodies.bodies.len() {
            let fine = bodies.anatomy(b, 1.0);
            for cell_mm in [2.0, 4.0] {
                let a = bodies.anatomy(b, cell_mm);
                for (i, p) in bodies.bodies[b].parts() {
                    let at = format!("{} {:?}, {cell_mm} mm", a.body, p.part());
                    let (c, f) = (
                        a.parts[i].as_ref().unwrap(),
                        fine.parts[i].as_ref().unwrap(),
                    );
                    let area = |c: &PartCells| c.area_mm2;
                    let near = |x: f64, y: f64, by: f64| (x - y).abs() <= by * y;
                    // (The play of the joints is wider in coarse cells.)
                    let hung = (0..PARTS).filter(|&o| bodies.bodies[b].parent(o) == Some(i));
                    let hung = hung.filter_map(|o| a.parts[o].as_ref());
                    let play: f64 = hung
                        .map(|o| o.seat.len() as f64 * cell_mm * PLAY * cell_mm)
                        .sum();
                    let (x, y) = (area(c), area(f));
                    assert!((x - y).abs() <= 0.03 * y + play, "{at}: {x} of {y} mm2");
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
                    // It is joined to what it hangs from at every angle, by a good piece.
                    if let (Some(on), Some(j)) = (bodies.bodies[b].parent(i), &p.joint) {
                        let socket = a.parts[on].as_ref().unwrap();
                        let mut least = f64::MAX;
                        for n in 0..=20 {
                            let deg = j.min_deg + (j.max_deg - j.min_deg) * n as f64 / 20.0;
                            let place = Place {
                                pos: p.hinge,
                                angle: deg.to_radians(),
                            };
                            let ties = socket.ties(|_| true, (c, place), |_| true);
                            least = least.min(ties as f64 * cell_mm);
                        }
                        println!("{at}: joined along {least:.0} mm at least");
                        short |= least < 24.0;
                    }
                }
            }
        }
        assert!(!short, "a joint has too little to hold by");
    }
}
