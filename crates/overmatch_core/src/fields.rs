//! Stress waves (linear acoustic system on a staggered grid), damage, plastic flow and
//! heat diffusion.
//!
//! Stress: p (compression positive) at cell centres, velocities on cell faces:
//!     dv/dt = -grad(p) / rho,     dp/dt = -rho c^2 div(v)
//! Air cells hold p = 0, so free surfaces reflect compression as tension, which is what
//! spalls the rear face. The scheme is stable for c dt / dx <= 1/sqrt(2).

use crate::data::AIR;
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK};
use crate::sim::Sim;

impl Sim {
    pub(crate) fn step_fields(&mut self, dt: f64) {
        let g = &mut self.grid;
        let (w, h) = (g.w, g.h);
        let dx = self.cell_mm as f32 * 1e-3;
        let dtf = dt as f32;
        let dt_us = dtf * 1e6;
        let active: Vec<usize> = (0..g.chunk_active.len()).filter(|&c| g.chunk_active[c]).collect();
        let pd = self.params.p_damping * 1e6;
        let vd = self.params.v_damping * 1e6;
        // 2.5D geometric spreading: a 2D slice spreads waves as r^-1/2 but the real 3D
        // field falls as r^-1. The missing factor is an extra decay rate c / (2 r) with r
        // the distance from the stress source.
        let (src, r0) = self.stress_source.map(|(p, r)| (p, r.max(self.cell_mm))).unwrap_or((V2::new(-1e9, -1e9), 1.0));
        let (sx, sy, r0f) = (src.x as f32, src.y as f32, r0 as f32);
        let cmm = self.cell_mm as f32;
        let geo = |i: usize, j: usize, c: f32| -> f32 {
            let dx = (i as f32 + 0.5) * cmm - sx;
            let dy = (j as f32 + 0.5) * cmm - sy;
            let r = (dx * dx + dy * dy).sqrt().max(r0f);
            c / (2.0 * r * 1e-3)
        };

        // ---- face velocities ----
        for &c in &active {
            let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
            let i0 = (cx * CHUNK).max(1);
            let j0 = (cy * CHUNK).max(1);
            let i1 = ((cx + 1) * CHUNK).min(w - 1);
            let j1 = ((cy + 1) * CHUNK).min(h - 1);
            for j in j0..j1 {
                for i in i0..i1 {
                    let k = j * w + i;
                    let s = g.mat[k] != AIR;
                    // x-face between (i-1, j) and (i, j)
                    let kl = k - 1;
                    let sl = g.mat[kl] != AIR;
                    let fx = j * (w + 1) + i;
                    if s || sl {
                        let (pl, rl) = if sl { (g.p[kl], self.props[g.mat[kl] as usize].rho) } else { (0.0, 0.0) };
                        let (pr, rr) = if s { (g.p[k], self.props[g.mat[k] as usize].rho) } else { (0.0, 0.0) };
                        let rho = if s && sl { 0.5 * (rl + rr) } else { rl + rr };
                        let v = g.vx[fx] - dtf / rho * (pr - pl) * 1e6 / dx;
                        let cg = if s { self.props[g.mat[k] as usize].c } else { self.props[g.mat[kl] as usize].c };
                        g.vx[fx] = v * (1.0 - dtf * (vd + geo(i, j, cg))).max(0.0);
                    } else {
                        g.vx[fx] = 0.0;
                    }
                    // y-face between (i, j-1) and (i, j)
                    let kd = k - w;
                    let sd = g.mat[kd] != AIR;
                    let fy = j * w + i;
                    if s || sd {
                        let (pd_, rd) = if sd { (g.p[kd], self.props[g.mat[kd] as usize].rho) } else { (0.0, 0.0) };
                        let (pu, ru) = if s { (g.p[k], self.props[g.mat[k] as usize].rho) } else { (0.0, 0.0) };
                        let rho = if s && sd { 0.5 * (rd + ru) } else { rd + ru };
                        let v = g.vy[fy] - dtf / rho * (pu - pd_) * 1e6 / dx;
                        let cg = if s { self.props[g.mat[k] as usize].c } else { self.props[g.mat[kd] as usize].c };
                        g.vy[fy] = v * (1.0 - dtf * (vd + geo(i, j, cg))).max(0.0);
                    } else {
                        g.vy[fy] = 0.0;
                    }
                }
                // Right-most face of this chunk row if the neighbour chunk is inactive.
                let i = i1;
                if i < w && (cx + 1 >= g.chunks_w || !g.chunk_active[c + 1]) {
                    let k = j * w + i;
                    let s = g.mat[k] != AIR;
                    let sl = g.mat[k - 1] != AIR;
                    let fx = j * (w + 1) + i;
                    if s || sl {
                        let (pl, rl) = if sl { (g.p[k - 1], self.props[g.mat[k - 1] as usize].rho) } else { (0.0, 0.0) };
                        let (pr, rr) = if s { (g.p[k], self.props[g.mat[k] as usize].rho) } else { (0.0, 0.0) };
                        let rho = if s && sl { 0.5 * (rl + rr) } else { rl + rr };
                        g.vx[fx] = (g.vx[fx] - dtf / rho * (pr - pl) * 1e6 / dx) * (1.0 - dtf * vd);
                    }
                }
            }
            // Top faces of this chunk if the chunk above is inactive.
            let j = j1;
            if j < h && (cy + 1 >= g.chunks_h || !g.chunk_active[c + g.chunks_w]) {
                for i in i0..i1 {
                    let k = j * w + i;
                    let s = g.mat[k] != AIR;
                    let sd = g.mat[k - w] != AIR;
                    let fy = j * w + i;
                    if s || sd {
                        let (pd_, rd) = if sd { (g.p[k - w], self.props[g.mat[k - w] as usize].rho) } else { (0.0, 0.0) };
                        let (pu, ru) = if s { (g.p[k], self.props[g.mat[k] as usize].rho) } else { (0.0, 0.0) };
                        let rho = if s && sd { 0.5 * (rd + ru) } else { rd + ru };
                        g.vy[fy] = (g.vy[fy] - dtf / rho * (pu - pd_) * 1e6 / dx) * (1.0 - dtf * vd);
                    }
                }
            }
        }

        // ---- pressure, damage, plastic flow ----
        let mut failed: Vec<usize> = Vec::new();
        let mut moves: Vec<(usize, usize)> = Vec::new();
        let mut wake: Vec<usize> = Vec::new();
        let mut peak = self.report.peak_stress_mpa;
        let cell_mm = self.cell_mm as f32;
        let recover = dt_us / self.params.elastic_recovery_us;
        let mut updates = 0u64;
        for &c in &active {
            let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
            let i0 = (cx * CHUNK).max(1);
            let j0 = (cy * CHUNK).max(1);
            let i1 = ((cx + 1) * CHUNK).min(w - 1);
            let j1 = ((cy + 1) * CHUNK).min(h - 1);
            let mut maxp = 0.0f32;
            let mut maxv = 0.0f32;
            let mut edge_live = [false; 4];
            for j in j0..j1 {
                for i in i0..i1 {
                    let k = j * w + i;
                    let m = g.mat[k];
                    if m == AIR {
                        continue;
                    }
                    updates += 1;
                    let pr = self.props[m as usize];
                    let fx = j * (w + 1) + i;
                    let fy = j * w + i;
                    let div = (g.vx[fx + 1] - g.vx[fx] + g.vy[fy + w] - g.vy[fy]) / dx;
                    let mut p = g.p[k] - dtf * pr.bulk_mpa * div;
                    p *= (1.0 - dtf * (pd + pr.damping + geo(i, j, pr.c))).max(0.0);
                    g.p[k] = p;
                    let ap = p.abs();
                    if ap > peak {
                        peak = ap;
                    }
                    let ux = 0.5 * (g.vx[fx] + g.vx[fx + 1]);
                    let uy = 0.5 * (g.vy[fy] + g.vy[fy + w]);
                    maxp = maxp.max(ap);
                    maxv = maxv.max(ux.abs().max(uy.abs()));
                    if ap > 1.0 || ux.abs() > 0.05 || uy.abs() > 0.05 {
                        if i == i0 { edge_live[0] = true; }
                        if i + 1 == i1 { edge_live[1] = true; }
                        if j == j0 { edge_live[2] = true; }
                        if j + 1 == j1 { edge_live[3] = true; }
                    }
                    // Spall: tension beyond the dynamic spall strength.
                    if p < -pr.spall_mpa {
                        let over = (-p / pr.spall_mpa - 1.0).min(3.0);
                        g.integ[k] -= dt_us / self.params.spall_time_us * over * 0.5;
                    }
                    // Shear strain from velocity gradients (cell-centred, solid neighbours).
                    let vel = |kk: usize, ii: usize, jj: usize| -> (f32, f32) {
                        let fx = jj * (w + 1) + ii;
                        let fy = jj * w + ii;
                        let _ = kk;
                        (0.5 * (g.vx[fx] + g.vx[fx + 1]), 0.5 * (g.vy[fy] + g.vy[fy + w]))
                    };
                    let su = g.mat[k + w] != AIR;
                    let sd = g.mat[k - w] != AIR;
                    let sr = g.mat[k + 1] != AIR;
                    let sl = g.mat[k - 1] != AIR;
                    let duxdy = if su && sd {
                        (vel(k + w, i, j + 1).0 - vel(k - w, i, j - 1).0) / (2.0 * dx)
                    } else {
                        0.0
                    };
                    let duydx = if sr && sl {
                        (vel(k + 1, i + 1, j).1 - vel(k - 1, i - 1, j).1) / (2.0 * dx)
                    } else {
                        0.0
                    };
                    let shear = (duxdy + duydx).abs();
                    if shear > 0.0 {
                        g.strain[k] += shear * dtf;
                        let lim = pr.strain_fail;
                        if g.strain[k] > lim {
                            let d = 1.0 - (g.strain[k] - lim) / lim;
                            if d < g.integ[k] {
                                g.integ[k] = d;
                            }
                        }
                    }
                    // Plastic displacement (bulging): persistent motion beyond elastic recovery.
                    let ddx = ux * dtf * 1000.0;
                    let ddy = uy * dtf * 1000.0;
                    g.disp_x[k] += ddx - g.disp_x[k] * recover;
                    g.disp_y[k] += ddy - g.disp_y[k] * recover;
                    let half = 0.5 * cell_mm;
                    if g.disp_x[k].abs() > half || g.disp_y[k].abs() > half {
                        let to = if g.disp_x[k].abs() >= g.disp_y[k].abs() {
                            if g.disp_x[k] > 0.0 { k + 1 } else { k - 1 }
                        } else if g.disp_y[k] > 0.0 {
                            k + w
                        } else {
                            k - w
                        };
                        if g.mat[to] == AIR && to % w != 0 && to % w != w - 1 && to / w != 0 && to / w != h - 1 {
                            moves.push((k, to));
                        } else {
                            g.disp_x[k] = g.disp_x[k].clamp(-half, half);
                            g.disp_y[k] = g.disp_y[k].clamp(-half, half);
                        }
                    }
                    if g.integ[k] <= 0.0 {
                        failed.push(k);
                    }
                }
            }
            g.chunk_version[c] = g.chunk_version[c].wrapping_add(1);
            // Wake neighbours where waves reach the chunk border.
            if edge_live[0] && cx > 0 { wake.push(c - 1); }
            if edge_live[1] && cx + 1 < g.chunks_w { wake.push(c + 1); }
            if edge_live[2] && cy > 0 { wake.push(c - g.chunks_w); }
            if edge_live[3] && cy + 1 < g.chunks_h { wake.push(c + g.chunks_w); }
            // Sleep quiet chunks.
            if maxp < 0.5 && maxv < 0.02 {
                g.chunk_active[c] = false;
                for j in j0..j1 {
                    for i in i0..i1 {
                        let k = j * w + i;
                        g.p[k] = 0.0;
                        g.vx[j * (w + 1) + i] = 0.0;
                        g.vy[j * w + i] = 0.0;
                    }
                    g.vx[j * (w + 1) + i1] = 0.0;
                }
                for i in i0..i1 {
                    g.vy[j1 * w + i] = 0.0;
                }
            }
        }
        for c in wake {
            g.chunk_active[c] = true;
        }
        self.report.peak_stress_mpa = peak;
        self.cell_updates += updates;

        // Apply plastic moves in a fixed order.
        for (from, to) in moves {
            if self.grid.mat[to] != AIR || self.grid.mat[from] == AIR {
                continue;
            }
            let dxm = self.grid.disp_x[from];
            let dym = self.grid.disp_y[from];
            self.grid.move_cell(from, to);
            // Keep the remainder of the displacement.
            let half = 0.5 * cell_mm;
            if to == from + 1 || to + 1 == from {
                self.grid.disp_x[to] = dxm - dxm.signum() * cell_mm;
                self.grid.disp_y[to] = dym.clamp(-half, half);
            } else {
                self.grid.disp_y[to] = dym - dym.signum() * cell_mm;
                self.grid.disp_x[to] = dxm.clamp(-half, half);
            }
            let (fi, fj) = (from % self.grid.w, from / self.grid.w);
            let (ti, tj) = (to % self.grid.w, to / self.grid.w);
            self.grid.recompute_normals(fi, fj, 2);
            self.grid.recompute_normals(ti, tj, 1);
            self.report.cells_moved += 1;
        }
        // Broken cells become debris; brittle materials crack their neighbours.
        for k in failed {
            if self.grid.mat[k] == AIR {
                continue;
            }
            let brit = self.props[self.grid.mat[k] as usize].brittleness;
            let w = self.grid.w;
            if brit > 0.0 {
                for nb in [k - 1, k + 1, k - w, k + w] {
                    if self.grid.mat[nb] != AIR {
                        self.grid.integ[nb] -= 0.3 * brit;
                    }
                }
            }
            self.break_cell(k % w, k / w, V2::ZERO);
        }
    }

    /// Heat diffusion and surface cooling on hot chunks.
    pub(crate) fn step_thermal(&mut self, dt_total: f64) {
        let g = &mut self.grid;
        let (w, h) = (g.w, g.h);
        let dx = self.cell_mm * 1e-3;
        // Split into stable substeps (alpha dt / dx^2 <= 0.2 for the most diffusive material).
        let alpha_max = 2.0e-5f64;
        let dt_max = 0.2 * dx * dx / alpha_max;
        let n = (dt_total / dt_max).ceil().max(1.0) as usize;
        let dt = dt_total / n as f64;
        let cool = (dt / self.params.cool_time_s as f64) as f32;
        let hot: Vec<usize> = (0..g.chunk_hot.len()).filter(|&c| g.chunk_hot[c]).collect();
        if hot.is_empty() {
            return;
        }
        let scratch = &mut self.scratch_f;
        for _ in 0..n {
            // Copy hot chunks (+1 ring) into scratch.
            for &c in &hot {
                let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
                let i0 = (cx * CHUNK).saturating_sub(1);
                let j0 = (cy * CHUNK).saturating_sub(1);
                let i1 = ((cx + 1) * CHUNK + 1).min(w);
                let j1 = ((cy + 1) * CHUNK + 1).min(h);
                for j in j0..j1 {
                    let r = j * w;
                    scratch[r + i0..r + i1].copy_from_slice(&g.temp[r + i0..r + i1]);
                }
            }
            for &c in &hot {
                let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
                let i0 = (cx * CHUNK).max(1);
                let j0 = (cy * CHUNK).max(1);
                let i1 = ((cx + 1) * CHUNK).min(w - 1);
                let j1 = ((cy + 1) * CHUNK).min(h - 1);
                for j in j0..j1 {
                    for i in i0..i1 {
                        let k = j * w + i;
                        let m = g.mat[k];
                        if m == AIR {
                            continue;
                        }
                        let t = scratch[k];
                        let a = self.props[m as usize].alpha as f64;
                        let f = (a * dt / (dx * dx)) as f32;
                        let mut lap = 0.0;
                        let mut exposed = false;
                        for nb in [k - 1, k + 1, k - w, k + w] {
                            if g.mat[nb] != AIR {
                                lap += scratch[nb] - t;
                            } else {
                                exposed = true;
                            }
                        }
                        let mut nt = t + f * lap;
                        if exposed {
                            nt -= (nt - AMBIENT_K) * cool;
                        } else {
                            nt -= (nt - AMBIENT_K) * cool * 0.1;
                        }
                        g.temp[k] = nt;
                    }
                }
            }
        }
        for &c in &hot {
            let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
            let i0 = (cx * CHUNK).max(1);
            let j0 = (cy * CHUNK).max(1);
            let i1 = ((cx + 1) * CHUNK).min(w - 1);
            let j1 = ((cy + 1) * CHUNK).min(h - 1);
            let mut max_t = 0.0f32;
            let mut edge = [false; 4];
            for j in j0..j1 {
                for i in i0..i1 {
                    let k = j * w + i;
                    if g.mat[k] == AIR {
                        continue;
                    }
                    let d = g.temp[k] - AMBIENT_K;
                    max_t = max_t.max(d);
                    if d > 5.0 {
                        if i == i0 { edge[0] = true; }
                        if i + 1 == i1 { edge[1] = true; }
                        if j == j0 { edge[2] = true; }
                        if j + 1 == j1 { edge[3] = true; }
                    }
                }
            }
            g.chunk_version[c] = g.chunk_version[c].wrapping_add(1);
            if max_t < 3.0 {
                g.chunk_hot[c] = false;
            }
            if edge[0] && cx > 0 { g.chunk_hot[c - 1] = true; }
            if edge[1] && cx + 1 < g.chunks_w { g.chunk_hot[c + 1] = true; }
            if edge[2] && cy > 0 { g.chunk_hot[c - g.chunks_w] = true; }
            if edge[3] && cy + 1 < g.chunks_h { g.chunk_hot[c + g.chunks_w] = true; }
        }
    }
}
