//! Row kernels of the stress solver (`fields.rs`), written so the compiler vectorizes
//! them: no branches on material, coefficients in flat arrays, one row of a chunk at a
//! time.

use crate::data::{AIR, MatId};
use crate::grid::CHUNK;
use crate::sim::MatProps;

/// Material coefficients per cell. Air has density 0. Rows are refreshed by comparing
/// the grid's materials with the ones last seen, so nothing has to report changes.
#[derive(Clone, Debug)]
pub(crate) struct Coef {
    seen: Vec<MatId>,
    pub rho: Vec<f32>,
    pub c: Vec<f32>,
    pub bulk: Vec<f32>,
    pub damping: Vec<f32>,
    pub spall: Vec<f32>,
    pub strain_fail: Vec<f32>,
    w: usize,
    chunks_w: usize,
    /// The part of each chunk row that has material, CHUNK rows per chunk.
    spans: Vec<Spans>,
    /// Chunks with material changes since their last velocity pass. The next one covers
    /// the whole chunk, so that faces between two air cells go to zero.
    changed: Vec<bool>,
    /// This substep's velocity pass must cover the whole chunk.
    full: Vec<bool>,
}

/// Ranges of columns, relative to the chunk's first one.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spans {
    /// Solid cells.
    pub cells: (u8, u8),
    /// Left faces of cells with material on either side (up to one past the last cell).
    pub fx: (u8, u8),
    /// Bottom faces with material on either side.
    pub fy: (u8, u8),
}

/// First to one past the last `x` in `0..n` for which `f` holds.
fn span(n: usize, f: impl Fn(usize) -> bool) -> (u8, u8) {
    match (0..n).find(|&x| f(x)) {
        Some(a) => (a as u8, (0..n).rfind(|&x| f(x)).unwrap_or(a) as u8 + 1),
        None => (0, 0),
    }
}

#[inline]
pub(crate) fn range(s: (u8, u8)) -> std::ops::Range<usize> {
    s.0 as usize..s.1 as usize
}

impl Coef {
    pub fn new(w: usize, h: usize) -> Self {
        let n = w * h;
        let chunks_w = w.div_ceil(CHUNK);
        let chunks = chunks_w * h.div_ceil(CHUNK);
        Self {
            w,
            chunks_w,
            spans: vec![Spans::default(); chunks * CHUNK],
            changed: vec![true; chunks],
            full: vec![false; chunks],
            seen: vec![AIR; n],
            rho: vec![0.0; n],
            c: vec![0.0; n],
            bulk: vec![0.0; n],
            damping: vec![0.0; n],
            spall: vec![f32::INFINITY; n],
            strain_fail: vec![1.0; n],
        }
    }

    /// Bring cells `k0..k1` (part of one row) up to date.
    #[inline]
    pub fn refresh(&mut self, mat: &[MatId], props: &[MatProps], k0: usize, k1: usize) {
        if self.seen[k0..k1] == mat[k0..k1] {
            return;
        }
        for k in k0..k1 {
            let m = mat[k];
            if self.seen[k] == m {
                continue;
            }
            self.seen[k] = m;
            // The faces to the right and above belong to the next cells.
            let (i, j) = (k % self.w, k / self.w);
            for (i, j) in [(i, j), (i + 1, j), (i, j + 1)] {
                if let Some(c) = self
                    .changed
                    .get_mut(j / CHUNK * self.chunks_w + i.min(self.w - 1) / CHUNK)
                {
                    *c = true;
                }
            }
            if m == AIR {
                self.rho[k] = 0.0;
                self.c[k] = 0.0;
                self.bulk[k] = 0.0;
                self.damping[k] = 0.0;
                self.spall[k] = f32::INFINITY;
                self.strain_fail[k] = 1.0;
            } else {
                let q = &props[m as usize];
                self.rho[k] = q.rho;
                self.c[k] = q.c;
                self.bulk[k] = q.bulk_mpa;
                self.damping[k] = q.damping;
                self.spall[k] = q.spall_mpa;
                self.strain_fail[k] = q.strain_fail;
            }
        }
    }
}

impl Coef {
    pub fn full(&self, chunk: usize) -> bool {
        self.full[chunk]
    }

    /// Spans of row `row` (0..CHUNK) of a chunk.
    #[inline]
    pub fn spans(&self, chunk: usize, row: usize) -> Spans {
        self.spans[chunk * CHUNK + row]
    }

    /// Once all active chunks are refreshed: recompute the spans of a chunk, with cells
    /// `i0..i1` by `j0..j1`, if its material changed.
    pub fn update_spans(&mut self, chunk: usize, (i0, j0, i1, j1): (usize, usize, usize, usize)) {
        self.full[chunk] = std::mem::take(&mut self.changed[chunk]);
        if !self.full[chunk] {
            return;
        }
        let n = i1 - i0;
        for j in j0..j1 {
            let k = j * self.w + i0;
            let solid = |k: usize| self.rho[k] > 0.0;
            self.spans[chunk * CHUNK + j % CHUNK] = Spans {
                cells: span(n, |x| solid(k + x)),
                fx: span(n + 1, |x| solid(k + x - 1) || solid(k + x)),
                fy: span(n, |x| solid(k + x - self.w) || solid(k + x)),
            };
        }
    }
}

/// Largest value of a row (0 if none is positive), in lanes: a plain fold over floats is
/// not vectorized.
#[inline]
fn max_of(v: &[f32]) -> f32 {
    let mut lanes = [0.0f32; 8];
    let (chunks, rest) = v.as_chunks::<8>();
    for c in chunks {
        for (l, x) in lanes.iter_mut().zip(c) {
            *l = if *x > *l { *x } else { *l };
        }
    }
    let mut m = 0.0f32;
    for x in lanes.iter().chain(rest) {
        m = m.max(*x);
    }
    m
}

/// Constants of one substep.
#[derive(Clone, Copy)]
pub(crate) struct Step {
    pub dx: f32,
    pub dtf: f32,
    pub dt_us: f32,
    pub vd: f32,
    pub pd: f32,
    pub recover: f32,
    pub cell_mm: f32,
    pub spall_time_us: f32,
    /// Least distance from the source for geometric spreading, mm.
    pub r_min: f32,
}

/// New velocities of a row of faces between cells `ka + x` (low side) and `kb + x`.
/// `x2` and `y2` are the squared distances to the stress source, mm^2.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn faces(
    s: &Step,
    v: &mut [f32],
    p: &[f32],
    co: &Coef,
    ka: usize,
    kb: usize,
    x2: &[f32],
    y2: f32,
) {
    let n = v.len();
    let (pa, pb) = (&p[ka..ka + n], &p[kb..kb + n]);
    let (ra, rb) = (&co.rho[ka..ka + n], &co.rho[kb..kb + n]);
    let (ca, cb) = (&co.c[ka..ka + n], &co.c[kb..kb + n]);
    let x2 = &x2[..n];
    for x in 0..n {
        // (Everything is loaded before it is chosen from: a load behind a condition keeps
        // the loop from being vectorized.)
        let (qa, qb, c0, c1) = (pa[x], pb[x], ca[x], cb[x]);
        let (sa, sb) = (ra[x] > 0.0, rb[x] > 0.0);
        let qa = if sa { qa } else { 0.0 };
        let qb = if sb { qb } else { 0.0 };
        let sum = ra[x] + rb[x];
        let rho = if sa & sb { 0.5 * sum } else { sum };
        let c = if sb { c1 } else { c0 };
        let r = (x2[x] + y2).sqrt().max(s.r_min);
        let geo = c / (2.0 * r * 1e-3);
        let nv = v[x] - s.dtf / rho * (qb - qa) * 1e6 / s.dx;
        let nv = nv * (1.0 - s.dtf * (s.vd + geo)).max(0.0);
        v[x] = if sa | sb { nv } else { 0.0 };
    }
}

/// Cell arrays a row of the pressure pass writes.
pub(crate) struct CellRow<'a> {
    pub p: &'a mut [f32],
    pub strain: &'a mut [f32],
    pub integ: &'a mut [f32],
    pub dx: &'a mut [f32],
    pub dy: &'a mut [f32],
}

/// What a row of the pressure pass reports.
#[derive(Default)]
pub(crate) struct RowOut {
    pub solid: u32,
    pub max_p: f32,
    pub max_v: f32,
    /// Cells moving or stressed enough to wake the next chunk: any, first, last.
    pub live: [bool; 3],
    /// Some cell failed or moved half a cell: look at them one by one.
    pub events: bool,
}

/// Pressure, damage and plastic displacement of one row of cells starting at `k`.
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn cells(
    s: &Step,
    row: CellRow,
    vx: &[f32],
    vy: &[f32],
    co: &Coef,
    k: usize,
    w: usize,
    x2: &[f32],
    y2: f32,
    quiet: Option<&[bool; CHUNK]>,
) -> RowOut {
    let n = row.p.len();
    let fx = k + k / w;
    let rho = &co.rho[k..k + n];
    let solid_n: u32 = rho.iter().map(|&r| (r > 0.0) as u32).sum();
    let mut out = RowOut {
        solid: solid_n,
        ..Default::default()
    };
    let mut ap = [0.0f32; CHUNK];
    let mut av = [0.0f32; CHUNK];
    let mut ux = [0.0f32; CHUNK];
    let mut uy = [0.0f32; CHUNK];
    // Pressure.
    {
        let (x0, x1) = (&vx[fx..fx + n], &vx[fx + 1..fx + 1 + n]);
        let (y0, y1) = (&vy[k..k + n], &vy[k + w..k + w + n]);
        let (c, bulk) = (&co.c[k..k + n], &co.bulk[k..k + n]);
        let damping = &co.damping[k..k + n];
        let x2 = &x2[..n];
        let pr = &mut row.p[..n];
        let (ap, av) = (&mut ap[..n], &mut av[..n]);
        let (ux, uy) = (&mut ux[..n], &mut uy[..n]);
        for x in 0..n {
            let solid = rho[x] > 0.0;
            let div = (x1[x] - x0[x] + y1[x] - y0[x]) / s.dx;
            let r = (x2[x] + y2).sqrt().max(s.r_min);
            let geo = c[x] / (2.0 * r * 1e-3);
            let p = pr[x] - s.dtf * bulk[x] * div;
            let p = p * (1.0 - s.dtf * (s.pd + damping[x] + geo)).max(0.0);
            let p = if solid { p } else { pr[x] };
            pr[x] = p;
            ap[x] = if solid { p.abs() } else { 0.0 };
            let a = 0.5 * (x0[x] + x1[x]);
            let b = 0.5 * (y0[x] + y1[x]);
            ux[x] = if solid { a } else { 0.0 };
            uy[x] = if solid { b } else { 0.0 };
            av[x] = ux[x].abs().max(uy[x].abs());
        }
    }
    out.max_p = max_of(&ap[..n]);
    out.max_v = max_of(&av[..n]);
    let live = |x: usize| ap[x] > 1.0 || av[x] > 0.05;
    out.live = [out.max_p > 1.0 || out.max_v > 0.05, live(0), live(n - 1)];

    let loud = match quiet {
        Some(q) => std::array::from_fn(|x| !q[x]),
        None => [true; CHUNK],
    };
    let loud = &loud[..n];
    // Spall: tension beyond the dynamic spall strength.
    {
        let (p, spall) = (&row.p[..n], &co.spall[k..k + n]);
        let integ = &mut row.integ[..n];
        for x in 0..n {
            let over = (-p[x] / spall[x] - 1.0).min(3.0);
            let d = s.dt_us / s.spall_time_us * over * 0.5;
            let hit = (p[x] < -spall[x]) & loud[x];
            integ[x] = if hit { integ[x] - d } else { integ[x] };
        }
    }
    // Shear strain from velocity gradients (interior cells only).
    {
        let up = &co.rho[k + w..k + w + n];
        let down = &co.rho[k - w..k - w + n];
        let right = &co.rho[k + 1..k + 1 + n];
        let left = &co.rho[k - 1..k - 1 + n];
        let row_f = w + 1;
        let (u0, u1) = (&vx[fx + row_f..][..n], &vx[fx + row_f + 1..][..n]);
        let (d0, d1) = (&vx[fx - row_f..][..n], &vx[fx - row_f + 1..][..n]);
        let (r0, r1) = (&vy[k + 1..][..n], &vy[k + 1 + w..][..n]);
        let (l0, l1) = (&vy[k - 1..][..n], &vy[k - 1 + w..][..n]);
        let lim = &co.strain_fail[k..k + n];
        let strain = &mut row.strain[..n];
        let integ = &mut row.integ[..n];
        for x in 0..n {
            let inside = (rho[x] > 0.0)
                & (up[x] > 0.0)
                & (down[x] > 0.0)
                & (left[x] > 0.0)
                & (right[x] > 0.0);
            let shear = ((0.5 * (u0[x] + u1[x]) - 0.5 * (d0[x] + d1[x]) + 0.5 * (r0[x] + r1[x])
                - 0.5 * (l0[x] + l1[x]))
                / (2.0 * s.dx))
                .abs();
            let on = inside & (shear > 0.0) & loud[x];
            let e = strain[x] + shear * s.dtf;
            let e = if on { e } else { strain[x] };
            strain[x] = e;
            let d = 1.0 - (e - lim[x]) / lim[x];
            let torn = on & (e > lim[x]) & (d < integ[x]);
            integ[x] = if torn { d } else { integ[x] };
        }
    }
    // Plastic displacement (bulging): persistent motion beyond elastic recovery.
    {
        let (dxr, dyr) = (&mut row.dx[..n], &mut row.dy[..n]);
        let integ = &row.integ[..n];
        let (ux, uy) = (&ux[..n], &uy[..n]);
        let half = 0.5 * s.cell_mm;
        let mut events = 0u32;
        for x in 0..n {
            let solid = rho[x] > 0.0;
            let a = dxr[x] + (ux[x] * s.dtf * 1000.0 - dxr[x] * s.recover);
            let b = dyr[x] + (uy[x] * s.dtf * 1000.0 - dyr[x] * s.recover);
            let a = if solid { a } else { dxr[x] };
            let b = if solid { b } else { dyr[x] };
            dxr[x] = a;
            dyr[x] = b;
            events |= (solid & ((a.abs() > half) | (b.abs() > half) | (integ[x] <= 0.0))) as u32;
        }
        out.events = events != 0;
    }
    out
}
