//! Row kernels of the stress solver (`fields.rs`), written so the compiler vectorizes
//! them: no branches on material, coefficients in flat arrays, one row of a chunk at a
//! time.

use crate::data::{AIR, MatId};
use crate::grid::CHUNK;
use crate::params::SimParams;
use crate::sim::MatProps;
use wide::f32x4;

/// Material coefficients per cell. Air has density 0. Rows are refreshed by comparing
/// the grid's materials with the ones last seen, so nothing has to report changes.
#[derive(Clone, Debug)]
pub(crate) struct Coef {
    seen: Vec<MatId>,
    pub rho: crate::field::Field,
    pub c: crate::field::Field,
    /// 0 also on the border of the window, whose cells are not stepped.
    pub bulk: crate::field::Field,
    pub damping: crate::field::Field,
    pub spall: crate::field::Field,
    pub strain_fail: crate::field::Field,
    /// Stress at which the material gives way in a crater (`MatProps::flow_pa`), Pa.
    pub flow: crate::field::Field,
    /// Density and wave speed at the left and bottom face of each cell; density 0
    /// between two air cells.
    pub rho_x: crate::field::Field,
    pub c_x: crate::field::Field,
    pub rho_y: crate::field::Field,
    pub c_y: crate::field::Field,
    /// 1 for cells with material on all four sides.
    pub inside: crate::field::Field,
    w: usize,
    chunks_w: usize,
    /// The part of each chunk row that has material, CHUNK rows per chunk.
    spans: Vec<Spans>,
    /// Cells whose material changed since `settle_changes`.
    changed: Vec<usize>,
    /// Scratch: chunk rows with a change (index into `spans`).
    rows: Vec<usize>,
}

/// Ranges of columns, relative to the chunk's first one, in whole blocks. The window is
/// a whole number of blocks wide.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spans {
    /// Solid cells.
    pub cells: (u8, u8),
    /// Left faces of cells with material on either side.
    pub fx: (u8, u8),
    /// Bottom faces with material on either side.
    pub fy: (u8, u8),
}

/// The smallest range of whole blocks, counted in cells, that covers every `x` in `0..n`
/// for which `f` holds.
fn span(n: usize, f: impl Fn(usize) -> bool) -> (u8, u8) {
    let Some(a) = (0..n).find(|&x| f(x)) else {
        return (0, 0);
    };
    let b = (0..n).rfind(|&x| f(x)).unwrap_or(a) + 1;
    ((a / LANES * LANES) as u8, b.next_multiple_of(LANES) as u8)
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
            changed: Vec::new(),
            rows: Vec::new(),
            seen: vec![AIR; n],
            rho: crate::field::Field::new(n, 0.0, 7),
            c: crate::field::Field::new(n, 0.0, 8),
            bulk: crate::field::Field::new(n, 0.0, 9),
            damping: crate::field::Field::new(n, 0.0, 10),
            spall: crate::field::Field::new(n, f32::INFINITY, 11),
            strain_fail: crate::field::Field::new(n, 1.0, 12),
            flow: crate::field::Field::new(n, f32::INFINITY, 13),
            rho_x: crate::field::Field::new(n, 0.0, 14),
            c_x: crate::field::Field::new(n, 0.0, 15),
            rho_y: crate::field::Field::new(n, 0.0, 16),
            c_y: crate::field::Field::new(n, 0.0, 17),
            inside: crate::field::Field::new(n, 0.0, 18),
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
            let (i, j) = (k % self.w, k / self.w);
            self.changed.push(k);
            if m == AIR {
                self.rho[k] = 0.0;
                self.c[k] = 0.0;
                self.bulk[k] = 0.0;
                self.damping[k] = 0.0;
                self.spall[k] = f32::INFINITY;
                self.strain_fail[k] = 1.0;
                self.flow[k] = f32::INFINITY;
            } else {
                let q = &props[m as usize];
                self.rho[k] = q.rho;
                self.c[k] = q.c;
                let border = i == 0 || j == 0 || i + 1 == self.w || k + self.w >= self.seen.len();
                self.bulk[k] = if border { 0.0 } else { q.bulk_mpa };
                self.damping[k] = q.damping;
                self.spall[k] = q.spall_mpa;
                self.strain_fail[k] = q.strain_fail;
                self.flow[k] = q.flow_pa() as f32;
            }
        }
    }
}

impl Coef {
    /// Spans of row `row` (0..CHUNK) of a chunk.
    #[inline]
    pub fn spans(&self, chunk: usize, row: usize) -> Spans {
        self.spans[chunk * CHUNK + row]
    }

    /// Once all active chunks are refreshed: update the faces, interior mask and spans
    /// around changed cells, and stop faces that now lie between two air cells.
    pub fn settle_changes(&mut self, vx: &mut [f32], vy: &mut [f32]) {
        let (w, h) = (self.w, self.seen.len() / self.w);
        let changed = std::mem::take(&mut self.changed);
        self.rows.clear();
        for &k in &changed {
            let (i, j) = (k % w, k / w);
            let steps = |i: usize, j: usize| i > 0 && j > 0 && i + 1 < w && j + 1 < h;
            for (i, k) in [(i, k), (i + 1, k + 1)] {
                if i > 0 && i < w && j > 0 && j + 1 < h {
                    (self.rho_x[k], self.c_x[k]) = self.face(k - 1, k);
                    if self.rho_x[k] == 0.0 {
                        vx[k + j] = 0.0;
                    }
                }
            }
            for (j, k) in [(j, k), (j + 1, k + w)] {
                if j > 0 && j < h && i > 0 && i + 1 < w {
                    (self.rho_y[k], self.c_y[k]) = self.face(k - w, k);
                    if self.rho_y[k] == 0.0 {
                        vy[k] = 0.0;
                    }
                }
            }
            for (di, dj) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (i, j) = (
                    i.wrapping_add_signed(di as isize),
                    j.wrapping_add_signed(dj as isize),
                );
                if i < w && j < h && steps(i, j) {
                    let k = j * w + i;
                    let inside = [k, k - 1, k + 1, k - w, k + w]
                        .iter()
                        .all(|&q| self.rho[q] > 0.0);
                    self.inside[k] = inside as u32 as f32;
                }
            }
            for (i, j) in [(i, j), (i + 1, j), (i, j + 1)] {
                if i < w && j < h {
                    let chunk = j / CHUNK * self.chunks_w + i / CHUNK;
                    self.rows.push(chunk * CHUNK + j % CHUNK);
                }
            }
        }
        self.rows.sort_unstable();
        self.rows.dedup();
        for &r in &self.rows {
            let chunk = r / CHUNK;
            let first = chunk % self.chunks_w * CHUNK;
            let k = (chunk / self.chunks_w * CHUNK + r % CHUNK) * w + first;
            let n = (w - first).min(CHUNK);
            self.spans[r] = Spans {
                cells: span(n, |x| self.bulk[k + x] > 0.0),
                fx: span(n, |x| self.rho_x[k + x] > 0.0),
                fy: span(n, |x| self.rho_y[k + x] > 0.0),
            };
        }
        self.changed = changed;
        self.changed.clear();
    }

    /// Density and wave speed of the face between cells `a` (low side) and `b`.
    fn face(&self, a: usize, b: usize) -> (f32, f32) {
        let (ra, rb) = (self.rho[a], self.rho[b]);
        let sum = ra + rb;
        let rho = if ra > 0.0 && rb > 0.0 { 0.5 * sum } else { sum };
        (rho, if rb > 0.0 { self.c[b] } else { self.c[a] })
    }
}

/// Cells per block. Four: wider blocks take two registers per value on NEON and wasm, and
/// the pressure pass then spills most of them.
pub(crate) const LANES: usize = 4;
type Lanes = f32x4;
type Block = [f32; LANES];

/// `n` blocks of a row from `at`. (Slices of the same known length: one check up front
/// instead of one per block.)
#[inline(always)]
fn blocks(v: &[f32], at: usize, n: usize) -> &[Block] {
    &v[at..at + n * LANES].as_chunks().0[..n]
}

#[inline(always)]
fn blocks_mut(v: &mut [f32], n: usize) -> &mut [Block] {
    &mut v.as_chunks_mut().0[..n]
}

#[inline(always)]
fn get(b: &Block) -> Lanes {
    Lanes::from_array(*b)
}

/// Largest lane, and 0.
#[inline]
fn max_lane(v: Lanes) -> f32 {
    v.to_array().into_iter().fold(0.0, f32::max)
}

/// All lanes `x`. Spelled out: `splat` and `vector * scalar` fill an array in a loop, which
/// the compiler turns into a library call (memset_pattern16) on macOS.
#[inline(always)]
fn all(x: f32) -> Lanes {
    Lanes::from_array([x, x, x, x])
}

/// Constants of one substep, made once so the kernels only load them.
#[derive(Clone, Copy)]
pub(crate) struct Step {
    dx: Lanes,
    dx2: Lanes,
    dtf: Lanes,
    vd: Lanes,
    pd: Lanes,
    recover: Lanes,
    half_cell: Lanes,
    spall_rate: Lanes,
    /// Least distance from the source for geometric spreading, mm.
    r_min: Lanes,
    zero: Lanes,
    half: Lanes,
    one: Lanes,
    two: Lanes,
    three: Lanes,
    milli: Lanes,
    kilo: Lanes,
    mega: Lanes,
}

impl Step {
    pub fn new(dt: f32, cell_mm: f64, r_min: f32, params: &SimParams) -> Self {
        let dx = cell_mm as f32 * 1e-3;
        Self {
            dx: all(dx),
            dx2: all(2.0 * dx),
            dtf: all(dt),
            vd: all(params.v_damping * 1e6),
            pd: all(params.p_damping * 1e6),
            recover: all(dt * 1e6 / params.elastic_recovery_us),
            half_cell: all(0.5 * cell_mm as f32),
            spall_rate: all(dt * 1e6 / params.spall_time_us),
            r_min: all(r_min),
            zero: all(0.0),
            half: all(0.5),
            one: all(1.0),
            two: all(2.0),
            three: all(3.0),
            milli: all(1e-3),
            kilo: all(1000.0),
            mega: all(1e6),
        }
    }
}

/// New velocities of a row of faces between cells `ka + x` (low side) and `kb + x`, with
/// densities `rho` and wave speeds `c` (indexed as `kb`). `x2` and `y2` are the squared
/// distances to the stress source, mm^2. (Air cells have p = 0.)
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn faces(
    s: &Step,
    v: &mut [f32],
    p: &[f32],
    rho: &[f32],
    c: &[f32],
    ka: usize,
    kb: usize,
    x2: &[f32],
    y2: f32,
) {
    let n = v.len() / LANES;
    let y2 = all(y2);
    let v = blocks_mut(v, n);
    let (pa, pb) = (blocks(p, ka, n), blocks(p, kb, n));
    let (rho, c) = (blocks(rho, kb, n), blocks(c, kb, n));
    let x2 = blocks(x2, 0, n);
    for b in 0..n {
        let rho = get(&rho[b]);
        let r = (get(&x2[b]) + y2).sqrt().fast_max(s.r_min);
        let geo = get(&c[b]) / (r * s.two * s.milli);
        let dp = get(&pb[b]) - get(&pa[b]);
        let nv = get(&v[b]) - s.dtf / rho * dp * s.mega / s.dx;
        let nv = nv * (s.one - (geo + s.vd) * s.dtf).fast_max(s.zero);
        v[b] = (rho.simd_gt(s.zero) & nv).to_array();
    }
}

/// `faces` for a single face.
#[allow(clippy::too_many_arguments)]
pub(crate) fn one_face(
    s: &Step,
    v: &mut f32,
    p: &[f32],
    rho: &[f32],
    c: &[f32],
    ka: usize,
    kb: usize,
    x2: f32,
    y2: f32,
) {
    let mut row = [*v, 0.0, 0.0, 0.0];
    let pad = |x: f32| [x, 0.0, 0.0, 0.0];
    let p = [p[ka], 0.0, 0.0, 0.0, p[kb], 0.0, 0.0, 0.0];
    let (mut rho8, mut c8) = ([0.0; 8], [0.0; 8]);
    (rho8[4], c8[4]) = (rho[kb], c[kb]);
    faces(s, &mut row, &p, &rho8, &c8, 0, 4, &pad(x2), y2);
    *v = row[0];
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

/// Pressure, damage and plastic displacement of one row of cells starting at `k` (a whole
/// number of blocks).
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
    let n = row.p.len() / LANES;
    let fx = k + k / w;
    // Faces one row up or down.
    let row_f = w + 1;
    let (zero, one, half) = (s.zero, s.one, s.half);
    let y2 = all(y2);
    let x2 = blocks(x2, 0, n);
    let (x0, x1) = (blocks(vx, fx, n), blocks(vx, fx + 1, n));
    let (y0, y1) = (blocks(vy, k, n), blocks(vy, k + w, n));
    let (u0, u1) = (blocks(vx, fx + row_f, n), blocks(vx, fx + row_f + 1, n));
    let (d0, d1) = (blocks(vx, fx - row_f, n), blocks(vx, fx - row_f + 1, n));
    let (r0, r1) = (blocks(vy, k + 1, n), blocks(vy, k + 1 + w, n));
    let (l0, l1) = (blocks(vy, k - 1, n), blocks(vy, k - 1 + w, n));
    let (bulk, c) = (blocks(&co.bulk, k, n), blocks(&co.c, k, n));
    let (damping, spall) = (blocks(&co.damping, k, n), blocks(&co.spall, k, n));
    let (inside, lim) = (blocks(&co.inside, k, n), blocks(&co.strain_fail, k, n));
    let (pr, strain) = (blocks_mut(row.p, n), blocks_mut(row.strain, n));
    let integ = blocks_mut(row.integ, n);
    let (dx, dy) = (blocks_mut(row.dx, n), blocks_mut(row.dy, n));

    let mut solid_n = zero;
    let mut max_p = zero;
    let mut max_v = zero;
    let mut events = zero;
    let mut out = RowOut::default();
    let live = |p: f32, v: f32| p > 1.0 || v > 0.05;
    for b in 0..n {
        let bulk = get(&bulk[b]);
        let solid = bulk.simd_gt(zero);
        solid_n += solid & one;
        // Pressure.
        let (x0, x1) = (get(&x0[b]), get(&x1[b]));
        let (y0, y1) = (get(&y0[b]), get(&y1[b]));
        let div = (x1 - x0 + y1 - y0) / s.dx;
        let r = (get(&x2[b]) + y2).sqrt().fast_max(s.r_min);
        let geo = get(&c[b]) / (r * s.two * s.milli);
        let p0 = get(&pr[b]);
        let q = p0 - bulk * s.dtf * div;
        let decay = one - (get(&damping[b]) + s.pd + geo) * s.dtf;
        let p = solid.select(q * decay.fast_max(zero), p0);
        pr[b] = p.to_array();
        let ap = solid & p.abs();
        let ux = solid & ((x0 + x1) * half);
        let uy = solid & ((y0 + y1) * half);
        let av = ux.abs().fast_max(uy.abs());
        max_p = max_p.fast_max(ap);
        max_v = max_v.fast_max(av);
        if b == 0 {
            out.live[1] = live(ap.to_array()[0], av.to_array()[0]);
        }
        if b + 1 == n {
            out.live[2] = live(ap.to_array()[LANES - 1], av.to_array()[LANES - 1]);
        }

        let mut damaged = get(&integ[b]);
        // Spall: tension beyond the dynamic spall strength.
        let spall = get(&spall[b]);
        let mut hit = p.simd_lt(-spall);
        // Plastic shear strain, from velocity gradients (interior cells only).
        let up = get(&u0[b]) + get(&u1[b]);
        let down = get(&d0[b]) + get(&d1[b]);
        let right = get(&r0[b]) + get(&r1[b]);
        let left = get(&l0[b]) + get(&l1[b]);
        let shear = (up * half - down * half + right * half - left * half) / s.dx2;
        let shear = shear.abs();
        let mut on = get(&inside[b]).simd_gt(zero) & shear.simd_gt(zero);
        if let Some(quiet) = quiet {
            let q = &quiet[b * LANES..][..LANES];
            let loud: Block = std::array::from_fn(|x| !q[x] as u32 as f32);
            let loud = get(&loud).simd_gt(zero);
            hit &= loud;
            on &= loud;
        }
        if hit.any() {
            let over = (-p / spall - one).fast_min(s.three);
            damaged -= hit & (over * s.spall_rate * half);
        }
        let e = get(&strain[b]) + (on & (shear * s.dtf));
        strain[b] = e.to_array();
        let lim = get(&lim[b]);
        let torn = on & e.simd_gt(lim);
        if torn.any() {
            let rest = one - (e - lim) / lim;
            damaged = (torn & rest.simd_lt(damaged)).select(rest, damaged);
        }
        integ[b] = damaged.to_array();
        // Plastic displacement (bulging): persistent motion beyond elastic recovery.
        let (dx0, dy0) = (get(&dx[b]), get(&dy[b]));
        let a = dx0 + (ux * s.dtf * s.kilo - dx0 * s.recover);
        let c = dy0 + (uy * s.dtf * s.kilo - dy0 * s.recover);
        let (a, c) = (solid.select(a, dx0), solid.select(c, dy0));
        dx[b] = a.to_array();
        dy[b] = c.to_array();
        events |= solid
            & (a.abs().simd_gt(s.half_cell) | c.abs().simd_gt(s.half_cell) | damaged.simd_le(zero));
    }
    out.solid = solid_n.to_array().iter().sum::<f32>() as u32;
    out.max_p = max_lane(max_p);
    out.max_v = max_lane(max_v);
    out.live[0] = live(out.max_p, out.max_v);
    out.events = events.any();
    out
}
