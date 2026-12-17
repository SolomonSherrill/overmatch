//! A body's cells as a seamless quad mesh, and that mesh rasterized onto the grid.
//!
//! Each live cell is a quadrilateral whose corners are shared with its lattice
//! neighbours: a corner is the average of where each live cell around it puts it. On
//! a straight body the quads are exactly the rotated cell squares; when the body
//! bends, the quads stretch on the outside of the bend and squeeze on the inside,
//! so the outline stays closed (squares would open wedge gaps there). The renderer
//! draws this mesh while the body moves, and settling rasterizes the same mesh, so
//! the shape does not change when a body comes to rest.

use crate::geom::V2;
use crate::shell::Body;
use std::collections::BTreeMap;

/// One block of a body's lattice (n x n cells) as a quad in world space.
#[derive(Clone, Debug)]
pub struct BlockQuad {
    /// Block coordinates (ka, kb divided by n).
    pub key: (i32, i32),
    /// Live cells in the block (indices into `Body::cells`).
    pub members: Vec<usize>,
    /// Corners, world mm, counter-clockwise in body space: (-,-), (+,-), (+,+), (-,+).
    pub corners: [V2; 4],
}

/// A grid cell covered by a body.
#[derive(Clone, Copy, Debug)]
pub struct RasterCell {
    pub i: usize,
    pub j: usize,
    /// Share of the grid cell covered (0..1).
    pub cover: f32,
    /// The body cell covering most of it.
    pub cell: usize,
    /// Coverage-weighted temperature of the body cells over it, K.
    pub temp: f32,
}

struct Lattice {
    ka0: i32,
    kb0: i32,
    na: i32,
    nb: i32,
    idx: Vec<u32>,
}

impl Lattice {
    fn get(&self, ka: i32, kb: i32) -> Option<usize> {
        let (x, y) = (ka - self.ka0, kb - self.kb0);
        if x < 0 || y < 0 || x >= self.na || y >= self.nb {
            return None;
        }
        let v = self.idx[(y * self.na + x) as usize];
        (v != u32::MAX).then_some(v as usize)
    }
}

impl Body {
    fn lattice(&self) -> Option<Lattice> {
        let mut live = self.cells.iter().filter(|c| c.alive);
        let first = live.next()?;
        let (mut ka0, mut ka1, mut kb0, mut kb1) = (first.ka, first.ka, first.kb, first.kb);
        for c in live {
            ka0 = ka0.min(c.ka);
            ka1 = ka1.max(c.ka);
            kb0 = kb0.min(c.kb);
            kb1 = kb1.max(c.kb);
        }
        let (na, nb) = (ka1 - ka0 + 1, kb1 - kb0 + 1);
        let mut idx = vec![u32::MAX; (na * nb) as usize];
        for (i, c) in self.cells.iter().enumerate().filter(|(_, c)| c.alive) {
            idx[((c.kb - kb0) * na + (c.ka - ka0)) as usize] = i as u32;
        }
        Some(Lattice {
            ka0,
            kb0,
            na,
            nb,
            idx,
        })
    }

    /// Body-space position of the lattice corner at (ca2 / 2, cb2 / 2) (odd numbers:
    /// between cells), averaged over the live cells around it; from `fallback` alone
    /// if none of them is alive.
    fn corner(&self, lat: &Lattice, ca2: i32, cb2: i32, cell: f64, fallback: usize) -> V2 {
        let at = |q: usize| {
            let c = &self.cells[q];
            V2::new(
                c.a + (ca2 as f64 * 0.5 - c.ka as f64) * cell,
                c.b + (cb2 as f64 * 0.5 - c.kb as f64) * cell,
            )
        };
        let mut sum = V2::ZERO;
        let mut n = 0.0;
        for ka in [(ca2 - 1).div_euclid(2), (ca2 + 1).div_euclid(2)] {
            for kb in [(cb2 - 1).div_euclid(2), (cb2 + 1).div_euclid(2)] {
                if let Some(q) = lat.get(ka, kb) {
                    sum = sum + at(q);
                    n += 1.0;
                }
            }
        }
        if n > 0.0 {
            sum * (1.0 / n)
        } else {
            at(fallback)
        }
    }

    /// The live cells grouped into n x n blocks of the lattice, each as one quad
    /// (n = 1: one quad per cell). Deterministic order.
    pub fn block_quads(&self, cell: f64, n: i32) -> Vec<BlockQuad> {
        let mut quads = Vec::new();
        self.each_block(cell, n, |key, members, corners| {
            quads.push(BlockQuad {
                key,
                members: members.to_vec(),
                corners,
            });
        });
        quads
    }

    /// The same one by one, without keeping them (a length of barrel has tens of thousands, and
    /// is drawn every frame): key, members and corners of each `BlockQuad`.
    pub fn each_block(
        &self,
        cell: f64,
        n: i32,
        mut show: impl FnMut((i32, i32), &[usize], [V2; 4]),
    ) {
        let Some(lat) = self.lattice() else {
            return;
        };
        let n = n.max(1);
        let blocks = |k0: i32, len: i32| k0.div_euclid(n)..=(k0 + len - 1).div_euclid(n);
        let mut members: Vec<usize> = Vec::with_capacity((n * n) as usize);
        for ga in blocks(lat.ka0, lat.na) {
            for gb in blocks(lat.kb0, lat.nb) {
                members.clear();
                for kb in gb * n..(gb + 1) * n {
                    members.extend((ga * n..(ga + 1) * n).filter_map(|ka| lat.get(ka, kb)));
                }
                members.sort_unstable();
                let Some(&f) = members.first() else {
                    continue;
                };
                let (lo_a, hi_a) = (2 * ga * n - 1, 2 * (ga * n + n - 1) + 1);
                let (lo_b, hi_b) = (2 * gb * n - 1, 2 * (gb * n + n - 1) + 1);
                let w = |ca2, cb2| {
                    let p = self.corner(&lat, ca2, cb2, cell, f);
                    self.pos + self.body_to_world_vec(p)
                };
                let corners = [w(lo_a, lo_b), w(hi_a, lo_b), w(hi_a, hi_b), w(lo_a, hi_b)];
                show((ga, gb), &members, corners);
            }
        }
    }

    /// The body's quad mesh rasterized onto a grid of `cell` mm cells, `w` x `h`
    /// (4 x 4 samples per grid cell). Inverse mapping: every sample that falls inside
    /// a cell's quad is covered by it, so there are no holes and no doubles at any
    /// angle or bend.
    pub fn raster(&self, cell: f64, w: usize, h: usize) -> Vec<RasterCell> {
        const S: usize = 4;
        struct Acc {
            mask: u16,
            tally: Vec<(usize, u8)>,
            tsum: f32,
        }
        let mut acc: BTreeMap<(usize, usize), Acc> = BTreeMap::new();
        for q in self.block_quads(cell, 1) {
            let ci = q.members[0];
            let temp = self.cells[ci].temp;
            let c = q.corners;
            let (mut lo, mut hi) = (c[0], c[0]);
            for p in &c[1..] {
                lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            let i0 = (lo.x / cell).floor().max(0.0) as usize;
            let j0 = (lo.y / cell).floor().max(0.0) as usize;
            let i1 = ((hi.x / cell).floor() as usize).min(w.saturating_sub(1));
            let j1 = ((hi.y / cell).floor() as usize).min(h.saturating_sub(1));
            if hi.x < 0.0 || hi.y < 0.0 {
                continue;
            }
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let mut mine = 0u8;
                    let mut mask_add = 0u16;
                    let prev = acc.get(&(i, j)).map(|a| a.mask).unwrap_or(0);
                    for sy in 0..S {
                        for sx in 0..S {
                            let bit = 1u16 << (sy * S + sx);
                            if prev & bit != 0 {
                                continue;
                            }
                            let p = V2::new(
                                (i as f64 + (sx as f64 + 0.5) / S as f64) * cell,
                                (j as f64 + (sy as f64 + 0.5) / S as f64) * cell,
                            );
                            if in_tri(p, c[0], c[1], c[2]) || in_tri(p, c[0], c[2], c[3]) {
                                mask_add |= bit;
                                mine += 1;
                            }
                        }
                    }
                    if mine > 0 {
                        let a = acc.entry((i, j)).or_insert(Acc {
                            mask: 0,
                            tally: Vec::new(),
                            tsum: 0.0,
                        });
                        a.mask |= mask_add;
                        a.tally.push((ci, mine));
                        a.tsum += temp * mine as f32;
                    }
                }
            }
        }
        let mut out: Vec<RasterCell> = acc
            .into_iter()
            .map(|((i, j), a)| {
                let n = a.mask.count_ones() as f32;
                let cell = a.tally.iter().max_by_key(|t| t.1).map(|t| t.0).unwrap_or(0);
                RasterCell {
                    i,
                    j,
                    cover: n / (S * S) as f32,
                    cell,
                    temp: a.tsum / n,
                }
            })
            .collect();
        fill_enclosed(&mut out);
        out
    }
}

/// Where a tight bend folds the lattice over on the inside, the folded quads can leave
/// a sliver no sample lands in. Grid cells enclosed by the body (not reachable from
/// outside without crossing it) are body material: fill them from a neighbour.
fn fill_enclosed(out: &mut Vec<RasterCell>) {
    let Some(first) = out.first() else {
        return;
    };
    let (mut i0, mut i1, mut j0, mut j1) = (first.i, first.i, first.j, first.j);
    for r in out.iter() {
        i0 = i0.min(r.i);
        i1 = i1.max(r.i);
        j0 = j0.min(r.j);
        j1 = j1.max(r.j);
    }
    let (bw, bh) = (i1 - i0 + 3, j1 - j0 + 3);
    // Box with a one-cell margin; slot of each raster cell.
    let mut slot = vec![usize::MAX; bw * bh];
    for (n, r) in out.iter().enumerate() {
        slot[(r.j - j0 + 1) * bw + (r.i - i0 + 1)] = n;
    }
    let mut outside = vec![false; bw * bh];
    let mut stack = vec![0usize];
    outside[0] = true;
    while let Some(s) = stack.pop() {
        let (x, y) = (s % bw, s / bw);
        let mut push = |nx: usize, ny: usize| {
            let t = ny * bw + nx;
            if !outside[t] && slot[t] == usize::MAX {
                outside[t] = true;
                stack.push(t);
            }
        };
        if x > 0 {
            push(x - 1, y);
        }
        if x + 1 < bw {
            push(x + 1, y);
        }
        if y > 0 {
            push(x, y - 1);
        }
        if y + 1 < bh {
            push(x, y + 1);
        }
    }
    for y in 1..bh - 1 {
        for x in 1..bw - 1 {
            let s = y * bw + x;
            if outside[s] || slot[s] != usize::MAX {
                continue;
            }
            let nb = [s - 1, s + 1, s - bw, s + bw]
                .into_iter()
                .find(|&t| slot[t] != usize::MAX)
                .map(|t| out[slot[t]]);
            if let Some(nb) = nb {
                out.push(RasterCell {
                    i: x + i0 - 1,
                    j: y + j0 - 1,
                    cover: 1.0,
                    ..nb
                });
            }
        }
    }
}

/// Point in triangle (either winding; edges count as inside).
pub(crate) fn in_tri(p: V2, a: V2, b: V2, c: V2) -> bool {
    let d1 = (b - a).cross(p - a);
    let d2 = (c - b).cross(p - b);
    let d3 = (a - c).cross(p - c);
    let neg = d1 < 0.0 || d2 < 0.0 || d3 < 0.0;
    let pos = d1 > 0.0 || d2 > 0.0 || d3 > 0.0;
    !(neg && pos)
}
