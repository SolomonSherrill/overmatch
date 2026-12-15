//! Test-range setup: bare plates described as vector shapes.

use crate::geom::{Shape, V2};
use crate::params::Resolution;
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

impl PlateSpec {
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
    pub fn shape(&self) -> Shape {
        let f = self.face_dir() * (self.height_mm * 0.5);
        let n = self.front_normal() * (self.thickness_mm * 0.5);
        let c = self.center;
        Shape::Polygon {
            points: vec![c - f + n, c - f - n, c + f - n, c + f + n],
        }
    }
}

/// Everything needed to rebuild the test range: resolution plus plates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RangeSetup {
    pub resolution: Resolution,
    pub plates: Vec<PlateSpec>,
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
        }
    }
}
