//! Rigid chunks: shear plugs, broken-off plate pieces and shell fragments, plus
//! settling chunks back into the grid and ground contact.

use crate::data::AIR;
use crate::events::EventKind;
use crate::geom::V2;
use crate::nose::NosePush;
use crate::shell::{Body, BodyKind, strip_area};
use crate::sim::Sim;

/// Ways a plug can go that are tried besides straight ahead.
const WAYS_OUT: usize = 4;

/// What is left of a plate ahead of a nose.
struct Ahead {
    owner: u16,
    /// Solid material, and where it ends, mm.
    mm: f64,
    to: f64,
    /// Its mean yield strength, Pa.
    yield_pa: f64,
}

impl Sim {
    /// March from `nose` along `u` through the plate there. None if there is nothing at the nose
    /// (any more): it cannot push on what lies further ahead.
    fn ahead_of(&self, nose: V2, u: V2) -> Option<Ahead> {
        let cell = self.cell_mm;
        let step = cell * 0.5;
        let mut t = -cell;
        let (mut owner, mut mm, mut to) = (None, 0.0, 0.0);
        let (mut strength, mut samples, mut air_run) = (0.0, 0.0, 0.0);
        while t < 600.0 {
            let p = nose + u * t;
            let Some((i, j)) = self.grid.cell_at(p.x, p.y) else {
                break;
            };
            let k = self.grid.idx(i, j);
            let m = self.grid.mat[k];
            if m != AIR {
                owner.get_or_insert(self.grid.owner[k]);
                air_run = 0.0;
                mm += step * self.grid.cover[k] as f64;
                let mp = &self.data.materials[m as usize - 1];
                strength += mp.yield_mpa as f64 * 1e6 * self.grid.integ[k].max(0.0) as f64;
                samples += 1.0;
                to = t;
            } else if owner.is_none() && t > cell {
                return None;
            } else if owner.is_some() {
                air_run += step;
                if air_run > cell {
                    break;
                }
            }
            t += step;
        }
        let yield_pa = strength / samples;
        let owner = owner.filter(|_| mm > 0.0)?;
        Some(Ahead {
            owner,
            mm,
            to,
            yield_pa,
        })
    }

    /// Shear plugging: if what the nose pushes the plate ahead of it with exceeds the shear
    /// capacity of the material left there (tau * pi * d * h), the plug is punched out as a
    /// chunk. (Not what it still pushes on a plate it has bored through: that does not shear a
    /// liner behind it.)
    #[inline(never)]
    pub(crate) fn try_plug(&mut self, si: usize, push: &NosePush, dt: f64) {
        let cell = self.cell_mm;
        let (vel, nose, d, m_s) = {
            let s = &self.bodies[si];
            (s.vel, s.nose_world(), 2.0 * s.penetrator_radius(), s.mass)
        };
        let sp = vel.len();
        if sp < 20.0 {
            return;
        }
        let vh = vel * (1.0 / sp);
        if push.from.is_empty() {
            return;
        }
        // The plate lets go the weakest way between straight ahead and square out of its rear
        // face: what the nose pushes that way with, against what is left to shear there.
        let Some(ahead) = self.ahead_of(nose, vh) else {
            return;
        };
        let owner = ahead.owner;
        // (The face it came in by: past the middle the nearest one is the rear.)
        let face = self.bodies[si].met.iter().find(|m| m.owner == owner);
        let turn = face.map_or(0.0, |m| vh.cross(-m.face).atan2(vh.dot(-m.face)));
        let pushed = |u: V2| -> f64 {
            let on_it = push.from.iter().filter(|f| f.0 == owner);
            on_it.map(|f| -f.1.dot(u)).sum()
        };
        let cap = |w: &Ahead| {
            self.params.plug_shear_k as f64 * w.yield_pa * std::f64::consts::PI * d * w.mm * 1e-6
        };
        let mut best = (pushed(vh) / cap(&ahead), vh, ahead);
        if turn.abs() < std::f64::consts::FRAC_PI_2 {
            for q in 1..=WAYS_OUT {
                let u = vh.rotate(turn * q as f64 / WAYS_OUT as f64);
                let Some(w) = self.ahead_of(nose, u).filter(|w| w.owner == owner) else {
                    continue;
                };
                let over = pushed(u) / cap(&w);
                if over > best.0 {
                    best = (over, u, w);
                }
            }
        }
        let (over, way, ahead) = best;
        if over <= 1.0 {
            return;
        }
        let (h, t_end, hold) = (ahead.mm, ahead.to, cap(&ahead));
        // (How fast the nose comes that way. From here on `vh` is the way the plug goes.)
        let (sp, vh) = (vel.dot(way), way);
        if sp < 20.0 {
            return;
        }
        // The plug does not let go at once: shear bands run round it while the nose
        // keeps pushing, so it forms over the time the nose takes to advance about a
        // third of the remaining thickness (faster the harder it is pushed). Until then
        // the band cells weaken and the crater response bulges the rear face.
        let rate = (over - 1.0).min(2.0) * sp / (h.max(cell) / 3.0 * 1e-3);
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
                let (i, j) = self.grid.ij(k);
                self.grid.touch(i, j);
            }
        }
        if progress < 1.0 || ks.len() < 2 {
            return;
        }
        // Cut free: the band breaks up, the plug goes as a chunk. The plug drags the band
        // along, and the nose drives it outward: material a nose pushes aside moves away from
        // the centre of its tip, at the speed the tip comes toward it, falling off with the
        // square of the distance (see `crater`).
        let tip = nose - vh * r;
        for &k in &band {
            let rel = self.grid.center_of(k) - tip;
            let far = rel.len().max(r);
            let outward = side * (rel.dot(side) / far);
            let aside = outward * (sp * (rel.dot(vh) / far).max(0.0) * (r / far).powi(2));
            if self.grid.mat[k] != AIR {
                let (i, j) = self.grid.ij(k);
                self.break_cell(i, j, vh * (sp * 0.4) + aside, sp);
            }
        }
        self.bodies[si].plug_progress = 0.0;
        // Real 3D plug mass: strip of a cylinder of diameter d through each cell.
        let mut m_p = 0.0;
        for &k in &ks {
            let lat = (self.grid.center_of(k) - nose).dot(side);
            let area = strip_area(r, lat - cell * 0.5, lat + cell * 0.5);
            m_p += self.prop(self.grid.mat[k]).rho as f64
                * self.grid.cover[k] as f64
                * area
                * cell
                * 1e-9;
        }
        // Momentum shared with the plug, minus what is still owed of the work of shearing it out:
        // that is half the plate's hold times its thickness, as the bands give way, and the plate
        // has pushed back on the nose for a third of the way already while they formed.
        let v_new = m_s * sp / (m_s + m_p);
        let owed = hold * h * 1e-3 * (1.0 / 2.0 - 1.0 / 3.0);
        let ke = 0.5 * (m_s + m_p) * v_new * v_new;
        let v_after = ((ke - owed).max(0.0) * 2.0 / (m_s + m_p)).sqrt();
        let vel_after = vh * v_after;
        self.bodies[si].vel = vel + vh * (v_after - sp);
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
        let mut cells = Vec::with_capacity(ks.len());
        let mut vsum = V2::ZERO;
        for &k in ks {
            let (i, j) = self.grid.ij(k);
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
                cover as f32,
            ));
        }
        let v = if plug_axis.is_some() {
            vel
        } else {
            vel + vsum * (1.0 / ks.len() as f64)
        };
        let spin = (self.rng.f64() - 0.5) * 200.0;
        let mut body = Body::chunk(&cells, v, spin, 2.0 * cell, cell);
        body.plug = plug_axis.is_some();
        for &k in ks {
            let (i, j) = self.grid.ij(k);
            self.grid.clear_cell(i, j);
            self.removed_since_islands += 1;
        }
        for &k in ks {
            let (i, j) = self.grid.ij(k);
            self.grid.recompute_normals(i, j, 2);
        }
        self.report.cells_destroyed += ks.len();
        self.add_body(body);
    }

    /// Put a loose block of `na` x `nb` cells into the world (tests, tools).
    pub fn add_block(&mut self, at: V2, na: i32, nb: i32, material: &str, vel: V2) {
        let Some(m) = self.data.material_id(material) else {
            return;
        };
        let cell = self.cell_mm;
        let area = cell * Self::DEBRIS_DEPTH_MM as f64;
        let mass = self.prop(m).rho as f64 * area * cell * 1e-9;
        let mut cells = Vec::new();
        for i in 0..na {
            for j in 0..nb {
                let p = at + V2::new(i as f64, j as f64) * cell;
                cells.push((p, m, mass, area, 1.0, crate::grid::AMBIENT_K, 0, i, j, 1.0));
            }
        }
        self.add_body(Body::chunk(&cells, vel, 0.0, 2.0 * cell, cell));
    }

    /// Per-step housekeeping for bodies: ground contact, settling, removal.
    #[inline(never)]
    pub(crate) fn maintain_bodies(&mut self, dt: f64) {
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            // Asleep already: nothing to do (but one that stopped this very step may be
            // small enough to settle).
            if !b.alive || b.exited || (b.asleep && b.keeps_body()) {
                continue;
            }
            self.ground_contact(si, dt);
            self.maybe_fracture(si);
            if !self.bodies[si].alive {
                continue;
            }
            self.rest_body(si, dt);
            self.bodies[si].touching = false;
        }
        // Drop dead bodies, but keep the primary for the report.
        if self.bodies.len() > 8
            && self.bodies.iter().filter(|b| !b.alive || b.exited).count() * 2 > self.bodies.len()
        {
            self.bodies.retain(|b| (b.alive && !b.exited) || b.primary);
        }
    }

    fn ground_contact(&mut self, si: usize, dt: f64) {
        let floor = self.cell_mm * 1.5;
        let b = &self.bodies[si];
        let fr = b.frame();
        if fr.com.y - b.radius() >= floor {
            return;
        }
        self.bodies[si].fresh_shape();
        let b = &self.bodies[si];
        let mut lowest = f64::MAX;
        let mut lp = V2::ZERO;
        for &ci in &b.shape.rim {
            let p = fr.world(&b.cells[ci as usize]);
            if p.y < lowest {
                lowest = p.y;
                lp = p;
            }
        }
        if lowest >= floor {
            return;
        }
        let n = V2::new(0.0, 1.0);
        let vp = b.point_vel(lp);
        let vn = vp.dot(n);
        let inv = b.inv_mass_at(lp, n);
        let transit = self.transit_time(si);
        let b = &mut self.bodies[si];
        b.touching = true;
        b.pos.y += floor - lowest;
        if vn < 0.0 {
            // A knock bounces a little and loses spin; lying or rocking does not bounce.
            let knock = vn < -1.0;
            let j = -(if knock { 1.2 } else { 1.0 }) * vn / inv;
            let f = j / transit;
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
            b.apply_impulse(lp, imp);
            b.source_speed = b.source_speed.max(b.top_speed());
            b.omega *= if knock { 0.9 } else { (-dt / 0.1).exp() };
        }
    }

    /// Whether a shell bends, erodes or shatters against a plate is settled where they touch
    /// (`step_body`), for as long as it exists. What can crack it here is another shell running
    /// into it, hard enough to break its penetrator.
    ///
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
            let load = (b.load_force, b.load_at);
            let strike = std::mem::take(&mut b.strike);
            b.load_force = V2::ZERO;
            if b.kind == BodyKind::Shell {
                strike
            } else {
                load
            }
        };
        let fl = f.len();
        let b = &self.bodies[si];
        if fl <= 0.0 || !b.alive {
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
        if b.kind == BodyKind::Shell
            && let Some(m) = b.extent.pen_mat
        {
            // (Its cap, its carrier or a cell worn thin give way without the core breaking.)
            uts_min = self.prop(m).uts_pa as f64;
        }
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

    /// A body at rest becomes solid cells again. Its quad mesh (what was drawn while it
    /// moved) is rasterized onto the grid by coverage, so the settled shape is the shape
    /// it had, with no holes at any angle or bend, and coverage is scaled so the slice
    /// area of material (hence its mass) is the same before and after.
    pub(crate) fn settle_body(&mut self, si: usize) {
        let (w, h) = (self.grid.w, self.grid.h);
        let (raster, target) = {
            let b = &self.bodies[si];
            let target: f64 = b
                .cells
                .iter()
                .filter(|c| c.alive)
                .map(|c| c.slice_area() as f64)
                .sum();
            (b.raster(self.cell_mm, w, h), target)
        };
        // Only empty cells inside the border can take material.
        let mut cover: Vec<f64> = raster
            .iter()
            .map(|r| {
                let open = r.i > 0
                    && r.j > 0
                    && r.i < w - 1
                    && r.j < h - 1
                    && self.grid.mat[self.grid.idx(r.i, r.j)] == AIR;
                if open { r.cover as f64 } else { 0.0 }
            })
            .collect();
        // Scale to the body's slice area; cells cannot hold more than full, so what
        // they cannot take goes to the partly covered ones.
        for _ in 0..6 {
            let sum: f64 = cover.iter().sum();
            let deficit = target - sum;
            if sum <= 0.0 || deficit.abs() < 1e-3 * target.max(1.0) {
                break;
            }
            let room: f64 = cover.iter().filter(|&&c| c > 0.0 && c < 1.0).sum();
            let base = if deficit > 0.0 && room > 0.0 {
                room
            } else {
                sum
            };
            let f = 1.0 + deficit / base;
            for c in cover.iter_mut().filter(|c| **c > 0.0) {
                if deficit < 0.0 || *c < 1.0 {
                    *c = (*c * f).clamp(0.0, 1.0);
                }
            }
        }
        let mut placed = 0u32;
        let mut centre = V2::ZERO;
        for (r, &cv) in raster.iter().zip(&cover) {
            if cv < 0.02 {
                continue;
            }
            let (m, integ, owner) = {
                let c = &self.bodies[si].cells[r.cell];
                (c.mat, c.integ, c.owner)
            };
            let (i, j) = (r.i, r.j);
            let k = self.grid.idx(i, j);
            self.grid.set_mat(k, m);
            self.grid.owner[k] = owner;
            self.grid.cover[k] = cv as f32;
            self.grid.integ[k] = integ.max(0.05);
            self.grid.temp[k] = r.temp.min(self.props[m as usize].melt_k);
            if r.temp > crate::grid::AMBIENT_K + 3.0 {
                self.grid.heat_flag(i, j);
            }
            self.grid.touch(i, j);
            placed += 1;
            centre = centre + self.grid.center_mm(i, j);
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
            dummies: Vec::new(),
            tanks: Vec::new(),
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
        let ks: Vec<usize> = sim
            .grid
            .solid_cells()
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
            dummies: Vec::new(),
            tanks: Vec::new(),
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
        let ks: Vec<usize> = sim
            .grid
            .solid_cells()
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
        let settled_behind = sim
            .grid
            .solid_cells()
            .filter(|&k| sim.grid.mat[k] != AIR && sim.grid.owner[k] == 2)
            .filter(|&k| sim.grid.center_of(k).x > xr)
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

    /// Settle `body` into an empty grid; returns (sim, body before settling).
    fn settle_one(cell: f32, body: crate::Body) -> (Sim, crate::Body) {
        let data = GameData::embedded();
        let setup = RangeSetup {
            dummies: Vec::new(),
            tanks: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: Vec::new(),
        };
        let mut sim = Sim::new(&data, SimParams::default(), &setup, 1);
        sim.bodies.push(body.clone());
        let si = sim.bodies.len() - 1;
        sim.settle_body(si);
        (sim, body)
    }

    fn shell_at(cell: f32, deg: f64, bend: f64) -> crate::Body {
        let data = GameData::embedded();
        let def = data.shell("ap").unwrap().clone();
        let mut b = crate::Body::new(
            &def,
            &data,
            cell as f64,
            V2::new(700.3, 450.7),
            V2::new(0.0, 0.0),
            deg.to_radians(),
        );
        // Plastic bend: the part ahead of the centre of mass turned about it.
        let pivot = b.com;
        let (sn, cs) = bend.sin_cos();
        for c in b.cells.iter_mut().filter(|c| c.a > pivot.x) {
            let (ra, rb) = (c.a - pivot.x, c.b - pivot.y);
            c.a = pivot.x + ra * cs - rb * sn;
            c.b = pivot.y + ra * sn + rb * cs;
        }
        b
    }

    fn chunk_at(cell: f32, deg: f64) -> crate::Body {
        let data = GameData::embedded();
        let setup = RangeSetup {
            dummies: Vec::new(),
            tanks: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: vec![PlateSpec {
                material: "rha".into(),
                thickness_mm: 40.0,
                height_mm: 90.0,
                angle_deg: 25.0,
                center: V2::new(700.0, 450.0),
            }],
        };
        let mut sim = Sim::new(&data, SimParams::default(), &setup, 3);
        let ks: Vec<usize> = sim
            .grid
            .solid_cells()
            .filter(|&k| sim.grid.mat[k] != AIR)
            .collect();
        sim.cells_to_chunk(&ks, None, V2::ZERO);
        let mut b = sim.bodies.pop().unwrap();
        b.angle += deg.to_radians();
        b
    }

    /// Empty cells inside the settled shape (not reachable from outside through air).
    fn interior_holes(sim: &Sim) -> usize {
        let g = &sim.grid;
        let solid: Vec<usize> = g.solid_cells().filter(|&k| g.mat[k] != AIR).collect();
        let (mut i0, mut i1, mut j0, mut j1) = (usize::MAX, 0, usize::MAX, 0);
        for &k in &solid {
            let (i, j) = g.ij(k);
            i0 = i0.min(i);
            i1 = i1.max(i);
            j0 = j0.min(j);
            j1 = j1.max(j);
        }
        let (i0, j0, i1, j1) = (i0 - 1, j0 - 1, i1 + 1, j1 + 1);
        let bw = i1 - i0 + 1;
        let mut seen = vec![false; bw * (j1 - j0 + 1)];
        let mut stack = vec![(i0, j0)];
        seen[0] = true;
        while let Some((i, j)) = stack.pop() {
            for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                let (ni, nj) = (i as i64 + di, j as i64 + dj);
                if ni < i0 as i64 || nj < j0 as i64 || ni > i1 as i64 || nj > j1 as i64 {
                    continue;
                }
                let (ni, nj) = (ni as usize, nj as usize);
                let s = (nj - j0) * bw + (ni - i0);
                if !seen[s] && g.mat[g.idx(ni, nj)] == AIR {
                    seen[s] = true;
                    stack.push((ni, nj));
                }
            }
        }
        let mut holes = 0;
        for j in j0..=j1 {
            for i in i0..=i1 {
                if g.mat[g.idx(i, j)] == AIR && !seen[(j - j0) * bw + (i - i0)] {
                    holes += 1;
                }
            }
        }
        holes
    }

    fn check_settled(label: &str, sim: &Sim, before: &crate::Body, bent: bool) {
        let g = &sim.grid;
        assert_eq!(
            interior_holes(sim),
            0,
            "{label}: holes inside the settled body"
        );
        // Mass (slice area times density) is the same before and after.
        let rho = |m: crate::data::MatId| sim.data.mat(m).density as f64;
        let m_before: f64 = before
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| rho(c.mat) * c.slice_area() as f64)
            .sum();
        let m_after: f64 = g
            .solid_cells()
            .filter(|&k| g.mat[k] != AIR)
            .map(|k| rho(g.mat[k]) * g.cover[k] as f64)
            .sum();
        let err = m_after / m_before - 1.0;
        assert!(
            err.abs() < 0.02,
            "{label}: mass changed by {:+.2}%",
            err * 100.0
        );
        // The settled outline is the live outline, within one cell.
        let cell = sim.cell_mm;
        let live: std::collections::BTreeSet<(i64, i64)> = before
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| {
                let p = before.cell_world(c);
                ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64)
            })
            .collect();
        let settled: std::collections::BTreeSet<(i64, i64)> = g
            .solid_cells()
            .filter(|&k| g.mat[k] != AIR)
            .map(|k| g.ij(k))
            .map(|(i, j)| (i as i64, j as i64))
            .collect();
        let near = |set: &std::collections::BTreeSet<(i64, i64)>, (i, j): (i64, i64)| {
            (-1..=1).any(|di| (-1..=1).any(|dj| set.contains(&(i + di, j + dj))))
        };
        // A bent body's mesh also covers the stretched outside of the bend, where the
        // rigidly turned cells leave a wedge between their centres: there the outline
        // is the drawn mesh.
        let quads = before.block_quads(cell, 1);
        let in_mesh = |(i, j): (i64, i64)| {
            (-1..=1).any(|di| {
                (-1..=1).any(|dj| {
                    let p = V2::new(
                        (i + di) as f64 * cell + 0.5 * cell,
                        (j + dj) as f64 * cell + 0.5 * cell,
                    );
                    quads.iter().any(|q| {
                        let c = q.corners;
                        crate::raster::in_tri(p, c[0], c[1], c[2])
                            || crate::raster::in_tri(p, c[0], c[2], c[3])
                    })
                })
            })
        };
        let stray = settled
            .iter()
            .filter(|&&p| !near(&live, p) && !(bent && in_mesh(p)))
            .count();
        let missing = live.iter().filter(|&&p| !near(&settled, p)).count();
        assert_eq!(stray, 0, "{label}: settled cells outside the live outline");
        assert_eq!(
            missing, 0,
            "{label}: live cells with nothing settled near them"
        );
    }

    #[test]
    fn settled_bodies_are_solid_and_keep_mass_and_shape() {
        for cell in [2.0f32, 4.0, 8.0] {
            for deg in (0..=90).step_by(5) {
                let deg = deg as f64;
                let (sim, b) = settle_one(cell, shell_at(cell, deg, 0.0));
                check_settled(&format!("shell {cell} mm {deg} deg"), &sim, &b, false);
                let (sim, b) = settle_one(cell, shell_at(cell, deg, 0.35));
                check_settled(&format!("bent shell {cell} mm {deg} deg"), &sim, &b, true);
                let (sim, b) = settle_one(cell, chunk_at(cell, deg));
                check_settled(&format!("chunk {cell} mm {deg} deg"), &sim, &b, false);
            }
        }
    }
}
