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
//! A chunk is stepped on its own pages, with copies of what it reads across its edges. Each
//! pass only writes inside its own chunk and only reads data that pass does not write, so
//! bands of chunk rows could run on threads with bit-identical results. Measured on an M4 at 2 mm (about 45 us per substep): rayon over
//! bands took 25% off this solver with 3 threads and was slower with 4 or more; 2 to 4
//! equal groups of bands gained nothing. That is not worth competing with the game's own
//! threads. (Where waves run through a whole tank there is more to share out, 200 to 360 us at
//! 2 mm: there, 3 threads made this solver 2.1 times as fast and 4 made it 2.5 times.) Threads are meant for running whole sims side by side (prediction).

use crate::data::AIR;
use crate::geom::V2;
use crate::grid::{AMBIENT_K, CHUNK};
use crate::sim::Sim;
use crate::wave::{self, Step};

#[derive(Clone, Copy)]
struct Ctx<'a> {
    step: Step,
    cell_mm: f32,
    /// Discs just ahead of each shell nose in contact (x, y, r^2, mm).
    zones: &'a [(f32, f32, f32)],
    src: (f32, f32),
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

/// A window of cells copied out of a plane: a chunk and what it reads around it. (A little
/// wider than the 34 columns it needs, so that whole blocks can be loaded anywhere in it.)
type Window = [[f32; CHUNK + 8]; CHUNK + 2];
const BLANK: Window = [[0.0; CHUNK + 8]; CHUNK + 2];

/// Results of the pressure pass in a row of chunks.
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
        let active = self.grid.chunk_active.clone();
        let on: Vec<usize> = active.iter().collect();
        let zones: Vec<(f32, f32, f32)> = self
            .bodies
            .iter()
            .filter(|b| b.in_contact && b.kind == crate::shell::BodyKind::Shell && b.alive)
            .map(|b| {
                let r = b.half_width() + self.cell_mm;
                let c = b.nose_world();
                (c.x as f32, c.y as f32, (r * r) as f32)
            })
            .collect();
        for &c in &on {
            self.coef.refresh_chunk(&self.grid, &self.props, c, &active);
        }
        self.coef
            .settle_changes(&mut self.grid.vx, &mut self.grid.vy);
        let co = &self.coef;
        let g = &mut self.grid;
        let ctx = Ctx {
            step: Step::new(dtf, self.cell_mm, r0, &self.params),
            cell_mm: self.cell_mm as f32,
            zones: &zones,
            src: (sx, sy),
        };
        let tiles_w = g.tiles_w();

        // ---- pass 1: face velocities ----
        let mut near_p = BLANK;
        for &c in &on {
            let (cx, cy) = (c % chunks_w, c / chunks_w);
            let (_, j0, _, j1) = chunk_range(cx, cy, w, h);
            let (i0, tile) = (cx * CHUNK, g.tile(c));
            let top = cy * CHUNK;
            let x2 = ctx.x2_row(i0);
            let s = &ctx.step;
            if let Some(spans) = co.spans(c) {
                let rows = &spans[j0 - top..j1 - top];
                let any_x = rows.iter().any(|r| r.fx.1 > 0);
                let any_y = rows.iter().any(|r| r.fy.1 > 0);
                if any_x || any_y {
                    // From the cell to the left and the row below on.
                    g.p.window(
                        i0 as isize - 1,
                        CHUNK + 1,
                        top as isize - 1,
                        &mut near_p[..CHUNK + 1],
                    );
                }
                if any_x {
                    let v = g.vx.page_mut(tile);
                    let (rho, cs) = (co.rho_x.page(tile), co.c_x.page(tile));
                    for j in j0..j1 {
                        let y = j - top;
                        let r = wave::range(spans[y].fx);
                        if r.is_empty() {
                            continue;
                        }
                        let q = y * CHUNK + r.start..y * CHUNK + r.end;
                        let p = &near_p[y + 1][r.start..];
                        let (v, rho, cs) = (&mut v[q.clone()], &rho[q.clone()], &cs[q]);
                        wave::faces(s, v, p, &p[1..], rho, cs, &x2[r], ctx.y2(j));
                    }
                }
                if any_y {
                    let v = g.vy.page_mut(tile);
                    let (rho, cs) = (co.rho_y.page(tile), co.c_y.page(tile));
                    for j in j0..j1 {
                        let y = j - top;
                        let r = wave::range(spans[y].fy);
                        if r.is_empty() {
                            continue;
                        }
                        let q = y * CHUNK + r.start..y * CHUNK + r.end;
                        let (pa, pb) = (&near_p[y][r.start + 1..], &near_p[y + 1][r.start + 1..]);
                        let (v, rho, cs) = (&mut v[q.clone()], &rho[q.clone()], &cs[q]);
                        wave::faces(s, v, pa, pb, rho, cs, &x2[r], ctx.y2(j));
                    }
                }
            }
            // The faces to the right and at the top are also ours if the neighbour is not
            // stepping them.
            let i1 = i0 + CHUNK;
            if i1 < w && !active.get(c + 1) && !co.rho_x.is_blank(tile + 1) {
                for j in j0..j1 {
                    let k = g.idx(i1, j);
                    let r2 = x2[CHUNK] + ctx.y2(j);
                    let (rho, cs) = (co.rho_x[k], co.c_x[k]);
                    let v = wave::one_face(s, g.vx[k], g.p[k - 1], g.p[k], rho, cs, r2);
                    g.vx.put(k, v);
                }
            }
            // (Up to the last row but one: the window's border does not step.)
            if j1 < h && (cy + 1 >= chunks_h || !active.get(c + chunks_w)) {
                let above = j1 / CHUNK * tiles_w + cx;
                if !co.rho_y.is_blank(above) {
                    let (k, n) = (g.idx(i0, j1), CHUNK.min(w - i0));
                    let mut v = [0.0f32; CHUNK];
                    v[..n].copy_from_slice(&g.vy.run(k)[..n]);
                    let (pa, pb) = (g.p.run(k - g.stride()), g.p.run(k));
                    let (rho, cs) = (co.rho_y.run(k), co.c_y.run(k));
                    wave::faces(s, &mut v[..n], pa, pb, rho, cs, &x2, ctx.y2(j1));
                    for (x, v) in v[..n].iter().enumerate() {
                        g.vy.put(k + x, *v);
                    }
                }
            }
        }

        // ---- pass 2: pressure, damage, plastic flow ----
        let half = 0.5 * ctx.cell_mm;
        let mut outs: Vec<BandOut> = Vec::new();
        let mut band = usize::MAX;
        let (mut near_vx, mut near_vy) = (BLANK, BLANK);
        for &c in &on {
            let (cx, cy) = (c % chunks_w, c / chunks_w);
            if cy != band {
                band = cy;
                outs.push(BandOut::default());
            }
            let out = outs.last_mut().unwrap();
            let (_, j0, _, j1) = chunk_range(cx, cy, w, h);
            let (i0, tile) = (cx * CHUNK, g.tile(c));
            let top = cy * CHUNK;
            let mut maxp = 0.0f32;
            let mut maxv = 0.0f32;
            let mut edge_live = [false; 4];
            let x2 = ctx.x2_row(i0);
            let n = CHUNK.min(w - i0);
            let spans = co.spans(c).filter(|s| {
                let rows = &s[j0 - top..j1 - top];
                rows.iter().any(|r| r.cells.1 > 0)
            });
            if let Some(spans) = spans {
                // Velocities from the row below on; `vy` also from the column to the left.
                let (x, y) = (i0 as isize, top as isize);
                g.vx.window(x, CHUNK + 1, y - 1, &mut near_vx);
                g.vy.window(x - 1, CHUNK + 2, y, &mut near_vy[..CHUNK + 1]);
                let (pb, sb) = (g.p.page_mut(tile), g.strain.page_mut(tile));
                let ib = g.integ.page_mut(tile);
                let (dxb, dyb) = (g.disp_x.page_mut(tile), g.disp_y.page_mut(tile));
                let (bulk, cs) = (co.bulk.page(tile), co.c.page(tile));
                let (damping, spall) = (co.damping.page(tile), co.spall.page(tile));
                let (inside, strain_fail) = (co.inside.page(tile), co.strain_fail.page(tile));
                for j in j0..j1 {
                    let y = j - top;
                    let span = wave::range(spans[y].cells);
                    if span.is_empty() {
                        continue;
                    }
                    let (a, len) = (span.start, span.len());
                    let r = y * CHUNK + a..y * CHUNK + span.end;
                    let quiet = ctx.contact_zone(i0 + a, len, j);
                    let row = wave::cells(
                        &ctx.step,
                        wave::CellRow {
                            p: &mut pb[r.clone()],
                            strain: &mut sb[r.clone()],
                            integ: &mut ib[r.clone()],
                            dx: &mut dxb[r.clone()],
                            dy: &mut dyb[r.clone()],
                        },
                        wave::CellIn {
                            vx: &near_vx[y + 1][a..],
                            vx_up: &near_vx[y + 2][a..],
                            vx_down: &near_vx[y][a..],
                            vy: &near_vy[y][a..],
                            vy_top: &near_vy[y + 1][a..],
                            bulk: &bulk[r.clone()],
                            c: &cs[r.clone()],
                            damping: &damping[r.clone()],
                            spall: &spall[r.clone()],
                            inside: &inside[r.clone()],
                            strain_fail: &strain_fail[r.clone()],
                        },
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
                    for q in r {
                        if bulk[q] == 0.0 {
                            continue;
                        }
                        let i = i0 + q % CHUNK;
                        if dxb[q].abs() > half || dyb[q].abs() > half {
                            let (ti, tj) = if dxb[q].abs() >= dyb[q].abs() {
                                (if dxb[q] > 0.0 { i + 1 } else { i - 1 }, j)
                            } else {
                                (i, if dyb[q] > 0.0 { j + 1 } else { j - 1 })
                            };
                            let to = (tj << g.shift) | ti;
                            if g.mat[to] == AIR && ti != 0 && ti != w - 1 && tj != 0 && tj != h - 1
                            {
                                out.moves.push(((j << g.shift) | i, to));
                            } else {
                                dxb[q] = dxb[q].clamp(-half, half);
                                dyb[q] = dyb[q].clamp(-half, half);
                            }
                        }
                        if ib[q] <= 0.0 {
                            out.failed.push((j << g.shift) | i);
                        }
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
        for &c in &on {
            g.chunk_version[c] = g.chunk_version[c].wrapping_add(1);
        }
        for o in outs {
            for c in o.sleep {
                g.chunk_active.set(c, false);
                let (i0, j0, i1, j1) = chunk_range(c % chunks_w, c / chunks_w, w, h);
                let tile = g.tile(c);
                for plane in [&mut g.p, &mut g.vx, &mut g.vy] {
                    if plane.uniform(tile).is_some_and(|v| v.to_bits() == 0) {
                        continue;
                    }
                    let page = plane.page_mut(tile);
                    for j in j0..j1 {
                        let y = j % CHUNK * CHUNK;
                        page[y + i0 % CHUNK..y + i1 - i0 / CHUNK * CHUNK].fill(0.0);
                    }
                }
                for j in j0..j1 {
                    let k = g.idx(i1, j);
                    g.vx.put(k, 0.0);
                }
                for i in i0..i1 {
                    let k = g.idx(i, j1);
                    g.vy.put(k, 0.0);
                }
            }
            for c in o.wake {
                g.chunk_active.set(c, true);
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
            let (fi, fj) = self.grid.ij(from);
            let (ti, tj) = self.grid.ij(to);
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
            let up = self.grid.stride();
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
                for nb in [k - 1, k + 1, k - up, k + up] {
                    if self.grid.mat[nb] != AIR {
                        self.grid.integ[nb] = (self.grid.integ[nb] - 0.3 * brit).max(floor);
                    }
                }
            }
            let (i, j) = self.grid.ij(k);
            self.break_cell(i, j, V2::ZERO, 0.0);
        }
    }

    /// Heat diffusion and surface cooling on hot chunks.
    #[inline(never)]
    pub(crate) fn step_thermal(&mut self, dt_total: f64) {
        let g = &mut self.grid;
        let (w, h) = (g.w, g.h);
        let (chunks_w, chunks_h) = (g.chunks_w, g.chunks_h);
        let dx = self.cell_mm * 1e-3;
        // Split into stable substeps (alpha dt / dx^2 <= 0.2 for the most diffusive material).
        let alpha_max = 2.0e-5f64;
        let dt_max = 0.2 * dx * dx / alpha_max;
        let n = (dt_total / dt_max).ceil().max(1.0) as usize;
        let dt = dt_total / n as f64;
        let cool = (dt / self.params.cool_time_s as f64) as f32;
        let hot: Vec<usize> = g.chunk_hot.iter().collect();
        if hot.is_empty() {
            return;
        }
        // Hot chunks with the cells around them: what is there, and the temperatures before the
        // substep.
        let around = |c: usize| {
            let (cx, cy) = (c % chunks_w, c / chunks_w);
            ((cx * CHUNK) as isize - 1, (cy * CHUNK) as isize - 1)
        };
        let mut mats = vec![[[AIR; CHUNK + 2]; CHUNK + 2]; hot.len()];
        for (&c, m) in hot.iter().zip(&mut mats) {
            let (x, y) = around(c);
            g.mat.window(x, CHUNK + 2, y, m);
        }
        let mut temps = vec![[[0.0f32; CHUNK + 2]; CHUNK + 2]; hot.len()];
        for _ in 0..n {
            for (&c, t) in hot.iter().zip(&mut temps) {
                let (x, y) = around(c);
                g.temp.window(x, CHUNK + 2, y, t);
            }
            for ((&c, mat), temp) in hot.iter().zip(&mats).zip(&temps) {
                if g.mat.uniform(g.tile(c)) == Some(AIR) {
                    continue;
                }
                let (i0, j0, i1, j1) = chunk_range(c % chunks_w, c / chunks_w, w, h);
                let page = g.temp.page_mut(g.tile(c));
                for j in j0..j1 {
                    for i in i0..i1 {
                        let (x, y) = (i % CHUNK + 1, j % CHUNK + 1);
                        let m = mat[y][x];
                        if m == AIR {
                            continue;
                        }
                        let t = temp[y][x];
                        let a = self.props[m as usize].alpha as f64;
                        let f = (a * dt / (dx * dx)) as f32;
                        let mut lap = 0.0;
                        let mut exposed = false;
                        for (x, y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
                            if mat[y][x] != AIR {
                                lap += temp[y][x] - t;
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
                        page[j % CHUNK * CHUNK + i % CHUNK] = nt.min(self.props[m as usize].melt_k);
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
                    let k = g.idx(i, j);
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
                g.chunk_hot.set(c, false);
            }
            if edge[0] && cx > 0 {
                g.chunk_hot.set(c - 1, true);
            }
            if edge[1] && cx + 1 < chunks_w {
                g.chunk_hot.set(c + 1, true);
            }
            if edge[2] && cy > 0 {
                g.chunk_hot.set(c - chunks_w, true);
            }
            if edge[3] && cy + 1 < chunks_h {
                g.chunk_hot.set(c + chunks_w, true);
            }
        }
    }
}
