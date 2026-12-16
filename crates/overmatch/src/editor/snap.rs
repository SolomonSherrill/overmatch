//! Snapping to the grid, to round angles and to the corners of what is there.

use overmatch_core::V2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    /// Distance of the grid's lines, mm; 0 for none.
    pub grid: f64,
    /// Plates and arcs only take angles that are multiples of this, degrees; 0 for any.
    pub angle: f64,
}

/// Grids to choose from, mm.
pub const GRIDS: [f64; 4] = [0.0, 5.0, 10.0, 50.0];
pub const ANGLE: f64 = 5.0;

impl Default for Snap {
    fn default() -> Self {
        Snap {
            grid: 10.0,
            angle: ANGLE,
        }
    }
}

fn round(v: f64, step: f64) -> f64 {
    if step > 0.0 {
        (v / step).round() * step
    } else {
        v
    }
}

impl Snap {
    /// Nothing snaps.
    pub const OFF: Snap = Snap {
        grid: 0.0,
        angle: 0.0,
    };

    pub fn point(&self, p: V2) -> V2 {
        V2::new(round(p.x, self.grid), round(p.y, self.grid))
    }

    /// A length. (Thin plates need finer steps than the grid has; without a grid, whole mm.)
    pub fn mm(&self, v: f64) -> f64 {
        round(v, self.grid.clamp(1.0, 5.0))
    }

    pub fn degrees(&self, deg: f64) -> f64 {
        round(deg, self.angle)
    }

    /// The other end of something that starts at `fixed`, pulled to `p`: at a round angle and
    /// a round length from there, or else on the grid.
    pub fn end(&self, fixed: V2, p: V2) -> V2 {
        if self.angle <= 0.0 {
            return self.point(p);
        }
        let d = p - fixed;
        let way = V2::from_angle(self.degrees(d.angle().to_degrees()).to_radians());
        fixed + way * round(d.dot(way).max(0.0), self.grid)
    }
}

/// The joint closest to `p`, if one is within `reach`.
pub fn joint(joints: &[V2], p: V2, reach: f64) -> Option<V2> {
    let near = joints.iter().filter(|j| (**j - p).len() <= reach);
    near.min_by(|a, b| (**a - p).len().total_cmp(&(**b - p).len()))
        .copied()
}
