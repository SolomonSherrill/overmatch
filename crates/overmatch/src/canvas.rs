//! The cell grid on screen: painted on the CPU into a texture with one texel per cell, lit at
//! a quarter of that resolution, and drawn by the camera's whole-number scale with nearest
//! filtering. Seen from so far that a cell is less than a pixel, a texel is the mean of 2, 4
//! or 8 cells each way.
//!
//! The texture is as large as the window, not as the range. Each chunk in view has a place in
//! it, by its position modulo the texture's size, so moving the view only paints the chunks
//! that come into it; up to four sprites put the pieces together. Only chunks whose cells or
//! light changed are painted, and only those are sent to the GPU (`upload`).

use crate::palette::Band;
use crate::palette::Palettes;
use crate::player::Player;
use crate::render::*;
use crate::state::*;
use crate::upload::{CanvasPatches, Patch};
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use half::{f16, slice::HalfFloatSliceExt};
use overmatch_core::grid::CHUNK;
use overmatch_core::plane::PAGE;
use overmatch_core::recording::{CellLook, Scene};
use overmatch_core::stood::Stood;
use overmatch_core::{AIR, V2};

/// Light with nothing in the way, and inside (behind armor), as a share of full colour.
pub const AMBIENT: f32 = 0.9;
/// (Only a little dimmer than outside: the back wall and the parts in front of it are drawn in
/// their own colours, as on the CutawaySpec board, with the wall already dimmed toward the dark.)
pub const INTERIOR: f32 = 0.82;
const WARM: C3 = [1.0, 0.55, 0.25];

/// Light is kept for squares of 4 x 4 cells: so many of them along a chunk.
const Q: usize = CHUNK / 4;
type Quarters = [f32; Q * Q];

/// What the whole picture depends on: view, palette, display block, cells per texel, plate
/// colours.
type Key = (View, u64, usize, usize, Owners<usize>, (bool, u64));

/// A place in the texture.
#[derive(Default)]
struct Slot {
    /// The chunk painted there.
    chunk: Option<usize>,
    /// Versions of its cells, its stress, what stood there (where that is shown) and the ambient
    /// light around it when it was painted.
    cells: (u32, u32, u64),
    ambient: u32,
    /// Colour and glow of its texels, row by row from the bottom; none if it is all air.
    colors: Option<Vec<(C3, C3)>>,
    glows: bool,
    /// Lit by something that glows when it was last painted.
    lit: bool,
}

#[derive(Resource)]
pub struct Canvas {
    pub image: Handle<Image>,
    sprites: [Entity; 4],
    /// The scene's size in cells, and the cells' in mm.
    w: usize,
    h: usize,
    cell: f32,
    chunks_w: usize,
    /// The scene painted (its `generation`): what is painted is kept by chunk and version, and
    /// another scene's versions are no guide to that.
    scene: u64,
    /// Cells per display block.
    pub block: u32,
    /// The texture's size in texels.
    size: (usize, usize),
    slots: Vec<Slot>,
    /// Chunks in view: first column and row, and the ones after the last.
    view: [usize; 4],
    key: Option<Key>,
    pub ambient: Ambient,
    /// What the glowing things in view give off, in quarter cells from the first chunk in view
    /// on, and a buffer for blurring it.
    light: Vec<C3>,
    blur: Vec<C3>,
    /// What is drawn as cut armor, worked out when the range changes.
    shells: Option<(Owners<C3>, Owners<Inner>, crate::render::RackPaint)>,
    /// Per chunk, as last painted: a digest of the parts of the cells along each side (left, right,
    /// bottom, top), as far in as a cell's outline and light look. A cell's look depends on the
    /// parts next to it, so when these change the chunk on that side is painted again too.
    borders: Vec<[u64; 4]>,
}

/// The texture's size for a window: there is always room for what is in view and a chunk more
/// on each side.
fn texture_size(window: Vec2) -> (usize, usize) {
    let side = |px: f32| (px.max(1.0) as usize + 4 * CHUNK).next_multiple_of(256);
    (side(window.x), side(window.y))
}

fn new_image(w: usize, h: usize) -> Image {
    let mut img = Image::new_fill(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0u8; 8],
        TextureFormat::Rgba16Float,
        // (Painted chunks go to the GPU directly; the main world needs no copy.)
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    img
}

pub fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    // (Sized when the first scene arrives.)
    let image = images.add(new_image(1, 1));
    let sprites = [(); 4].map(|_| {
        let sprite = Sprite {
            image: image.clone(),
            custom_size: Some(Vec2::ONE),
            ..default()
        };
        commands
            .spawn((
                sprite,
                Anchor::BOTTOM_LEFT,
                Visibility::Hidden,
                NoFrustumCulling,
            ))
            .id()
    });
    commands.insert_resource(Canvas {
        image,
        sprites,
        w: 0,
        h: 0,
        cell: 1.0,
        chunks_w: 0,
        scene: 0,
        block: 1,
        size: (0, 0),
        slots: Vec::new(),
        view: [0; 4],
        key: None,
        ambient: Ambient::default(),
        light: Vec::new(),
        blur: Vec::new(),
        shells: None,
        borders: Vec::new(),
    });
}

impl Canvas {
    /// Light falling on a point (world mm) that is no cell of the grid: bodies and debris.
    pub fn light_on(&self, p: Vec2) -> C3 {
        if self.w == 0 {
            return [AMBIENT; 3];
        }
        let at = |v: f32, n: usize| ((v / self.cell).max(0.0) as usize).min(n - 1);
        let (i, j) = (at(p.x, self.w), at(p.y, self.h));
        let a = between(&|x, y| self.ambient.at(x, y), i, j);
        let l = between(&|x, y| self.glow_at(x, y), i, j);
        [l[0] + a, l[1] + a, l[2] + a]
    }

    /// Light of glowing things at a quarter cell.
    fn glow_at(&self, x: isize, y: isize) -> C3 {
        let [x0, y0, x1, y1] = self.view.map(|v| (v * Q) as isize);
        if x < x0 || y < y0 || x >= x1 || y >= y1 || self.light.is_empty() {
            return [0.0; 3];
        }
        self.light[((y - y0) * (x1 - x0) + x - x0) as usize]
    }

    /// Is anything within `r` of a point (world mm) on screen?
    pub fn sees(&self, p: V2, r: f64) -> bool {
        let side = (CHUNK as f32 * self.cell) as f64;
        let [x0, y0, x1, y1] = self.view.map(|v| v as f64 * side);
        p.x + r >= x0 && p.y + r >= y0 && p.x - r <= x1 && p.y - r <= y1
    }

    /// Chunks in view that show something.
    pub fn chunks_in_view<'a>(&self, s: &'a Scene) -> impl Iterator<Item = usize> + 'a {
        let [x0, y0, x1, y1] = self.view;
        let all = (y0..y1).flat_map(move |cy| (x0..x1).map(move |cx| (cx, cy)));
        all.filter(|&(cx, cy)| cx < s.chunks_w && cy < s.chunks_h)
            .map(|(cx, cy)| cy * s.chunks_w + cx)
            .filter(|&c| !s.is_blank(c))
    }

    /// Memory taken by what is painted, bytes.
    pub fn bytes(&self) -> usize {
        let painted = self.slots.iter().flat_map(|s| &s.colors);
        painted.map(Vec::capacity).sum::<usize>() * size_of::<(C3, C3)>()
            + self.slots.capacity() * size_of::<Slot>()
            + (self.light.capacity() + self.blur.capacity()) * size_of::<C3>()
            + self.ambient.bytes()
    }

    /// Memory taken by the texture, bytes.
    pub fn texture_bytes(&self) -> usize {
        self.size.0 * self.size.1 * 8
    }
}

/// Chunks of a range of `w` x `h` cells that a window shows, with one more on each side.
fn in_view(at: Vec2, half: Vec2, cell: f32, (w, h): (usize, usize)) -> [usize; 4] {
    let side = CHUNK as f32 * cell;
    let (lo, hi) = ((at - half) / side, (at + half) / side);
    let (cw, ch) = (w.div_ceil(CHUNK), h.div_ceil(CHUNK));
    let first = |v: f32, n: usize| ((v.floor() - 1.0).max(0.0) as usize).min(n);
    let last = |v: f32, n: usize| ((v.floor() + 2.0).max(0.0) as usize).min(n);
    let (x0, y0) = (first(lo.x, cw), first(lo.y, ch));
    [x0, y0, last(hi.x, cw).max(x0), last(hi.y, ch).max(y0)]
}

/// A stretch of texels `from..to` on one axis, cut where the texture (`n` texels) starts over.
fn pieces(from: usize, to: usize, n: usize) -> [(usize, usize); 2] {
    let cut = (from / n * n + n).min(to);
    [(from, cut), (cut, to)]
}

/// A value that light can be made of.
trait Blend: Copy {
    fn mix(self, to: Self, t: f32) -> Self;
}
impl Blend for f32 {
    #[inline]
    fn mix(self, to: f32, t: f32) -> f32 {
        self + (to - self) * t
    }
}
impl Blend for C3 {
    #[inline]
    fn mix(self, to: C3, t: f32) -> C3 {
        mix(self, to, t)
    }
}

/// A map of quarter cells at cell (i, j), interpolated between their centres so light falls
/// off smoothly instead of in 4x4 blocks.
fn between<T: Blend>(map: &dyn Fn(isize, isize) -> T, i: usize, j: usize) -> T {
    let (x, fx) = quarter(i as isize);
    let (y, fy) = quarter(j as isize);
    let low = map(x, y).mix(map(x + 1, y), fx);
    let high = map(x, y + 1).mix(map(x + 1, y + 1), fx);
    low.mix(high, fy)
}

/// The quarter cell whose centre is at or before cell `i`, and how far `i` is on the way to
/// the next one.
#[inline]
fn quarter(i: isize) -> (isize, f32) {
    let q = (i - 2).div_euclid(4);
    (q, ((i - 2).rem_euclid(4) as f32 + 0.5) / 4.0)
}

/// The quarter cells of a chunk and one more on each side.
type Around<T> = [[T; Q + 2]; Q + 2];

fn around<T: Copy + Default>(
    (cx, cy): (usize, usize),
    map: impl Fn(isize, isize) -> T,
) -> Around<T> {
    let mut out = [[T::default(); Q + 2]; Q + 2];
    for (y, row) in out.iter_mut().enumerate() {
        for (x, v) in row.iter_mut().enumerate() {
            let at = |c: usize, n: usize| (c * Q + n) as isize - 1;
            *v = map(at(cx, x), at(cy, y));
        }
    }
    out
}

/// Such a map at a cell, counted from the chunk's first.
#[inline]
fn inside<T: Blend>(map: &Around<T>, x: isize, y: isize) -> T {
    let (qx, fx) = quarter(x);
    let (qy, fy) = quarter(y);
    let (a, b) = ((qx + 1) as usize, (qy + 1) as usize);
    let low = map[b][a].mix(map[b][a + 1], fx);
    let high = map[b + 1][a].mix(map[b + 1][a + 1], fx);
    low.mix(high, fy)
}

/// Ambient light on the whole range: full where nothing stands between a place and the open
/// side (left, where the gun is), dim behind armor, with a soft edge. A hole lets the light
/// through.
#[derive(Default)]
pub struct Ambient {
    cw: usize,
    ch: usize,
    /// Versions of the chunks taken into account.
    seen: Vec<Option<u32>>,
    /// Solid share of each quarter cell; none where all is air.
    solid: Vec<Option<Box<Quarters>>>,
    /// What stands before it: 0 = nothing, 1 = armor. And the light that leaves, its edges
    /// softened.
    shade: Vec<Quarters>,
    light: Vec<Quarters>,
    /// Counts the changes of each chunk's light.
    version: Vec<u32>,
}

impl Ambient {
    fn new(cw: usize, ch: usize) -> Self {
        let n = cw * ch;
        Ambient {
            cw,
            ch,
            seen: vec![None; n],
            solid: vec![None; n],
            shade: vec![[0.0; Q * Q]; n],
            light: vec![[AMBIENT; Q * Q]; n],
            version: vec![0; n],
        }
    }

    fn bytes(&self) -> usize {
        let solid = self.solid.iter().flatten().count();
        (self.shade.len() * 2 + solid) * size_of::<Quarters>() + self.seen.len() * 20
    }

    /// The light at a quarter cell, or at the nearest one on the range.
    fn at(&self, x: isize, y: isize) -> f32 {
        Self::of(&self.light, (self.cw, self.ch), x, y)
    }

    #[inline]
    fn of(map: &[Quarters], (cw, ch): (usize, usize), x: isize, y: isize) -> f32 {
        let x = x.clamp(0, (cw * Q) as isize - 1) as usize;
        let y = y.clamp(0, (ch * Q) as isize - 1) as usize;
        map[y / Q * cw + x / Q][y % Q * Q + x % Q]
    }

    /// Take in how the scene looks now.
    fn follow(&mut self, s: &Scene) {
        let mut new = Vec::new();
        for c in 0..self.seen.len() {
            if self.seen[c] != Some(s.version[c]) {
                self.seen[c] = Some(s.version[c]);
                let solid = s.chunk(c).map(|look| {
                    let mut sum = Box::new([0.0; Q * Q]);
                    for q in 0..PAGE {
                        let (cell, ..) = look.at(q);
                        sum[q / CHUNK / 4 * Q + q % CHUNK / 4] += cell.cover() / 16.0;
                    }
                    sum
                });
                new.push((c, solid));
            }
        }
        self.change(new);
    }

    /// Other cells in some chunks: cast the shadows of the rows they are in anew.
    fn change(&mut self, new: Vec<(usize, Option<Box<Quarters>>)>) {
        let mut rows = vec![false; self.ch];
        for (c, solid) in new {
            if self.solid[c] != solid {
                self.solid[c] = solid;
                rows[c / self.cw] = true;
            }
        }
        let mut soften = vec![false; self.seen.len()];
        for cy in (0..self.ch).filter(|&cy| rows[cy]) {
            // Most solid quarter cell of the plates passed so far, and of the one being crossed.
            let (mut behind, mut plate) = ([0.0f32; Q], [0.0f32; Q]);
            for cx in 0..self.cw {
                let c = cy * self.cw + cx;
                let mut shade = [0.0; Q * Q];
                for y in 0..Q {
                    for x in 0..Q {
                        let s = self.solid[c].as_ref().map_or(0.0, |s| s[y * Q + x]);
                        if s > 0.25 {
                            plate[y] = plate[y].max(s);
                        } else {
                            behind[y] = behind[y].max(plate[y]);
                            plate[y] = 0.0;
                        }
                        shade[y * Q + x] = behind[y];
                    }
                }
                if self.shade[c] != shade {
                    self.shade[c] = shade;
                    for y in cy.saturating_sub(1)..(cy + 2).min(self.ch) {
                        for x in cx.saturating_sub(1)..(cx + 2).min(self.cw) {
                            soften[y * self.cw + x] = true;
                        }
                    }
                }
            }
        }
        for c in (0..soften.len()).filter(|&c| soften[c]) {
            let light = self.soft(c);
            let old = &self.light[c];
            if light.iter().zip(old).any(|(a, b)| (a - b).abs() > 2e-3) {
                self.light[c] = light;
                self.version[c] = self.version[c].wrapping_add(1);
            }
        }
    }

    /// The light in a chunk: two box blurs each way over the shade, which reach one chunk far.
    fn soft(&self, c: usize) -> Quarters {
        const R: usize = Q / 2;
        const N: usize = 3 * Q;
        let light = |shade: f32| AMBIENT + (INTERIOR - AMBIENT) * shade;
        let from = |c: usize| (c * Q) as isize - Q as isize;
        let (x0, y0) = (from(c % self.cw), from(c / self.cw));
        let mut v = [[0.0f32; N]; N];
        for (y, row) in v.iter_mut().enumerate() {
            for (x, v) in row.iter_mut().enumerate() {
                let (x, y) = (x0 + x as isize, y0 + y as isize);
                *v = Self::of(&self.shade, (self.cw, self.ch), x, y);
            }
        }
        if v.iter().flatten().all(|s| *s == v[0][0]) {
            return [light(v[0][0]); Q * Q];
        }
        for _ in 0..2 {
            for row in &mut v {
                let old = *row;
                for x in R..N - R {
                    row[x] = old[x - R..=x + R].iter().sum::<f32>() / (2 * R + 1) as f32;
                }
            }
            let old = v;
            for y in R..N - R {
                for x in 0..N {
                    let sum: f32 = old[y - R..=y + R].iter().map(|r| r[x]).sum();
                    v[y][x] = sum / (2 * R + 1) as f32;
                }
            }
        }
        let mut out = [0.0; Q * Q];
        for (q, o) in out.iter_mut().enumerate() {
            *o = light(v[Q + q / Q][Q + q % Q]);
        }
        out
    }

    /// The version of the light a chunk is drawn in, which is its neighbours' as well.
    fn version_around(&self, c: usize) -> u32 {
        let (cx, cy) = (c % self.cw, c / self.cw);
        let mut sum = 0u32;
        for y in cy.saturating_sub(1)..(cy + 2).min(self.ch) {
            for x in cx.saturating_sub(1)..(cx + 2).min(self.cw) {
                sum = sum.wrapping_add(self.version[y * self.cw + x]);
            }
        }
        sum
    }
}

/// Blur the light of `cw` x `ch` chunks. Each of the three passes spreads it by two quarter cells,
/// so it gets no further than the chunks next to one with a source in it: only those (`near`)
/// are looked at.
fn blur(light: &mut [C3], tmp: &mut Vec<C3>, (cw, ch): (usize, usize), near: &[bool]) {
    let (lw, lh) = (cw * Q, ch * Q);
    tmp.clear();
    tmp.resize(lw * lh, [0.0; 3]);
    // The mean of five in a row, `step` apart, around number `n` of `count`.
    let mean = |from: &[C3], at: usize, step: usize, n: usize, count: usize, gain: f32| {
        let mut s = [0.0; 3];
        for d in 0..5 {
            let m = (n + d).saturating_sub(2).min(count - 1);
            let v = from[at + m * step - n * step];
            s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
        }
        scale(s, gain)
    };
    let cells = || {
        let chunks = (0..cw * ch).filter(|&c| near[c]);
        chunks.flat_map(move |c| {
            let (x0, y0) = (c % cw * Q, c / cw * Q);
            (0..Q * Q).map(move |q| (x0 + q % Q, y0 + q / Q))
        })
    };
    for _ in 0..3 {
        for (i, j) in cells() {
            tmp[j * lw + i] = mean(light, j * lw + i, 1, i, lw, 0.2);
        }
        for (i, j) in cells() {
            light[j * lw + i] = mean(tmp, j * lw + i, lw, j, lh, 0.2 * 1.6);
        }
    }
}

/// What the cells are painted with.
struct Painter<'a> {
    s: &'a Scene,
    look: &'a Look,
    view: View,
    armor: &'a Owners<C3>,
    /// What the modules paint on themselves (Normal view).
    inner: &'a Owners<Inner>,
    /// The paint of the rounds in the racks (Normal view).
    racks: &'a crate::render::RackPaint,
    /// What stood there once, if that is to be seen.
    stood: Option<&'a Stood>,
    /// The tanks' insides, where their back walls are drawn (only in the Normal view).
    walls: &'a [crate::backdrop::Enclosed],
    /// Cells per display block: the unit of tiles, outlines and light from above, so that they read
    /// as whole blocks at any zoom.
    unit: usize,
}

/// Which part a cell is of, for the cutaway's outlines (Normal view): air outside a tank, air
/// inside one, or else its material and owner.
const OUTSIDE: u32 = 0;
const INSIDE: u32 = 1;
#[inline]
fn part_key(c: CellLook) -> u32 {
    ((c.mat as u32 + 1) << 16) | c.owner as u32
}
/// The material of a part (0 for air).
#[inline]
fn key_mat(k: u32) -> u32 {
    k >> 16
}

/// The parts of a chunk's cells and of those within `reach` of it (see `Painter::hood`).
struct Hood {
    x0: isize,
    y0: isize,
    w: usize,
    keys: Vec<u32>,
}

impl Hood {
    #[inline]
    fn get(&self, i: isize, j: isize) -> u32 {
        self.keys[(j - self.y0) as usize * self.w + (i - self.x0) as usize]
    }
}

impl Painter<'_> {
    /// How far from a cell its look depends on other cells: its outline looks a block away, the
    /// light under its top edge two.
    fn reach(&self) -> usize {
        2 * self.unit
    }

    /// The part of cell (i, j) (see `part_key`); off the range is air outside.
    fn key_at(&self, i: isize, j: isize) -> u32 {
        if i < 0 || j < 0 || i as usize >= self.s.w || j as usize >= self.s.h {
            return OUTSIDE;
        }
        let (i, j) = (i as usize, j as usize);
        let c = j / CHUNK * self.s.chunks_w + i / CHUNK;
        let cell = self
            .s
            .chunk(c)
            .map_or_else(CellLook::default, |l| l.at(j % CHUNK * CHUNK + i % CHUNK).0);
        if cell.mat != AIR {
            part_key(cell)
        } else if self.walls.iter().any(|e| e.covers(i, j)) {
            INSIDE
        } else {
            OUTSIDE
        }
    }

    /// The parts of chunk `c`'s cells and of all within `reach` of them.
    fn hood(&self, c: usize) -> Hood {
        let r = self.reach() as isize;
        let (x0, y0) = (
            (c % self.s.chunks_w * CHUNK) as isize - r,
            (c / self.s.chunks_w * CHUNK) as isize - r,
        );
        let w = CHUNK + 2 * r as usize;
        let mut keys = Vec::with_capacity(w * w);
        for y in 0..w as isize {
            for x in 0..w as isize {
                keys.push(self.key_at(x0 + x, y0 + y));
            }
        }
        Hood { x0, y0, w, keys }
    }

    /// Where cell (i, j), which looks like `c`, lies in its part, for its tile (Normal view); none
    /// for air or a material without a tile. `key` gives the part of any cell within `reach`.
    /// Cut armor gets the bright edge where it meets the air outside while the cell is sound (a
    /// damaged one keeps its damage colours, as before the tiles), and an outline only where it
    /// meets another material (its inner face sits on the back wall's shade, and
    /// plates of one material run on without a seam); every other part an outline wherever it meets
    /// something else, the block under its top edge lit and the one over its bottom edge shaded.
    fn place(
        &self,
        c: CellLook,
        i: usize,
        j: usize,
        key: impl Fn(isize, isize) -> u32,
    ) -> Option<Place> {
        if c.mat == AIR || self.view != View::Normal {
            return None;
        }
        let tile = self.look.mat(c.mat).tile?;
        let k = part_key(c);
        let cut = tile.cut && self.armor.get(c.owner).is_some();
        let u = self.unit as isize;
        let (x, y) = (i as isize, j as isize);
        let sides = [key(x - u, y), key(x + u, y), key(x, y - u), key(x, y + u)];
        let (bright, outline, band, top) = if cut {
            let bright = sides.contains(&OUTSIDE) && c.sound() >= 1.0;
            let other = sides
                .iter()
                .any(|&n| n > INSIDE && key_mat(n) != key_mat(k));
            (bright, !bright && other, Band::Plain, false)
        } else {
            let top = key(x, y + 2 * u) != k;
            let band = if top {
                Band::Lit
            } else if key(x, y - 2 * u) != k {
                Band::Shaded
            } else {
                Band::Plain
            };
            (false, sides.iter().any(|&n| n != k), band, top)
        };
        let inner = self.inner.get(c.owner).copied().unwrap_or_default();
        // (A racked round's outline, or the round's in a gun's chamber: its paint, by where the
        // cell is.)
        use overmatch_core::tank::owner;
        let chamber = owner::tank(c.owner).is_some_and(|(_, n)| n == owner::STOWED);
        let paint = ((inner == Inner::Rack || chamber) && outline)
            .then(|| {
                let mm = self.s.cell_mm as f64;
                let at = V2::new((i as f64 + 0.5) * mm, (j as f64 + 0.5) * mm);
                self.racks.at(at, self.unit as f64 * mm, c.mat)
            })
            .flatten();
        Some(Place {
            x: (i / self.unit) as i64,
            y: -((j / self.unit) as i64),
            band,
            outline,
            bright,
            top,
            inner,
            open: sides.iter().any(|&n| key_mat(n) == 0),
            paint,
        })
    }

    /// Surface colour and glow of cell (i, j), which looks like `at` and lies at `place` in its
    /// part.
    fn color(&self, at: (CellLook, i8, u8), i: usize, j: usize, place: Option<Place>) -> (C3, C3) {
        if at.0.mat == AIR {
            if self.stood.is_some_and(|s| s.held(i, j)) {
                return (self.look.gone, [0.0; 3]);
            }
            if let Some(wall) = self.walls.iter().find_map(|e| e.wall(i, j)) {
                return (wall, [0.0; 3]);
            }
            if let Some(gear) = self.walls.iter().find_map(|e| e.gear(i, j)) {
                return (gear, [0.0; 3]);
            }
        }
        let (mut rgb, glow) = cell_colors(
            self.look,
            self.view,
            self.armor,
            at,
            self.s.cell_mm,
            i,
            j,
            place,
        );
        // A cut face's outer edge, where it meets the air outside the tank, is bright. (Tiled
        // materials have theirs from `place`.)
        let c = at.0;
        if self.view == View::Normal
            && place.is_none()
            && c.mat != AIR
            && c.sound() >= 1.0
            && self.armor.get(c.owner).is_some()
        {
            let outside = |x: Option<usize>, y: Option<usize>| match (x, y) {
                (Some(x), Some(y)) if x < self.s.w && y < self.s.h => {
                    self.mat_at(x, y) == AIR && !self.walls.iter().any(|e| e.covers(x, y))
                }
                _ => true,
            };
            let edge = outside(i.checked_sub(1), Some(j))
                || outside(Some(i + 1), Some(j))
                || outside(Some(i), j.checked_sub(1))
                || outside(Some(i), Some(j + 1));
            if edge {
                rgb = mix(rgb, self.look.mat(c.mat).light, crate::render::CUT_EDGE);
            }
        }
        (rgb, glow)
    }

    /// The material of cell (i, j).
    fn mat_at(&self, i: usize, j: usize) -> overmatch_core::MatId {
        let c = j / CHUNK * self.s.chunks_w + i / CHUNK;
        self.s
            .chunk(c)
            .map_or(AIR, |l| l.at(j % CHUNK * CHUNK + i % CHUNK).0.mat)
    }

    /// Surface colour and glow of any cell of the range.
    fn cell(&self, i: usize, j: usize) -> (C3, C3) {
        let c = j / CHUNK * self.s.chunks_w + i / CHUNK;
        let look = self.s.chunk(c);
        let at = look.map_or_else(Default::default, |l| l.at(j % CHUNK * CHUNK + i % CHUNK));
        let place = self.place(at.0, i, j, |x, y| self.key_at(x, y));
        self.color(at, i, j, place)
    }

    /// How much of the `lod` x `lod` cells from (i, j) on hide a backdrop: what is not air, or
    /// all of them inside a tank (its inside stays dark, as it is lit).
    fn cover(&self, i: usize, j: usize, lod: usize, backdrop: &crate::backdrop::Backdrop) -> f32 {
        let mut solid = 0;
        for q in 0..lod * lod {
            let x = (i + q % lod).min(self.s.w - 1);
            let y = (j + q / lod).min(self.s.h - 1);
            let c = y / CHUNK * self.s.chunks_w + x / CHUNK;
            let at = self
                .s
                .chunk(c)
                .map_or_else(Default::default, |l| l.at(y % CHUNK * CHUNK + x % CHUNK));
            let held = at.0.mat == AIR && self.stood.is_some_and(|s| s.held(x, y));
            solid += (at.0.mat != AIR || held || backdrop.sheltered(x, y)) as usize;
        }
        solid as f32 / (lod * lod) as f32
    }

    /// The mean of the `lod` x `lod` cells from (i, j) on.
    fn texel(&self, i: usize, j: usize, lod: usize) -> (C3, C3) {
        let mut sum = ([0.0; 3], [0.0; 3]);
        for q in 0..lod * lod {
            let x = (i + q % lod).min(self.s.w - 1);
            let y = (j + q / lod).min(self.s.h - 1);
            let (b, e) = self.cell(x, y);
            for n in 0..3 {
                sum.0[n] += b[n];
                sum.1[n] += e[n];
            }
        }
        let share = 1.0 / (lod * lod) as f32;
        (scale(sum.0, share), scale(sum.1, share))
    }

    /// A digest of the parts of the cells along each side of chunk `c` (left, right, bottom, top),
    /// `reach` deep.
    fn sides(&self, c: usize) -> [u64; 4] {
        let Some(look) = self.s.chunk(c) else {
            return [u64::MAX; 4];
        };
        let r = self.reach().min(CHUNK);
        let key = |x: usize, y: usize| {
            let cell = look.at(y * CHUNK + x).0;
            if cell.mat == AIR {
                0
            } else {
                part_key(cell) as u64
            }
        };
        let mut out = [0xcbf2_9ce4_8422_2325u64; 4];
        let mut add = |s: usize, v: u64| out[s] = (out[s] ^ v).wrapping_mul(0x0100_0000_01b3);
        for n in 0..CHUNK {
            for d in 0..r {
                add(0, key(d, n));
                add(1, key(CHUNK - 1 - d, n));
                add(2, key(n, d));
                add(3, key(n, CHUNK - 1 - d));
            }
        }
        out
    }

    /// All texels of chunk `c`, each the mean of `lod` x `lod` cells, unless it is all air (and
    /// always was, where that is shown).
    fn chunk(&self, c: usize, lod: usize) -> Option<Vec<(C3, C3)>> {
        let look = self.s.chunk(c);
        let (x0, y0) = (c % self.s.chunks_w * CHUNK, c / self.s.chunks_w * CHUNK);
        if look.is_none() && self.stood.is_none_or(|s| s.is_empty(c)) {
            return None;
        }
        let side = CHUNK / lod;
        let mut out = vec![([0.0; 3], [0.0; 3]); side * side];
        let share = 1.0 / (lod * lod) as f32;
        let hood = (self.view == View::Normal && look.is_some()).then(|| self.hood(c));
        for q in 0..PAGE {
            let (x, y) = (q % CHUNK, q / CHUNK);
            let (i, j) = (x0 + x, y0 + y);
            let at = look.as_ref().map_or_else(Default::default, |l| l.at(q));
            let place = hood
                .as_ref()
                .and_then(|h| self.place(at.0, i, j, |x, y| h.get(x, y)));
            let (b, e) = self.color(at, i, j, place);
            let o = &mut out[y / lod * side + x / lod];
            for n in 0..3 {
                o.0[n] += b[n] * share;
                o.1[n] += e[n] * share;
            }
        }
        Some(out)
    }
}

/// The most cells along a chunk when the display blocks that overlap it are completed (blocks
/// of 3 cells do not divide a chunk).
const WIDE: usize = CHUNK + 4;

pub fn paint(
    range: Res<Range>,
    pal: Res<Palettes>,
    player: Res<Player>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    cam: Res<CamState>,
    backdrop: Res<crate::backdrop::Backdrop>,
    mut canvas: ResMut<Canvas>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<(&mut Sprite, &mut Transform, &mut Visibility)>,
    mut patches: ResMut<CanvasPatches>,
    mut times: ResMut<DrawTimes>,
) {
    let start = Instant::now();
    times.paint_ms = 0.0;
    times.sent = 0;
    let s = &player.scene;
    if s.w == 0 {
        return;
    }
    let c = &mut *canvas;
    let (w, h) = (s.w, s.h);
    // Another range, or the same one in another scene (as when a level is put on screen and
    // the test range kept for later): nothing painted so far is of any use.
    if (w, h, s.cell_mm, s.generation()) != (c.w, c.h, c.cell, c.scene) {
        (c.w, c.h, c.cell, c.chunks_w) = (w, h, s.cell_mm, s.chunks_w);
        c.scene = s.generation();
        c.ambient = Ambient::new(s.chunks_w, s.chunks_h);
        c.key = None;
        c.borders.clear();
    }
    if c.borders.len() != s.chunks_w * s.chunks_h {
        c.borders = vec![[u64::MAX; 4]; s.chunks_w * s.chunks_h];
    }
    let size = texture_size(cam.window);
    if size != c.size {
        c.size = size;
        c.image = images.add(new_image(size.0, size.1));
        c.key = None;
    }
    let look = Look::new(&pal, &range.data);
    let view = settings.view;
    // Cells per texel, and per display block.
    let lod = cam.cells_per_texel();
    let block = match settings.pixel_size {
        PixelSize::Fixed(n) => n as usize,
        PixelSize::Auto => ((cam.ppc / 6.0).round() as usize).clamp(1, 4),
    }
    .next_multiple_of(lod);
    let levels = match view {
        View::Armor => effective(&range).map(|&mm| armor_level(mm)),
        _ => Owners::default(),
    };
    // (In the Normal view: what is drawn as cut armor.)
    if range.is_changed() || c.shells.is_none() {
        c.shells = Some((
            crate::render::shells(&range),
            crate::render::patterns(&range),
            crate::render::RackPaint::of(&range),
        ));
    }
    let (armor, inner, racks) = match (view, &c.shells) {
        (View::Normal, Some((shells, inner, racks))) => {
            (shells.clone(), inner.clone(), racks.clone())
        }
        _ => (
            levels.map(|&l| look.armor[l]),
            Owners::default(),
            Default::default(),
        ),
    };
    let walls: &[crate::backdrop::Enclosed] = match view {
        View::Normal => &backdrop.shelters,
        _ => &[],
    };
    let stood = (view == View::Damage).then_some(&*s.stood);
    // With a backdrop the air is clear, except inside the tanks (visual only).
    let clear = backdrop.on() && view == View::Normal;
    let key = (
        view,
        pal.generation,
        block,
        lod,
        levels,
        (clear, backdrop.version),
    );
    // Texels and slots along a chunk and along the texture.
    let side = CHUNK / lod;
    let (nx, ny) = (size.0 / side, size.1 / side);
    if c.key.as_ref() != Some(&key) {
        c.key = Some(key);
        c.slots.clear();
        c.slots.resize_with(nx * ny, Slot::default);
    }
    c.block = block as u32;
    let lighting = view == View::Normal;
    if lighting {
        c.ambient.follow(s);
    }
    let half = cam.window * (0.5 * s.cell_mm / cam.ppc);
    c.view = in_view(cam.at, half, s.cell_mm, (w, h));
    let [x0, y0, x1, y1] = c.view;
    let in_view = |cx: usize, cy: usize| cx >= x0 && cx < x1 && cy >= y0 && cy < y1;
    for slot in &mut c.slots {
        let gone = |c: usize| !in_view(c % s.chunks_w, c / s.chunks_w);
        if slot.chunk.is_some_and(gone) {
            *slot = Slot::default();
        }
    }
    let painter = Painter {
        s,
        look: &look,
        view,
        armor: &armor,
        inner: &inner,
        racks: &racks,
        stood,
        walls,
        unit: block,
    };
    let visible = || (y0..y1).flat_map(move |cy| (x0..x1).map(move |cx| (cx, cy)));
    let slot_of = |cx: usize, cy: usize| cy % ny * nx + cx % nx;
    let mut dirty = vec![false; (x1 - x0) * (y1 - y0)];
    let place = |cx: usize, cy: usize| (cy - y0) * (x1 - x0) + cx - x0;
    let mut painted = vec![false; dirty.len()];
    // (Chunks beside one whose sides changed, to be painted again for their cut edges.)
    let mut beside: Vec<(usize, usize)> = Vec::new();
    let reach = !CHUNK.is_multiple_of(block) as usize;
    let mark = |dirty: &mut [bool], cx: usize, cy: usize| {
        for y in cy.saturating_sub(reach).max(y0)..(cy + reach + 1).min(y1) {
            for x in cx.saturating_sub(reach).max(x0)..(cx + reach + 1).min(x1) {
                dirty[place(x, y)] = true;
            }
        }
    };
    for (cx, cy) in visible() {
        let ci = cy * s.chunks_w + cx;
        let slot = &mut c.slots[slot_of(cx, cy)];
        // (Stress is only drawn in its own view.)
        let stress = match view {
            View::Stress => s.stress_version[ci],
            _ => 0,
        };
        let now = (s.version[ci], stress, stood.map_or(0, |x| x.version(ci)));
        if slot.chunk != Some(ci) || slot.cells != now {
            slot.colors = painter.chunk(ci, lod);
            let mut texels = slot.colors.iter().flatten();
            slot.glows = texels.any(|c| c.1[0] > 0.0);
            slot.cells = now;
            // (Blocks that do not divide a chunk also show cells of the next one.)
            mark(&mut dirty, cx, cy);
            painted[place(cx, cy)] = true;
            if view == View::Normal {
                let sides = painter.sides(ci);
                let was = std::mem::replace(&mut c.borders[ci], sides);
                let next = [
                    (cx.wrapping_sub(1), cy),
                    (cx + 1, cy),
                    (cx, cy.wrapping_sub(1)),
                    (cx, cy + 1),
                ];
                for (k, at) in next.into_iter().enumerate() {
                    if was[k] != sides[k] {
                        beside.push(at);
                    }
                }
            }
        }
        if lighting {
            let ambient = c.ambient.version_around(ci);
            dirty[place(cx, cy)] |= slot.ambient != ambient;
            slot.ambient = ambient;
        }
        slot.chunk = Some(ci);
    }
    for (cx, cy) in beside {
        let seen = cx >= x0 && cx < x1 && cy >= y0 && cy < y1;
        if !seen || painted[place(cx, cy)] {
            continue;
        }
        painted[place(cx, cy)] = true;
        let ci = cy * s.chunks_w + cx;
        let slot = &mut c.slots[slot_of(cx, cy)];
        slot.colors = painter.chunk(ci, lod);
        let mut texels = slot.colors.iter().flatten();
        slot.glows = texels.any(|c| c.1[0] > 0.0);
        mark(&mut dirty, cx, cy);
    }
    // Lights: hot cells (plate and bodies), hot debris, muzzle flash. By quarter cells,
    // box-blurred.
    let cell = c.cell;
    let (lw, lh) = ((x1 - x0) * Q, (y1 - y0) * Q);
    c.light.clear();
    c.light.resize(lw * lh, [0.0; 3]);
    // Chunks in view that something glows in, and then those that its light falls in.
    let mut sources = vec![false; dirty.len()];
    let mut near = vec![false; dirty.len()];
    if lighting {
        let light = &mut c.light;
        let mut add = |i: usize, j: usize, e: C3, k: f32| {
            let (li, lj) = (i / 4, j / 4);
            if li < x0 * Q || lj < y0 * Q || li >= x1 * Q || lj >= y1 * Q {
                return;
            }
            let (li, lj) = (li - x0 * Q, lj - y0 * Q);
            let l = &mut light[lj * lw + li];
            *l = [l[0] + e[0] * k, l[1] + e[1] * k, l[2] + e[2] * k];
            sources[lj / Q * (x1 - x0) + li / Q] = true;
        };
        for slot in c.slots.iter().filter(|s| s.glows) {
            let (Some(ci), Some(colors)) = (slot.chunk, &slot.colors) else {
                continue;
            };
            for (q, (_, e)) in colors.iter().enumerate().filter(|c| c.1.1[0] > 0.0) {
                let i = ci % s.chunks_w * CHUNK + q % side * lod;
                let j = ci / s.chunks_w * CHUNK + q / side * lod;
                add(i, j, *e, (lod * lod) as f32 / 16.0);
            }
        }
        let inside = |p: Vec2| {
            let (x, y) = (p.x / cell, p.y / cell);
            (x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32)
                .then_some((x as usize, y as usize))
        };
        for b in &s.bodies {
            for bc in b.cells.iter().filter(|c| c.alive && c.temp > GLOW_MIN_K) {
                let p = v2(b.pos + b.body_to_world_vec(V2::new(bc.a, bc.b)));
                if let Some((i, j)) = inside(p) {
                    add(i, j, glow(bc.temp), 1.0 / 16.0);
                }
            }
        }
        for (d, (x, y)) in s.debris() {
            if d.temp() > GLOW_MIN_K
                && let Some((i, j)) = inside(Vec2::new(x, y))
            {
                add(i, j, glow(d.temp()), 1.0 / 8.0);
            }
        }
        if feel.flash > 0.02
            && let Some((i, j)) = feel.muzzle.and_then(|m| inside(m.0))
        {
            add(i, j, WARM, 40.0 * feel.flash);
        }
        for &(at, _, strength) in &feel.blasts {
            if let Some((i, j)) = inside(at) {
                add(i, j, WARM, 80.0 * strength);
            }
        }
        let (cw, ch) = (x1 - x0, y1 - y0);
        for n in (0..sources.len()).filter(|&n| sources[n]) {
            let (x, y) = (n % cw, n / cw);
            for y in y.saturating_sub(1)..(y + 2).min(ch) {
                for x in x.saturating_sub(1)..(x + 2).min(cw) {
                    near[y * cw + x] = true;
                }
            }
        }
        // Three box-blur passes (radius 2) approximate a soft falloff.
        if near.contains(&true) {
            blur(&mut c.light, &mut c.blur, (cw, ch), &near);
        }
    }
    // Paint the chunks whose cells changed, and those lit now or last time.
    let mut texels: Vec<f32> = Vec::with_capacity(side * 4);
    let mut half_texels = vec![f16::ZERO; side * 4];
    for (cx, cy) in visible() {
        // (Texels take light from the next quarter cell too. Less than can be seen is none.)
        let lamps = near[place(cx, cy)]
            .then(|| around((cx, cy), |x, y| c.glow_at(x, y)))
            .filter(|l| l.iter().flatten().any(|l| l[0] > 2e-3));
        let is_lit = lamps.is_some();
        let at = slot_of(cx, cy);
        let was_lit = std::mem::replace(&mut c.slots[at].lit, is_lit);
        if !(dirty[place(cx, cy)] || is_lit || was_lit) {
            continue;
        }
        let ambient = around((cx, cy), |x, y| c.ambient.at(x, y));
        let plain = ambient.iter().flatten().all(|a| *a == ambient[0][0]);
        let slot = &c.slots[at];
        // From here on in texels. Whole display blocks that overlap the chunk:
        let block = block / lod;
        let (bx, by) = (cx * side / block * block, cy * side / block * block);
        let ex = ((cx + 1) * side)
            .next_multiple_of(block)
            .min(w.div_ceil(lod));
        let ey = ((cy + 1) * side)
            .next_multiple_of(block)
            .min(h.div_ceil(lod));
        let mut out = [[[0.0f32; 3]; WIDE]; WIDE];
        let mut alpha = [[1.0f32; WIDE]; WIDE];
        for j in by..ey {
            for i in bx..ex {
                if clear {
                    alpha[j - by][i - bx] = painter.cover(i * lod, j * lod, lod, &backdrop);
                }
                let own = i / side == cx && j / side == cy;
                let (b, e) = match &slot.colors {
                    Some(colors) if own => colors[j % side * side + i % side],
                    // (The next chunk's, or air.)
                    _ => painter.texel(i * lod, j * lod, lod),
                };
                out[j - by][i - bx] = if lighting {
                    // In the light at the texel's middle.
                    let x = (i * lod + lod / 2) as isize - (cx * CHUNK) as isize;
                    let y = (j * lod + lod / 2) as isize - (cy * CHUNK) as isize;
                    let a = if plain {
                        ambient[0][0]
                    } else {
                        inside(&ambient, x, y)
                    };
                    let mut l = [a; 3];
                    if let Some(lamps) = &lamps {
                        let x = inside(lamps, x, y);
                        l = [a + x[0], a + x[1], a + x[2]];
                    }
                    let v = lit(b, l);
                    [v[0] + e[0], v[1] + e[1], v[2] + e[2]]
                } else {
                    b
                };
            }
        }
        // Display pixel size: average n x n of them into one block (visual only).
        if block > 1 {
            for j0 in (0..ey - by).step_by(block) {
                for i0 in (0..ex - bx).step_by(block) {
                    let (j1, i1) = ((j0 + block).min(ey - by), (i0 + block).min(ex - bx));
                    // (Over a backdrop, colour by how much of each texel covers it.)
                    let (mut sum, mut weight) = ([0.0; 3], 0.0);
                    for (row, a) in out[j0..j1].iter().zip(&alpha[j0..j1]) {
                        for (v, a) in row[i0..i1].iter().zip(&a[i0..i1]) {
                            let a = if clear { *a } else { 1.0 };
                            sum = [sum[0] + v[0] * a, sum[1] + v[1] * a, sum[2] + v[2] * a];
                            weight += a;
                        }
                    }
                    let mean = scale(sum, 1.0 / weight.max(1e-6));
                    for row in &mut out[j0..j1] {
                        row[i0..i1].fill(mean);
                    }
                    if clear {
                        let rows = &alpha[j0..j1];
                        let sum: f32 = rows.iter().flat_map(|r| &r[i0..i1]).sum();
                        let mean = sum / ((j1 - j0) * (i1 - i0)) as f32;
                        for row in &mut alpha[j0..j1] {
                            row[i0..i1].fill(mean);
                        }
                    }
                }
            }
        }
        // Rows top down, as the texture has them.
        let (dx, dy) = (cx * side - bx, cy * side - by);
        let mut bytes = Vec::with_capacity(side * side * 8);
        for y in (0..side).rev() {
            texels.clear();
            for x in 0..side {
                let v = out[dy + y][dx + x];
                texels.extend([v[0], v[1], v[2], alpha[dy + y][dx + x]]);
            }
            // (A row at a time: converting single values checks the CPU's features on
            // each call.)
            half_texels.convert_from_f32_slice(&texels);
            bytes.extend(half_texels.iter().flat_map(|v| v.to_le_bytes()));
        }
        times.sent += bytes.len();
        patches.0.push(Patch {
            image: c.image.id(),
            x: (cx % nx * side) as u32,
            y: ((ny - 1 - cy % ny) * side) as u32,
            w: side as u32,
            h: side as u32,
            bytes,
        });
    }
    // Put the pieces of the texture where they belong.
    let (tw, th) = (nx * side, ny * side);
    let xs = pieces(x0 * side, (x1 * side).min(w.div_ceil(lod)), tw);
    let ys = pieces(y0 * side, (y1 * side).min(h.div_ceil(lod)), th);
    let mm = lod as f32 * s.cell_mm;
    for (n, &entity) in c.sprites.iter().enumerate() {
        let Ok((mut sprite, mut tf, mut shown)) = sprites.get_mut(entity) else {
            continue;
        };
        let ((a, b), (lo, hi)) = (xs[n % 2], ys[n / 2]);
        let want = if a < b && lo < hi {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        shown.set_if_neq(want);
        if want == Visibility::Hidden {
            continue;
        }
        // (The texture's first row is the top one.)
        let left = (a % tw) as f32;
        let top = (th - lo % th - (hi - lo)) as f32;
        let texels = Vec2::new((b - a) as f32, (hi - lo) as f32);
        let rect = Some(Rect::new(left, top, left + texels.x, top + texels.y));
        let size = Some(texels * mm);
        if (sprite.rect, sprite.custom_size) != (rect, size) || sprite.image != c.image {
            sprite.image = c.image.clone();
            (sprite.rect, sprite.custom_size) = (rect, size);
        }
        tf.set_if_neq(Transform::from_xyz(a as f32 * mm, lo as f32 * mm, 0.0));
    }
    times.paint_ms = start.elapsed().as_secs_f64() * 1e3;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_dim_behind_a_plate_except_behind_a_hole() {
        let (cw, ch) = (8, 8);
        let mut amb = Ambient::new(cw, ch);
        let wall = |hole: bool| {
            let mut new = Vec::new();
            for cy in 0..ch {
                let mut s = Box::new([0.0; Q * Q]);
                for (q, s) in s.iter_mut().enumerate() {
                    let j = cy * Q + q / Q;
                    let open = hole && (25..40).contains(&j);
                    *s = if q % Q >= 4 && !open { 1.0 } else { 0.0 };
                }
                new.push((cy * cw + 2, Some(s)));
            }
            new
        };
        amb.change(wall(false));
        assert!((amb.at(50, 32) - INTERIOR).abs() < 1e-3, "behind");
        let before = amb.version_around(4 * cw + 6);
        // Shot through: light falls in, and what it falls on is painted again.
        amb.change(wall(true));
        assert_ne!(amb.version_around(4 * cw + 6), before);
        let at = |i: isize, j: isize| amb.at(i, j);
        assert!((at(5, 5) - AMBIENT).abs() < 1e-3, "in front");
        assert!((at(50, 5) - INTERIOR).abs() < 1e-3, "behind");
        assert!((at(50, 32) - AMBIENT).abs() < 0.02, "behind the hole");
        // No hard edges.
        for j in 0..64 {
            for i in 1..64 {
                assert!((at(i, j) - at(i - 1, j)).abs() < 0.08);
            }
        }
    }

    /// Let the player show what it has been given.
    fn settle(w: &mut World) {
        use crate::player::Tick;
        for _ in 0..5000 {
            let mut p = w.resource_mut::<Player>();
            p.advance(Tick {
                dt: 0.05,
                speed: 1.0,
                step: false,
            });
            if p.ready() && !p.computing() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        panic!("the player never got ready");
    }

    /// Paint the scene on screen as `paint` does, put the texture together from what it sends
    /// (onto `tex`, as the GPU keeps what it was sent before) and compare each texel the sprites
    /// show with the cells it stands for. The number of texels that are wrong, and the first.
    fn painted(
        w: &mut World,
        (view, ppc, px): (View, f32, PixelSize),
        at: Vec2,
        tex: &mut Vec<C3>,
    ) -> (usize, Option<(usize, usize, C3, C3)>) {
        use bevy::ecs::system::RunSystemOnce;
        {
            let mut settings = w.resource_mut::<Settings>();
            (settings.view, settings.pixel_size) = (view, px);
        }
        {
            let mut cam = w.resource_mut::<CamState>();
            (cam.window, cam.ppc, cam.at) = (Vec2::new(2880.0, 1720.0), ppc, at);
        }
        w.resource_mut::<CanvasPatches>().0.clear();
        w.run_system_once(paint).unwrap();
        let c = w.resource::<Canvas>();
        let (tw, th) = c.size;
        if tex.len() != tw * th {
            *tex = vec![[f32::NAN; 3]; tw * th];
        }
        for p in &w.resource::<CanvasPatches>().0 {
            for (n, texel) in p.bytes.chunks(8).enumerate() {
                let (x, y) = (
                    p.x as usize + n % p.w as usize,
                    p.y as usize + n / p.w as usize,
                );
                let v = |k: usize| f16::from_le_bytes([texel[2 * k], texel[2 * k + 1]]).to_f32();
                tex[y * tw + x] = [v(0), v(1), v(2)];
            }
        }
        let (s, range) = (&w.resource::<Player>().scene, w.resource::<Range>());
        let look = Look::new(w.resource::<Palettes>(), &range.data);
        // (As `paint` has them.)
        let levels = match view {
            View::Armor => effective(range).map(|&mm| armor_level(mm)),
            _ => Owners::default(),
        };
        let armor = match view {
            View::Normal => crate::render::shells(range),
            _ => levels.map(|&l| look.armor[l]),
        };
        let inner = match view {
            View::Normal => crate::render::patterns(range),
            _ => Owners::default(),
        };
        let racks = match view {
            View::Normal => crate::render::RackPaint::of(range),
            _ => Default::default(),
        };
        let walls: &[crate::backdrop::Enclosed] = match view {
            View::Normal => &w.resource::<crate::backdrop::Backdrop>().shelters,
            _ => &[],
        };
        let painter = Painter {
            s,
            look: &look,
            view,
            armor: &armor,
            inner: &inner,
            racks: &racks,
            stood: (view == View::Damage).then_some(&*s.stood),
            walls,
            unit: c.block as usize,
        };
        let lod = (1.0 / ppc).round().max(1.0) as usize;
        let block = c.block as usize / lod;
        let (wt, ht) = (s.w.div_ceil(lod), s.h.div_ceil(lod));
        let mm = lod as f32 * s.cell_mm;
        let (mut bad, mut first) = (0, None);
        for &e in &c.sprites {
            if w.get::<Visibility>(e) == Some(&Visibility::Hidden) {
                continue;
            }
            let (rect, tf) = (
                w.get::<Sprite>(e).unwrap().rect.unwrap(),
                w.get::<Transform>(e).unwrap(),
            );
            let x0 = (tf.translation.x / mm).round() as usize;
            let y0 = (tf.translation.y / mm).round() as usize;
            let (rw, rh) = (rect.width() as usize, rect.height() as usize);
            for (u, v) in (0..rh).flat_map(|v| (0..rw).map(move |u| (u, v))) {
                // (The texture's rows go down, the range's up.)
                let (ti, tj) = (x0 + u, y0 + rh - 1 - v);
                let got = tex[(rect.min.y as usize + v) * tw + rect.min.x as usize + u];
                // The mean of the display block the texel is in.
                let (bi, bj) = (ti / block * block, tj / block * block);
                let texels = (bj..(bj + block).min(ht))
                    .flat_map(|j| (bi..(bi + block).min(wt)).map(move |i| (i, j)));
                let (mut sum, mut n) = ([0.0f32; 3], 0.0);
                for (i, j) in texels {
                    let b = painter.texel(i * lod, j * lod, lod).0;
                    sum = [sum[0] + b[0], sum[1] + b[1], sum[2] + b[2]];
                    n += 1.0;
                }
                let want = scale(sum, 1.0 / n);
                // (Never painted is wrong too.)
                let wrong = |d: f32, most: f32| d.is_nan() || d.abs() > most;
                let off = match view {
                    // Lit: the light is the canvas's own business, but not the colour.
                    View::Normal => {
                        let hue = |c: C3| scale(c, 1.0 / c[0].max(c[1]).max(c[2]).max(1e-4));
                        let (a, b) = (hue(got), hue(want));
                        (0..3).any(|q| wrong(a[q] - b[q], 0.08))
                    }
                    _ => (0..3).any(|q| wrong(got[q] - want[q], 2e-3 + 2e-3 * want[q])),
                };
                if off {
                    bad += 1;
                    first = first.or(Some((ti, tj, got, want)));
                }
            }
        }
        (bad, first)
    }

    /// What the texture shows is the cells on screen, however it got there: from one world to
    /// another (a level put on screen with the test range kept for later, the menu, another level,
    /// back to the range), with the camera moving about, at every level of detail and display
    /// pixel size, at both cell sizes. (Each world has its own scene, whose chunks are numbered and
    /// versioned like any other's: once, chunks of the last one stayed on screen where their
    /// versions matched, which drew tanks in shifted pieces.)
    #[test]
    fn the_texture_shows_the_cells_whatever_was_shown_before() {
        use crate::attacker::{Attacker, Screen};
        use crate::ui::act::{Act, Ctx};
        use bevy::ecs::system::RunSystemOnce;
        let act = |w: &mut World, a: Act| {
            w.run_system_once(move |mut ctx: Ctx| ctx.run(a.clone()))
                .unwrap();
            settle(w);
        };
        for cell_mm in overmatch_core::testing::cells().into_iter().rev() {
            let mut w = crate::ui::world_for_tests();
            w.resource_mut::<Range>().setup.resolution = overmatch_core::Resolution { cell_mm };
            w.init_resource::<Assets<Image>>();
            w.init_resource::<CanvasPatches>();
            w.init_resource::<DrawTimes>();
            let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
            w.insert_resource(backdrop);
            w.run_system_once(setup).unwrap();
            let mut tex = Vec::new();
            act(&mut w, Act::Go(Screen::Range));
            w.run_system_once(|mut ctx: Ctx| ctx.place_tank("hartmann", Vec2::new(6000.0, 1000.0)))
                .unwrap();
            settle(&mut w);
            let levels = w.resource::<Attacker>().levels.levels.clone();
            let open: Vec<usize> = (0..levels.len())
                .filter(|&n| levels[n].closed.is_none())
                .collect();
            let worlds = [
                ("range", None),
                ("level", Some(Act::Play(open[0]))),
                ("menu", Some(Act::Go(Screen::Home))),
                ("another level", Some(Act::Play(open[open.len() / 2]))),
                ("range again", Some(Act::Go(Screen::Range))),
            ];
            for (name, go) in worlds {
                if let Some(go) = go {
                    act(&mut w, go);
                }
                let middle = {
                    let r = w.resource::<Range>();
                    let (lo, hi) = r.section(0).unwrap().bounds().unwrap();
                    v2(r.setup.tanks[0].at + (lo + hi) * 0.5)
                };
                let mut looks = Vec::new();
                for ppc in [1.0f32, 0.5, 0.25, 0.125, 3.0] {
                    for n in [1, 2, 3, 4] {
                        looks.push((View::Stress, ppc, PixelSize::Fixed(n), middle));
                    }
                }
                for (view, ppc) in [
                    (View::Temperature, 1.0),
                    (View::Armor, 0.5),
                    (View::Damage, 2.0),
                ] {
                    looks.push((view, ppc, PixelSize::Fixed(1), middle));
                }
                for d in 0..4 {
                    let by = Vec2::new(d as f32 * 377.0 - 600.0, (d % 3) as f32 * 211.0 - 200.0);
                    looks.push((View::Normal, 2.0, PixelSize::Auto, middle + by));
                    looks.push((View::Stress, 1.0, PixelSize::Auto, middle - by));
                }
                for (view, ppc, px, at) in looks {
                    let (bad, first) = painted(&mut w, (view, ppc, px), at, &mut tex);
                    assert_eq!(
                        bad, 0,
                        "{cell_mm} mm, {name}, {view:?} at {ppc} px per cell, {px:?}: {first:?}"
                    );
                }
            }
        }
    }

    /// Visual settings never change the simulation (hard invariant 2): the same shot into a tank,
    /// once painted plainly and once with every drawing setting changing from frame to frame while
    /// it plays (each view in turn, the palettes, each display pixel size, gore, snapped bodies,
    /// the zoom, the back walls worked out again), ends in the same world.
    #[test]
    fn drawing_settings_never_change_the_sim() {
        use crate::player::Tick;
        use bevy::ecs::system::RunSystemOnce;
        use overmatch_core::tank::ModuleKind;
        use overmatch_core::{Facing, V2};
        let run = |busy: bool| {
            let mut w = crate::ui::world_for_tests();
            w.init_resource::<Assets<Image>>();
            w.init_resource::<CanvasPatches>();
            w.init_resource::<DrawTimes>();
            let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
            w.insert_resource(backdrop);
            w.run_system_once(setup).unwrap();
            settle(&mut w);
            let fire = |mut range: ResMut<Range>, mut player: ResMut<Player>| {
                let at = V2::new(6000.0, 1300.0);
                range
                    .add_tank("ft", Facing::Front, at, &mut player)
                    .unwrap();
                let section = range.section(0).unwrap();
                let mut all = section.modules.iter();
                let engine = all.find(|m| m.kind == ModuleKind::Engine).unwrap();
                let (lo, hi) = engine.shape.bbox();
                let at = (lo + hi) * 0.5 + range.setup.tanks[0].at;
                (range.gun.aim_x_mm, range.gun.aim_mm) = (at.x, at.y);
                range.solve_aim();
                range.fire(&mut player, 0.0).unwrap();
            };
            w.run_system_once(fire).unwrap();
            let walls =
                |range: Res<Range>, mut b: ResMut<crate::backdrop::Backdrop>| b.shelter(&range);
            w.run_system_once(walls).unwrap();
            let views = [
                View::Normal,
                View::Stress,
                View::Temperature,
                View::Armor,
                View::Damage,
            ];
            let start = std::time::Instant::now();
            for n in 0.. {
                if w.resource::<Player>().at_rest().is_some() {
                    break;
                }
                assert!(start.elapsed().as_secs() < 900, "it never comes to rest");
                if busy {
                    let mut s = w.resource_mut::<Settings>();
                    s.view = views[n % views.len()];
                    s.pixel_size = PixelSize::ALL[n % PixelSize::ALL.len()];
                    s.gore = crate::state::Gore::ALL[n % 3];
                    s.snap_chunks = n % 2 == 1;
                    s.shake = n % 3 == 0;
                    if n % 7 == 0 {
                        w.resource_mut::<Palettes>().cycle(false);
                    }
                    let mut cam = w.resource_mut::<CamState>();
                    (cam.window, cam.ppc) = (Vec2::new(1600.0, 900.0), [0.5, 1.0, 3.0, 8.0][n % 4]);
                    w.run_system_once(walls).unwrap();
                }
                w.run_system_once(paint).unwrap();
                w.resource_mut::<CanvasPatches>().0.clear();
                w.resource_mut::<Player>().advance(Tick {
                    dt: 0.05,
                    speed: 1.0,
                    step: false,
                });
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let end = w.resource::<Player>().at_rest().unwrap();
            end.sim.state_hash()
        };
        assert_eq!(run(false), run(true));
    }

    /// Racked rounds, and the round in the breech, are painted in their nation's colour code of
    /// their era (decisions 18, 19 and 29): the outlines of the Panzer IV's shots black (Pzgr 39)
    /// and yellow (Sprgr 34), the Sherman's APC M62 black like AP with yellow markings, the
    /// KV-1E's bare steel, the Tiger's Pzgr 39 in its breech black; never the outline of a shot's
    /// filler.
    #[test]
    fn racked_rounds_wear_their_colour_code() {
        use bevy::ecs::system::RunSystemOnce;
        use overmatch_core::{Facing, V2};
        let lin = |h: &str| crate::palette::hex(h).unwrap().lin();
        for (tank, want) in [
            ("hartmann", &["#1E1F22", "#E0C040"][..]),
            // (Its rack in this cut holds one round, an APC M62: black with its yellow markings.)
            ("sherman", &["#1E1F22", "#E0C040"]),
            ("kv1e", &["#5E6266"]),
            // (Its racks lie across the cut: only the round in its breech shows its paint.)
            ("tiger", &["#1E1F22"]),
        ] {
            let mut w = crate::ui::world_for_tests();
            w.init_resource::<Assets<Image>>();
            w.init_resource::<CanvasPatches>();
            w.init_resource::<DrawTimes>();
            let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
            w.insert_resource(backdrop);
            w.run_system_once(setup).unwrap();
            settle(&mut w);
            let add = move |mut range: ResMut<Range>, mut player: ResMut<Player>| {
                range
                    .add_tank(tank, Facing::Front, V2::new(6000.0, 1300.0), &mut player)
                    .unwrap();
            };
            w.run_system_once(add).unwrap();
            settle(&mut w);
            let (s, range) = (&w.resource::<Player>().scene, w.resource::<Range>());
            let look = Look::new(w.resource::<Palettes>(), &range.data);
            let armor = crate::render::shells(range);
            let inner = crate::render::patterns(range);
            let racks = crate::render::RackPaint::of(range);
            // (At the finest display blocks and at the chunkiest, whose outline is 4 cells deep.)
            for unit in [1, 4] {
                let painter = Painter {
                    s,
                    look: &look,
                    view: View::Normal,
                    armor: &armor,
                    inner: &inner,
                    racks: &racks,
                    stood: None,
                    walls: &[],
                    unit,
                };
                let filler = range.data.material_id("explosive").unwrap();
                let (mut seen, mut on_filler) = (Vec::new(), 0);
                for j in 0..s.h {
                    for i in 0..s.w {
                        let c = j / CHUNK * s.chunks_w + i / CHUNK;
                        let Some(l) = s.chunk(c) else { continue };
                        let at = l.at(j % CHUNK * CHUNK + i % CHUNK).0;
                        let place = painter.place(at, i, j, |x, y| painter.key_at(x, y));
                        let Some(paint) = place.and_then(|p| p.paint) else {
                            continue;
                        };
                        on_filler += (at.mat == filler) as usize;
                        if !seen.contains(&paint) {
                            seen.push(paint);
                        }
                    }
                }
                for h in want {
                    assert!(
                        seen.contains(&lin(h)),
                        "{tank} at {unit}: no {h} in {seen:?}"
                    );
                }
                assert_eq!(on_filler, 0, "{tank} at {unit}: paint on filler");
            }
        }
    }

    /// A cut face's bright outer edge is only on sound cells: damaged armor next to the air outside
    /// keeps its damage colours (the review found the tiles had lost this).
    #[test]
    fn damaged_cut_armor_has_no_bright_edge() {
        use crate::player::Tick;
        use bevy::ecs::system::RunSystemOnce;
        use overmatch_core::tank::ModuleKind;
        use overmatch_core::{Facing, V2};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Assets<Image>>();
        w.init_resource::<CanvasPatches>();
        w.init_resource::<DrawTimes>();
        let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
        w.insert_resource(backdrop);
        w.run_system_once(setup).unwrap();
        settle(&mut w);
        let fire = |mut range: ResMut<Range>, mut player: ResMut<Player>| {
            let at = V2::new(6000.0, 1300.0);
            range
                .add_tank("ft", Facing::Front, at, &mut player)
                .unwrap();
            let section = range.section(0).unwrap();
            let mut all = section.modules.iter();
            let engine = all.find(|m| m.kind == ModuleKind::Engine).unwrap();
            let (lo, hi) = engine.shape.bbox();
            let at = (lo + hi) * 0.5 + range.setup.tanks[0].at;
            (range.gun.aim_x_mm, range.gun.aim_mm) = (at.x, at.y);
            range.solve_aim();
            range.fire(&mut player, 0.0).unwrap();
        };
        w.run_system_once(fire).unwrap();
        let walls = |range: Res<Range>, mut b: ResMut<crate::backdrop::Backdrop>| b.shelter(&range);
        w.run_system_once(walls).unwrap();
        let start = std::time::Instant::now();
        while w.resource::<Player>().at_rest().is_none() {
            assert!(start.elapsed().as_secs() < 900, "it never comes to rest");
            w.resource_mut::<Player>().advance(Tick {
                dt: 0.05,
                speed: 1.0,
                step: false,
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let (s, range) = (&w.resource::<Player>().scene, w.resource::<Range>());
        let look = Look::new(w.resource::<Palettes>(), &range.data);
        let armor = crate::render::shells(range);
        let inner = crate::render::patterns(range);
        let racks = crate::render::RackPaint::of(range);
        let painter = Painter {
            s,
            look: &look,
            view: View::Normal,
            armor: &armor,
            inner: &inner,
            racks: &racks,
            stood: None,
            walls: &w.resource::<crate::backdrop::Backdrop>().shelters,
            unit: 1,
        };
        let (mut bright, mut damaged_edge) = (0, 0);
        for j in 0..s.h {
            for i in 0..s.w {
                let c = j / CHUNK * s.chunks_w + i / CHUNK;
                let Some(l) = s.chunk(c) else { continue };
                let cell = l.at(j % CHUNK * CHUNK + i % CHUNK).0;
                let key = |x: isize, y: isize| painter.key_at(x, y);
                let Some(p) = painter.place(cell, i, j, key) else {
                    continue;
                };
                let outside = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                    .iter()
                    .any(|&(dx, dy)| key(i as isize + dx, j as isize + dy) == OUTSIDE);
                let cut = armor.get(cell.owner).is_some();
                if p.bright {
                    bright += 1;
                    assert!(
                        cell.sound() >= 1.0,
                        "a damaged cell at {i},{j} has the bright edge"
                    );
                } else if cut && outside && cell.sound() < 1.0 {
                    damaged_edge += 1;
                }
            }
        }
        assert!(bright > 0, "no bright edge at all");
        assert!(
            damaged_edge > 0,
            "the shot left no damaged armor on the outside"
        );
    }

    /// A cut face's bright outer edge follows the air next to it, also across a chunk border:
    /// when cells along one chunk's side are lost, the unchanged chunk beside it is painted again
    /// where its edge now meets that air (lane 3 saw stale edges there).
    #[test]
    fn cut_face_edges_follow_holes_across_chunk_borders() {
        use overmatch_core::recording::{Batch, Recorder, Recording};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Assets<Image>>();
        w.init_resource::<CanvasPatches>();
        w.init_resource::<DrawTimes>();
        let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
        w.insert_resource(backdrop);
        bevy::ecs::system::RunSystemOnce::run_system_once(&mut w, setup).unwrap();
        settle(&mut w);
        let mut sim = {
            let r = w.resource::<Range>();
            overmatch_core::Sim::new(&r.data, r.params.clone(), &r.setup, 1)
        };
        let mut rec = Recording::new(&sim);
        let mut recorder = Recorder::new(&sim, 0);
        let mut batch = Batch::default();
        recorder.finish(&sim, &mut batch);
        rec.extend(batch);
        // Two chunks one above the other, armor on both sides of the border between them.
        let g = &sim.grid;
        let cw = g.w.div_ceil(CHUNK);
        let solid = |i: usize, j: usize| i < g.w && j < g.h && g.solid(g.idx(i, j));
        let (below, cols) = (0..cw * g.h.div_ceil(CHUNK))
            .find_map(|c| {
                let (x0, top) = (c % cw * CHUNK, c / cw * CHUNK + CHUNK - 1);
                let cols: Vec<usize> = (x0..x0 + CHUNK)
                    .filter(|&i| solid(i, top) && solid(i, top + 1))
                    .collect();
                (cols.len() > 2).then_some((c, cols))
            })
            .expect("armor across a chunk border");
        let above = below + cw;
        let top = below / cw * CHUNK + CHUNK - 1;
        let look = |w: &World, c: usize| {
            let (s, range) = (&w.resource::<Player>().scene, w.resource::<Range>());
            let look = Look::new(w.resource::<Palettes>(), &range.data);
            let armor = crate::render::shells(range);
            let inner = crate::render::patterns(range);
            let racks = crate::render::RackPaint::of(range);
            let painter = Painter {
                s,
                look: &look,
                view: View::Normal,
                armor: &armor,
                inner: &inner,
                racks: &racks,
                stood: None,
                walls: &w.resource::<crate::backdrop::Backdrop>().shelters,
                unit: 1,
            };
            painter.chunk(c, 1)
        };
        let painted_now = |w: &World, c: usize| {
            let canvas = w.resource::<Canvas>();
            let slot = canvas.slots.iter().find(|s| s.chunk == Some(c));
            slot.map(|s| s.colors.clone())
        };
        let mut tex = Vec::new();
        let at = {
            let (x, y) = (
                (cols[0] as f32 + 0.5) * g.cell_mm,
                (top as f32 + 0.5) * g.cell_mm,
            );
            Vec2::new(x, y)
        };
        let show = |w: &mut World, rec: &Recording, frame: usize, tex: &mut Vec<C3>| {
            {
                let mut p = w.resource_mut::<Player>();
                if frame == 0 {
                    p.scene.switch(rec);
                }
                p.scene.show(rec, frame, 0.0);
            }
            painted(w, (View::Normal, 2.0, PixelSize::Fixed(1)), at, tex);
        };
        show(&mut w, &rec, 0, &mut tex);
        let before = look(&w, above);
        assert_eq!(painted_now(&w, above), Some(before.clone()));
        // The top row of the lower chunk goes; the upper chunk's cells stay as they were.
        for &i in &cols {
            sim.grid.clear_cell(i, top);
        }
        let mut batch = Batch::default();
        recorder.finish(&sim, &mut batch);
        rec.extend(batch);
        show(&mut w, &rec, 1, &mut tex);
        let after = look(&w, above);
        assert_ne!(after, before, "no edge where the air came");
        assert_eq!(painted_now(&w, above), Some(after));
    }

    /// Whatever the place and scale, all of the window is covered, and every chunk in view has
    /// a place in the texture to itself.
    #[test]
    fn every_chunk_in_view_has_a_place_of_its_own() {
        let window = Vec2::new(2880.0, 1720.0);
        let (tw, th) = texture_size(window);
        for cell in [2.0f32, 4.0] {
            let world = ((12000.0 / cell) as usize, (4500.0 / cell) as usize);
            for ppc in [0.125f32, 0.25, 0.5, 1.0, 3.0, 40.0] {
                let side = CHUNK / (1.0 / ppc).max(1.0) as usize;
                let (nx, ny) = (tw / side, th / side);
                for at in [
                    (0.0, 0.0),
                    (6000.0, 2250.0),
                    (11900.0, 90.0),
                    (3333.3, 4444.4),
                ] {
                    let at = Vec2::new(at.0, at.1);
                    let half = window * (0.5 * cell / ppc);
                    let [x0, y0, x1, y1] = in_view(at, half, cell, world);
                    assert!(x1 - x0 <= nx && y1 - y0 <= ny, "{cell} {ppc} {at}");
                    let mm = CHUNK as f32 * cell;
                    let size = Vec2::new(world.0 as f32, world.1 as f32) * cell;
                    let (lo, hi) = ((at - half).max(Vec2::ZERO), (at + half).min(size));
                    assert!(x0 as f32 * mm <= lo.x && y0 as f32 * mm <= lo.y);
                    assert!(x1 as f32 * mm >= hi.x && y1 as f32 * mm >= hi.y);
                    // Pieces of the texture make up the view, each in one go.
                    let [(a, b), (c, d)] = pieces(x0 * side, x1 * side, nx * side);
                    assert_eq!((a, b, d), (x0 * side, c, (x1 * side).max(c)));
                    for (a, b) in [(a, b), (c, d)] {
                        assert!(a == b || a / (nx * side) == (b - 1) / (nx * side));
                    }
                }
            }
        }
    }

    /// However the chunks are cut, light spreads evenly from its source and fades out.
    #[test]
    fn light_spreads_across_chunks() {
        let (cw, ch) = (5, 5);
        let mut light = vec![[0.0f32; 3]; cw * ch * Q * Q];
        let lw = cw * Q;
        let at = |light: &[C3], x: usize, y: usize| light[y * lw + x][0];
        // At the corner of the middle chunk.
        let (x, y) = (2 * Q, 2 * Q);
        light[y * lw + x] = [40.0; 3];
        let mut near = vec![false; cw * ch];
        for (cx, cy) in (1..4).flat_map(|y| (1..4).map(move |x| (x, y))) {
            near[cy * cw + cx] = true;
        }
        blur(&mut light, &mut Vec::new(), (cw, ch), &near);
        assert!(at(&light, x, y) > 1.0);
        for d in 1..=6 {
            let v = at(&light, x + d, y);
            assert!(v > 0.0 && v < at(&light, x + d - 1, y), "{d}");
            for other in [(x - d, y), (x, y + d), (x, y - d)] {
                assert!((at(&light, other.0, other.1) - v).abs() < 1e-5, "{d}");
            }
        }
        assert_eq!(at(&light, x + 7, y), 0.0);
        assert_eq!(at(&light, x, y - 7), 0.0);
    }

    /// Within a chunk and by itself, light is the same at the same cell.
    #[test]
    fn light_is_interpolated_alike_everywhere() {
        let map = |x: isize, y: isize| ((x * 7 + y * 13) % 11) as f32;
        let here = around((3, 2), map);
        for (x, y) in [(0isize, 0isize), (31, 31), (-2, 5), (17, 33), (2, 1)] {
            let (i, j) = (3 * 32 + x, 2 * 32 + y);
            let want = between(&map, i as usize, j as usize);
            assert!((inside(&here, x, y) - want).abs() < 1e-6, "{x} {y}");
        }
    }

    /// Seen from far away, an empty chunk looks like the air in one that has something in it.
    #[test]
    fn empty_chunks_look_like_their_neighbours_from_afar() {
        use overmatch_core::{RangeSetup, Resolution, Sim, SimParams};
        let data = overmatch_core::GameData::embedded();
        let setup = RangeSetup::single_plate(Resolution { cell_mm: 4.0 }, "rha", 20.0, 0.0);
        let sim = Sim::new(&data, SimParams::default(), &setup, 1);
        let mut rec = overmatch_core::recording::Recording::new(&sim);
        let mut batch = overmatch_core::recording::Batch::default();
        overmatch_core::recording::Recorder::new(&sim, 0).finish(&sim, &mut batch);
        rec.extend(batch);
        let mut scene = Scene::default();
        scene.switch(&rec);
        scene.show(&rec, 0, 0.0);
        let look = Look::new(&Palettes::embedded(), &data);
        let painter = Painter {
            s: &scene,
            look: &look,
            view: View::Normal,
            armor: &Owners::default(),
            inner: &Owners::default(),
            racks: &Default::default(),
            stood: None,
            walls: &[],
            unit: 1,
        };
        let solid = (0..scene.chunks_w * scene.chunks_h)
            .find(|&c| painter.chunk(c, 1).is_some())
            .unwrap();
        let (x0, y0) = (
            solid % scene.chunks_w * CHUNK,
            solid / scene.chunks_w * CHUNK,
        );
        for lod in [1, 2, 4, 8] {
            let side = CHUNK / lod;
            for (n, want) in painter.chunk(solid, lod).unwrap().into_iter().enumerate() {
                let got = painter.texel(x0 + n % side * lod, y0 + n / side * lod, lod);
                for k in 0..3 {
                    assert!((got.0[k] - want.0[k]).abs() < 1e-5, "{lod}: texel {n}");
                }
            }
        }
    }

    /// Time spent drawing (the backdrop, the cell texture, the contact shadows) per frame at Fine while a Panzer
    /// IV's ammo rack cooks off: the Normal view, a backdrop, the whole tank on a 2560 x 1440
    /// window. A measurement, not a check (it depends on the machine and what else runs on it):
    /// run it by hand, under the benchmark lock, with
    /// `cargo test --release -p overmatch drawing_a_cook_off -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement: run by hand"]
    fn drawing_a_cook_off() {
        use crate::player::Tick;
        use crate::ui::act::{Act, Ctx};
        use bevy::ecs::system::RunSystemOnce;
        use std::time::Duration;
        let mut w = crate::ui::world_for_tests();
        {
            // (Without the test plate in front of the gun.)
            let mut r = w.resource_mut::<Range>();
            r.setup.resolution = overmatch_core::Resolution { cell_mm: 2.0 };
            r.setup.plates.clear();
            r.selected = None;
        }
        w.init_resource::<Assets<Image>>();
        w.init_resource::<CanvasPatches>();
        w.init_resource::<DrawTimes>();
        w.init_resource::<Time<bevy::time::Real>>();
        let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
        w.insert_resource(backdrop);
        w.run_system_once(setup).unwrap();
        w.run_system_once(crate::contact::setup).unwrap();
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Go(crate::attacker::Screen::Range)))
            .unwrap();
        w.run_system_once(|mut ctx: Ctx| ctx.place_tank("hartmann", Vec2::new(6000.0, 1000.0)))
            .unwrap();
        settle(&mut w);
        let middle = {
            let mut r = w.resource_mut::<Range>();
            let s = r.section(0).unwrap().clone();
            let at = r.setup.tanks[0].at;
            let rack = s
                .modules
                .iter()
                .find(|m| m.kind == overmatch_core::tank::ModuleKind::AmmoRack)
                .unwrap();
            let (lo, hi) = rack.shape.bbox();
            // (APCR from close by, through the front and low into the rack, where the shot meets
            // rounds and not the gap between two rows.)
            r.shell_idx = r.data.shells.iter().position(|s| s.id == "apcr").unwrap();
            r.gun.range_m = 100.0;
            r.gun.aim_x_mm = at.x + 0.5 * (lo.x + hi.x);
            r.gun.aim_mm = at.y + lo.y + 0.4 * (hi.y - lo.y);
            r.solve_aim();
            let (lo, hi) = s.bounds().unwrap();
            v2(at + (lo + hi) * 0.5)
        };
        {
            let mut settings = w.resource_mut::<Settings>();
            settings.view = View::Normal;
            settings.pixel_size = PixelSize::Fixed(1);
            settings.backdrop = Some("night".into());
        }
        {
            let mut cam = w.resource_mut::<CamState>();
            (cam.window, cam.ppc, cam.at) = (Vec2::new(2560.0, 1440.0), 0.5, middle);
        }
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        // (One schedule for all frames, as in the game: what only changes with the range is kept.)
        let mut drawing = Schedule::default();
        drawing.add_systems((crate::backdrop::show, paint, crate::contact::draw).chain());
        // Frame times while something burns, after the first two (which paint everything).
        let mut times = Vec::new();
        for frame in 0..6000 {
            w.resource_mut::<Player>().advance(Tick {
                dt: 1.0 / 120.0,
                speed: 1.0,
                step: false,
            });
            w.resource_mut::<Time<bevy::time::Real>>()
                .update_with_duration(Duration::from_micros(8333));
            let start = std::time::Instant::now();
            drawing.run(&mut w);
            let ms = start.elapsed().as_secs_f64() * 1e3;
            let scene = &w.resource::<Player>().scene;
            if frame >= 2 && scene.burning {
                times.push(ms);
            }
            if times.len() >= 600 || scene.time > 3.0 {
                break;
            }
            w.resource_mut::<CanvasPatches>().0.clear();
            // (Room for the sim to run ahead, as it does beside the frames in the game.)
            std::thread::sleep(Duration::from_millis(2));
        }
        let lit = w.resource::<Player>().scene.debris().count();
        assert!(times.len() > 100, "only {} frames with fire", times.len());
        times.sort_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / times.len() as f64;
        let at = |q: f64| times[((times.len() - 1) as f64 * q) as usize];
        println!(
            "drawing a cook-off at 2 mm: mean {mean:.2} ms, median {:.2}, 95% {:.2}, worst {:.2} ({} frames with fire, {lit} pieces of debris at the end)",
            at(0.5),
            at(0.95),
            at(1.0),
            times.len()
        );
    }

    /// Over a backdrop the air is clear and what is not air is not; so is the air inside a tank,
    /// which shows its back wall (with a backdrop or without). In the Normal view only.
    #[test]
    fn a_backdrop_shows_through_the_air_only() {
        use crate::attacker::Screen;
        use crate::ui::act::{Act, Ctx};
        use bevy::ecs::system::RunSystemOnce;
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Assets<Image>>();
        w.init_resource::<CanvasPatches>();
        w.init_resource::<DrawTimes>();
        let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
        w.insert_resource(backdrop);
        w.run_system_once(setup).unwrap();
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Go(Screen::Range)))
            .unwrap();
        w.run_system_once(|mut ctx: Ctx| ctx.place_tank("hartmann", Vec2::new(6000.0, 1000.0)))
            .unwrap();
        settle(&mut w);
        w.resource_scope(|w, mut b: Mut<crate::backdrop::Backdrop>| {
            b.choose(Some("night"));
            b.shelter(w.resource::<Range>());
        });
        let (seat, above, mm) = {
            let r = w.resource::<Range>();
            let s = r.section(0).unwrap();
            let (_, hi) = s.bounds().unwrap();
            let at = r.setup.tanks[0].at;
            (
                at + s.crew[0].at + V2::new(0.0, 300.0),
                at + V2::new(s.crew[0].at.x, hi.y + 400.0),
                r.cell_mm(),
            )
        };
        // (The back wall's light comes from the lit interior, the same with a backdrop or none.)
        let bg = Look::new(w.resource::<Palettes>(), &w.resource::<Range>().data).bg;
        let mut walls = Vec::new();
        for (view, scene) in [
            (View::Normal, Some("night")),
            (View::Stress, Some("night")),
            (View::Normal, None),
        ] {
            w.resource_mut::<crate::backdrop::Backdrop>().choose(scene);
            let clear = view == View::Normal && scene.is_some();
            let mut tex = Vec::new();
            let at = Vec2::new(seat.x as f32, seat.y as f32);
            painted(&mut w, (view, 1.0, PixelSize::Fixed(1)), at, &mut tex);
            // The colour and alpha of the cell at p, from what was sent.
            let texel = |w: &World, p: V2| {
                let c = w.resource::<Canvas>();
                let (i, j) = ((p.x / mm) as usize, (p.y / mm) as usize);
                for &e in &c.sprites {
                    let (rect, tf) = (
                        w.get::<Sprite>(e).unwrap().rect.unwrap(),
                        w.get::<Transform>(e).unwrap(),
                    );
                    let (x0, y0) = (
                        (tf.translation.x as f64 / mm).round() as usize,
                        (tf.translation.y as f64 / mm).round() as usize,
                    );
                    let (rw, rh) = (rect.width() as usize, rect.height() as usize);
                    if !(x0..x0 + rw).contains(&i) || !(y0..y0 + rh).contains(&j) {
                        continue;
                    }
                    let (tx, ty) = (
                        rect.min.x as usize + i - x0,
                        rect.min.y as usize + (rh - 1 - (j - y0)),
                    );
                    for p in &w.resource::<CanvasPatches>().0 {
                        let (px, py) = (p.x as usize, p.y as usize);
                        if (px..px + p.w as usize).contains(&tx)
                            && (py..py + p.h as usize).contains(&ty)
                        {
                            let n = ((ty - py) * p.w as usize + tx - px) * 8;
                            let v = |k: usize| {
                                f16::from_le_bytes([p.bytes[n + 2 * k], p.bytes[n + 2 * k + 1]])
                                    .to_f32()
                            };
                            return Some(([v(0), v(1), v(2)], v(3)));
                        }
                    }
                }
                None
            };
            let alpha = |w: &World, p: V2| texel(w, p).map(|t| t.1);
            assert_eq!(alpha(&w, seat), Some(1.0), "{view:?}: inside the tank");
            let open = if clear { 0.0 } else { 1.0 };
            assert_eq!(alpha(&w, above), Some(open), "{view:?}: above the tank");
            // In the Normal view, with a backdrop or not, the inside is the back wall: lighter
            // than the empty background (never black); in the data views it is not drawn.
            let (rgb, _) = texel(&w, seat).unwrap();
            let brighter = rgb.iter().zip(bg).all(|(v, b)| *v > b * 1.5 + 1e-3);
            assert_eq!(
                brighter,
                view == View::Normal,
                "{view:?} {scene:?}: {rgb:?} against {bg:?}"
            );
            if view == View::Normal {
                walls.push(rgb);
            }
        }
        assert_eq!(
            walls[0], walls[1],
            "the back wall with and without a backdrop"
        );
    }
}
