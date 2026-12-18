//! Test-range setup: bare plates described as vector shapes.

use crate::crew::{Cut, DummySpec};
use crate::geom::{Depth, Shape, V2};
use crate::params::Resolution;
use crate::tank::TankSpec;
use crate::terrain::Terrain;
use serde::{Deserialize, Serialize};

/// A rectangular plate. Angle is measured from vertical; positive leans the top away
/// from the shooter (who is on the left, firing toward +x).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlateSpec {
    pub material: String,
    pub thickness_mm: f64,
    /// Length of the plate face, mm.
    pub height_mm: f64,
    pub angle_deg: f64,
    /// Plate centre in window coordinates (mm, y up from the ground).
    pub center: V2,
}

/// Limits of plate edits.
pub const THICKNESS_MM: (f64, f64) = (2.0, 400.0);
pub const LENGTH_MM: (f64, f64) = (30.0, 880.0);
pub const ANGLE_DEG: (f64, f64) = (-85.0, 85.0);

impl PlateSpec {
    /// Where a straight line of fire meets the plane of the front face, if it does.
    pub fn front_hit(&self, from: V2, dir: V2) -> Option<V2> {
        let n = self.front_normal();
        let closing = -dir.dot(n);
        let at = self.center + n * (self.thickness_mm * 0.5);
        (closing > 1e-6).then(|| from + dir * ((from - at).dot(n) / closing))
    }

    /// What stays put when the plate is turned: the point of the front face the line of
    /// fire meets, or the middle of the face if it passes the plate by. As a distance along
    /// the face from its middle.
    fn anchor(&self, aim: Option<(V2, V2)>) -> f64 {
        aim.and_then(|(from, dir)| self.front_hit(from, dir))
            .map(|p| (p - self.center).dot(self.face_dir()))
            .filter(|s| s.abs() <= self.height_mm * 0.5)
            .unwrap_or(0.0)
    }

    /// Change the thickness: the front face stays, the plate grows away from the gun.
    pub fn set_thickness(&mut self, mm: f64) {
        let front = self.center + self.front_normal() * (self.thickness_mm * 0.5);
        self.thickness_mm = mm.clamp(THICKNESS_MM.0, THICKNESS_MM.1);
        self.center = front - self.front_normal() * (self.thickness_mm * 0.5);
    }

    /// Change the angle: the plate turns about the point where the line of fire `aim`
    /// (a point on it and its direction) meets the front face.
    pub fn set_angle(&mut self, deg: f64, aim: Option<(V2, V2)>) {
        let along = self.anchor(aim);
        let half = self.thickness_mm * 0.5;
        let pivot = self.center + self.front_normal() * half + self.face_dir() * along;
        self.angle_deg = deg.clamp(ANGLE_DEG.0, ANGLE_DEG.1);
        self.center = pivot - self.face_dir() * along - self.front_normal() * half;
    }

    /// Change the length: it grows equally both ways along the face.
    pub fn set_length(&mut self, mm: f64) {
        self.height_mm = mm.clamp(LENGTH_MM.0, LENGTH_MM.1);
    }

    /// Unit vector along the plate face (bottom to top).
    pub fn face_dir(&self) -> V2 {
        let a = self.angle_deg.to_radians();
        V2::new(a.sin(), a.cos())
    }
    /// Front normal (facing the shooter at angle 0).
    pub fn front_normal(&self) -> V2 {
        let a = self.angle_deg.to_radians();
        V2::new(-a.cos(), a.sin())
    }
    /// Line-of-sight thickness for a shot in direction `dir` (unit vector), mm.
    pub fn effective_mm(&self, dir: V2) -> f64 {
        self.thickness_mm / self.front_normal().dot(dir).abs().max(0.03)
    }
    /// How deep something is under its front.
    pub fn depth(&self) -> Depth {
        Depth::Flat {
            at: self.center + self.front_normal() * (self.thickness_mm * 0.5),
            into: -self.front_normal(),
            mm: self.thickness_mm,
        }
    }
    pub fn shape(&self) -> Shape {
        let f = self.face_dir() * (self.height_mm * 0.5);
        let n = self.front_normal() * (self.thickness_mm * 0.5);
        let c = self.center;
        Shape::Polygon {
            points: vec![c - f + n, c - f - n, c + f - n, c + f + n],
        }
    }
}

/// Everything needed to rebuild the test range: resolution, plates, tanks and crew dummies.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Written")]
pub struct RangeSetup {
    pub resolution: Resolution,
    pub plates: Vec<PlateSpec>,
    #[serde(default)]
    pub dummies: Vec<DummySpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tanks: Vec<TankSpec>,
    /// Berms, rock and sandbags, where they are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain: Vec<Terrain>,
}

/// A setup as it is in a file. Those from before dummies had two cuts do not say which one a
/// tank's crew is in: it is that of the tank.
#[derive(Deserialize)]
#[serde(rename = "RangeSetup")]
struct Written {
    resolution: Resolution,
    plates: Vec<PlateSpec>,
    #[serde(default)]
    dummies: Vec<DummySpec>,
    #[serde(default)]
    tanks: Vec<TankSpec>,
    #[serde(default)]
    terrain: Vec<Terrain>,
}

impl From<Written> for RangeSetup {
    fn from(w: Written) -> Self {
        let mut dummies = w.dummies;
        for t in &w.tanks {
            for &k in &t.crew {
                if let Some(d) = dummies.get_mut(k) {
                    d.cut = Cut::of(t.facing);
                }
            }
        }
        RangeSetup {
            resolution: w.resolution,
            plates: w.plates,
            dummies,
            tanks: w.tanks,
            terrain: w.terrain,
        }
    }
}

impl RangeSetup {
    pub fn single_plate(
        resolution: Resolution,
        material: &str,
        thickness_mm: f64,
        angle_deg: f64,
    ) -> Self {
        RangeSetup {
            resolution,
            plates: vec![PlateSpec {
                material: material.to_string(),
                thickness_mm,
                height_mm: 600.0,
                angle_deg,
                center: V2::new(800.0, 450.0),
            }],
            dummies: Vec::new(),
            tanks: Vec::new(),
            terrain: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the edit, the shot lands on the same point of the window as before.
    #[test]
    fn edits_do_not_move_the_aim_point() {
        for (tilt, height) in [(0.0, 450.0), (-2.5, 520.0), (4.0, 300.0)] {
            let aim = (V2::new(0.0, height), V2::from_angle(f64::to_radians(tilt)));
            for angle in [-40.0, 0.0, 30.0, 60.0] {
                let mut p = RangeSetup::single_plate(Resolution::DEFAULT, "rha", 80.0, angle);
                let p = &mut p.plates[0];
                let hit = p.front_hit(aim.0, aim.1).unwrap();
                assert!((hit - p.center).dot(p.face_dir()).abs() < p.height_mm * 0.5);
                let same = |p: &PlateSpec, what: &str| {
                    let now = p.front_hit(aim.0, aim.1).unwrap();
                    assert!((now - hit).len() < 1e-6, "{what} moved it to {now:?}");
                };
                for mm in [20.0, 200.0, 1000.0, 45.0] {
                    p.set_thickness(mm);
                    same(p, "thickness");
                }
                assert_eq!(p.thickness_mm, 45.0);
                for deg in [0.0, 55.0, -30.0, angle] {
                    p.set_angle(deg, Some(aim));
                    same(p, "angle");
                }
                p.set_length(300.0);
                same(p, "length");
            }
        }
    }

    #[test]
    fn thickness_grows_away_from_the_gun_and_length_both_ways() {
        let mut p = RangeSetup::single_plate(Resolution::DEFAULT, "rha", 80.0, 0.0)
            .plates
            .remove(0);
        let (front, top) = (p.center.x - 40.0, p.center.y + 300.0);
        p.set_thickness(120.0);
        assert!((p.center.x - 60.0 - front).abs() < 1e-9 && p.thickness_mm == 120.0);
        p.set_length(700.0);
        assert!((p.center.y + 350.0 - (top + 50.0)).abs() < 1e-9);
    }

    /// A line of fire that passes the plate by leaves the middle of its face in place.
    #[test]
    fn a_plate_that_is_not_aimed_at_turns_about_its_middle() {
        let mut p = RangeSetup::single_plate(Resolution::DEFAULT, "rha", 80.0, 0.0)
            .plates
            .remove(0);
        let front = p.center + p.front_normal() * 40.0;
        p.set_angle(45.0, Some((V2::new(0.0, 5.0), V2::new(1.0, 0.0))));
        let now = p.center + p.front_normal() * 40.0;
        assert!((now - front).len() < 1e-9);
    }
}
