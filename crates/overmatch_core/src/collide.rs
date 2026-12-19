//! Contact between bodies, and between debris and bodies.
//!
//! Bodies meet at sample points: the outline cells of each that lie inside the other.
//! One impulse per pair and step, at the mean contact point, stops the approach (with a
//! little bounce and friction). The same impulse, spread over the time an elastic wave
//! needs to cross the body, is its impact force, so only hard hits fracture anything
//! (`maybe_fracture`). Debris particles are point masses that bounce off in the same way.
//!
//! A sleeping body is immovable unless the impulse would move it noticeably; then it
//! wakes and takes the hit like any other.

use crate::debris::Debris;
use crate::fire::Striker;
use crate::geom::V2;
use crate::params::SLICE_MM;
use crate::shell::{Body, BodyKind, Frame};
use crate::sim::Sim;

/// Restitution and friction of metal bodies knocking together.
const BOUNCE: f64 = 0.2;
const FRICTION: f64 = 0.3;
/// Speed at which overlapping bodies are eased apart, m/s.
const EASE_M_S: f64 = 1.0;

/// A body that debris can run into: its frame and bounding circle for this step.
pub(crate) struct Target {
    pub si: usize,
    pub frame: Frame,
    cx: f32,
    cy: f32,
    r2: f32,
}

impl Target {
    #[inline]
    pub fn near(&self, x: f32, y: f32) -> bool {
        let (dx, dy) = (x - self.cx, y - self.cy);
        dx * dx + dy * dy <= self.r2
    }
}

/// Impulse (along the contact normal `n`, and along the tangent against sliding) that
/// stops `vrel` between two contact points with summed mobility `inv` (1/kg).
fn contact_impulse(vrel: V2, n: V2, inv: f64, bounce: f64) -> V2 {
    let vn = vrel.dot(n);
    let j = -(1.0 + bounce) * vn / inv;
    let vt = vrel - n * vn;
    let vt_len = vt.len();
    if vt_len < 1e-9 {
        return n * j;
    }
    n * j - vt * ((FRICTION * j).min(vt_len / inv) / vt_len)
}

impl Body {
    /// How deep it pushes on average, mm: a shell is round, anything else as deep as the slice.
    pub(crate) fn depth_mm(&self) -> f64 {
        if self.shell_id.is_empty() {
            SLICE_MM
        } else {
            std::f64::consts::FRAC_PI_2 * self.penetrator_radius()
        }
    }

    /// Outward normal of the body's outline near world point `w`, from the occupancy
    /// around it. Zero if `w` is deep inside or far outside.
    pub(crate) fn outline_normal(&self, fr: &Frame, w: V2) -> V2 {
        let (a, b) = fr.local(w);
        let c = self.cell_mm;
        let mut g = V2::ZERO;
        for j in -2i32..=2 {
            for i in -2i32..=2 {
                let (da, db) = (i as f64, j as f64);
                if self.shape.contains(a + da * c, b + db * c, c) {
                    g = g - V2::new(da, db);
                }
            }
        }
        if g.len2() < 1.0 {
            return V2::ZERO;
        }
        let g = g.norm();
        fr.d * g.x + fr.p * g.y
    }
}

impl Sim {
    /// Bodies debris can run into this step.
    pub(crate) fn debris_targets(&mut self) -> Vec<Target> {
        for b in &mut self.bodies {
            b.fresh_shape();
        }
        self.bodies
            .iter()
            .enumerate()
            .filter(|(_, b)| b.alive && !b.exited)
            .map(|(si, b)| {
                let frame = b.frame();
                let r = b.radius() + self.cell_mm;
                Target {
                    si,
                    frame,
                    cx: frame.com.x as f32,
                    cy: frame.com.y as f32,
                    r2: (r * r) as f32,
                }
            })
            .collect()
    }

    /// Is the point inside target `o`?
    #[inline]
    pub(crate) fn in_target(&self, o: &Target, x: f32, y: f32) -> bool {
        o.near(x, y) && self.bodies[o.si].covers(&o.frame, V2::new(x as f64, y as f64))
    }

    /// First body on the particle's straight path from (x0, y0) to where it is now.
    /// Returns the target index and the last free point before it.
    pub(crate) fn first_body_hit(
        &self,
        targets: &[Target],
        d: &Debris,
        x0: f32,
        y0: f32,
    ) -> Option<(usize, f32, f32)> {
        let (dx, dy) = (d.x - x0, d.y - y0);
        let len2 = dx * dx + dy * dy;
        let mut best: Option<(u32, usize)> = None;
        let n = ((len2.sqrt() / (0.5 * self.cell_mm as f32)).ceil() as u32).max(1);
        for (ti, o) in targets.iter().enumerate() {
            // Closest approach of the path to the bounding circle.
            let t = if len2 > 0.0 {
                (((o.cx - x0) * dx + (o.cy - y0) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if !o.near(x0 + dx * t, y0 + dy * t) {
                continue;
            }
            for s in 0..=n {
                if best.is_some_and(|b| s >= b.0) {
                    break;
                }
                let t = s as f32 / n as f32;
                if self.in_target(o, x0 + dx * t, y0 + dy * t) {
                    best = Some((s, ti));
                    break;
                }
            }
        }
        best.map(|(s, ti)| {
            let t = s.saturating_sub(1) as f32 / n as f32;
            (ti, x0 + dx * t, y0 + dy * t)
        })
    }

    /// A particle strikes a body from outside: it bounces off and pushes the body, which
    /// wakes if it was asleep and the push is enough to move it. `d` is at the last free
    /// point before the body.
    pub(crate) fn debris_hits_body(&mut self, o: &mut Target, d: &mut Debris) {
        let p = V2::new(d.x as f64, d.y as f64);
        let v = V2::new(d.vx as f64, d.vy as f64);
        let vrel = v - o.frame.point_vel(p);
        let b = &self.bodies[o.si];
        let mut n = b.outline_normal(&o.frame, p);
        if vrel.dot(n) >= 0.0 {
            n = -vrel.norm();
        }
        if n == V2::ZERO {
            return;
        }
        let m = d.mass as f64;
        // While a shell bores into a plate, the ejecta streaming back over it is the other
        // half of the resistance it already feels from the cells it cuts: pushing it with
        // them as well would count that momentum twice.
        let boring = b.kind == BodyKind::Shell && b.in_contact && !b.asleep;
        let inv_b = b.inv_mass_at(p, n);
        let free = contact_impulse(vrel, n, 1.0 / m + inv_b, BOUNCE);
        let moves = !boring && (!b.asleep || free.len() * inv_b > self.params.wake_dv as f64);
        let (j, inv) = if moves {
            self.wake_body(o.si);
            self.hit_body(o.si, p, -free, false);
            o.frame = self.bodies[o.si].frame();
            (free, 1.0 / m + inv_b)
        } else {
            (contact_impulse(vrel, n, 1.0 / m, BOUNCE), 1.0 / m)
        };
        // (What the blow turns from motion into something else: filler in the body may go off.)
        let lost = -j.dot(vrel) - 0.5 * j.len2() * inv;
        self.blow_loose(o.si, Striker::Fragment(d.id), lost);
        let v = v + j * (1.0 / m);
        // Knocked by something heavier it can leave faster than that moves (by the bounce).
        let knock = self.bodies[o.si].top_speed() + BOUNCE * vrel.len();
        d.source_speed = d.source_speed.max(knock as f32);
        d.vx = v.x as f32;
        d.vy = v.y as f32;
        // Too slow to bounce: it lies on the body (and is let go when the body moves).
        let b = &self.bodies[o.si];
        if b.asleep && d.speed() < 3.0 {
            d.resting = true;
            d.vx = 0.0;
            d.vy = 0.0;
        }
    }

    /// Apply an impulse to a body and record the impact force it stands for. `struck`: it is a
    /// shell, hit by another one.
    fn hit_body(&mut self, si: usize, p: V2, j: V2, struck: bool) {
        let f = j * (1.0 / self.transit_time(si));
        let b = &mut self.bodies[si];
        b.apply_impulse(p, j);
        b.source_speed = b.source_speed.max(b.top_speed());
        if struck && f.len2() > b.strike.0.len2() {
            b.strike = (f, p);
        }
        if f.len2() > b.load_force.len2() {
            b.load_force = f;
            b.load_at = p;
        }
    }

    /// Time over which an impact loads a body: an elastic wave's way across it and back
    /// (gives the classic rho * c * dv / 2 impact stress), s.
    pub(crate) fn transit_time(&self, si: usize) -> f64 {
        let b = &self.bodies[si];
        4.0 * b.radius().max(self.cell_mm) * 1e-3 / self.prop(b.extent.mat).c.max(100.0) as f64
    }

    /// Contact between all pairs of bodies.
    #[inline(never)]
    pub(crate) fn collide_bodies(&mut self, dt: f64) {
        let n = self.bodies.len();
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (&self.bodies[i], &self.bodies[j]);
                if !a.alive || a.exited || !b.alive || b.exited || (a.asleep && b.asleep) {
                    continue;
                }
                let r = a.radius() + b.radius() + self.cell_mm;
                if (a.com_world() - b.com_world()).len2() > r * r {
                    continue;
                }
                self.bodies[i].fresh_shape();
                self.bodies[j].fresh_shape();
                let marked =
                    self.marks.body(self.bodies[i].id) || self.marks.body(self.bodies[j].id);
                let (was, n0) = (self.marks.begin(marked), self.removed_since_islands);
                self.collide_pair(i, j, dt);
                self.marks.end(was, self.removed_since_islands > n0);
            }
        }
    }

    fn collide_pair(&mut self, i: usize, j: usize, dt: f64) {
        let cell = self.cell_mm;
        let (a, b) = (&self.bodies[i], &self.bodies[j]);
        let (fa, fb) = (a.frame(), b.frame());
        // Sample points; `n` points from b to a.
        let (mut p, mut n, mut cnt) = (V2::ZERO, V2::ZERO, 0.0);
        // Per side: cells touching, and the material of the last of them.
        let mut sides = [(0.0f64, 0usize); 2];
        let mut touching: Vec<V2> = Vec::new();
        for (q, (s, fs, t, ft, sign)) in [(a, &fa, b, &fb, 1.0), (b, &fb, a, &fa, -1.0)]
            .into_iter()
            .enumerate()
        {
            for &ci in &s.shape.rim {
                let w = fs.world(&s.cells[ci as usize]);
                if t.covers(ft, w) {
                    p = p + w;
                    touching.push(w);
                    n = n + t.outline_normal(ft, w) * sign;
                    cnt += 1.0;
                    sides[q] = (sides[q].0 + 1.0, s.cells[ci as usize].mat as usize);
                }
            }
        }
        if cnt == 0.0 {
            return;
        }
        let p = p * (1.0 / cnt);
        let mut n = n.norm();
        if n == V2::ZERO {
            n = (fa.com - fb.com).norm();
        }
        // How deep they overlap along the normal (in half cells, up to two cells).
        let mut depth = 0.0;
        while depth < 2.0 * cell && a.covers(&fa, p - n * depth) && b.covers(&fb, p + n * depth) {
            depth += 0.5 * cell;
        }
        let vrel = fa.point_vel(p) - fb.point_vel(p);
        let (ia, ib) = (a.inv_mass_at(p, n), b.inv_mass_at(p, n));
        let (mut wa, mut wb) = (ia, ib);
        if vrel.dot(n) < 0.0 {
            let bounce = if vrel.dot(n) < -1.0 { BOUNCE } else { 0.0 };
            let free = contact_impulse(vrel, n, ia + ib, bounce);
            let wake = self.params.wake_dv as f64;
            if a.asleep && free.len() * ia <= wake {
                wa = 0.0;
            }
            if b.asleep && free.len() * ib <= wake {
                wb = 0.0;
            }
            let mut imp = contact_impulse(vrel, n, wa + wb, bounce);
            // The push cannot exceed what the softer side bears before it crushes (an
            // aluminium carrier hardly drives a hard core): its flow stress plus the
            // inertia of the crushing material, over the contact patch. What it cannot
            // bear crushes it: its touching cells lose the depth it is driven in.
            let flow = |q: usize| self.props[sides[q].1].yield_pa as f64;
            let q = if sides[0].0 == 0.0 || (sides[1].0 > 0.0 && flow(1) < flow(0)) {
                1
            } else {
                0
            };
            let rho = self.props[sides[q].1].rho as f64;
            let bears = flow(q) + 0.5 * rho * vrel.dot(n).powi(2);
            // Patch: as wide as the contact runs across the push, as deep as the thinner body.
            let side = n.perp();
            let (lo, hi) = touching.iter().fold((f64::MAX, f64::MIN), |(lo, hi), w| {
                let s = (*w - p).dot(side);
                (lo.min(s), hi.max(s))
            });
            let patch = (hi - lo + cell) * a.depth_mm().min(b.depth_mm()) * 1e-6;
            let most = bears * patch * dt;
            let full = imp.len();
            if full > most {
                imp = imp * (most / full);
                let crushed = (-vrel.dot(n) * dt * 1e3 / cell * (1.0 - most / full)) as f32;
                let (soft, other, fs, fo) = if q == 0 {
                    (i, j, &fa, &fb)
                } else {
                    (j, i, &fb, &fa)
                };
                let rim = self.bodies[soft].shape.rim.clone();
                for ci in rim {
                    let w = fs.world(&self.bodies[soft].cells[ci as usize]);
                    if self.bodies[other].covers(fo, w) {
                        let b = &mut self.bodies[soft];
                        b.cells[ci as usize].integ -= crushed;
                        b.cracked |= b.cells[ci as usize].integ <= 0.0;
                    }
                }
            }
            // What the blow turns from motion into something else: filler in either may go off.
            let lost = -imp.dot(vrel) - 0.5 * imp.len2() * (wa + wb);
            let ids = (self.bodies[i].id, self.bodies[j].id);
            self.blow_loose(i, Striker::Body(ids.1), lost);
            self.blow_loose(j, Striker::Body(ids.0), lost);
            let struck = [i, j]
                .iter()
                .all(|&q| self.bodies[q].kind == BodyKind::Shell);
            if wa > 0.0 {
                self.wake_body(i);
                self.hit_body(i, p, imp, struck);
            }
            if wb > 0.0 {
                self.wake_body(j);
                self.hit_body(j, p, -imp, struck);
            }
        } else {
            if a.asleep {
                wa = 0.0;
            }
            if b.asleep {
                wb = 0.0;
            }
        }
        // Ease overlapping bodies apart, slowly: this moves them without giving them speed,
        // so it must never carry a shell noticeably forward during an impact.
        let push = (0.5 * (depth - 0.5 * cell)).clamp(0.0, EASE_M_S * dt * 1e3);
        if push > 0.0 && wa + wb > 0.0 {
            self.bodies[i].pos = self.bodies[i].pos + n * (push * wa / (wa + wb));
            self.bodies[j].pos = self.bodies[j].pos - n * (push * wb / (wa + wb));
        }
        for (q, away) in [(i, n), (j, -n)] {
            self.arm_fuze(q);
            let b = &mut self.bodies[q];
            b.touching = true;
            if b.primary {
                b.knocked = Some(away);
                self.report.first_contact_s.get_or_insert(self.time);
            }
        }
    }

    /// Largest step that cannot carry two bodies through each other, s.
    pub(crate) fn body_pair_dt(&self) -> f64 {
        let cell = self.cell_mm;
        let mut dt = f64::MAX;
        for (i, a) in self.bodies.iter().enumerate() {
            if !a.alive || a.exited {
                continue;
            }
            for b in &self.bodies[i + 1..] {
                if !b.alive || b.exited || (a.asleep && b.asleep) {
                    continue;
                }
                let (ra, rb) = (a.radius(), b.radius());
                let v = (a.vel - b.vel).len() + (a.omega.abs() * ra + b.omega.abs() * rb) * 1e-3;
                let v = v.max(1.0);
                let gap = (a.com_world() - b.com_world()).len() - ra - rb - cell;
                // Far apart: at most half the gap. Close: less than half a cell.
                dt = dt.min((0.5 * gap).max(0.4 * cell) * 1e-3 / v);
            }
        }
        dt
    }
}
