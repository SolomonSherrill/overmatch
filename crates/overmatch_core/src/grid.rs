//! The cell grid. Structure-of-arrays storage, chunked so only active chunks update.
//!
//! Row 0 is the bottom (ground level); y grows upward. The outermost ring of cells is
//! kept as air so the solvers never need boundary special cases.

use crate::data::{AIR, MatId};
use crate::geom::{Shape, V2};

pub const CHUNK: usize = 32;
pub const AMBIENT_K: f32 = 293.15;

#[derive(Clone, Debug)]
pub struct Grid {
    pub w: usize,
    pub h: usize,
    pub cell_mm: f32,
    pub mat: Vec<MatId>,
    /// Which shape (plate) a cell came from, 1-based; 0 = none.
    pub owner: Vec<u16>,
    /// Fraction of the cell covered by material (edge cells < 1). Scales mass and strength.
    pub cover: Vec<f32>,
    /// Structural integrity 0..1 (damage from stress, strain and fragments).
    pub integ: crate::field::Field,
    /// Outward surface normal; zero for interior cells.
    pub nx: Vec<f32>,
    pub ny: Vec<f32>,
    /// Stress (pressure-like, compression positive), MPa.
    pub p: crate::field::Field,
    /// Face velocities, m/s. vx: (w+1)*h, face i sits between cell i-1 and i.
    pub vx: crate::field::Field,
    /// vy: w*(h+1), face j sits between cell j-1 and j.
    pub vy: crate::field::Field,
    /// Plastic displacement, mm.
    pub disp_x: crate::field::Field,
    pub disp_y: crate::field::Field,
    /// Accumulated shear strain.
    pub strain: crate::field::Field,
    /// Progress of a shell consuming this cell (0..1).
    pub eat: Vec<f32>,
    /// Plastic crushing around a penetrating nose (0..1). Drawn as damage and breaks
    /// cells off beside the shell's path, but is the work the contact resistance
    /// already pays for, so it does not weaken the cell against the shell.
    pub crush: Vec<f32>,
    /// Temperature, K.
    pub temp: Vec<f32>,
    pub chunks_w: usize,
    pub chunks_h: usize,
    /// Chunk runs the stress solver.
    pub chunk_active: Vec<bool>,
    /// Chunk has cells above ambient temperature.
    pub chunk_hot: Vec<bool>,
    /// Bumped whenever a chunk's visible state changes (renderer bookkeeping only).
    pub chunk_version: Vec<u32>,
}

impl Grid {
    pub fn new(w: usize, h: usize, cell_mm: f32) -> Self {
        let n = w * h;
        let chunks_w = w.div_ceil(CHUNK);
        let chunks_h = h.div_ceil(CHUNK);
        let nc = chunks_w * chunks_h;
        Grid {
            w,
            h,
            cell_mm,
            mat: vec![AIR; n],
            owner: vec![0; n],
            cover: vec![0.0; n],
            integ: crate::field::Field::new(n, 0.0, 0),
            nx: vec![0.0; n],
            ny: vec![0.0; n],
            p: crate::field::Field::new(n, 0.0, 1),
            vx: crate::field::Field::new((w + 1) * h, 0.0, 2),
            vy: crate::field::Field::new(w * (h + 1), 0.0, 3),
            disp_x: crate::field::Field::new(n, 0.0, 4),
            disp_y: crate::field::Field::new(n, 0.0, 5),
            strain: crate::field::Field::new(n, 0.0, 6),
            eat: vec![0.0; n],
            crush: vec![0.0; n],
            temp: vec![AMBIENT_K; n],
            chunks_w,
            chunks_h,
            chunk_active: vec![false; nc],
            chunk_hot: vec![false; nc],
            chunk_version: vec![0; nc],
        }
    }

    #[inline]
    pub fn idx(&self, i: usize, j: usize) -> usize {
        j * self.w + i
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
        self.chunk_active[c] = true;
    }
    #[inline]
    pub fn heat_flag(&mut self, i: usize, j: usize) {
        let c = self.chunk_of(i, j);
        self.chunk_hot[c] = true;
    }

    /// Cell-centred velocity (average of the four faces), m/s.
    #[inline]
    pub fn cell_vel(&self, i: usize, j: usize) -> (f32, f32) {
        let fx = j * (self.w + 1) + i;
        let fy = j * self.w + i;
        (
            0.5 * (self.vx[fx] + self.vx[fx + 1]),
            0.5 * (self.vy[fy] + self.vy[fy + self.w]),
        )
    }

    /// Rasterize vector shapes. Later shapes win where coverage is larger.
    /// Edge cells get coverage < 1 and the true outward normal from the geometry.
    pub fn rasterize(&mut self, shapes: &[(Shape, MatId, u16)]) {
        let c = self.cell_mm as f64;
        const S: usize = 6;
        for (shape, mat, owner) in shapes {
            let (lo, hi) = shape.bbox();
            let i0 = ((lo.x / c).floor().max(1.0)) as usize;
            let j0 = ((lo.y / c).floor().max(1.0)) as usize;
            let i1 = ((hi.x / c).ceil() as isize).clamp(0, self.w as isize - 1) as usize;
            let j1 = ((hi.y / c).ceil() as isize).clamp(0, self.h as isize - 1) as usize;
            for j in j0..j1 {
                for i in i0..i1 {
                    let mut hits = 0;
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
                    if hits == 0 {
                        continue;
                    }
                    let cov = hits as f32 / (S * S) as f32;
                    if cov < 0.03 {
                        continue;
                    }
                    let k = self.idx(i, j);
                    if self.mat[k] != AIR && self.cover[k] >= cov {
                        // Overlap: keep the existing material, but add coverage.
                        self.cover[k] = (self.cover[k] + cov).min(1.0);
                        continue;
                    }
                    let prev = if self.mat[k] != AIR {
                        self.cover[k]
                    } else {
                        0.0
                    };
                    self.mat[k] = *mat;
                    self.owner[k] = *owner;
                    self.cover[k] = (cov + prev).min(1.0);
                    self.integ[k] = 1.0;
                    self.temp[k] = AMBIENT_K;
                    let n = if cov < 1.0 {
                        shape.outward_normal_near(self.center_mm(i, j))
                    } else {
                        V2::ZERO
                    };
                    self.nx[k] = n.x as f32;
                    self.ny[k] = n.y as f32;
                }
            }
            // Full-coverage cells that touch air are surface cells too.
            for j in j0..j1 {
                for i in i0..i1 {
                    let k = self.idx(i, j);
                    if self.mat[k] == AIR || self.owner[k] != *owner || self.cover[k] < 1.0 {
                        continue;
                    }
                    if self.touches_air(i, j) {
                        let n = shape.outward_normal_near(self.center_mm(i, j));
                        self.nx[k] = n.x as f32;
                        self.ny[k] = n.y as f32;
                    }
                }
            }
        }
        for v in self.chunk_version.iter_mut() {
            *v = v.wrapping_add(1);
        }
    }

    pub fn touches_air(&self, i: usize, j: usize) -> bool {
        let w = self.w;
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
            let row = y as usize * self.w;
            let cells = row + lo as usize..row + hi as usize + 1;
            let mut sum = 0.0f32;
            for (n, (c, m)) in self.cover[cells.clone()]
                .iter()
                .zip(&self.mat[cells])
                .enumerate()
            {
                gx += (lo + n as i32 - i as i32) as f32 * c;
                sum += c;
                any_air |= *m == AIR;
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
        for j in j0..=j1 {
            for i in i0..=i1 {
                let k = self.idx(i, j);
                if self.mat[k] == AIR {
                    self.nx[k] = 0.0;
                    self.ny[k] = 0.0;
                    continue;
                }
                let mut any_air = false;
                let mut gx = 0.0f32;
                let mut gy = 0.0f32;
                for dj in -1i32..=1 {
                    for di in -1i32..=1 {
                        let kk =
                            (k as isize + dj as isize * self.w as isize + di as isize) as usize;
                        let f = if self.mat[kk] != AIR {
                            self.cover[kk]
                        } else {
                            0.0
                        };
                        if self.mat[kk] == AIR {
                            any_air = true;
                        }
                        let wgt = if di == 0 || dj == 0 { 2.0 } else { 1.0 };
                        gx += di as f32 * f * wgt;
                        gy += dj as f32 * f * wgt;
                    }
                }
                let l = (gx * gx + gy * gy).sqrt();
                if any_air && l > 1e-4 {
                    self.nx[k] = -gx / l;
                    self.ny[k] = -gy / l;
                } else if !any_air {
                    self.nx[k] = 0.0;
                    self.ny[k] = 0.0;
                }
            }
        }
    }

    /// Remove a cell's material (it became debris or was consumed).
    /// Fill an air cell with settled debris: loose, partly covering, already damaged.
    pub fn place_rubble(&mut self, i: usize, j: usize, mat: MatId, cover: f32, temp: f32) {
        let k = self.idx(i, j);
        self.mat[k] = mat;
        self.owner[k] = 0;
        self.cover[k] = cover;
        self.integ[k] = 0.5;
        self.p[k] = 0.0;
        self.strain[k] = 0.0;
        self.eat[k] = 0.0;
        self.crush[k] = 0.0;
        self.disp_x[k] = 0.0;
        self.disp_y[k] = 0.0;
        self.temp[k] = temp;
        self.touch(i, j);
        self.activate(i, j);
    }

    pub fn clear_cell(&mut self, i: usize, j: usize) {
        let k = self.idx(i, j);
        self.mat[k] = AIR;
        self.owner[k] = 0;
        self.cover[k] = 0.0;
        self.integ[k] = 0.0;
        self.p[k] = 0.0;
        self.strain[k] = 0.0;
        self.eat[k] = 0.0;
        self.crush[k] = 0.0;
        self.disp_x[k] = 0.0;
        self.disp_y[k] = 0.0;
        self.temp[k] = AMBIENT_K;
        self.nx[k] = 0.0;
        self.ny[k] = 0.0;
        self.touch(i, j);
    }

    /// Move a cell's contents into an empty neighbour (plastic flow / bulging).
    pub fn move_cell(&mut self, from: usize, to: usize) {
        self.mat[to] = self.mat[from];
        self.owner[to] = self.owner[from];
        self.cover[to] = self.cover[from];
        self.integ[to] = self.integ[from];
        self.p[to] = self.p[from];
        self.strain[to] = self.strain[from];
        self.temp[to] = self.temp[from];
        self.eat[to] = 0.0;
        self.crush[to] = self.crush[from];
        self.crush[from] = 0.0;
        self.disp_x[to] = 0.0;
        self.disp_y[to] = 0.0;
        let (fi, fj) = (from % self.w, from / self.w);
        let (ti, tj) = (to % self.w, to / self.w);
        self.clear_cell(fi, fj);
        self.touch(ti, tj);
        self.activate(ti, tj);
    }

    pub fn solid_count(&self) -> usize {
        self.mat.iter().filter(|&&m| m != AIR).count()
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
