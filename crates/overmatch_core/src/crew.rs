//! The crew dummy as data: what it is made of, how it is posed, what its role needs.
//!
//! This module only describes; `dummy` keeps what has happened to each dummy, and `ragdoll`
//! moves the limp ones.

use crate::geom::V2;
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
    /// Toward the viewer.
    Left,
    Right,
}

/// One of the ten parts of a body.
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

    /// Such as "left upper arm".
    pub fn name(self, def: &CrewDef) -> String {
        let name = def.part(self).name.to_lowercase();
        match self.side {
            Side::Middle => name,
            Side::Left => format!("left {name}"),
            Side::Right => format!("right {name}"),
        }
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
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layers<T> {
    pub skin: T,
    pub flesh: T,
    pub bone: T,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Skin,
    Flesh,
    Bone,
}

impl<T> Layers<T> {
    pub fn get(&self, l: Layer) -> &T {
        match l {
            Layer::Skin => &self.skin,
            Layer::Flesh => &self.flesh,
            Layer::Bone => &self.bone,
        }
    }
    pub fn get_mut(&mut self, l: Layer) -> &mut T {
        match l {
            Layer::Skin => &mut self.skin,
            Layer::Flesh => &mut self.flesh,
            Layer::Bone => &mut self.bone,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tissue {
    pub strength_mpa: f64,
    pub density: f64,
}

/// Drag coefficients in tissue: of a tumbling fragment, and of a shell or chunk, which parts it
/// with a smoother front.
pub const DRAG_FRAGMENT: f64 = 1.2;
pub const DRAG_BODY: f64 = 0.4;

impl Tissue {
    /// Pressure on something moving through it at `v` m/s, Pa.
    pub fn pressure(&self, v: f64, drag: f64) -> f64 {
        self.strength_mpa * 1e6 + 0.5 * drag * self.density * v * v
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointDef {
    pub parent: PartKind,
    /// Where it is in the parent's frame, mm.
    pub at: (f64, f64),
    /// How far the part turns against its parent, degrees.
    pub min_deg: f64,
    pub max_deg: f64,
    /// Damage that tears it apart, J.
    pub hp_j: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PartDef {
    pub kind: PartKind,
    pub name: String,
    pub description: String,
    pub mass_kg: f64,
    pub depth_mm: f64,
    pub offset_mm: f64,
    pub shape: Vec<Rod>,
    pub skin_mm: f64,
    pub bone_mm: (f64, f64),
    pub bone_share: f64,
    pub hp_j: Layers<f64>,
    pub joint: Option<JointDef>,
}

impl PartDef {
    /// How deep `p` (in the part's frame) is under the surface, mm; negative outside.
    pub fn depth(&self, p: V2) -> f64 {
        let each = self.shape.iter().map(|r| r.depth(p));
        each.fold(f64::MIN, f64::max)
    }

    /// Extent in its own frame.
    pub fn bbox(&self) -> (V2, V2) {
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for rod in &self.shape {
            let (a, b) = rod.ends();
            for (p, r) in [(a, rod.2), (b, rod.3)] {
                lo = V2::new(lo.x.min(p.x - r), lo.y.min(p.y - r));
                hi = V2::new(hi.x.max(p.x + r), hi.y.max(p.y + r));
            }
        }
        (lo, hi)
    }

    /// The tissue at depth `t` mm. `bone` (0 to 1) says whether what is passing is in line
    /// with the bone.
    pub fn layer(&self, t: f64, bone: f64) -> Layer {
        if t < self.skin_mm {
            Layer::Skin
        } else if t >= self.bone_mm.0 && t <= self.bone_mm.1 && bone < self.bone_share {
            Layer::Bone
        } else {
            Layer::Flesh
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PoseDef {
    pub id: String,
    pub name: String,
    pub torso: f64,
    pub head: f64,
    /// Left and right.
    pub upper_arm: (f64, f64),
    pub lower_arm: (f64, f64),
    pub upper_leg: (f64, f64),
    pub lower_leg: (f64, f64),
}

impl PoseDef {
    pub fn angle_deg(&self, p: BodyPart) -> f64 {
        let pair = match p.kind {
            PartKind::Torso => (self.torso, self.torso),
            PartKind::Head => (self.head, self.head),
            PartKind::UpperArm => self.upper_arm,
            PartKind::LowerArm => self.lower_arm,
            PartKind::UpperLeg => self.upper_leg,
            PartKind::LowerLeg => self.lower_leg,
        };
        if p.side == Side::Right {
            pair.1
        } else {
            pair.0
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

/// crew.ron.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrewDef {
    pub tissue: Layers<Tissue>,
    pub joint_reach_mm: f64,
    pub parts: Vec<PartDef>,
    pub poses: Vec<PoseDef>,
    pub roles: Vec<RoleDef>,
}

/// A dummy as placed on the range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DummySpec {
    pub role: String,
    pub pose: String,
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

impl CrewDef {
    pub fn part(&self, p: BodyPart) -> &PartDef {
        let mut all = self.parts.iter();
        all.find(|d| d.kind == p.kind)
            .expect("validated: every kind is there")
    }

    /// The part that part `i` hangs from.
    pub fn parent(&self, i: usize) -> Option<usize> {
        let p = BodyPart::ALL[i];
        self.part(p).joint.as_ref().map(|j| p.on(j.parent))
    }

    pub fn pose(&self, id: &str) -> Option<&PoseDef> {
        self.poses.iter().find(|p| p.id == id)
    }

    pub fn role(&self, id: &str) -> Option<&RoleDef> {
        self.roles.iter().find(|r| r.id == id)
    }

    /// Where each part of a dummy is while it holds its pose.
    pub fn posture(&self, spec: &DummySpec) -> [Place; PARTS] {
        let mut out = [Place::default(); PARTS];
        let Some(pose) = self.pose(&spec.pose) else {
            return out;
        };
        for (i, part) in BodyPart::ALL.into_iter().enumerate() {
            out[i].angle = pose.angle_deg(part).to_radians();
            if let (Some(j), Some(on)) = (&self.part(part).joint, self.parent(i)) {
                out[i].pos = out[on].world(V2::new(j.at.0, j.at.1));
            }
        }
        let low = self.bounds(&out).0.y;
        for p in &mut out {
            p.pos = p.pos + V2::new(spec.at.x, spec.at.y - low);
        }
        out
    }

    /// Box round a whole body.
    pub fn bounds(&self, places: &[Place; PARTS]) -> (V2, V2) {
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for (p, place) in BodyPart::ALL.into_iter().zip(places) {
            for rod in &self.part(p).shape {
                let (a, b) = rod.ends();
                for (q, r) in [(place.world(a), rod.2), (place.world(b), rod.3)] {
                    lo = V2::new(lo.x.min(q.x - r), lo.y.min(q.y - r));
                    hi = V2::new(hi.x.max(q.x + r), hi.y.max(q.y + r));
                }
            }
        }
        (lo, hi)
    }

    /// Which parts are still connected to the torso, going by which are still on their joints.
    pub fn connected(&self, attached: &[bool; PARTS]) -> [bool; PARTS] {
        fn on(def: &CrewDef, attached: &[bool; PARTS], i: usize) -> bool {
            attached[i] && def.parent(i).is_none_or(|p| on(def, attached, p))
        }
        std::array::from_fn(|i| on(self, attached, i))
    }

    /// The point a dummy is picked up by: where it was placed, if it still holds its pose there,
    /// or else the lowest level of it, below its middle. Only the parts that are `on` count.
    pub fn foot(&self, spec: &DummySpec, places: &[Place; PARTS], on: &[bool; PARTS]) -> V2 {
        let posture = self.posture(spec);
        if (0..PARTS).all(|i| !on[i] || places[i] == posture[i]) {
            return spec.at;
        }
        // (What is off counts as being where the torso is.)
        let torso = BodyPart {
            kind: PartKind::Torso,
            side: Side::Middle,
        };
        let torso = places[torso.index()];
        let body = std::array::from_fn(|i| if on[i] { places[i] } else { torso });
        let (lo, hi) = self.bounds(&body);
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

    /// The part at a point, if any (the one it is deepest in).
    pub fn part_at(&self, places: &[Place; PARTS], w: V2) -> Option<usize> {
        let depth = |i: usize| self.part(BodyPart::ALL[i]).depth(places[i].local(w));
        (0..PARTS)
            .filter(|&i| depth(i) > 0.0)
            .max_by(|&a, &b| depth(a).total_cmp(&depth(b)))
    }

    pub fn validate(&self) -> Result<(), String> {
        for p in BodyPart::ALL {
            let mut of_kind = self.parts.iter().filter(|d| d.kind == p.kind);
            let d = of_kind
                .next()
                .ok_or_else(|| format!("crew.ron: no {:?}", p.kind))?;
            if of_kind.next().is_some() {
                return Err(format!("crew.ron: {:?} is there twice", p.kind));
            }
            let hangs = match p.kind {
                PartKind::Torso => None,
                PartKind::LowerArm => Some(PartKind::UpperArm),
                PartKind::LowerLeg => Some(PartKind::UpperLeg),
                _ => Some(PartKind::Torso),
            };
            if d.joint.as_ref().map(|j| j.parent) != hangs {
                return Err(format!("crew.ron: {:?} must hang from {hangs:?}", p.kind));
            }
            if d.shape.is_empty() || d.mass_kg <= 0.0 {
                return Err(format!("crew.ron: {:?} needs a shape and a mass", p.kind));
            }
        }
        if self.poses.is_empty() || self.roles.is_empty() {
            return Err("crew.ron: needs at least one pose and one role".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GameData;

    #[test]
    fn a_dummy_is_life_size() {
        let crew = GameData::embedded().crew;
        let at = V2::new(500.0, 0.0);
        let size = |pose: &str| {
            let spec = DummySpec {
                role: "none".into(),
                pose: pose.into(),
                at,
            };
            let (lo, hi) = crew.bounds(&crew.posture(&spec));
            assert!(lo.y.abs() < 1e-9, "{pose} stands at {}", lo.y);
            hi - lo
        };
        let standing = size("standing").y;
        assert!((standing - 1800.0).abs() < 25.0, "{standing} mm tall");
        let seated = size("seated").y;
        assert!((1300.0..1480.0).contains(&seated), "{seated} mm seated");
        let kg: f64 = BodyPart::ALL.iter().map(|&p| crew.part(p).mass_kg).sum();
        assert!((70.0..90.0).contains(&kg), "{kg} kg");
    }

    /// Every pose can be held by the joints as they are: nothing snaps back when it goes limp.
    #[test]
    fn poses_are_within_the_joints_limits() {
        let crew = GameData::embedded().crew;
        for pose in &crew.poses {
            for (i, p) in BodyPart::ALL.into_iter().enumerate() {
                let Some(on) = crew.parent(i) else { continue };
                let j = crew.part(p).joint.as_ref().unwrap();
                let a = pose.angle_deg(p) - pose.angle_deg(BodyPart::ALL[on]);
                assert!(a >= j.min_deg && a <= j.max_deg, "{} {p:?}: {a}", pose.id);
            }
        }
    }

    #[test]
    fn parts_come_after_what_they_hang_from() {
        let crew = GameData::embedded().crew;
        for i in 0..PARTS {
            assert!(crew.parent(i).is_none_or(|on| on < i));
            assert_eq!(BodyPart::ALL[i].index(), i);
        }
    }
}
