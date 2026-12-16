//! Stress waves (linear acoustic system on a staggered grid), damage, plastic flow and
//! heat diffusion.
//!
//! Stress: p (compression positive) at cell centres, velocities on cell faces:
//!     dv/dt = -grad(p) / rho,     dp/dt = -rho c^2 div(v)
//! Air cells hold p = 0, so free surfaces reflect compression as tension, which is what
//! spalls the rear face. The scheme is stable for c dt / dx <= 1/sqrt(2).
//!
//! Only active chunks are stepped (a chunk sleeps when its stress and speed die down and
//! wakes when a neighbour's reach its edge), and in them only the span of each row that
//! has material. The arithmetic is in `wave.rs`.
//!
//! The solver works in bands of chunk rows. Each pass only writes inside its own band
//! and only reads data that pass does not write, so bands could run on threads with
//! bit-identical results. Measured on an M4 at 2 mm (about 45 us per substep): rayon over
//! bands took 25% off this solver with 3 threads and was slower with 4 or more; 2 to 4
//! equal groups of bands gained nothing. That is not worth competing with the game's own
//! threads. Threads are meant for running whole sims side by side (prediction).

use crate::data::{AIR, MatId};
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK};
use crate::sim::Sim;
use crate::wave::{self, Coef, Step};

#[derive(Clone, Copy)]
struct Ctx<'a> {
    step: Step,
    cell_mm: f32,
    /// Discs just ahead of each shell nose in contact (x, y, r^2, mm).
    zones: &'a [(f32, f32, f32)],
    src: (f32, f32),
    mat: &'a [MatId],
    co: &'a Coef,
    active: &'a [bool],
}

impl Ctx<'_> {
    /// Cells of a row inside the contact zone of a nose: the material there is pressed by
    /// the shell, and contact and the crater response own its damage. Tension the
    /// acoustic field shows there is ringing from the moving contact (a real contact
    /// cannot pull: it would separate), so it does no spall or shear damage.
    #[inline]
    fn contact_zone(&self, i0: usize, n: usize, j: usize) -> Option<[bool; CHUNK]> {
        let cell = self.cell_mm;
        let y = (j as f32 + 0.5) * cell;
        let mut quiet = [false; CHUNK];
        let mut any = false;
        for &(zx, zy, r2) in self.zones {
            let dy2 = (y - zy) * (y - zy);
            if dy2 > r2 {
                continue;
            }
            for (x, q) in quiet[..n].iter_mut().enumerate() {
                let dx = ((i0 + x) as f32 + 0.5) * cell - zx;
                *q |= dx * dx + dy2 <= r2;
                any |= *q;
            }
        }
        any.then_some(quiet)
    }
    /// Squared distance of column `i` (or row `j`) to the stress source, mm^2.
    #[inline]
    fn x2(&self, i: usize) -> f32 {
        let dx = (i as f32 + 0.5) * self.cell_mm - self.src.0;
        dx * dx
    }
    #[inline]
    fn y2(&self, j: usize) -> f32 {
        let dy = (j as f32 + 0.5) * self.cell_mm - self.src.1;
        dy * dy
    }
    /// `x2` for a chunk's columns and the one after them.
    #[inline]
    fn x2_row(&self, i0: usize) -> [f32; CHUNK + 1] {
        std::array::from_fn(|x| self.x2(i0 + x))
    }
}

/// Cells of a chunk the solver steps (i0, j0, i1, j1): all but the window's border.
#[inline]
fn chunk_range(cx: usize, cy: usize, w: usize, h: usize) -> (usize, usize, usize, usize) {
    let i0 = (cx * CHUNK).max(1);
    let j0 = (cy * CHUNK).max(1);
    let i1 = ((cx + 1) * CHUNK).min(w - 1);
    let j1 = ((cy + 1) * CHUNK).min(h - 1);
    (i0, j0, i1, j1)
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
            .filter(|b| b.in_contact && b.kind == crate::shell::BodyKind::Shell && b.alive)
            .map(|b| {
                let r = b.penetrator_radius() + self.cell_mm;
                let c = b.nose_world();
                (c.x as f32, c.y as f32, (r * r) as f32)
            })
            .collect();
        let ranges = |c: usize| {
            let (cx, cy) = (c % chunks_w, c / chunks_w);
            chunk_range(cx, cy, w, h)
        };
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
        let on = || (0..active_flags.len()).filter(|&c| active_flags[c]);
        for c in on() {
            // The chunk and one cell around it.
            let (i0, j0, i1, j1) = ranges(c);
            for j in j0 - 1..j1 + 1 {
                self.coef
                    .refresh(mat, &self.props, j * w + i0 - 1, j * w + i1 + 1);
            }
        }
        self.coef.settle_changes(gvx, gvy);
        let ctx = Ctx {
            step: Step::new(dtf, self.cell_mm, r0, &self.params),
            cell_mm: self.cell_mm as f32,
            zones: &zones,
            src: (sx, sy),
            mat,
            co: &self.coef,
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
                    let i0 = cx * CHUNK;
                    let (_, j0, _, j1) = chunk_range(cx, cy, w, h);
                    let x2 = ctx.x2_row(i0);
                    // The right-most face is also ours if the neighbour is not stepping it.
                    let i1 = i0 + CHUNK;
                    let last = i1 < w && !ctx.active[c + 1];
                    let (s, co) = (&ctx.step, ctx.co);
                    for j in j0..j1 {
                        let rx = (j - cy * CHUNK) * (w + 1) + i0;
                        let ry = (j - cy * CHUNK) * w + i0;
                        let k = j * w + i0;
                        let y2 = ctx.y2(j);
                        let span = co.spans(c, j - cy * CHUNK);
                        let r = wave::range(span.fx);
                        if !r.is_empty() {
                            let v = &mut vxb[rx + r.start..rx + r.end];
                            let (kb, x2) = (k + r.start, &x2[r]);
                            wave::faces(s, v, p, &co.rho_x, &co.c_x, kb - 1, kb, x2, y2);
                        }
                        if last {
                            let (v, kb) = (&mut vxb[rx + CHUNK], k + CHUNK);
                            let x2 = x2[CHUNK];
                            wave::one_face(s, v, p, &co.rho_x, &co.c_x, kb - 1, kb, x2, y2);
                        }
                        let r = wave::range(span.fy);
                        if !r.is_empty() {
                            let v = &mut vyb[ry + r.start..ry + r.end];
                            let (kb, x2) = (k + r.start, &x2[r]);
                            wave::faces(s, v, p, &co.rho_y, &co.c_y, kb - w, kb, x2, y2);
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
                    let i0 = cx * CHUNK;
                    let (_, _, _, j1) = chunk_range(cx, cy, w, h);
                    if j1 < h && (cy + 1 >= chunks_h || !ctx.active[c + chunks_w]) {
                        let x2 = ctx.x2_row(i0);
                        let (k, n) = (j1 * w + i0, CHUNK.min(w - i0));
                        let y2 = ctx.y2(j1);
                        let (s, co, v) = (&ctx.step, ctx.co, &mut gvy[k..k + n]);
                        wave::faces(s, v, p, &co.rho_y, &co.c_y, k - w, k, &x2, y2);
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
            let half = 0.5 * ctx.cell_mm;
            for cx in 0..chunks_w {
                let c = cy * chunks_w + cx;
                if !ctx.active[c] {
                    continue;
                }
                let i0 = cx * CHUNK;
                let (_, j0, _, j1) = chunk_range(cx, cy, w, h);
                let mut maxp = 0.0f32;
                let mut maxv = 0.0f32;
                let mut edge_live = [false; 4];
                let x2 = ctx.x2_row(i0);
                let n = CHUNK.min(w - i0);
                for j in j0..j1 {
                    let span = wave::range(ctx.co.spans(c, j - cy * CHUNK).cells);
                    if span.is_empty() {
                        continue;
                    }
                    let k0 = j * w + i0 + span.start;
                    let len = span.len();
                    let r = k0 - base..k0 - base + len;
                    let quiet = ctx.contact_zone(i0 + span.start, len, j);
                    let row = wave::cells(
                        &ctx.step,
                        wave::CellRow {
                            p: &mut pb[r.clone()],
                            strain: &mut sb[r.clone()],
                            integ: &mut ib[r.clone()],
                            dx: &mut dxb[r.clone()],
                            dy: &mut dyb[r],
                        },
                        vx,
                        vy,
                        ctx.co,
                        k0,
                        w,
                        &x2[span.clone()],
                        ctx.y2(j),
                        quiet.as_ref(),
                    );
                    out.updates += row.solid as u64;
                    maxp = maxp.max(row.max_p);
                    maxv = maxv.max(row.max_v);
                    edge_live[0] |= row.live[1] && span.start == 0;
                    edge_live[1] |= row.live[2] && span.end == n;
                    edge_live[2] |= row.live[0] && j == j0;
                    edge_live[3] |= row.live[0] && j + 1 == j1;
                    if !row.events {
                        continue;
                    }
                    for k in k0..k0 + len {
                        if ctx.co.bulk[k] == 0.0 {
                            continue;
                        }
                        let kl = k - base;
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
                out.peak = out.peak.max(maxp);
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
            if self.grid.mat[to] != AIR
                || self.grid.mat[from] == AIR
                || self.body_in_the_way(to, self.grid.cover[from])
            {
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
            self.break_cell(k % w, k / w, V2::ZERO, 0.0);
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
