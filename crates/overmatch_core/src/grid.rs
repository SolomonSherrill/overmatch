//! The cell grid. Structure-of-arrays storage in chunks (`plane`), so that only material takes
//! memory and only active chunks update.
//!
//! Row 0 is the bottom (ground level); y grows upward. The outermost ring of cells is
//! kept as air so the solvers never need boundary special cases.
//!
//! A cell index goes up by 1 to the right and by `stride` upward, in every plane.

use crate::data::{AIR, MatId};
use crate::geom::{Depth, Shape, V2};
use crate::plane::{Flags, PAGE, Plane};
use crate::tank::owner;

pub const CHUNK: usize = 32;
pub const AMBIENT_K: f32 = 293.15;
/// A cell with no air beside it cools this many times slower than one at a surface.
pub(crate) const INSIDE_COOLS: f64 = 10.0;
/// Cells each way whose normals are worked out together.
const NORMALS: usize = 5;

#[derive(Clone, Debug)]
pub struct Grid {
    /// Cells across and up.
    pub w: usize,
    pub h: usize,
    pub cell_mm: f32,
    /// Columns in a row of cell indices, as a power of two (at least `w + 1`).
    pub(crate) shift: u32,
    /// Material. Changed through `set_mat` only.
    pub mat: Plane<MatId>,
    /// Which shape (plate) a cell came from, 1-based; 0 = none.
    pub owner: Plane<u16>,
    /// Fraction of the cell covered by material (edge cells < 1). Scales mass and strength.
    pub cover: Plane<f32>,
    /// Structural integrity 0..1 (damage from stress, strain and fragments).
    pub integ: Plane<f32>,
    /// Outward surface normal; zero for interior cells.
    pub nx: Plane<f32>,
    pub ny: Plane<f32>,
    /// Stress (pressure-like, compression positive), MPa.
    pub p: Plane<f32>,
    /// Velocity at the left and bottom face of each cell, m/s (there is a last face to the
    /// right of and above the last cell).
    pub vx: Plane<f32>,
    pub vy: Plane<f32>,
    /// Plastic displacement, mm.
    pub disp_x: Plane<f32>,
    pub disp_y: Plane<f32>,
    /// Accumulated shear strain.
    pub strain: Plane<f32>,
    /// Progress of a shell consuming this cell (0..1).
    pub eat: Plane<f32>,
    /// Plastic crushing around a penetrating nose (0..1). Drawn as damage and breaks
    /// cells off beside the shell's path, but is the work the contact resistance
    /// already pays for, so it does not weaken the cell against the shell.
    pub crush: Plane<f32>,
    /// Temperature, K.
    pub temp: Plane<f32>,
    pub chunks_w: usize,
    pub chunks_h: usize,
    /// Chunk runs the stress solver.
    pub chunk_active: Flags,
    /// Chunk has cells above ambient temperature.
    pub chunk_hot: Flags,
    /// Chunk where material has changed since grains last looked (`terrain`).
    pub grains: Flags,
    /// Bumped whenever a chunk's visible state changes (renderer bookkeeping only).
    pub chunk_version: Vec<u32>,
    /// Cells of each material.
    pub(crate) count: Vec<u32>,
    /// Cells whose material has changed since pieces that came loose were last looked for.
    pub(crate) disturbed: Vec<usize>,
    /// Shapes were added since then.
    pub(crate) reshaped: bool,
}

impl Grid {
    pub fn new(w: usize, h: usize, cell_mm: f32) -> Self {
        let chunks_w = w.div_ceil(CHUNK);
        let chunks_h = h.div_ceil(CHUNK);
        let nc = chunks_w * chunks_h;
        let shift = (w + 1).max(CHUNK).next_power_of_two().trailing_zeros();
        let zero = |slot: usize| Plane::new(shift, h + 1, 0.0, slot);
        Grid {
            w,
            h,
            cell_mm,
            shift,
            mat: Plane::new(shift, h + 1, AIR, 0),
            owner: Plane::new(shift, h + 1, 0, 0),
            cover: zero(0),
            integ: zero(0),
            nx: zero(0),
            ny: zero(0),
            p: zero(1),
            vx: zero(2),
            vy: zero(3),
            disp_x: zero(4),
            disp_y: zero(5),
            strain: zero(6),
            eat: zero(0),
            crush: zero(0),
            temp: Plane::new(shift, h + 1, AMBIENT_K, 0),
            chunks_w,
            chunks_h,
            chunk_active: Flags::new(nc),
            chunk_hot: Flags::new(nc),
            grains: Flags::new(nc),
            chunk_version: vec![0; nc],
            count: vec![0; MatId::MAX as usize + 1],
            disturbed: Vec::new(),
            reshaped: false,
        }
    }

    #[inline(always)]
    pub fn idx(&self, i: usize, j: usize) -> usize {
        (j << self.shift) | i
    }
    /// Column and row of cell `k`.
    #[inline(always)]
    pub fn ij(&self, k: usize) -> (usize, usize) {
        (k & (self.stride() - 1), k >> self.shift)
    }
    /// From a cell's index to that of the one above it.
    #[inline(always)]
    pub fn stride(&self) -> usize {
        1 << self.shift
    }
    /// Does the chunk with cell (i, j) in it keep values of its own for each of its cells?
    pub fn is_unpacked(&self, i: usize, j: usize) -> bool {
        let tile = self.tile(j / CHUNK * self.chunks_w + i / CHUNK);
        self.mat.is_own(tile) || self.integ.is_own(tile) || self.p.is_own(tile)
    }

    /// Chunk `c`'s place in the planes' tables.
    #[inline(always)]
    pub(crate) fn tile(&self, c: usize) -> usize {
        let (cx, cy) = (c % self.chunks_w, c / self.chunks_w);
        (cy << (self.shift - CHUNK.trailing_zeros())) | cx
    }
    /// Tiles in a row of the planes' tables.
    #[inline(always)]
    pub(crate) fn tiles_w(&self) -> usize {
        self.stride() / CHUNK
    }
    #[inline]
    pub fn solid(&self, k: usize) -> bool {
        self.mat[k] != AIR
    }
    #[inline]
    pub fn chunk_of(&self, i: usize, j: usize) -> usize {
        (j / CHUNK) * self.chunks_w + i / CHUNK
    }
    /// Cell containing a point in mm, if inside the grid.
    #[inline]
    pub fn cell_at(&self, x_mm: f64, y_mm: f64) -> Option<(usize, usize)> {
        let c = self.cell_mm as f64;
        if x_mm < 0.0 || y_mm < 0.0 {
            return None;
        }
        let i = (x_mm / c) as usize;
        let j = (y_mm / c) as usize;
        if i < self.w && j < self.h {
            Some((i, j))
        } else {
            None
        }
    }
    pub fn center_mm(&self, i: usize, j: usize) -> V2 {
        let c = self.cell_mm as f64;
        V2::new((i as f64 + 0.5) * c, (j as f64 + 0.5) * c)
    }
    /// `center_mm` of cell `k`.
    pub fn center_of(&self, k: usize) -> V2 {
        let (i, j) = self.ij(k);
        self.center_mm(i, j)
    }
    /// Put `m` into cell `k`: the only way materials change.
    #[inline]
    pub(crate) fn set_mat(&mut self, k: usize, m: MatId) {
        let was = self.mat[k];
        if was != m {
            self.count[was as usize] = self.count[was as usize].wrapping_sub(1);
            self.count[m as usize] = self.count[m as usize].wrapping_add(1);
            self.mat[k] = m;
            let (i, j) = self.ij(k);
            let c = self.chunk_of(i, j);
            self.grains.set(c, true);
        }
        self.disturbed.push(k);
    }
    /// Is there any of material `m`?
    pub fn has(&self, m: MatId) -> bool {
        self.count[m as usize] > 0
    }
    pub fn width_mm(&self) -> f64 {
        self.w as f64 * self.cell_mm as f64
    }
    pub fn height_mm(&self) -> f64 {
        self.h as f64 * self.cell_mm as f64
    }

    #[inline]
    pub fn touch(&mut self, i: usize, j: usize) {
        let c = self.chunk_of(i, j);
        self.chunk_version[c] = self.chunk_version[c].wrapping_add(1);
    }
    #[inline]
    pub fn activate(&mut self, i: usize, j: usize) {
        let c = self.chunk_of(i, j);
        self.chunk_active.set(c, true);
    }
    #[inline]
    pub fn heat_flag(&mut self, i: usize, j: usize) {
        let c = self.chunk_of(i, j);
        self.chunk_hot.set(c, true);
    }

    /// Cell-centred velocity (average of the four faces), m/s.
    #[inline]
    pub fn cell_vel(&self, i: usize, j: usize) -> (f32, f32) {
        let k = self.idx(i, j);
        (
            0.5 * (self.vx[k] + self.vx[k + 1]),
            0.5 * (self.vy[k] + self.vy[k + self.stride()]),
        )
    }

    /// Rasterize vector shapes. Later shapes win where coverage is larger; one of `AIR` is a hole.
    /// Edge cells get coverage < 1 and the true outward normal from the geometry.
    pub fn rasterize(&mut self, shapes: &[(Shape, MatId, u16)]) {
        for (shape, mat, owner) in shapes {
            self.rasterize_one(shape, *mat, *owner);
        }
        self.reshaped = true;
        for v in self.chunk_version.iter_mut() {
            *v = v.wrapping_add(1);
        }
    }

    /// Give the cells of `owner` that are of `mat` the layers of it, going by how deep they are.
    /// The cells at the face are of the first layer, however thin that is: a plate thinner than
    /// a few cells would lose its face otherwise, which no cell's middle lies in.
    pub fn grade(&mut self, owner: u16, mat: MatId, depth: &Depth, layers: &[(f64, MatId)]) {
        let Some(last) = layers.last() else { return };
        let mine = |g: &Grid, k: &usize| g.owner[*k] == owner && g.mat[*k] == mat;
        let cells: Vec<usize> = self.solid_cells().filter(|k| mine(self, k)).collect();
        for k in cells {
            let at = self.center_of(k);
            let deep = depth.share(at);
            let layer = layers.iter().find(|l| deep < l.0).unwrap_or(last);
            let cell = self.cell_mm as f64;
            let front = at - depth.into(at) * cell;
            let covered = self
                .cell_at(front.x, front.y)
                .is_some_and(|(i, j)| self.owner[self.idx(i, j)] == owner);
            let face = depth.mm(at) <= 0.5 * cell + 1e-6 || (!covered && depth.mm(at) < 1.5 * cell);
            let layer = if face { &layers[0] } else { layer };
            self.set_mat(k, layer.1);
        }
    }

    /// Take away what the tank with the number `owner` has inside `shape`. (Cells it covers less
    /// than half of stay.)
    fn drill(&mut self, shape: &Shape, owner: u16) {
        let c = self.cell_mm as f64;
        let (lo, hi) = shape.bbox();
        let at = |mm: f64, n: usize| ((mm / c).max(1.0) as usize).min(n - 1);
        for j in at(lo.y, self.h)..(at(hi.y, self.h) + 1).min(self.h - 1) {
            for i in at(lo.x, self.w)..(at(hi.x, self.w) + 1).min(self.w - 1) {
                let k = self.idx(i, j);
                if self.mat[k] != AIR
                    && owner::same_tank(self.owner[k], owner)
                    && shape.contains(self.center_mm(i, j))
                {
                    self.clear_cell(i, j);
                }
            }
        }
    }

    fn rasterize_one(&mut self, shape: &Shape, mat: MatId, owner: u16) {
        if mat == AIR {
            return self.drill(shape, owner);
        }
        let c = self.cell_mm as f64;
        let (lo, hi) = shape.bbox();
        let i0 = ((lo.x / c).floor().max(1.0)) as usize;
        let j0 = ((lo.y / c).floor().max(1.0)) as usize;
        let i1 = ((hi.x / c).ceil() as isize).clamp(0, self.w as isize - 1) as usize;
        let j1 = ((hi.y / c).ceil() as isize).clamp(0, self.h as isize - 1) as usize;
        if i0 >= i1 || j0 >= j1 {
            return;
        }
        // Chunks the outline does not come near are all inside or all outside. The rest (and
        // those that hold something already) go cell by cell.
        let half = std::f64::consts::FRAC_1_SQRT_2 * CHUNK as f64 * c;
        let mut mixed: Vec<[usize; 4]> = Vec::new();
        for cy in j0 / CHUNK..=(j1 - 1) / CHUNK {
            for cx in i0 / CHUNK..=(i1 - 1) / CHUNK {
                let (x0, y0) = (cx * CHUNK, cy * CHUNK);
                let mid = V2::new(x0 as f64 + 16.0, y0 as f64 + 16.0) * c;
                let area = [
                    x0.max(i0),
                    y0.max(j0),
                    (x0 + CHUNK).min(i1),
                    (y0 + CHUNK).min(j1),
                ];
                // (With the cells around it, so that none of it is at a surface.)
                if shape.clearance(mid) <= half + 2.0 * c {
                    mixed.push(area);
                } else if shape.contains(mid) {
                    let tile = self.tile(cy * self.chunks_w + cx);
                    let at_edge =
                        x0 < 2 || y0 < 2 || x0 + CHUNK + 2 > self.w || y0 + CHUNK + 2 > self.h;
                    if at_edge || self.mat.uniform(tile) != Some(AIR) {
                        mixed.push(area);
                        continue;
                    }
                    self.mat.fill_tile(tile, mat);
                    self.count[AIR as usize] = self.count[AIR as usize].wrapping_sub(PAGE as u32);
                    self.count[mat as usize] += PAGE as u32;
                    self.owner.fill_tile(tile, owner);
                    self.cover.fill_tile(tile, 1.0);
                    self.integ.fill_tile(tile, 1.0);
                    self.temp.fill_tile(tile, AMBIENT_K);
                    self.nx.fill_tile(tile, 0.0);
                    self.ny.fill_tile(tile, 0.0);
                }
            }
        }
        for &[i0, j0, i1, j1] in &mixed {
            for j in j0..j1 {
                for i in i0..i1 {
                    self.cover_cell(i, j, shape, mat, owner);
                }
            }
        }
        // Full-coverage cells that touch air are surface cells too.
        for &[i0, j0, i1, j1] in &mixed {
            for j in j0..j1 {
                for i in i0..i1 {
                    let k = self.idx(i, j);
                    if self.mat[k] == AIR || self.owner[k] != owner || self.cover[k] < 1.0 {
                        continue;
                    }
                    if self.touches_air(i, j) {
                        let n = shape.outward_normal_near(self.center_mm(i, j));
                        self.nx.put(k, n.x as f32);
                        self.ny.put(k, n.y as f32);
                    }
                }
            }
        }
    }

    /// Rasterize one cell of a shape.
    fn cover_cell(&mut self, i: usize, j: usize, shape: &Shape, mat: MatId, owner: u16) {
        const S: usize = 6;
        let c = self.cell_mm as f64;
        let centre = self.center_mm(i, j);
        let far = std::f64::consts::FRAC_1_SQRT_2 * c * 1.001;
        let mut hits = 0;
        if shape.clearance(centre) > far {
            // The outline does not cross it.
            if shape.contains(centre) {
                hits = S * S;
            }
        } else {
            for sy in 0..S {
                for sx in 0..S {
                    let p = V2::new(
                        (i as f64 + (sx as f64 + 0.5) / S as f64) * c,
                        (j as f64 + (sy as f64 + 0.5) / S as f64) * c,
                    );
                    if shape.contains(p) {
                        hits += 1;
                    }
                }
            }
        }
        let cov = hits as f32 / (S * S) as f32;
        if cov < 0.03 {
            return;
        }
        let k = self.idx(i, j);
        let there = self.mat[k] != AIR;
        // Armor always takes the cells of terrain it is put into, so a plate or a tank stands in
        // a berm the same however the two were put down.
        use crate::tank::owner;
        let ground = |o: u16| owner::terrain(o).is_some();
        let displaced = there && ground(self.owner[k]) && !ground(owner);
        if there && !displaced && self.cover[k] >= cov {
            // Overlap: keep the existing material, but add coverage.
            let sum = (self.cover[k] + cov).min(1.0);
            self.cover.put(k, sum);
            return;
        }
        let prev = if there && !displaced {
            self.cover[k]
        } else {
            0.0
        };
        self.set_mat(k, mat);
        self.owner[k] = owner;
        self.cover[k] = (cov + prev).min(1.0);
        self.integ[k] = 1.0;
        self.temp.put(k, AMBIENT_K);
        let n = if cov < 1.0 {
            shape.outward_normal_near(centre)
        } else {
            V2::ZERO
        };
        self.nx.put(k, n.x as f32);
        self.ny.put(k, n.y as f32);
    }

    pub fn touches_air(&self, i: usize, j: usize) -> bool {
        let w = self.stride();
        let k = self.idx(i, j);
        self.mat[k - 1] == AIR
            || self.mat[k + 1] == AIR
            || self.mat[k - w] == AIR
            || self.mat[k + w] == AIR
    }

    /// Outward normal of the material's surface near a cell, as far as there is air within
    /// `reach` cells of it; zero deep inside. The stored normal sees as far as the next cell.
    pub fn normal_around(&self, i: usize, j: usize, reach: i32) -> V2 {
        let k = self.idx(i, j);
        if reach <= 1 {
            return V2::new(self.nx[k] as f64, self.ny[k] as f64);
        }
        let (mut gx, mut gy, mut any_air) = (0.0f32, 0.0f32, false);
        for dj in -reach..=reach {
            let y = j as i32 + dj;
            if y < 0 || y >= self.h as i32 {
                continue;
            }
            // A row of the disc: cells without material have no cover.
            let wide = ((reach * reach - dj * dj) as f32).sqrt() as i32;
            let lo = (i as i32 - wide).max(0);
            let hi = (i as i32 + wide).min(self.w as i32 - 1);
            let mut sum = 0.0f32;
            let mut x = lo;
            while x <= hi {
                let k = self.idx(x as usize, y as usize);
                let (cover, mat) = (self.cover.run(k), self.mat.run(k));
                let n = cover.len().min((hi + 1 - x) as usize);
                for (n, (c, m)) in cover[..n].iter().zip(&mat[..n]).enumerate() {
                    gx += (x + n as i32 - i as i32) as f32 * c;
                    sum += c;
                    any_air |= *m == AIR;
                }
                x += n as i32;
            }
            gy += dj as f32 * sum;
        }
        let l = (gx * gx + gy * gy).sqrt();
        if any_air && l > 1e-3 {
            V2::new((-gx / l) as f64, (-gy / l) as f64)
        } else {
            V2::ZERO
        }
    }

    /// Recompute surface normals from neighbouring coverage around a damaged spot.
    pub fn recompute_normals(&mut self, ci: usize, cj: usize, radius: usize) {
        let i0 = ci.saturating_sub(radius).max(1);
        let j0 = cj.saturating_sub(radius).max(1);
        let i1 = (ci + radius).min(self.w - 2);
        let j1 = (cj + radius).min(self.h - 2);
        // (In blocks small enough to copy out with the cells around them.)
        for y0 in (j0..=j1).step_by(NORMALS) {
            for x0 in (i0..=i1).step_by(NORMALS) {
                let (x1, y1) = ((x0 + NORMALS - 1).min(i1), (y0 + NORMALS - 1).min(j1));
                self.normals_of_block(x0, y0, x1, y1);
            }
        }
    }

    /// Normals of the cells `i0..=i1`, `j0..=j1`: at most `NORMALS` each way.
    fn normals_of_block(&mut self, i0: usize, j0: usize, i1: usize, j1: usize) {
        let mut mat = [[AIR; NORMALS + 3]; NORMALS + 2];
        let mut cover = [[0.0f32; NORMALS + 3]; NORMALS + 2];
        let (nx, ny) = (i1 - i0 + 3, j1 - j0 + 3);
        let (x0, y0) = (i0 as isize - 1, j0 as isize - 1);
        self.mat.window(x0, nx, y0, &mut mat[..ny]);
        self.cover.window(x0, nx, y0, &mut cover[..ny]);
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = self.idx(i, j);
                let (y, x) = (j - j0, i - i0);
                if mat[y + 1][x + 1] == AIR {
                    self.nx.put(k, 0.0);
                    self.ny.put(k, 0.0);
                    continue;
                }
                let mut any_air = false;
                let mut gx = 0.0f32;
                let mut gy = 0.0f32;
                for dj in 0..3 {
                    for di in 0..3 {
                        let air = mat[y + dj][x + di] == AIR;
                        let f = if air { 0.0 } else { cover[y + dj][x + di] };
                        any_air |= air;
                        let wgt = if di == 1 || dj == 1 { 2.0 } else { 1.0 };
                        gx += (di as f32 - 1.0) * f * wgt;
                        gy += (dj as f32 - 1.0) * f * wgt;
                    }
                }
                let l = (gx * gx + gy * gy).sqrt();
                if any_air && l > 1e-4 {
                    self.nx.put(k, -gx / l);
                    self.ny.put(k, -gy / l);
                } else if !any_air {
                    self.nx.put(k, 0.0);
                    self.ny.put(k, 0.0);
                }
            }
        }
    }

    /// Fill an air cell with settled debris: loose, partly covering, already damaged.
    pub fn place_rubble(&mut self, i: usize, j: usize, mat: MatId, cover: f32, temp: f32) {
        let k = self.idx(i, j);
        self.set_mat(k, mat);
        self.owner.put(k, 0);
        self.cover[k] = cover;
        self.integ[k] = 0.5;
        self.forget_wear(k);
        self.temp.put(k, temp);
        self.touch(i, j);
        self.activate(i, j);
    }

    /// Everything that has been done to the material of cell `k`, apart from damage and heat.
    fn forget_wear(&mut self, k: usize) {
        for plane in [
            &mut self.p,
            &mut self.strain,
            &mut self.eat,
            &mut self.crush,
            &mut self.disp_x,
            &mut self.disp_y,
        ] {
            plane.put(k, 0.0);
        }
    }

    /// Remove a cell's material (it became debris or was consumed).
    pub fn clear_cell(&mut self, i: usize, j: usize) {
        let k = self.idx(i, j);
        self.set_mat(k, AIR);
        self.owner.put(k, 0);
        self.cover.put(k, 0.0);
        self.integ.put(k, 0.0);
        self.forget_wear(k);
        self.temp.put(k, AMBIENT_K);
        self.nx.put(k, 0.0);
        self.ny.put(k, 0.0);
        self.touch(i, j);
    }

    /// Move a cell's contents into an empty neighbour (plastic flow / bulging).
    pub fn move_cell(&mut self, from: usize, to: usize) {
        self.set_mat(to, self.mat[from]);
        self.owner.put(to, self.owner[from]);
        for plane in [
            &mut self.cover,
            &mut self.integ,
            &mut self.p,
            &mut self.strain,
            &mut self.temp,
            &mut self.crush,
        ] {
            plane.put(to, plane[from]);
        }
        self.eat.put(to, 0.0);
        self.disp_x.put(to, 0.0);
        self.disp_y.put(to, 0.0);
        let (fi, fj) = self.ij(from);
        let (ti, tj) = self.ij(to);
        self.clear_cell(fi, fj);
        self.touch(ti, tj);
        self.activate(ti, tj);
    }

    pub fn solid_count(&self) -> usize {
        self.count[1..].iter().map(|&n| n as usize).sum()
    }

    /// Every cell with material, in order.
    pub fn solid_cells(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.h).flat_map(move |j| {
            let mut i = 0;
            std::iter::from_fn(move || {
                while i < self.w {
                    let k = self.idx(i, j);
                    if i % CHUNK == 0 && self.mat.is_blank(self.tile(self.chunk_of(i, j))) {
                        i += CHUNK;
                        continue;
                    }
                    i += 1;
                    if self.mat[k] != AIR {
                        return Some(k);
                    }
                }
                None
            })
        })
    }

    /// The first cell of every row of cells with material side by side that is shorter than
    /// `max`, in order.
    pub(crate) fn short_rows(&self, max: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for j in 0..self.h {
            let end = self.idx(0, j) + self.w;
            // Cells with material just before `k`.
            let mut n = 0;
            let mut done = |k: usize, n: &mut usize| {
                if (1..max).contains(n) {
                    out.push(k - *n);
                }
                *n = 0;
            };
            let mut k = self.idx(0, j);
            while k < end {
                let row = self.mat.run(k);
                let row = &row[..row.len().min(end - k)];
                if self
                    .mat
                    .is_blank(self.tile(self.chunk_of(k - self.idx(0, j), j)))
                {
                    done(k, &mut n);
                } else {
                    for (x, &m) in row.iter().enumerate() {
                        if m == AIR {
                            done(k + x, &mut n);
                        } else {
                            n += 1;
                        }
                    }
                }
                k += row.len();
            }
            done(end, &mut n);
        }
        out
    }

    /// Take shape `owner` out of the numbering: those after it move up.
    pub(crate) fn renumber(&mut self, new: impl Fn(u16) -> u16) {
        self.owner.map(new);
    }

    /// Give back the memory of chunks (a plane at a time) that are all the same inside. Call
    /// when nothing much happens: whatever is written to next is unpacked again. Changes no value.
    pub fn pack(&mut self) {
        self.mat.pack();
        self.owner.pack();
        self.each_field(|f| f.pack());
    }

    fn each_field(&mut self, mut f: impl FnMut(&mut Plane<f32>)) {
        for plane in [
            &mut self.cover,
            &mut self.integ,
            &mut self.nx,
            &mut self.ny,
            &mut self.p,
            &mut self.vx,
            &mut self.vy,
            &mut self.disp_x,
            &mut self.disp_y,
            &mut self.strain,
            &mut self.eat,
            &mut self.crush,
            &mut self.temp,
        ] {
            f(plane);
        }
    }

    /// Memory taken by the cells, bytes.
    pub fn bytes(&self) -> usize {
        let fields = [
            &self.cover,
            &self.integ,
            &self.nx,
            &self.ny,
            &self.p,
            &self.vx,
            &self.vy,
            &self.disp_x,
            &self.disp_y,
            &self.strain,
            &self.eat,
            &self.crush,
            &self.temp,
        ];
        self.mat.bytes() + self.owner.bytes() + fields.iter().map(|f| f.bytes()).sum::<usize>()
    }

    /// Thickness of solid material along a ray (mm), measured by marching the grid,
    /// weighting each cell by coverage. Optionally restricted to one owner.
    pub fn los_thickness(&self, origin: V2, dir: V2, max_mm: f64, owner: Option<u16>) -> f64 {
        let step = self.cell_mm as f64 * 0.25;
        let d = dir.norm();
        let mut t = 0.0;
        let mut total = 0.0;
        while t < max_mm {
            let p = origin + d * t;
            if let Some((i, j)) = self.cell_at(p.x, p.y) {
                let k = self.idx(i, j);
                if self.mat[k] != AIR && owner.is_none_or(|o| self.owner[k] == o) {
                    total += step * self.cover[k] as f64;
                }
            }
            t += step;
        }
        total
    }
}
