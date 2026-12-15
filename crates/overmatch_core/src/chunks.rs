//! Rigid chunks: shear plugs, broken-off plate pieces and shell fragments, plus
//! settling chunks back into the grid and ground contact.

use crate::data::AIR;
use crate::events::EventKind;
use crate::geom::V2;
use crate::shell::{Body, BodyKind, strip_area};
use crate::sim::Sim;

impl Sim {
    /// Shear plugging: if the shell's push exceeds the shear capacity of the plate
    /// material left ahead of it (tau * pi * d * h), the plug is punched out as a chunk.
    #[inline(never)]
    pub(crate) fn try_plug(&mut self, si: usize, force: V2, dt: f64) {
        let cell = self.cell_mm;
        let (vel, nose, d, m_s) = {
            let s = &self.bodies[si];
            (
                s.vel,
                s.nose_world(),
                2.0 * s.penetrator_radius(cell),
                s.mass,
            )
        };
        let sp = vel.len();
        if sp < 20.0 {
            return;
        }
        let vh = vel * (1.0 / sp);
        let f_ax = -force.dot(vh);
        if f_ax <= 0.0 {
            return;
        }
        // March ahead of the nose through the remaining plate.
        let step = cell * 0.5;
        let mut t = -cell;
        let mut h = 0.0;
        let mut started = false;
        let mut air_run = 0.0;
        let mut owner = 0u16;
        let mut strength = 0.0;
        let mut samples = 0.0;
        let mut t_end = 0.0;
        while t < 600.0 {
            let p = nose + vh * t;
            let Some((i, j)) = self.grid.cell_at(p.x, p.y) else {
                break;
            };
            let k = self.grid.idx(i, j);
            let m = self.grid.mat[k];
            if m != AIR {
                if !started {
                    owner = self.grid.owner[k];
                }
                started = true;
                air_run = 0.0;
                h += step * self.grid.cover[k] as f64;
                let mp = &self.data.materials[m as usize - 1];
                strength += mp.yield_mpa as f64 * self.grid.integ[k].max(0.0) as f64;
                samples += 1.0;
                t_end = t;
            } else if started {
                air_run += step;
                if air_run > cell {
                    break;
                }
            }
            t += step;
        }
        if !started || h <= 0.0 || samples == 0.0 {
            return;
        }
        let tau = self.params.plug_shear_k as f64 * strength / samples * 1e6;
        let cap = tau * std::f64::consts::PI * d * h * 1e-6;
        if f_ax <= cap {
            return;
        }
        // The plug does not let go at once: shear bands run round it while the nose
        // keeps pushing, so it forms over the time the nose takes to advance about a
        // third of the remaining thickness (faster the harder it is pushed). Until then
        // the band cells weaken and the crater response bulges the rear face.
        let rate = (f_ax / cap - 1.0).min(2.0) * sp / (h.max(cell) / 3.0 * 1e-3);
        let progress = {
            let s = &mut self.bodies[si];
            s.plug_progress = (s.plug_progress + rate * dt).min(1.0);
            s.plug_progress
        };
        // Collect the plug: cells ahead of the nose within the shell's width.
        let side = vh.perp();
        let r = d * 0.5;
        let reach = t_end + cell;
        let corners = [
            nose + side * r - vh * cell,
            nose - side * r - vh * cell,
            nose + side * r + vh * reach,
            nose - side * r + vh * reach,
        ];
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for c in corners {
            lo = V2::new(lo.x.min(c.x), lo.y.min(c.y));
            hi = V2::new(hi.x.max(c.x), hi.y.max(c.y));
        }
        let i0 = ((lo.x / cell).floor().max(1.0)) as usize;
        let j0 = ((lo.y / cell).floor().max(1.0)) as usize;
        let i1 = ((hi.x / cell).ceil() as usize).min(self.grid.w - 2);
        let j1 = ((hi.y / cell).ceil() as usize).min(self.grid.h - 2);
        let i0 = i0.saturating_sub(1).max(1);
        let j0 = j0.saturating_sub(1).max(1);
        let i1 = (i1 + 1).min(self.grid.w - 2);
        let j1 = (j1 + 1).min(self.grid.h - 2);
        let mut ks = Vec::new();
        let mut band = Vec::new();
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = self.grid.idx(i, j);
                if self.grid.mat[k] == AIR || (owner != 0 && self.grid.owner[k] != owner) {
                    continue;
                }
                let rel = self.grid.center_mm(i, j) - nose;
                let along = rel.dot(vh);
                let lat = rel.dot(side);
                if along < -cell || along > reach {
                    continue;
                }
                if lat.abs() <= r - 0.5 * cell {
                    ks.push(k);
                } else if lat.abs() <= r + 0.5 * cell {
                    band.push(k);
                }
            }
        }
        // The shear band shows as the plug forms (as crushing: it is the work of the
        // plug forming, not extra weakness against the nose).
        for &k in &band {
            let c = progress as f32 * 0.9;
            if self.grid.crush[k] < c {
                self.grid.crush[k] = c;
                self.grid.touch(k % self.grid.w, k / self.grid.w);
            }
        }
        if progress < 1.0 || ks.len() < 2 {
            return;
        }
        // Cut free: the band breaks up, the plug goes as a chunk.
        for &k in &band {
            if self.grid.mat[k] != AIR {
                self.break_cell(k % self.grid.w, k / self.grid.w, vh * (sp * 0.4));
            }
        }
        self.bodies[si].plug_progress = 0.0;
        // Real 3D plug mass: strip of a cylinder of diameter d through each cell.
        let mut m_p = 0.0;
        for &k in &ks {
            let lat = (self.grid.center_mm(k % self.grid.w, k / self.grid.w) - nose).dot(side);
            let area = strip_area(r, lat - cell * 0.5, lat + cell * 0.5);
            m_p += self.prop(self.grid.mat[k]).rho as f64
                * self.grid.cover[k] as f64
                * area
                * cell
                * 1e-9;
        }
        // Momentum shared with the plug, minus the work of shearing it out.
        let v_new = m_s * sp / (m_s + m_p);
        let shear_work = tau * std::f64::consts::PI * d * 1e-3 * (h * 1e-3).powi(2) * 0.5;
        let ke = 0.5 * (m_s + m_p) * v_new * v_new;
        let v_after = ((ke - shear_work).max(0.0) * 2.0 / (m_s + m_p)).sqrt();
        let vel_after = vh * v_after;
        self.bodies[si].vel = vel_after;
        let nose_c = nose;
        let plug_vel = vel_after * 1.02;
        let n_before = self.bodies.len();
        self.cells_to_chunk(&ks, Some((nose_c, vh, r)), plug_vel);
        // The two sides of the band never let go at exactly the same instant: the plug
        // leaves with a little spin.
        if self.bodies.len() > n_before {
            let spin = self.rng.normal() as f64 * 0.04 * v_after / (d * 1e-3);
            if let Some(b) = self.bodies.last_mut() {
                b.omega += spin;
            }
        }
        self.emit(
            nose + vh * (h * 0.5),
            EventKind::Plug {
                owner,
                mass_kg: m_p,
            },
        );
    }

    /// Cut grid cells out into a rigid chunk. `plug_axis` gives (point, direction,
    /// radius) for plugs so their 3D depth follows the shell's cross-section; other
    /// chunks use the standard debris depth.
    pub(crate) fn cells_to_chunk(
        &mut self,
        ks: &[usize],
        plug_axis: Option<(V2, V2, f64)>,
        vel: V2,
    ) {
        let cell = self.cell_mm;
        let w = self.grid.w;
        let mut cells = Vec::with_capacity(ks.len());
        let mut vsum = V2::ZERO;
        for &k in ks {
            let (i, j) = (k % w, k / w);
            let c = self.grid.center_mm(i, j);
            let m = self.grid.mat[k];
            let rho = self.prop(m).rho as f64;
            let cover = self.grid.cover[k] as f64;
            let area = match plug_axis {
                Some((p0, dir, r)) => {
                    let lat = (c - p0).dot(dir.perp());
                    strip_area(r, lat - cell * 0.5, lat + cell * 0.5).max(cell * cell * 0.25)
                }
                None => cell * Self::DEBRIS_DEPTH_MM as f64,
            };
            let mass = rho * cover * area * cell * 1e-9;
            let (ux, uy) = self.grid.cell_vel(i, j);
            vsum = vsum + V2::new(ux as f64, uy as f64);
            cells.push((
                c,
                m,
                mass,
                area,
                self.grid.integ[k],
                self.grid.temp[k],
                self.grid.owner[k],
                i as i32,
                j as i32,
            ));
        }
        let v = if plug_axis.is_some() {
            vel
        } else {
            vel + vsum * (1.0 / ks.len() as f64)
        };
        let spin = (self.rng.f64() - 0.5) * 200.0;
        let body = Body::chunk(&cells, v, spin, 2.0 * cell);
        for &k in ks {
            self.grid.clear_cell(k % w, k / w);
            self.removed_since_islands += 1;
        }
        for &k in ks {
            self.grid.recompute_normals(k % w, k / w, 2);
        }
        self.report.cells_destroyed += ks.len();
        self.bodies.push(body);
    }

    /// Per-step housekeeping for bodies: ground contact, settling, removal.
    #[inline(never)]
    pub(crate) fn maintain_bodies(&mut self, dt: f64) {
        let decided = self.report.outcome.is_some();
        for si in 0..self.bodies.len() {
            if !self.bodies[si].alive || self.bodies[si].exited {
                continue;
            }
            self.ground_contact(si, dt);
            self.maybe_fracture(si);
            if !self.bodies[si].alive {
                continue;
            }
            let b = &self.bodies[si];
            let can_settle = b.kind == BodyKind::Chunk || !b.primary || decided;
            if !can_settle {
                continue;
            }
            let sp = b.speed();
            let settle = b.stopped
                || (b.in_contact && sp < 5.0)
                || (b.contact_time > 3e-3 && sp < 30.0)
                || (b.ground_rest() && sp < 3.0);
            if settle {
                self.settle_body(si);
            }
        }
        // Drop dead bodies, but keep the primary for the report.
        if self.bodies.len() > 8
            && self.bodies.iter().filter(|b| !b.alive || b.exited).count() * 2 > self.bodies.len()
        {
            self.bodies.retain(|b| (b.alive && !b.exited) || b.primary);
        }
    }

    fn ground_contact(&mut self, si: usize, _dt: f64) {
        let b = &self.bodies[si];
        let mut lowest = f64::MAX;
        let mut lp = V2::ZERO;
        for c in b.cells.iter().filter(|c| c.alive) {
            let p = b.cell_world(c);
            if p.y < lowest {
                lowest = p.y;
                lp = p;
            }
        }
        let floor = self.cell_mm * 1.5;
        if lowest >= floor {
            return;
        }
        let vp = b.point_vel(lp);
        let n = V2::new(0.0, 1.0);
        let vn = vp.dot(n);
        let r = (lp - b.com_world()) * 1e-3;
        // Impact force for fracture: the impulse acts over the elastic wave transit
        // time across the body (gives the classic rho * c * dv / 2 impact stress).
        let (size_m, c_wave) = {
            let b = &self.bodies[si];
            let m = b.cells.iter().find(|c| c.alive).map(|c| c.mat).unwrap_or(0);
            (
                2.0 * b.radius().max(self.cell_mm) * 1e-3,
                self.prop(m).c.max(100.0) as f64,
            )
        };
        let b = &mut self.bodies[si];
        b.pos.y += floor - lowest;
        if vn < 0.0 {
            let e = 0.2;
            let rn = r.cross(n);
            let j = -(1.0 + e) * vn / (1.0 / b.mass + rn * rn / b.inertia);
            let f = j / (2.0 * size_m / c_wave);
            if f > b.load_force.len() {
                b.load_force = n * f;
                b.load_at = lp;
            }
            let t = V2::new(vp.x, 0.0);
            let tl = t.len();
            let mut imp = n * j;
            if tl > 1e-6 {
                imp = imp - t * ((0.5 * j).min(tl * b.mass) / tl);
            }
            b.vel = b.vel + imp * (1.0 / b.mass);
            b.omega += r.cross(imp) / b.inertia;
            b.omega *= 0.9;
        }
    }

    /// Loose chunks (and broken-off shell pieces) crack when the bulk stress of the
    /// latest impact, F * rho * L / m (the force carried through the body's
    /// cross-section), exceeds the UTS of their weakest material. The crack walks
    /// from the load point along the load direction through the weakest neighbouring
    /// cells; the pieces become separate chunks, tiny ones become particles. Later
    /// impacts can split the pieces again, down to single particles.
    #[inline(never)]
    fn maybe_fracture(&mut self, si: usize) {
        let cell = self.cell_mm;
        let (f, at) = {
            let b = &mut self.bodies[si];
            let r = (b.load_force, b.load_at);
            b.load_force = V2::ZERO;
            r
        };
        let fl = f.len();
        let b = &self.bodies[si];
        if fl <= 0.0 || (b.kind == BodyKind::Shell && b.primary) || !b.alive {
            return;
        }
        let dir = f * (1.0 / fl);
        let (mut uts_min, mut rho_sum, mut n) = (f64::MAX, 0.0, 0usize);
        let (mut lo, mut hi) = (f64::MAX, f64::MIN);
        for c in b.cells.iter().filter(|c| c.alive) {
            let pr = self.prop(c.mat);
            uts_min = uts_min.min(pr.uts_pa as f64 * c.integ.clamp(0.05, 1.0) as f64);
            rho_sum += pr.rho as f64;
            n += 1;
            let s = b.cell_world(c).dot(dir);
            lo = lo.min(s);
            hi = hi.max(s);
        }
        if n == 0 {
            return;
        }
        let length_m = (hi - lo + cell) * 1e-3;
        let sigma = fl * (rho_sum / n as f64) * length_m / b.mass.max(1e-9);
        if sigma <= self.params.chunk_fracture_k as f64 * uts_min {
            return;
        }
        let mut crack: Vec<usize> = Vec::new();
        if n <= 3 {
            crack.extend((0..b.cells.len()).filter(|&i| b.cells[i].alive));
        } else {
            // Lattice lookup.
            let (mut amin, mut amax, mut bmin, mut bmax) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
            for c in &b.cells {
                amin = amin.min(c.ka);
                amax = amax.max(c.ka);
                bmin = bmin.min(c.kb);
                bmax = bmax.max(c.kb);
            }
            let na = (amax - amin + 1) as usize;
            let nb = (bmax - bmin + 1) as usize;
            let mut lut = vec![u32::MAX; na * nb];
            for (ci, c) in b.cells.iter().enumerate() {
                if c.alive {
                    lut[(c.ka - amin) as usize * nb + (c.kb - bmin) as usize] = ci as u32;
                }
            }
            let at_lat = |a: i32, bb: i32| -> Option<usize> {
                if a < amin || a > amax || bb < bmin || bb > bmax {
                    return None;
                }
                let v = lut[(a - amin) as usize * nb + (bb - bmin) as usize];
                (v != u32::MAX).then_some(v as usize)
            };
            // Start at the alive cell nearest the load point.
            let start = (0..b.cells.len())
                .filter(|&i| b.cells[i].alive)
                .min_by(|&x, &y| {
                    let dx = (b.cell_world(&b.cells[x]) - at).len2();
                    let dy = (b.cell_world(&b.cells[y]) - at).len2();
                    dx.partial_cmp(&dy).unwrap().then(x.cmp(&y))
                })
                .unwrap();
            // Load direction in the body's lattice frame, jittered.
            let d = b.dir();
            let jit = self.rng.normal() as f64 * 0.35;
            let (ux, uy) = (dir.dot(d), dir.dot(d.perp()));
            let (s, c) = jit.sin_cos();
            let u = V2::new(ux * c - uy * s, ux * s + uy * c);
            let strength = |ci: usize| -> f64 {
                let c = &b.cells[ci];
                let h = ((c.ka as u32).wrapping_mul(0x9E37_79B1)
                    ^ (c.kb as u32).wrapping_mul(0x85EB_CA77))
                .wrapping_mul(0x2C1B_3C6D)
                    >> 16;
                let noise = (h & 0xFFFF) as f64 / 65535.0;
                self.prop(c.mat).uts_pa as f64 * c.integ.max(0.0) as f64 * (0.7 + 0.6 * noise)
            };
            crack.push(start);
            let max_steps = (na + nb) * 2;
            for sign in [1.0, -1.0] {
                let step = u * sign;
                let side = step.perp();
                let (mut fa, mut fb) = (b.cells[start].ka as f64, b.cells[start].kb as f64);
                let mut misses = 0;
                for _ in 0..max_steps {
                    fa += step.x;
                    fb += step.y;
                    let mut best: Option<(f64, usize)> = None;
                    for k in [-1.0, 0.0, 1.0] {
                        let a = (fa + side.x * k).round() as i32;
                        let bb = (fb + side.y * k).round() as i32;
                        if let Some(ci) = at_lat(a, bb)
                            && !crack.contains(&ci)
                        {
                            let s = strength(ci);
                            if best.is_none_or(|(bs, _)| s < bs) {
                                best = Some((s, ci));
                            }
                        }
                    }
                    match best {
                        Some((_, ci)) => {
                            misses = 0;
                            crack.push(ci);
                            fa = 0.5 * (fa + b.cells[ci].ka as f64);
                            fb = 0.5 * (fb + b.cells[ci].kb as f64);
                        }
                        None => {
                            misses += 1;
                            if misses >= 2 {
                                break;
                            }
                        }
                    }
                }
            }
        }
        let before = self.bodies.len();
        for &ci in &crack {
            self.bodies[si].cells[ci].integ = 0.0;
        }
        self.fail_shell_cells(si);
        let pieces =
            (self.bodies.len() - before) as u32 + self.bodies[si].alive_cells().min(1) as u32;
        if self.bodies[si].alive_cells() == 0 {
            self.bodies[si].alive = false;
        }
        self.emit(
            at,
            EventKind::ChunkFracture {
                cells: crack.len() as u32,
                pieces,
            },
        );
    }

    /// A chunk at rest becomes solid cells again.
    pub(crate) fn settle_body(&mut self, si: usize) {
        let cells: Vec<(V2, crate::data::MatId, f32, f32, u16)> = {
            let b = &self.bodies[si];
            b.cells
                .iter()
                .filter(|c| c.alive)
                .map(|c| (b.cell_world(c), c.mat, c.integ, c.temp, c.owner))
                .collect()
        };
        let mut placed = 0u32;
        let mut centre = V2::ZERO;
        for (p, m, integ, temp, owner) in cells {
            let Some((i, j)) = self.grid.cell_at(p.x, p.y) else {
                continue;
            };
            if i == 0 || j == 0 || i >= self.grid.w - 1 || j >= self.grid.h - 1 {
                continue;
            }
            let k = self.grid.idx(i, j);
            if self.grid.mat[k] != AIR {
                continue;
            }
            self.grid.mat[k] = m;
            self.grid.owner[k] = owner;
            self.grid.cover[k] = 1.0;
            self.grid.integ[k] = integ.max(0.05);
            self.grid.temp[k] = temp;
            if temp > crate::grid::AMBIENT_K + 3.0 {
                self.grid.heat_flag(i, j);
            }
            self.grid.touch(i, j);
            placed += 1;
            centre = centre + p;
        }
        if placed > 0 {
            let c = centre * (1.0 / placed as f64);
            if let Some((ci, cj)) = self.grid.cell_at(c.x, c.y) {
                let r = (self.bodies[si].caliber_mm.max(40.0) / self.cell_mm) as usize + 4;
                self.grid.recompute_normals(ci, cj, r);
            }
            self.update_dt_fine();
            self.emit(c, EventKind::ChunkSettled { cells: placed });
        }
        self.bodies[si].alive = false;
    }
}

#[cfg(test)]
mod tests {
    use crate::events::EventKind;
    use crate::geom::V2;
    use crate::params::{Resolution, SimParams};
    use crate::range::{PlateSpec, RangeSetup};
    use crate::{AIR, GameData, Sim};

    /// Cut a 48 mm block loose and throw it at the ground. Returns (fractures, debris, hash).
    fn drop_block(material: &str, cell: f32, speed: f64) -> (usize, usize, u64) {
        let data = GameData::embedded();
        let setup = RangeSetup {
            resolution: Resolution { cell_mm: cell },
            plates: vec![PlateSpec {
                material: material.into(),
                thickness_mm: 48.0,
                height_mm: 48.0,
                angle_deg: 0.0,
                center: V2::new(800.0, 120.0),
            }],
        };
        let mut sim = Sim::new(&data, SimParams::default(), &setup, 3);
        let ks: Vec<usize> = (0..sim.grid.mat.len())
            .filter(|&k| sim.grid.mat[k] != AIR)
            .collect();
        sim.cells_to_chunk(&ks, None, V2::new(0.0, -speed));
        while sim.time < 0.03 && sim.bodies.iter().any(|b| b.alive && !b.exited) {
            sim.step();
        }
        let fractures = sim
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::ChunkFracture { .. }))
            .count();
        (fractures, sim.debris.len(), sim.state_hash())
    }

    /// Throw a 16 mm block at a 20 mm RHA plate. Returns (chunk cells that ended up
    /// behind the plate, plate cells destroyed).
    fn throw_block(cell: f32, speed: f64) -> (usize, usize) {
        let data = GameData::embedded();
        let setup = RangeSetup {
            resolution: Resolution { cell_mm: cell },
            plates: vec![
                PlateSpec {
                    material: "rha".into(),
                    thickness_mm: 20.0,
                    height_mm: 300.0,
                    angle_deg: 0.0,
                    center: V2::new(800.0, 400.0),
                },
                PlateSpec {
                    material: "rha".into(),
                    thickness_mm: 16.0,
                    height_mm: 16.0,
                    angle_deg: 0.0,
                    center: V2::new(600.0, 400.0),
                },
            ],
        };
        let mut sim = Sim::new(&data, SimParams::default(), &setup, 5);
        let xr = 810.0 + cell as f64;
        let ks: Vec<usize> = (0..sim.grid.mat.len())
            .filter(|&k| sim.grid.owner[k] == 2)
            .collect();
        sim.cells_to_chunk(&ks, None, V2::new(speed, 0.0));
        while sim.time < 0.004 {
            sim.step();
        }
        let behind = sim
            .bodies
            .iter()
            .filter(|b| b.alive && !b.exited)
            .flat_map(|b| {
                b.cells
                    .iter()
                    .filter(|c| c.alive)
                    .map(move |c| b.cell_world(c))
            })
            .filter(|p| p.x > xr)
            .count();
        // Settled pieces behind the plate count too.
        let settled_behind = (0..sim.grid.mat.len())
            .filter(|&k| sim.grid.mat[k] != AIR && sim.grid.owner[k] == 2)
            .filter(|&k| sim.grid.center_mm(k % sim.grid.w, k / sim.grid.w).x > xr)
            .count();
        (behind + settled_behind, sim.report.cells_destroyed)
    }

    /// Chunks move with the same swept rule as shells: they cannot skip through a
    /// plate between steps, however fast; they only get behind it by breaking it.
    #[test]
    fn chunks_never_tunnel_through_plates() {
        for cell in [2.0, 4.0, 8.0] {
            for speed in [150.0, 800.0, 2500.0, 6000.0] {
                let (behind, destroyed) = throw_block(cell, speed);
                println!(
                    "{cell} mm {speed} m/s: {behind} chunk cells behind, {destroyed} plate cells destroyed"
                );
                assert!(
                    behind == 0 || destroyed > 0,
                    "{cell} mm, {speed} m/s: chunk behind an intact plate"
                );
                if speed <= 150.0 {
                    assert_eq!(behind, 0, "{cell} mm: a slow chunk must stay in front");
                }
            }
        }
    }

    #[test]
    fn chunks_crack_on_hard_impacts_only() {
        for cell in [2.0, 4.0, 8.0] {
            assert_eq!(
                drop_block("rha", cell, 5.0).0,
                0,
                "{cell} mm: a 5 m/s drop must not break RHA"
            );
            let (fast, debris, h1) = drop_block("rha", cell, 400.0);
            assert!(
                fast >= 1 && debris > 0,
                "{cell} mm: a 400 m/s impact should crack RHA"
            );
            assert_eq!(
                h1,
                drop_block("rha", cell, 400.0).2,
                "fracture must be deterministic"
            );
            assert!(
                drop_block("ceramic", cell, 40.0).0 >= 1,
                "{cell} mm: brittle ceramic should crack at 40 m/s"
            );
        }
    }
}
