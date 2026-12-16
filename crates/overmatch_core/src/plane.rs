//! Values per grid cell, stored in pages of one chunk each, and only where there is something to
//! store.
//!
//! A chunk whose cells all have the same value shares a page with every other such chunk, in
//! this plane, and takes no memory of its own: that is how empty air is kept (the first shared
//! page, `blank`), and the inside of an untouched plate. Reading does not care. The first write
//! to a shared page gives the chunk a page of its own; `pack` takes it back once all its cells
//! are the same again. Sharing compares bits, so packing never changes a value.

use crate::grid::CHUNK;
use std::ops::{Index, IndexMut};

/// Cells in a page.
pub const PAGE: usize = CHUNK * CHUNK;
const BITS: u32 = CHUNK.trailing_zeros();

pub trait Value: Copy + std::fmt::Debug + 'static {
    /// Bit for bit the same (0.0 and -0.0 are not).
    fn same(self, other: Self) -> bool;
}

impl Value for u8 {
    fn same(self, o: u8) -> bool {
        self == o
    }
}
impl Value for u16 {
    fn same(self, o: u16) -> bool {
        self == o
    }
}
impl Value for u32 {
    fn same(self, o: u32) -> bool {
        self == o
    }
}
impl Value for f32 {
    fn same(self, o: f32) -> bool {
        self.to_bits() == o.to_bits()
    }
}

/// Marks a page in `Plane::table` as belonging to that chunk alone.
const OWN: u32 = 1 << 31;

/// Values that shared pages are kept for, at most. (Materials, owners and "full" or "sound".)
const MAX_SHARED: usize = 256;

#[derive(Clone, Debug)]
pub struct Plane<T> {
    /// Cells from one row to the next in a cell index, as a power of two.
    shift: u32,
    /// Each chunk's page.
    table: Vec<u32>,
    values: Vec<T>,
    /// Where the first page starts. (The CPU compares only the low bits of addresses at first:
    /// a load from one plane right after a store to the same place in the page of another would
    /// wait for it. Planes used together start at different offsets.)
    start: usize,
    pages: u32,
    free: Vec<u32>,
    /// Shared pages and their values; the first is `blank`.
    shared: Vec<(T, u32)>,
}

impl<T: Value> Plane<T> {
    /// All `blank`, for cell indices with `1 << shift` cells a row and up to `rows` rows.
    pub fn new(shift: u32, rows: usize, blank: T, slot: usize) -> Self {
        let start = slot * 208;
        Plane {
            shift,
            table: vec![0; rows.div_ceil(CHUNK) << (shift - BITS)],
            values: vec![blank; start + PAGE],
            start,
            pages: 1,
            free: Vec::new(),
            shared: vec![(blank, 0)],
        }
    }

    pub fn blank(&self) -> T {
        self.shared[0].0
    }

    /// Forget everything.
    pub fn clear(&mut self) {
        self.table.fill(0);
        self.shared.truncate(1);
        self.free.clear();
        self.pages = 1;
        self.values.truncate(self.start + PAGE);
        self.values.shrink_to(self.start + 64 * PAGE);
    }

    /// Where cell `k` is: its chunk's place in the table, and its place in the page.
    #[inline(always)]
    fn place(&self, k: usize) -> (usize, usize) {
        let s = self.shift;
        let (i, j) = (k & ((1 << s) - 1), k >> s);
        let tile = ((j >> BITS) << (s - BITS)) | (i >> BITS);
        (tile, ((j % CHUNK) << BITS) | (i % CHUNK))
    }

    #[inline(always)]
    fn first(&self, tile: usize) -> usize {
        self.start + (((self.table[tile] & !OWN) as usize) << (2 * BITS))
    }

    #[inline(always)]
    pub fn page(&self, tile: usize) -> &[T; PAGE] {
        let a = self.first(tile);
        self.values[a..a + PAGE].first_chunk().unwrap()
    }

    /// The page to write to: from now on the chunk's own.
    #[inline(always)]
    pub fn page_mut(&mut self, tile: usize) -> &mut [T; PAGE] {
        if self.table[tile] & OWN == 0 {
            self.unpack(tile);
        }
        let a = self.first(tile);
        self.values[a..a + PAGE].first_chunk_mut().unwrap()
    }

    /// The pages of these chunks (no chunk twice) to write to, all at once.
    pub fn pages_mut(
        &mut self,
        tiles: impl Iterator<Item = Option<usize>> + Clone,
    ) -> Vec<Option<&mut [T; PAGE]>> {
        for t in tiles.clone().flatten() {
            if self.table[t] & OWN == 0 {
                self.unpack(t);
            }
        }
        let (all, _) = self.values[self.start..].as_chunks_mut::<PAGE>();
        let mut all: Vec<_> = all.iter_mut().map(Some).collect();
        let table = &self.table;
        tiles
            .map(|t| t.and_then(|t| all[(table[t] & !OWN) as usize].take()))
            .collect()
    }

    /// Write `v` to cell `k`, unless it is there already.
    #[inline(always)]
    pub fn put(&mut self, k: usize, v: T) {
        if !self[k].same(v) {
            self[k] = v;
        }
    }

    /// Nothing but `blank` there, as far as can be told without looking at every cell.
    #[inline(always)]
    pub fn is_blank(&self, tile: usize) -> bool {
        self.table[tile] == 0
    }

    /// The value of all cells of a chunk, if it shares its page.
    pub fn uniform(&self, tile: usize) -> Option<T> {
        (!self.is_own(tile)).then(|| self.values[self.first(tile)])
    }

    pub fn is_own(&self, tile: usize) -> bool {
        self.table[tile] & OWN != 0
    }

    /// The values from cell `k` to the end of its row in the chunk.
    #[inline(always)]
    pub fn run(&self, k: usize) -> &[T] {
        let (tile, q) = self.place(k);
        &self.page(tile)[q..(q | (CHUNK - 1)) + 1]
    }

    #[cold]
    #[inline(never)]
    fn unpack(&mut self, tile: usize) {
        let value = self.values[self.first(tile)];
        let page = self.free.pop().unwrap_or_else(|| {
            let new = self.start + ((self.pages as usize + 1) << (2 * BITS));
            if new > self.values.capacity() {
                // (By a quarter: doubling would leave half of a big tank's memory unused.)
                let more = (self.values.len() / 4).max(16 * PAGE);
                self.values.reserve_exact(more);
            }
            self.values.resize(new, value);
            self.pages += 1;
            self.pages - 1
        });
        self.table[tile] = page | OWN;
        let a = self.first(tile);
        self.values[a..a + PAGE].fill(value);
    }

    /// Give a whole chunk one value.
    pub fn fill_tile(&mut self, tile: usize, value: T) {
        let found = self.shared.iter().find(|s| s.0.same(value)).map(|s| s.1);
        let page = match found {
            Some(p) => p,
            None if self.shared.len() >= MAX_SHARED => {
                self.page_mut(tile).fill(value);
                return;
            }
            None => {
                // (Its page is made like any other, then shared.)
                self.page_mut(tile).fill(value);
                let p = self.table[tile] & !OWN;
                self.shared.push((value, p));
                self.table[tile] = p;
                return;
            }
        };
        if self.is_own(tile) {
            self.free.push(self.table[tile] & !OWN);
        }
        self.table[tile] = page;
    }

    /// Give back the pages of chunks whose cells are all the same.
    pub fn pack(&mut self) {
        for tile in 0..self.table.len() {
            if !self.is_own(tile) {
                continue;
            }
            let page = self.page(tile);
            let v = page[0];
            if page.iter().all(|x| x.same(v)) {
                self.fill_tile(tile, v);
            }
        }
        if self.free.len() > 64 && self.free.len() * 2 > self.pages as usize {
            self.move_together();
        }
    }

    /// Close the gaps that free pages leave.
    fn move_together(&mut self) {
        let mut values = self.values[..self.start].to_vec();
        let used = self.pages as usize - self.free.len();
        values.reserve_exact(used * PAGE);
        let mut n = 0;
        let mut take = |page: u32, values: &mut Vec<T>| {
            let a = self.start + ((page as usize) << (2 * BITS));
            values.extend_from_slice(&self.values[a..a + PAGE]);
            n += 1;
            n - 1
        };
        let mut shared = self.shared.clone();
        for s in &mut shared {
            s.1 = take(s.1, &mut values);
        }
        for e in &mut self.table {
            *e = if *e & OWN != 0 {
                take(*e & !OWN, &mut values) | OWN
            } else {
                let old = self.shared.iter().position(|s| s.1 == *e).unwrap();
                shared[old].1
            };
        }
        self.shared = shared;
        self.values = values;
        self.pages = n;
        self.free.clear();
    }

    /// Change every value, without giving any chunk a page of its own.
    pub fn map(&mut self, f: impl Fn(T) -> T) {
        for tile in 0..self.table.len() {
            if self.is_own(tile) {
                self.page_mut(tile).iter_mut().for_each(|v| *v = f(*v));
            } else {
                let v = self.values[self.first(tile)];
                let new = f(v);
                if !new.same(v) {
                    self.fill_tile(tile, new);
                }
            }
        }
    }

    /// Copy a window of `n` columns and `out.len()` rows, from column `i0` and row `j0` on.
    /// What lies outside the plane is `blank`.
    pub fn window<const N: usize>(&self, i0: isize, n: usize, j0: isize, out: &mut [[T; N]]) {
        debug_assert!(n <= N);
        let wide = 1isize << (self.shift - BITS);
        let high = self.table.len() as isize / wide;
        let size = CHUNK as isize;
        let mut r = 0;
        while r < out.len() {
            let j = j0 + r as isize;
            let (cy, y) = (j.div_euclid(size), j.rem_euclid(size) as usize);
            let rows = (CHUNK - y).min(out.len() - r);
            let mut x = 0;
            while x < n {
                let i = i0 + x as isize;
                let (cx, q) = (i.div_euclid(size), i.rem_euclid(size) as usize);
                let len = (CHUNK - q).min(n - x);
                let to = &mut out[r..r + rows];
                if cx < 0 || cy < 0 || cx >= wide || cy >= high {
                    let blank = self.blank();
                    to.iter_mut().for_each(|t| t[x..x + len].fill(blank));
                } else {
                    let page = self.page((cy * wide + cx) as usize);
                    let (from, _) = page[y * CHUNK..].as_chunks::<CHUNK>();
                    if len == CHUNK {
                        for (t, f) in to.iter_mut().zip(from) {
                            t[x..x + CHUNK].copy_from_slice(f);
                        }
                    } else if len == 1 {
                        for (t, f) in to.iter_mut().zip(from) {
                            t[x] = f[q];
                        }
                    } else {
                        for (t, f) in to.iter_mut().zip(from) {
                            t[x..x + len].copy_from_slice(&f[q..q + len]);
                        }
                    }
                }
                x += len;
            }
            r += rows;
        }
    }

    /// Memory taken, bytes.
    pub fn bytes(&self) -> usize {
        self.values.capacity() * size_of::<T>() + (self.table.capacity() + self.free.capacity()) * 4
    }

    /// Chunks with a page of their own.
    pub fn own_pages(&self) -> usize {
        self.table.iter().filter(|e| **e & OWN != 0).count()
    }
}

impl<T: Value> Index<usize> for Plane<T> {
    type Output = T;
    #[inline(always)]
    fn index(&self, k: usize) -> &T {
        let (tile, q) = self.place(k);
        &self.values[self.first(tile) + q]
    }
}

impl<T: Value> IndexMut<usize> for Plane<T> {
    #[inline(always)]
    fn index_mut(&mut self, k: usize) -> &mut T {
        let (tile, q) = self.place(k);
        if self.table[tile] & OWN == 0 {
            self.unpack(tile);
        }
        let a = self.first(tile) + q;
        &mut self.values[a]
    }
}

/// A flag for each chunk, quick to look through when few are set.
#[derive(Clone, Debug, Default)]
pub struct Flags {
    words: Vec<u64>,
    len: usize,
    count: usize,
}

impl Flags {
    pub fn new(len: usize) -> Self {
        Flags {
            words: vec![0; len.div_ceil(64)],
            len,
            count: 0,
        }
    }
    #[inline]
    pub fn get(&self, c: usize) -> bool {
        self.words[c / 64] >> (c % 64) & 1 != 0
    }
    #[inline]
    pub fn set(&mut self, c: usize, on: bool) {
        debug_assert!(c < self.len);
        let (word, bit) = (&mut self.words[c / 64], 1 << (c % 64));
        let was = *word & bit != 0;
        if was != on {
            *word ^= bit;
            self.count = if on { self.count + 1 } else { self.count - 1 };
        }
    }
    #[inline]
    pub fn any(&self) -> bool {
        self.count > 0
    }
    pub fn count(&self) -> usize {
        self.count
    }
    /// Those that are set, in order.
    pub fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.words.iter().enumerate().flat_map(|(n, &word)| {
            let mut left = word;
            std::iter::from_fn(move || {
                (left != 0).then(|| {
                    let b = left.trailing_zeros() as usize;
                    left &= left - 1;
                    n * 64 + b
                })
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHIFT: u32 = 7;

    /// Against a plain array, through any mix of writes, packing and mapping.
    #[test]
    fn a_plane_holds_what_is_written_to_it() {
        let mut rng = crate::rng::SimRng::new(3);
        let rows = 100;
        let n = rows << SHIFT;
        let mut plane = Plane::new(SHIFT, rows, 1.5f32, 3);
        let mut plain = vec![1.5f32; n];
        for round in 0..400 {
            for _ in 0..50 {
                let k = (rng.f64() * n as f64) as usize;
                let v = [1.5, 0.0, -0.0, 7.25][(rng.f64() * 4.0) as usize];
                plane[k] = v;
                plain[k] = v;
            }
            match round % 5 {
                0 => plane.pack(),
                1 => {
                    // One whole chunk, across and up.
                    let (cx, cy) = (round % 4, round % 3);
                    plane.fill_tile(cy * 4 + cx, 0.0);
                    for q in 0..PAGE {
                        let (i, j) = (cx * CHUNK + q % CHUNK, cy * CHUNK + q / CHUNK);
                        plain[(j << SHIFT) + i] = 0.0;
                    }
                }
                2 => {
                    let f = |v: f32| if v == 7.25 { 1.5 } else { v };
                    plane.map(f);
                    plain.iter_mut().for_each(|v| *v = f(*v));
                }
                3 => plane.move_together(),
                _ => {}
            }
            assert!((0..n).all(|k| plane[k].same(plain[k])), "round {round}");
        }
        plane.map(|_| 1.5);
        plane.pack();
        assert_eq!(plane.own_pages(), 0);
    }

    #[test]
    fn a_window_reaches_across_chunks_and_past_the_edge() {
        let mut plane = Plane::new(SHIFT, 64, 9u16, 0);
        for k in 0..64 << SHIFT {
            plane[k] = (k % 5000) as u16;
        }
        let mut out = [[0u16; 36]; 34];
        for (i0, j0) in [(31, 31), (-1, -1), (95, 40)] {
            plane.window(i0, 34, j0, &mut out);
            for (r, row) in out.iter().enumerate() {
                for (x, v) in row[..34].iter().enumerate() {
                    let (i, j) = (i0 + x as isize, j0 + r as isize);
                    let inside = (0..128).contains(&i) && (0..64).contains(&j);
                    let want = if inside {
                        (((j << SHIFT) + i) % 5000) as u16
                    } else {
                        9
                    };
                    assert_eq!(*v, want, "{i} {j}");
                }
            }
        }
    }

    #[test]
    fn untouched_chunks_take_no_memory() {
        let mut plane = Plane::new(13, 2500, 0.0f32, 0);
        let empty = plane.bytes();
        assert!(empty < 200_000, "{empty} bytes");
        for tile in 0..2000 {
            plane.fill_tile(tile, 1.0);
        }
        assert!(plane.bytes() < empty + 200_000);
        assert_eq!(plane.own_pages(), 0);
        plane[5] = 2.0;
        assert_eq!((plane.own_pages(), plane[5], plane[6]), (1, 2.0, 1.0));
    }

    #[test]
    fn flags_count_and_list_what_is_set() {
        let mut f = Flags::new(200);
        for c in [3, 64, 199, 64] {
            f.set(c, true);
        }
        assert_eq!(
            (f.count(), f.iter().collect::<Vec<_>>()),
            (3, vec![3, 64, 199])
        );
        f.set(64, false);
        assert!(!f.get(64) && f.get(199) && f.any());
    }
}
