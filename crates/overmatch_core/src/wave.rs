//! Row kernels of the stress solver (`fields.rs`), written so the compiler vectorizes
//! them: no branches on material, coefficients in flat arrays, one row of a chunk at a
//! time.

use crate::data::{AIR, MatId};
use crate::grid::{CHUNK, Grid};
use crate::params::SimParams;
use crate::plane::{Flags, Plane};
use crate::sim::MatProps;
use wide::f32x4;

/// Material coefficients per cell, for the chunks the solver has been in since it was last
/// quiet (`reset`). Air has density 0. Chunks are refreshed by comparing the grid's materials
/// with the ones last seen, so nothing has to report changes.
#[derive(Clone, Debug)]
pub(crate) struct Coef {
    seen: Plane<MatId>,
    pub rho: Plane<f32>,
    pub c: Plane<f32>,
    /// 0 also on the border of the window, whose cells are not stepped.
    pub bulk: Plane<f32>,
    pub damping: Plane<f32>,
    pub spall: Plane<f32>,
    pub strain_fail: Plane<f32>,
    /// Stress at which the material gives way in a crater (`MatProps::flow_pa`), Pa.
    pub flow: Plane<f32>,
    /// Density and wave speed at the left and bottom face of each cell; density 0
    /// between two air cells.
    pub rho_x: Plane<f32>,
    pub c_x: Plane<f32>,
    pub rho_y: Plane<f32>,
    pub c_y: Plane<f32>,
    /// 1 for cells with material on all four sides.
    pub inside: Plane<f32>,
    w: usize,
    h: usize,
    shift: u32,
    chunks_w: usize,
    /// The part of each row of a chunk that has material.
    spans: Vec<Option<Box<[Spans; CHUNK]>>>,
    /// Cells whose material changed since `settle_changes`.
    changed: Vec<usize>,
    /// Scratch: chunk rows with a change (chunk * CHUNK + row).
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
    pub fn new(g: &Grid) -> Self {
        let plane = |blank: f32, slot: usize| Plane::new(g.shift, g.h + 1, blank, slot);
        Self {
            w: g.w,
            h: g.h,
            shift: g.shift,
            chunks_w: g.chunks_w,
            spans: vec![None; g.chunks_w * g.chunks_h],
            changed: Vec::new(),
            rows: Vec::new(),
            seen: Plane::new(g.shift, g.h + 1, AIR, 0),
            rho: plane(0.0, 7),
            c: plane(0.0, 8),
            bulk: plane(0.0, 9),
            damping: plane(0.0, 10),
            spall: plane(f32::INFINITY, 11),
            strain_fail: plane(1.0, 12),
            flow: plane(f32::INFINITY, 13),
            rho_x: plane(0.0, 14),
            c_x: plane(0.0, 15),
            rho_y: plane(0.0, 16),
            c_y: plane(0.0, 17),
            inside: plane(0.0, 18),
        }
    }

    /// Forget all of it and give the memory back, when no chunk is active: it is worked out
    /// again where waves next run, as at the very start.
    pub fn reset(&mut self) {
        self.seen.clear();
        for plane in [
            &mut self.rho,
            &mut self.c,
            &mut self.bulk,
            &mut self.damping,
            &mut self.spall,
            &mut self.strain_fail,
            &mut self.flow,
            &mut self.rho_x,
            &mut self.c_x,
            &mut self.rho_y,
            &mut self.c_y,
            &mut self.inside,
        ] {
            plane.clear();
        }
        self.spans.fill(None);
        self.changed.clear();
    }

    pub fn bytes(&self) -> usize {
        let fields = [
            &self.rho,
            &self.c,
            &self.bulk,
            &self.damping,
            &self.spall,
            &self.strain_fail,
            &self.flow,
            &self.rho_x,
            &self.c_x,
            &self.rho_y,
            &self.c_y,
            &self.inside,
        ];
        let spans = self.spans.iter().flatten().count() * CHUNK * size_of::<Spans>();
        self.seen.bytes()
            + fields.iter().map(|f| f.bytes()).sum::<usize>()
            + spans
            + self.spans.len() * size_of::<usize>()
    }

    /// Bring chunk `c` and the cells around it up to date. (Chunks that are `active`
    /// themselves have their own turn.)
    #[inline]
    pub fn refresh_chunk(&mut self, g: &Grid, props: &[MatProps], c: usize, active: &Flags) {
        let tile = g.tile(c);
        let (cx, cy) = (c % g.chunks_w, c / g.chunks_w);
        let (i0, j0) = (cx * CHUNK, cy * CHUNK);
        if self.seen.page(tile) != g.mat.page(tile) {
            let (w, h) = (CHUNK.min(g.w - i0), CHUNK.min(g.h - j0));
            for j in j0..j0 + h {
                for i in i0..i0 + w {
                    self.see(g, props, g.idx(i, j));
                }
            }
        }
        // One cell around it.
        let (i1, j1) = (i0 + CHUNK, j0 + CHUNK);
        let on = |dx: isize, dy: isize| {
            let (x, y) = (cx as isize + dx, cy as isize + dy);
            let there = x >= 0 && y >= 0 && x < g.chunks_w as isize && y < g.chunks_h as isize;
            !there || active.get(y as usize * g.chunks_w + x as usize)
        };
        if !on(-1, 0) {
            for j in j0..j1.min(g.h) {
                self.see(g, props, g.idx(i0 - 1, j));
            }
        }
        if !on(1, 0) {
            for j in j0..j1.min(g.h) {
                self.see(g, props, g.idx(i1, j));
            }
        }
        if !on(0, -1) {
            for i in i0..i1.min(g.w) {
                self.see(g, props, g.idx(i, j0 - 1));
            }
        }
        if !on(0, 1) {
            for i in i0..i1.min(g.w) {
                self.see(g, props, g.idx(i, j1));
            }
        }
        for (dx, dy) in [(-1, -1), (1, -1), (-1, 1), (1, 1)] {
            if !on(dx, dy) {
                let i = if dx < 0 { i0 - 1 } else { i1 };
                let j = if dy < 0 { j0 - 1 } else { j1 };
                self.see(g, props, g.idx(i, j));
            }
        }
    }

    /// Bring `n` cells from `k` on (part of one row of a chunk) up to date.
    #[inline]
    pub fn refresh(&mut self, g: &Grid, props: &[MatProps], k: usize, n: usize) {
        if self.seen.run(k)[..n] != g.mat.run(k)[..n] {
            for k in k..k + n {
                self.see(g, props, k);
            }
        }
    }

    /// Bring cell `k` up to date.
    #[inline(always)]
    fn see(&mut self, g: &Grid, props: &[MatProps], k: usize) {
        let m = g.mat[k];
        if self.seen[k] != m {
            self.note_change(g, props, k, m);
        }
    }

    fn note_change(&mut self, g: &Grid, props: &[MatProps], k: usize, m: MatId) {
        self.seen[k] = m;
        let (i, j) = g.ij(k);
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
            let border = i == 0 || j == 0 || i + 1 == self.w || j + 1 == self.h;
            self.bulk[k] = if border { 0.0 } else { q.bulk_mpa };
            self.damping[k] = q.damping;
            // (Grains carry no tension and flow without breaking: nothing here cracks them.)
            let grain = q.grain.is_some();
            self.spall[k] = if grain { f32::INFINITY } else { q.spall_mpa };
            self.strain_fail[k] = if grain { f32::MAX } else { q.strain_fail };
            self.flow[k] = q.flow_pa() as f32;
        }
    }

    /// Spans of the rows of a chunk; none if it has no material.
    #[inline]
    pub fn spans(&self, chunk: usize) -> Option<&[Spans; CHUNK]> {
        self.spans[chunk].as_deref()
    }

    /// Once all active chunks are refreshed: update the faces, interior mask and spans
    /// around changed cells, and stop faces that now lie between two air cells.
    pub fn settle_changes(&mut self, vx: &mut Plane<f32>, vy: &mut Plane<f32>) {
        if self.changed.is_empty() {
            return;
        }
        let (w, h, up) = (self.w, self.h, 1usize << self.shift);
        let mut changed = std::mem::take(&mut self.changed);
        self.rows.clear();
        for &k in &changed {
            let (i, j) = (k & (up - 1), k >> self.shift);
            let steps = |i: usize, j: usize| i > 0 && j > 0 && i + 1 < w && j + 1 < h;
            for (i, k) in [(i, k), (i + 1, k + 1)] {
                if i > 0 && i < w && j > 0 && j + 1 < h {
                    let (rho, c) = self.face(k - 1, k);
                    self.rho_x.put(k, rho);
                    self.c_x.put(k, c);
                    if rho == 0.0 {
                        vx.put(k, 0.0);
                    }
                }
            }
            for (j, k) in [(j, k), (j + 1, k + up)] {
                if j > 0 && j < h && i > 0 && i + 1 < w {
                    let (rho, c) = self.face(k - up, k);
                    self.rho_y.put(k, rho);
                    self.c_y.put(k, c);
                    if rho == 0.0 {
                        vy.put(k, 0.0);
                    }
                }
            }
            for (di, dj) in [(0i32, 0i32), (1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (i, j) = (
                    i.wrapping_add_signed(di as isize),
                    j.wrapping_add_signed(dj as isize),
                );
                if i < w && j < h && steps(i, j) {
                    let k = j * up + i;
                    let inside = [k, k - 1, k + 1, k - up, k + up]
                        .iter()
                        .all(|&q| self.rho[q] > 0.0);
                    self.inside.put(k, inside as u32 as f32);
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
            let k = (chunk / self.chunks_w * CHUNK + r % CHUNK) * up + first;
            let n = (w - first).min(CHUNK);
            let (bulk, rho_x, rho_y) = (self.bulk.run(k), self.rho_x.run(k), self.rho_y.run(k));
            let new = Spans {
                cells: span(n, |x| bulk[x] > 0.0),
                fx: span(n, |x| rho_x[x] > 0.0),
                fy: span(n, |x| rho_y[x] > 0.0),
            };
            self.spans[chunk].get_or_insert_default()[r % CHUNK] = new;
        }
        changed.clear();
        self.changed = changed;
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

/// New velocities `v` of a row of faces between cells with stress `pa` (low side) and `pb`,
/// densities `rho` and wave speeds `c`. `x2` and `y2` are the squared distances to the stress
/// source, mm^2. (Air cells have p = 0.)
#[inline]
pub(crate) fn faces(
    s: &Step,
    v: &mut [f32],
    pa: &[f32],
    pb: &[f32],
    rho: &[f32],
    c: &[f32],
    x2: &[f32],
    y2: f32,
) {
    let n = v.len() / LANES;
    let y2 = all(y2);
    let v = blocks_mut(v, n);
    let (pa, pb) = (blocks(pa, 0, n), blocks(pb, 0, n));
    let (rho, c) = (blocks(rho, 0, n), blocks(c, 0, n));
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

/// `faces` for a single face: its new velocity.
pub(crate) fn one_face(s: &Step, v: f32, pa: f32, pb: f32, rho: f32, c: f32, r2: f32) -> f32 {
    let mut row = [v, 0.0, 0.0, 0.0];
    let pad = |x: f32| [x, 0.0, 0.0, 0.0];
    faces(
        s,
        &mut row,
        &pad(pa),
        &pad(pb),
        &pad(rho),
        &pad(c),
        &pad(r2),
        0.0,
    );
    row[0]
}

/// Cell arrays a row of the pressure pass writes.
pub(crate) struct CellRow<'a> {
    pub p: &'a mut [f32],
    pub strain: &'a mut [f32],
    pub integ: &'a mut [f32],
    pub dx: &'a mut [f32],
    pub dy: &'a mut [f32],
}

/// What it reads: velocities at the faces of the row's cells and of the rows above and below
/// (`vx` from the row's first left face on; `vy` from the column before it on, at the bottom
/// and the top faces), and the coefficients of its cells.
pub(crate) struct CellIn<'a> {
    pub vx: &'a [f32],
    pub vx_up: &'a [f32],
    pub vx_down: &'a [f32],
    pub vy: &'a [f32],
    pub vy_top: &'a [f32],
    pub bulk: &'a [f32],
    pub c: &'a [f32],
    pub damping: &'a [f32],
    pub spall: &'a [f32],
    pub inside: &'a [f32],
    pub strain_fail: &'a [f32],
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

/// Pressure, damage and plastic displacement of one row of cells (a whole number of blocks).
#[inline]
#[allow(clippy::too_many_arguments)]
pub(crate) fn cells(
    s: &Step,
    row: CellRow,
    i: CellIn,
    x2: &[f32],
    y2: f32,
    quiet: Option<&[bool; CHUNK]>,
) -> RowOut {
    let n = row.p.len() / LANES;
    let (zero, one, half) = (s.zero, s.one, s.half);
    let y2 = all(y2);
    let x2 = blocks(x2, 0, n);
    let (x0, x1) = (blocks(i.vx, 0, n), blocks(i.vx, 1, n));
    let (y0, y1) = (blocks(i.vy, 1, n), blocks(i.vy_top, 1, n));
    let (u0, u1) = (blocks(i.vx_up, 0, n), blocks(i.vx_up, 1, n));
    let (d0, d1) = (blocks(i.vx_down, 0, n), blocks(i.vx_down, 1, n));
    let (r0, r1) = (blocks(i.vy, 2, n), blocks(i.vy_top, 2, n));
    let (l0, l1) = (blocks(i.vy, 0, n), blocks(i.vy_top, 0, n));
    let (bulk, c) = (blocks(i.bulk, 0, n), blocks(i.c, 0, n));
    let (damping, spall) = (blocks(i.damping, 0, n), blocks(i.spall, 0, n));
    let (inside, lim) = (blocks(i.inside, 0, n), blocks(i.strain_fail, 0, n));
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
