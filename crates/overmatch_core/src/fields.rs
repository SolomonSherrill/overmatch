//! Stress waves (linear acoustic system on a staggered grid), damage, plastic flow and
//! heat diffusion.
//!
//! Stress: p (compression positive) at cell centres, velocities on cell faces:
//!     dv/dt = -grad(p) / rho,     dp/dt = -rho c^2 div(v)
//! Air cells hold p = 0, so free surfaces reflect compression as tension, which is what
//! spalls the rear face. The scheme is stable for c dt / dx <= 1/sqrt(2).
//!
//! The solver works in bands of chunk rows. Each pass only writes inside its own band
//! and only reads data that pass does not write, so bands are independent and could
//! run on threads with bit-identical results. Measured on an M4, rayon over bands was
//! about 25% slower: a fine substep touches only ~20 us of work, less than the fork/join
//! cost. Threads are instead meant for running whole sims side by side (prediction).

use crate::data::{AIR, MatId};
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK};
use crate::sim::{MatProps, Sim};

#[derive(Clone, Copy)]
struct Ctx<'a> {
    w: usize,
    h: usize,
    dx: f32,
    dtf: f32,
    dt_us: f32,
    vd: f32,
    pd: f32,
    recover: f32,
    cell_mm: f32,
    spall_time_us: f32,
    /// Discs just ahead of each shell nose in contact (x, y, r^2, mm).
    zones: &'a [(f32, f32, f32)],
    src: (f32, f32, f32),
    mat: &'a [MatId],
    props: &'a [MatProps],
    active: &'a [bool],
}

impl Ctx<'_> {
    /// Inside the contact zone of a nose: the material there is pressed by the shell, and
    /// contact and the crater response own its damage. Tension the acoustic field
    /// shows there is ringing from the moving contact (a real contact cannot pull: it
    /// would separate), so it does no spall or shear damage.
    #[inline]
    fn in_contact_zone(&self, i: usize, j: usize) -> bool {
        if self.zones.is_empty() {
            return false;
        }
        let x = (i as f32 + 0.5) * self.cell_mm;
        let y = (j as f32 + 0.5) * self.cell_mm;
        self.zones
            .iter()
            .any(|&(zx, zy, r2)| (x - zx) * (x - zx) + (y - zy) * (y - zy) <= r2)
    }
    #[inline]
    fn geo(&self, i: usize, j: usize, c: f32) -> f32 {
        let dx = (i as f32 + 0.5) * self.cell_mm - self.src.0;
        let dy = (j as f32 + 0.5) * self.cell_mm - self.src.1;
        let r = (dx * dx + dy * dy).sqrt().max(self.src.2);
        c / (2.0 * r * 1e-3)
    }
    #[inline]
    fn chunk_range(&self, cx: usize, cy: usize) -> (usize, usize, usize, usize) {
        let i0 = (cx * CHUNK).max(1);
        let j0 = (cy * CHUNK).max(1);
        let i1 = ((cx + 1) * CHUNK).min(self.w - 1);
        let j1 = ((cy + 1) * CHUNK).min(self.h - 1);
        (i0, j0, i1, j1)
    }
    /// New face velocity between cells a (low side) and b (high side).
    #[inline]
    fn face(&self, v: f32, a: usize, b: usize, p: &[f32], i: usize, j: usize) -> f32 {
        let ma = self.mat[a];
        let mb = self.mat[b];
        let sa = ma != AIR;
        let sb = mb != AIR;
        if !sa && !sb {
            return 0.0;
        }
        let (pa, ra, ca) = if sa {
            let q = &self.props[ma as usize];
            (p[a], q.rho, q.c)
        } else {
            (0.0, 0.0, 0.0)
        };
        let (pb, rb, cb) = if sb {
            let q = &self.props[mb as usize];
            (p[b], q.rho, q.c)
        } else {
            (0.0, 0.0, 0.0)
        };
        let rho = if sa && sb { 0.5 * (ra + rb) } else { ra + rb };
        let c = if sb { cb } else { ca };
        let nv = v - self.dtf / rho * (pb - pa) * 1e6 / self.dx;
        nv * (1.0 - self.dtf * (self.vd + self.geo(i, j, c))).max(0.0)
    }
}

/// One band of the per-cell arrays written by the pressure pass:
/// ((((p, strain), integrity), disp_x), disp_y).
type CellBand<'a> = (
    (
        ((&'a mut [f32], &'a mut [f32]), &'a mut [f32]),
        &'a mut [f32],
    ),
    &'a mut [f32],
);

/// Per-band results of the pressure pass.
#[derive(Default)]
struct BandOut {
    failed: Vec<usize>,
    moves: Vec<(usize, usize)>,
    wake: Vec<usize>,
    sleep: Vec<usize>,
    peak: f32,
    updates: u64,
}

impl Sim {
    #[inline(never)]
    pub(crate) fn step_fields(&mut self, dt: f64) {
        let (w, h) = (self.grid.w, self.grid.h);
        let chunks_w = self.grid.chunks_w;
        let chunks_h = self.grid.chunks_h;
        let (sx, sy, r0) = self
            .stress_source
            .map(|(p, r)| (p.x as f32, p.y as f32, r.max(self.cell_mm) as f32))
            .unwrap_or((-1e9, -1e9, 1.0));
        let dtf = dt as f32;
        let active_flags = self.grid.chunk_active.clone();
        let zones: Vec<(f32, f32, f32)> = self
            .bodies
            .iter()
            .filter(|b| {
                b.in_contact && b.kind == crate::shell::BodyKind::Shell && b.alive_cells() > 0
            })
            .map(|b| {
                let r = b.penetrator_radius(self.cell_mm) + self.cell_mm;
                let c = b.nose_world();
                (c.x as f32, c.y as f32, (r * r) as f32)
            })
            .collect();
        let crate::grid::Grid {
            mat,
            p: gp,
            vx: gvx,
            vy: gvy,
            strain: gstrain,
            integ: ginteg,
            disp_x: gdx,
            disp_y: gdy,
            ..
        } = &mut self.grid;
        let mat: &[MatId] = mat;
        let ctx = Ctx {
            w,
            h,
            dx: self.cell_mm as f32 * 1e-3,
            dtf,
            dt_us: dtf * 1e6,
            vd: self.params.v_damping * 1e6,
            pd: self.params.p_damping * 1e6,
            recover: dtf * 1e6 / self.params.elastic_recovery_us,
            cell_mm: self.cell_mm as f32,
            spall_time_us: self.params.spall_time_us,
            zones: &zones,
            src: (sx, sy, r0),
            mat,
            props: &self.props,
            active: &active_flags,
        };

        // ---- pass 1: face velocities (writes vx, vy rows of the band) ----
        {
            let p: &[f32] = gp;
            let band_x = CHUNK * (w + 1);
            let band_y = CHUNK * w;
            let vy_main = &mut gvy[..h * w];
            let work = |(cy, (vxb, vyb)): (usize, (&mut [f32], &mut [f32]))| {
                for cx in 0..chunks_w {
                    let c = cy * chunks_w + cx;
                    if !ctx.active[c] {
                        continue;
                    }
                    let (i0, j0, i1, j1) = ctx.chunk_range(cx, cy);
                    for j in j0..j1 {
                        let rx = (j - cy * CHUNK) * (w + 1);
                        let ry = (j - cy * CHUNK) * w;
                        for i in i0..i1 {
                            let k = j * w + i;
                            vxb[rx + i] = ctx.face(vxb[rx + i], k - 1, k, p, i, j);
                            vyb[ry + i] = ctx.face(vyb[ry + i], k - w, k, p, i, j);
                        }
                        // Right-most face of this chunk if the neighbour is not stepping it.
                        if i1 < w && (cx + 1 >= chunks_w || !ctx.active[c + 1]) {
                            let k = j * w + i1;
                            vxb[rx + i1] = ctx.face(vxb[rx + i1], k - 1, k, p, i1, j);
                        }
                    }
                }
            };
            gvx.chunks_mut(band_x)
                .zip(vy_main.chunks_mut(band_y))
                .enumerate()
                .for_each(work);
            // Top faces of active chunks whose upper neighbour is inactive (other band).
            for cy in 0..chunks_h {
                for cx in 0..chunks_w {
                    let c = cy * chunks_w + cx;
                    if !ctx.active[c] {
                        continue;
                    }
                    let (i0, _, i1, j1) = ctx.chunk_range(cx, cy);
                    if j1 < h && (cy + 1 >= chunks_h || !ctx.active[c + chunks_w]) {
                        for i in i0..i1 {
                            let k = j1 * w + i;
                            let fy = j1 * w + i;
                            gvy[fy] = ctx.face(gvy[fy], k - w, k, p, i, j1);
                        }
                    }
                }
            }
        }

        // ---- pass 2: pressure, damage, plastic flow (writes cell rows of the band) ----
        let band = CHUNK * w;
        let (vx, vy): (&[f32], &[f32]) = (gvx, gvy);
        let work = |(cy, ((((pb, sb), ib), dxb), dyb)): (usize, CellBand)| -> BandOut {
            let mut out = BandOut::default();
            let base = cy * band;
            let vel = |ii: usize, jj: usize| -> (f32, f32) {
                let fx = jj * (w + 1) + ii;
                let fy = jj * w + ii;
                (0.5 * (vx[fx] + vx[fx + 1]), 0.5 * (vy[fy] + vy[fy + w]))
            };
            for cx in 0..chunks_w {
                let c = cy * chunks_w + cx;
                if !ctx.active[c] {
                    continue;
                }
                let (i0, j0, i1, j1) = ctx.chunk_range(cx, cy);
                let mut maxp = 0.0f32;
                let mut maxv = 0.0f32;
                let mut edge_live = [false; 4];
                for j in j0..j1 {
                    for i in i0..i1 {
                        let k = j * w + i;
                        let m = ctx.mat[k];
                        if m == AIR {
                            continue;
                        }
                        let kl = k - base;
                        out.updates += 1;
                        let pr = &ctx.props[m as usize];
                        let fx = j * (w + 1) + i;
                        let fy = j * w + i;
                        let div = (vx[fx + 1] - vx[fx] + vy[fy + w] - vy[fy]) / ctx.dx;
                        let mut p = pb[kl] - ctx.dtf * pr.bulk_mpa * div;
                        p *= (1.0 - ctx.dtf * (ctx.pd + pr.damping + ctx.geo(i, j, pr.c))).max(0.0);
                        pb[kl] = p;
                        let ap = p.abs();
                        out.peak = out.peak.max(ap);
                        let ux = 0.5 * (vx[fx] + vx[fx + 1]);
                        let uy = 0.5 * (vy[fy] + vy[fy + w]);
                        maxp = maxp.max(ap);
                        maxv = maxv.max(ux.abs().max(uy.abs()));
                        if ap > 1.0 || ux.abs() > 0.05 || uy.abs() > 0.05 {
                            if i == i0 {
                                edge_live[0] = true;
                            }
                            if i + 1 == i1 {
                                edge_live[1] = true;
                            }
                            if j == j0 {
                                edge_live[2] = true;
                            }
                            if j + 1 == j1 {
                                edge_live[3] = true;
                            }
                        }
                        let quiet = ctx.in_contact_zone(i, j);
                        // Spall: tension beyond the dynamic spall strength.
                        if p < -pr.spall_mpa && !quiet {
                            let over = (-p / pr.spall_mpa - 1.0).min(3.0);
                            ib[kl] -= ctx.dt_us / ctx.spall_time_us * over * 0.5;
                        }
                        // Shear strain from velocity gradients (interior cells only).
                        let interior = ctx.mat[k + w] != AIR
                            && ctx.mat[k - w] != AIR
                            && ctx.mat[k + 1] != AIR
                            && ctx.mat[k - 1] != AIR;
                        let shear = if interior {
                            ((vel(i, j + 1).0 - vel(i, j - 1).0 + vel(i + 1, j).1
                                - vel(i - 1, j).1)
                                / (2.0 * ctx.dx))
                                .abs()
                        } else {
                            0.0
                        };
                        if shear > 0.0 && !quiet {
                            sb[kl] += shear * ctx.dtf;
                            let lim = pr.strain_fail;
                            if sb[kl] > lim {
                                let d = 1.0 - (sb[kl] - lim) / lim;
                                if d < ib[kl] {
                                    ib[kl] = d;
                                }
                            }
                        }
                        // Plastic displacement (bulging): persistent motion beyond elastic recovery.
                        dxb[kl] += ux * ctx.dtf * 1000.0 - dxb[kl] * ctx.recover;
                        dyb[kl] += uy * ctx.dtf * 1000.0 - dyb[kl] * ctx.recover;
                        let half = 0.5 * ctx.cell_mm;
                        if dxb[kl].abs() > half || dyb[kl].abs() > half {
                            let to = if dxb[kl].abs() >= dyb[kl].abs() {
                                if dxb[kl] > 0.0 { k + 1 } else { k - 1 }
                            } else if dyb[kl] > 0.0 {
                                k + w
                            } else {
                                k - w
                            };
                            if ctx.mat[to] == AIR
                                && to % w != 0
                                && to % w != w - 1
                                && to / w != 0
                                && to / w != h - 1
                            {
                                out.moves.push((k, to));
                            } else {
                                dxb[kl] = dxb[kl].clamp(-half, half);
                                dyb[kl] = dyb[kl].clamp(-half, half);
                            }
                        }
                        if ib[kl] <= 0.0 {
                            out.failed.push(k);
                        }
                    }
                }
                if edge_live[0] && cx > 0 {
                    out.wake.push(c - 1);
                }
                if edge_live[1] && cx + 1 < chunks_w {
                    out.wake.push(c + 1);
                }
                if edge_live[2] && cy > 0 {
                    out.wake.push(c - chunks_w);
                }
                if edge_live[3] && cy + 1 < chunks_h {
                    out.wake.push(c + chunks_w);
                }
                if maxp < 0.5 && maxv < 0.02 {
                    out.sleep.push(c);
                }
            }
            out
        };
        let outs: Vec<BandOut> = gp
            .chunks_mut(band)
            .zip(gstrain.chunks_mut(band))
            .zip(ginteg.chunks_mut(band))
            .zip(gdx.chunks_mut(band))
            .zip(gdy.chunks_mut(band))
            .enumerate()
            .map(work)
            .collect();

        // ---- merge band results in band order (deterministic) ----
        let mut failed = Vec::new();
        let mut moves = Vec::new();
        let mut peak = self.report.peak_stress_mpa;
        for o in &outs {
            peak = peak.max(o.peak);
            self.cell_updates += o.updates;
        }
        self.report.peak_stress_mpa = peak;
        let g = &mut self.grid;
        for (ver, &on) in g.chunk_version.iter_mut().zip(&active_flags) {
            if on {
                *ver = ver.wrapping_add(1);
            }
        }
        for o in outs {
            for c in o.sleep {
                g.chunk_active[c] = false;
                let (cx, cy) = (c % chunks_w, c / chunks_w);
                let i0 = (cx * CHUNK).max(1);
                let j0 = (cy * CHUNK).max(1);
                let i1 = ((cx + 1) * CHUNK).min(w - 1);
                let j1 = ((cy + 1) * CHUNK).min(h - 1);
                for j in j0..j1 {
                    for i in i0..i1 {
                        g.p[j * w + i] = 0.0;
                        g.vx[j * (w + 1) + i] = 0.0;
                        g.vy[j * w + i] = 0.0;
                    }
                    g.vx[j * (w + 1) + i1] = 0.0;
                }
                for i in i0..i1 {
                    g.vy[j1 * w + i] = 0.0;
                }
            }
            for c in o.wake {
                g.chunk_active[c] = true;
            }
            failed.extend(o.failed);
            moves.extend(o.moves);
        }

        let cell_mm = self.cell_mm as f32;
        // Apply plastic moves in a fixed order.
        for (from, to) in moves {
            if self.grid.mat[to] != AIR || self.grid.mat[from] == AIR {
                continue;
            }
            let dxm = self.grid.disp_x[from];
            let dym = self.grid.disp_y[from];
            self.grid.move_cell(from, to);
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
            // Crushed brittle rubble has already failed: it cannot fail again in
            // tension. It stays as confined rubble until the shell eats it or it comes
            // loose as an island.
            if brit > 0.5 && self.grid.integ[k] <= crate::sim::RUBBLE_INTEG + 0.05 {
                continue;
            }
            if brit > 0.0 {
                let floor = if brit > 0.5 {
                    crate::sim::RUBBLE_INTEG
                } else {
                    f32::MIN
                };
                for nb in [k - 1, k + 1, k - w, k + w] {
                    if self.grid.mat[nb] != AIR {
                        self.grid.integ[nb] = (self.grid.integ[nb] - 0.3 * brit).max(floor);
                    }
                }
            }
            self.break_cell(k % w, k / w, V2::ZERO);
        }
    }

    /// Heat diffusion and surface cooling on hot chunks.
    #[inline(never)]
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
                        // (A hotter neighbour of another metal cannot heat it past its own
                        // melting point.)
                        g.temp[k] = nt.min(self.props[m as usize].melt_k);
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
                        if i == i0 {
                            edge[0] = true;
                        }
                        if i + 1 == i1 {
                            edge[1] = true;
                        }
                        if j == j0 {
                            edge[2] = true;
                        }
                        if j + 1 == j1 {
                            edge[3] = true;
                        }
                    }
                }
            }
            g.chunk_version[c] = g.chunk_version[c].wrapping_add(1);
            if max_t < 3.0 {
                g.chunk_hot[c] = false;
            }
            if edge[0] && cx > 0 {
                g.chunk_hot[c - 1] = true;
            }
            if edge[1] && cx + 1 < g.chunks_w {
                g.chunk_hot[c + 1] = true;
            }
            if edge[2] && cy > 0 {
                g.chunk_hot[c - g.chunks_w] = true;
            }
            if edge[3] && cy + 1 < g.chunks_h {
                g.chunk_hot[c + g.chunks_w] = true;
            }
        }
    }
}
