//! The plate's response around a penetrating nose, every substep.
//!
//! Contact pressure spreads into the plate around the nose like an expanding cavity:
//! stress falls off as (a / r)^2 from the nose (radius a), and the stress field adds
//! whatever the waves carry. Where that stress exceeds the material's flow stress the
//! plate yields, so the size of the damaged zone comes from the material: about
//! a * sqrt(p / Y). What the yielding does depends on how ductile the material is:
//!
//! - ductile steels flow: cells are pushed radially away from the nose, which at a
//!   free surface means they move out of the plate (a raised lip round the entry
//!   hole, a bulge and petals at the rear) and lose little integrity;
//! - harder, less ductile steels crack: damage runs out along a few radial lines;
//! - brittle ceramics crush: everything in a cone ahead of the nose is comminuted.
//!
//! Damage is plastic strain over the material's failure strain, so cells weaken
//! progressively and break (into debris) a little ahead of the nose. Cells breaking
//! near the entry face are thrown back out of the hole (splash).

use crate::geom::V2;
use crate::grid::CHUNK;
use crate::params::SLICE_MM;
use crate::{AIR, Sim};

impl Sim {
    /// Plate response around body `si`'s nose for one substep. `p_c`: peak contact
    /// pressure this substep, Pa.
    pub(crate) fn crater_response(&mut self, si: usize, p_c: f64, dt: f64) {
        // Contact heat owed to the wall this substep (spent below on the yielding wall).
        let q_wall = std::mem::take(&mut self.bodies[si].heat_wall_j);
        if p_c <= 0.0 {
            return;
        }
        let cell = self.cell_mm;
        let (nose, vh, v, a, half_width, n_e, face_pt, entry_seed) = {
            let s = &self.bodies[si];
            let sp = s.speed();
            if sp < 1.0 {
                return;
            }
            let vh = s.dir();
            (
                s.nose_world(),
                vh,
                s.vel.dot(vh).max(0.0),
                s.penetrator_radius().max(0.5 * cell),
                s.half_width(),
                s.contact_normal,
                s.contact_point,
                (s.contact_point.x * 7.31 + s.contact_point.y * 3.17).to_bits(),
            )
        };
        if v <= 0.0 {
            return;
        }
        // Centre of the nose's rounded tip.
        let c0 = nose - vh * a;
        let travel_mm = v * dt * 1000.0;
        let reach = 3.5 * a + cell;
        let g = &self.grid;
        let i0 = (((c0.x - reach) / cell).floor().max(1.0)) as usize;
        let j0 = (((c0.y - reach) / cell).floor().max(1.0)) as usize;
        let i1 = (((c0.x + reach) / cell).ceil() as usize).min(g.w - 2);
        let j1 = (((c0.y + reach) / cell).ceil() as usize).min(g.h - 2);
        // Crack directions for this contact episode (fixed per impact point).
        let mut h = entry_seed ^ 0x9e37_79b9_7f4a_7c15;
        let mut cracks = [0.0f64; 5];
        for c in cracks.iter_mut() {
            h ^= h << 13;
            h ^= h >> 7;
            h ^= h << 17;
            // Forward half-plane: cracks run on into the plate and out to the sides.
            *c = ((h % 10_000) as f64 / 10_000.0 - 0.5) * 2.8;
        }
        let params = &self.params;
        let (dmg_k, flow_k) = (params.crater_damage_k as f64, params.crater_flow_k as f64);
        let half = 0.5 * cell;
        let mut breaks: Vec<(usize, usize, V2)> = Vec::new();
        let mut moves: Vec<(usize, usize)> = Vec::new();
        // Wall cells beside the nose that yield this substep, weighted by plastic work.
        let mut heated: Vec<(usize, usize, f64)> = Vec::new();
        let gw = self.grid.stride();
        let mut yields = vec![false; (i1 + 1).saturating_sub(i0)];
        let mut row: Vec<usize> = Vec::with_capacity(yields.len());
        for j in j0..=j1 {
            if i0 > i1 {
                break;
            }
            // Most cells in reach carry too little stress to yield: sort those out first,
            // a row at a time (the margin keeps rounding from deciding).
            // (From chunk to chunk: that is how cells lie in memory.)
            let mut at = i0;
            while at <= i1 {
                let k = self.grid.idx(at, j);
                let n = (CHUNK - at % CHUNK).min(i1 + 1 - at);
                self.coef.refresh(&self.grid, &self.props, k, n);
                let (flow, p) = (&self.coef.flow.run(k)[..n], &self.grid.p.run(k)[..n]);
                let dy = ((j as f64 + 0.5) * cell - c0.y) as f32;
                let (a2, pa2) = ((a * a) as f32, (p_c * a * a) as f32);
                let (cx, cellf) = (c0.x as f32, cell as f32);
                let yields = &mut yields[at - i0..at - i0 + n];
                for x in 0..n {
                    let dx = ((at + x) as u32 as f32 + 0.5) * cellf - cx;
                    let bound = flow[x] * 0.9999;
                    yields[x] =
                        (p[x].abs() * 1e6 >= bound) | (pa2 >= bound * (dx * dx + dy * dy).max(a2));
                }
                at += n;
            }
            row.clear();
            for (b, block) in yields.chunks(8).enumerate() {
                // (Compared as one word: most blocks have none.)
                if block.as_array() == Some(&[false; 8]) {
                    continue;
                }
                let on = block.iter().enumerate().filter(|(_, y)| **y);
                row.extend(on.map(|(x, _)| i0 + b * 8 + x));
            }
            for &i in &row {
                let k = self.grid.idx(i, j);
                let m = self.grid.mat[k];
                if m == AIR {
                    continue;
                }
                let q = self.grid.center_mm(i, j);
                let rel = q - c0;
                let field = self.grid.p[k].abs() as f64 * 1e6;
                let tp = &self.props[m as usize];
                let b = tp.brittleness as f64;
                let flow = tp.flow_pa();
                let strain_fail = (tp.strain_fail as f64).max(1e-3);
                let r = rel.len();
                if r > reach || r < 1e-6 {
                    continue;
                }
                let er = rel * (1.0 / r);
                let cos_t = er.dot(vh);
                // Well behind the tip is the hole wall along the body: not loaded here.
                if cos_t < -0.35 {
                    continue;
                }
                let sigma_contact = p_c * (a / r.max(a)).powi(2);
                let over = (sigma_contact.max(field) / flow - 1.0).clamp(0.0, 4.0);
                if over <= 0.0 {
                    continue;
                }
                // Plastic strain increment for this substep.
                let de = over * travel_mm / r.max(a);
                // Where brittle damage goes: a crushed cone for ceramics, radial cracks
                // for hard steels, everywhere for ductile ones.
                // Cracks radiate from the impact point, fixed in the plate.
                let s_cone = ((b - 0.5) / 0.4).clamp(0.0, 1.0);
                let s_crack = (b / 0.2).clamp(0.0, 1.0) * (1.0 - s_cone);
                let crack = if s_crack > 0.0 {
                    let from_hit = q - face_pt;
                    let theta = vh.cross(from_hit).atan2(vh.dot(from_hit));
                    cracks
                        .iter()
                        .map(|&c| (-((theta - c) / 0.12).powi(2)).exp())
                        .fold(0.0, f64::max)
                } else {
                    0.0
                };
                let cone = if cos_t > (65f64).to_radians().cos() {
                    1.0
                } else {
                    0.1
                };
                let w = (1.0 - s_crack - s_cone) + s_crack * (0.15 + 0.85 * crack) + s_cone * cone;
                let dd = dmg_k * de * w / strain_fail;
                // Brittle damage really weakens the material (comminuted ceramic resists
                // less: dwell, then penetration). Ductile yielding is the work the contact
                // resistance already pays for, so it is kept apart as `crush`: drawn as
                // damage, and it breaks cells off beside the path, but it does not make
                // the cell weaker against the nose. Cells in the path are left for the
                // nose to eat.
                // Every cell the nose's footprint touches counts as in the path (on a
                // coarse grid the edge cells sit at different fractions on each side;
                // breaking them on one side only would leave lopsided resistance and yaw
                // the shell).
                let lat_v = rel - vh * rel.dot(vh);
                let lat = lat_v.len();
                let in_path = lat < half_width + 0.5 * cell && cos_t > 0.0;
                let integ = &mut self.grid.integ[k];
                *integ -= (dd * b) as f32;
                // Crushed brittle material stays where it is as rubble that still resists:
                // the shell has to eat through it. (Rear-face break-up of the cone is the
                // stress field's job: spall.)
                if b > 0.5 {
                    *integ = integ.max(crate::sim::RUBBLE_INTEG);
                }
                let integ_now = *integ;
                if b > 0.5 && integ_now <= crate::sim::RUBBLE_INTEG + 0.05 {
                    self.crushed(k);
                }
                let crush = &mut self.grid.crush[k];
                *crush = (*crush + (dd * (1.0 - b)) as f32).min(if in_path { 0.9 } else { 1.0 });
                let broke = !in_path && (integ_now <= 0.0 || integ_now - *crush <= 0.0);
                self.grid.touch(i, j);
                if broke {
                    // Near the entry face material splashes back out of the hole.
                    let near_face = (q - face_pt).dot(n_e) > -2.0 * cell;
                    let vel = if near_face {
                        (n_e + er * 0.7).norm() * (v * 0.12)
                    } else {
                        er * (v * (0.03 + 0.15 * b))
                    };
                    breaks.push((i, j, vel));
                    continue;
                }
                // Ductile flow. Ahead of the nose material is pushed on radially (at the
                // rear face that is the bulge); beside it, sideways away from the axis;
                // near the entry face it is squeezed back out past the free surface,
                // which raises the lip.
                let e_lat = if lat > 1e-6 { lat_v * (1.0 / lat) } else { er };
                let depth = -(q - face_pt).dot(n_e);
                let dir = if cos_t > 0.5 {
                    er
                } else if depth < a && n_e.len2() > 0.5 {
                    (e_lat + n_e * (1.5 * (1.0 - depth.max(0.0) / a))).norm()
                } else {
                    e_lat
                };
                // The nose eats what is in its path; it does not shove it ahead.
                if in_path {
                    continue;
                }
                // Plastic work heats the wall beside the nose (cells ahead are about to
                // be cut and are heated by the contact itself).
                if cos_t < 0.6 {
                    heated.push((i, j, flow * de * self.grid.cover[k] as f64));
                }
                // Material near the nose moves at most as far as the nose does (the
                // displacement field of an expanding cavity falls off as (a/r)^2):
                // otherwise cells ahead outrun the nose and pile up as a snowplough.
                let du = dir
                    * (((1.0 - b) * flow_k * over).min(1.0) * travel_mm * (a / r.max(a)).powi(2));
                let (dx, dy) = (
                    self.grid.disp_x[k] + du.x as f32,
                    self.grid.disp_y[k] + du.y as f32,
                );
                self.grid.disp_x[k] = dx.clamp(-(cell as f32), cell as f32);
                self.grid.disp_y[k] = dy.clamp(-(cell as f32), cell as f32);
                let (ax, ay) = (dx.abs() as f64, dy.abs() as f64);
                if ax.max(ay) > half {
                    let tx = if dx > 0.0 { k + 1 } else { k - 1 };
                    let ty = if dy > 0.0 { k + gw } else { k - gw };
                    // Main direction first; if that is blocked, the other one (material
                    // squeezed sideways out past a free surface: the lip).
                    let order = if ax >= ay { [tx, ty] } else { [ty, tx] };
                    for to in order {
                        // Only out into free space, never toward the shell's axis, and never
                        // into the ring of air round the window (ground under a nose).
                        let (ti, tj) = self.grid.ij(to);
                        let inner =
                            ti > 0 && tj > 0 && ti + 1 < self.grid.w && tj + 1 < self.grid.h;
                        if inner && self.grid.mat[to] == AIR {
                            let t = self.grid.center_of(to) - c0;
                            let t_lat = (t - vh * t.dot(vh)).len();
                            if t_lat >= lat - 1e-6
                                && (cos_t > 0.5 || t.len() >= r - 1e-6 || t_lat > lat + 0.1)
                            {
                                moves.push((k, to));
                                break;
                            }
                        }
                    }
                }
            }
        }
        let cell_f = cell as f32;
        for (from, to) in moves {
            if self.grid.mat[to] != AIR
                || self.grid.mat[from] == AIR
                || self.body_in_the_way(to, self.grid.cover[from])
            {
                continue;
            }
            let (dxm, dym) = (self.grid.disp_x[from], self.grid.disp_y[from]);
            self.grid.move_cell(from, to);
            if to == from + 1 || to + 1 == from {
                self.grid.disp_x[to] = dxm - dxm.signum() * cell_f;
                self.grid.disp_y[to] = dym.clamp(-0.5 * cell_f, 0.5 * cell_f);
            } else {
                self.grid.disp_y[to] = dym - dym.signum() * cell_f;
                self.grid.disp_x[to] = dxm.clamp(-0.5 * cell_f, 0.5 * cell_f);
            }
            let (fi, fj) = self.grid.ij(from);
            let (ti, tj) = self.grid.ij(to);
            self.grid.recompute_normals(fi, fj, 2);
            self.grid.recompute_normals(ti, tj, 1);
            self.report.cells_moved += 1;
            self.crew.press(self.grid.center_of(to));
        }
        // Spend the wall's share of the contact heat, in proportion to plastic work. Each
        // wall cell stands for a strip of the hole's lining: one cell long, a cell deep, half
        // the circumference round (each side of the slice owns half), and never less than the
        // cell itself, as deep as the slice: the temperature field holds the heat in all of it,
        // so less would make heat (see `step_body`).
        let total_w: f64 = heated.iter().map(|h| h.2).sum();
        if q_wall > 0.0 && total_w > 0.0 {
            let lining = std::f64::consts::PI * a;
            for (i, j, wgt) in heated {
                let k = self.grid.idx(i, j);
                let m = self.grid.mat[k];
                if m == AIR {
                    continue;
                }
                let rho = self.props[m as usize].rho as f64;
                let cover = self.grid.cover[k].max(0.05) as f64;
                let m_cell = rho * cover * cell * cell * lining.max(SLICE_MM) * 1e-9;
                let molten = self.heat_grid_cell(k, q_wall * wgt / total_w, m_cell, m_cell);
                self.grid.heat_flag(i, j);
                if molten > 0.0 {
                    self.grid.integ[k] -= molten as f32;
                    if self.grid.integ[k] <= 0.0 {
                        breaks.push((i, j, V2::ZERO));
                    }
                }
            }
        }
        for (i, j, vel) in breaks {
            if self.grid.mat[self.grid.idx(i, j)] != AIR {
                self.break_cell(i, j, vel, v);
            }
        }
    }
}
