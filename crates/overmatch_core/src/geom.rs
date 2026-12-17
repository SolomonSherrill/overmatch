//! 2D vector geometry: polygons and arcs that get rasterized into cells.

use serde::{Deserialize, Serialize};
use std::ops::{Add, Mul, Neg, Sub};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct V2 {
    pub x: f64,
    pub y: f64,
}

impl V2 {
    pub const ZERO: V2 = V2 { x: 0.0, y: 0.0 };
    pub const fn new(x: f64, y: f64) -> Self {
        V2 { x, y }
    }
    pub fn from_angle(rad: f64) -> Self {
        V2::new(rad.cos(), rad.sin())
    }
    pub fn dot(self, o: V2) -> f64 {
        self.x * o.x + self.y * o.y
    }
    /// z component of the 3D cross product.
    pub fn cross(self, o: V2) -> f64 {
        self.x * o.y - self.y * o.x
    }
    pub fn len(self) -> f64 {
        self.dot(self).sqrt()
    }
    pub fn len2(self) -> f64 {
        self.dot(self)
    }
    pub fn norm(self) -> V2 {
        let l = self.len();
        if l > 1e-12 {
            self * (1.0 / l)
        } else {
            V2::ZERO
        }
    }
    /// Rotated +90 degrees.
    pub fn perp(self) -> V2 {
        V2::new(-self.y, self.x)
    }
    pub fn rotate(self, rad: f64) -> V2 {
        let (s, c) = rad.sin_cos();
        V2::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }
    pub fn angle(self) -> f64 {
        self.y.atan2(self.x)
    }
}

impl Add for V2 {
    type Output = V2;
    fn add(self, o: V2) -> V2 {
        V2::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for V2 {
    type Output = V2;
    fn sub(self, o: V2) -> V2 {
        V2::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f64> for V2 {
    type Output = V2;
    fn mul(self, s: f64) -> V2 {
        V2::new(self.x * s, self.y * s)
    }
}
impl Neg for V2 {
    type Output = V2;
    fn neg(self) -> V2 {
        V2::new(-self.x, -self.y)
    }
}

/// How deep in a piece of armor something is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Depth {
    /// Under a flat face through `at`, `into` it.
    Flat { at: V2, into: V2, mm: f64 },
    /// Under a round one.
    Round { center: V2, radius: f64, mm: f64 },
}

impl Depth {
    /// From 0 at the face to 1 at the back.
    pub fn share(&self, p: V2) -> f64 {
        let (Depth::Flat { mm, .. } | Depth::Round { mm, .. }) = *self;
        (self.mm(p) / mm.max(1e-9)).clamp(0.0, 1.0)
    }

    /// How far under the face `p` is, mm (less than 0: outside).
    pub fn mm(&self, p: V2) -> f64 {
        match *self {
            Depth::Flat { at, into, .. } => (p - at).dot(into),
            Depth::Round { center, radius, .. } => radius - (p - center).len(),
        }
    }

    /// The way into the armor at `p`.
    pub fn into(&self, p: V2) -> V2 {
        match *self {
            Depth::Flat { into, .. } => into,
            Depth::Round { center, .. } => (center - p).norm(),
        }
    }

    pub fn shifted(self, by: V2) -> Self {
        match self {
            Depth::Flat { at, into, mm } => Depth::Flat {
                at: at + by,
                into,
                mm,
            },
            Depth::Round { center, radius, mm } => Depth::Round {
                center: center + by,
                radius,
                mm,
            },
        }
    }
}

/// A filled 2D shape in millimetres.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    /// Simple polygon (either winding).
    Polygon { points: Vec<V2> },
    /// Annular sector: the region between two radii, between two angles (degrees,
    /// counter-clockwise from +x, from `start_deg` to `end_deg`).
    Arc {
        center: V2,
        r_inner: f64,
        r_outer: f64,
        start_deg: f64,
        end_deg: f64,
    },
}

fn seg_dist2(p: V2, a: V2, b: V2) -> f64 {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.len2().max(1e-12)).clamp(0.0, 1.0);
    (a + ab * t - p).len2()
}

fn wrap_deg(a: f64) -> f64 {
    let mut a = a % 360.0;
    if a < 0.0 {
        a += 360.0;
    }
    a
}

impl Shape {
    pub fn bbox(&self) -> (V2, V2) {
        match self {
            Shape::Polygon { points } => {
                let mut lo = V2::new(f64::MAX, f64::MAX);
                let mut hi = V2::new(f64::MIN, f64::MIN);
                for p in points {
                    lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
                    hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
                }
                (lo, hi)
            }
            Shape::Arc {
                center, r_outer, ..
            } => (
                V2::new(center.x - r_outer, center.y - r_outer),
                V2::new(center.x + r_outer, center.y + r_outer),
            ),
        }
    }

    fn arc_span(start: f64, end: f64) -> (f64, f64) {
        let s = wrap_deg(start);
        let mut span = end - start;
        if span <= 0.0 || span > 360.0 {
            span = wrap_deg(span);
            if span == 0.0 {
                span = 360.0;
            }
        }
        (s, span)
    }

    pub fn contains(&self, p: V2) -> bool {
        match self {
            Shape::Polygon { points } => {
                let n = points.len();
                let mut inside = false;
                let mut j = n - 1;
                for i in 0..n {
                    let (a, b) = (points[i], points[j]);
                    if (a.y > p.y) != (b.y > p.y) {
                        let x = a.x + (p.y - a.y) * (b.x - a.x) / (b.y - a.y);
                        if p.x < x {
                            inside = !inside;
                        }
                    }
                    j = i;
                }
                inside
            }
            Shape::Arc {
                center,
                r_inner,
                r_outer,
                start_deg,
                end_deg,
            } => {
                let d = p - *center;
                let r = d.len();
                if r < *r_inner || r > *r_outer {
                    return false;
                }
                let (s, span) = Self::arc_span(*start_deg, *end_deg);
                if span >= 360.0 {
                    return true;
                }
                let a = wrap_deg(d.angle().to_degrees() - s);
                a <= span
            }
        }
    }

    /// At most the distance from `p` to the outline: within it there is no boundary.
    pub fn clearance(&self, p: V2) -> f64 {
        match self {
            Shape::Polygon { points } => {
                let n = points.len();
                let far = |i: usize| seg_dist2(p, points[i], points[(i + 1) % n]);
                (0..n).map(far).fold(f64::MAX, f64::min).sqrt()
            }
            Shape::Arc {
                center,
                r_inner,
                r_outer,
                start_deg,
                end_deg,
            } => {
                let r = (p - *center).len();
                let round = (r_outer - r).abs().min((r - r_inner).abs());
                let (s, span) = Self::arc_span(*start_deg, *end_deg);
                if span >= 360.0 {
                    return round;
                }
                let end = |deg: f64| {
                    let e = V2::from_angle(deg.to_radians());
                    seg_dist2(p, *center + e * *r_inner, *center + e * *r_outer).sqrt()
                };
                round.min(end(s)).min(end(s + span))
            }
        }
    }

    /// Outward unit normal of the boundary closest to `p`.
    pub fn outward_normal_near(&self, p: V2) -> V2 {
        match self {
            Shape::Polygon { points } => {
                let n = points.len();
                // Signed area tells the winding.
                let mut area = 0.0;
                for i in 0..n {
                    area += points[i].cross(points[(i + 1) % n]);
                }
                let ccw = area > 0.0;
                let mut best = f64::MAX;
                let mut normal = V2::ZERO;
                for i in 0..n {
                    let a = points[i];
                    let b = points[(i + 1) % n];
                    let d = seg_dist2(p, a, b);
                    if d < best - 1e-9 {
                        best = d;
                        let e = (b - a).norm();
                        normal = if ccw {
                            V2::new(e.y, -e.x)
                        } else {
                            V2::new(-e.y, e.x)
                        };
                    }
                }
                normal
            }
            Shape::Arc {
                center,
                r_inner,
                r_outer,
                start_deg,
                end_deg,
            } => {
                let d = p - *center;
                let r = d.len();
                let radial = d.norm();
                let mut best = (r_outer - r).abs();
                let mut normal = radial;
                if *r_inner > 0.0 && (r - r_inner).abs() < best {
                    best = (r - r_inner).abs();
                    normal = -radial;
                }
                let (s, span) = Self::arc_span(*start_deg, *end_deg);
                if span < 360.0 {
                    let a0 = s.to_radians();
                    let a1 = (s + span).to_radians();
                    let e0 = V2::from_angle(a0);
                    let e1 = V2::from_angle(a1);
                    let d0 = seg_dist2(p, *center + e0 * *r_inner, *center + e0 * *r_outer).sqrt();
                    if d0 < best {
                        best = d0;
                        normal = -e0.perp();
                    }
                    let d1 = seg_dist2(p, *center + e1 * *r_inner, *center + e1 * *r_outer).sqrt();
                    if d1 < best {
                        normal = e1.perp();
                    }
                }
                normal
            }
        }
    }

    /// Boundary as a closed polyline (arcs are subdivided).
    pub fn outline(&self) -> Vec<V2> {
        match self {
            Shape::Polygon { points } => points.clone(),
            Shape::Arc {
                center,
                r_inner,
                r_outer,
                start_deg,
                end_deg,
            } => {
                let (s, span) = Self::arc_span(*start_deg, *end_deg);
                let n = ((span / 5.0).ceil() as usize).max(2);
                let mut pts = Vec::with_capacity(2 * n + 2);
                for i in 0..=n {
                    let a = (s + span * i as f64 / n as f64).to_radians();
                    pts.push(*center + V2::from_angle(a) * *r_outer);
                }
                for i in (0..=n).rev() {
                    let a = (s + span * i as f64 / n as f64).to_radians();
                    pts.push(*center + V2::from_angle(a) * *r_inner);
                }
                pts
            }
        }
    }

    /// Distance along a ray to the first boundary crossing, if any.
    pub fn ray_hit(&self, origin: V2, dir: V2) -> Option<f64> {
        let pts = self.outline();
        let n = pts.len();
        let mut best: Option<f64> = None;
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let e = b - a;
            let den = dir.cross(e);
            if den.abs() < 1e-12 {
                continue;
            }
            let t = (a - origin).cross(e) / den;
            let u = (a - origin).cross(dir) / den;
            if t >= 0.0 && (0.0..=1.0).contains(&u) {
                best = Some(best.map_or(t, |b: f64| b.min(t)));
            }
        }
        best
    }

    /// Chord length through the shape along a ray (sum of inside segments).
    pub fn chord_along(&self, origin: V2, dir: V2) -> f64 {
        let pts = self.outline();
        let n = pts.len();
        let mut ts = Vec::new();
        for i in 0..n {
            let a = pts[i];
            let b = pts[(i + 1) % n];
            let e = b - a;
            let den = dir.cross(e);
            if den.abs() < 1e-12 {
                continue;
            }
            let t = (a - origin).cross(e) / den;
            let u = (a - origin).cross(dir) / den;
            if (0.0..1.0).contains(&u) {
                ts.push(t);
            }
        }
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let mut total = 0.0;
        let mut i = 0;
        while i + 1 < ts.len() {
            total += ts[i + 1] - ts[i];
            i += 2;
        }
        total
    }

    pub fn area(&self) -> f64 {
        let pts = self.outline();
        let n = pts.len();
        let mut a = 0.0;
        for i in 0..n {
            a += pts[i].cross(pts[(i + 1) % n]);
        }
        (a * 0.5).abs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn polygon_contains_and_normal() {
        let sq = Shape::Polygon {
            points: vec![
                V2::new(0., 0.),
                V2::new(10., 0.),
                V2::new(10., 10.),
                V2::new(0., 10.),
            ],
        };
        assert!(sq.contains(V2::new(5., 5.)));
        assert!(!sq.contains(V2::new(15., 5.)));
        let n = sq.outward_normal_near(V2::new(9.5, 5.));
        assert!((n.x - 1.0).abs() < 1e-9);
        assert!((sq.chord_along(V2::new(-5., 5.), V2::new(1., 0.)) - 10.0).abs() < 1e-9);
    }
    #[test]
    fn arc_contains() {
        let a = Shape::Arc {
            center: V2::ZERO,
            r_inner: 5.,
            r_outer: 10.,
            start_deg: 0.,
            end_deg: 90.,
        };
        assert!(a.contains(V2::new(5., 5.)));
        assert!(!a.contains(V2::new(-5., 5.)));
        assert!(!a.contains(V2::new(1., 1.)));
        let n = a.outward_normal_near(V2::new(0.0, 9.9).rotate(-0.3));
        assert!(n.y > 0.5);
    }
}
