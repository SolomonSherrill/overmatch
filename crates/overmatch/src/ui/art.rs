//! Pictures for the UI, made at run time: icons from pixel drawings, material swatches with
//! the same texture as the plates, and shells from their cell layouts.

use super::panels::PATCHES;
use crate::palette::{MatCols, Palettes, Rgb, UiCols};
use crate::render::{mix, texture};
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use overmatch_core::tank::{Origin, Recipe, raster};
use overmatch_core::{Condition, Facing, GameData, Grid, MatId, Section, ShellDef, TankDef, V2};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Icon {
    Menu,
    Hide,
    Help,
    Settings,
    Armor,
    Crew,
    Setups,
    Search,
    Close,
    Down,
    Rotate,
    Thickness,
    Repair,
    Duplicate,
    Delete,
    Pause,
    Play,
    Step,
    Replay,
    Tank,
    Pointer,
    Plate,
    Polygon,
    Arc,
    Mirror,
    Array,
    Undo,
    Redo,
    Brush,
    Grid,
    Star,
    NoStar,
    Back,
    Terrain,
    Lock,
    Left,
    Right,
}

/// In the order of `Icon`.
const ICONS: [[&str; 12]; 37] = [
    [
        "............",
        "............",
        ".##########.",
        ".##########.",
        "............",
        ".##########.",
        ".##########.",
        "............",
        ".##########.",
        ".##########.",
        "............",
        "............",
    ],
    [
        "............",
        "............",
        "....####....",
        "..##....##..",
        ".#...##...#.",
        "#...####...#",
        "#...####...#",
        ".#...##...#.",
        "..##....##..",
        "....####....",
        "............",
        "............",
    ],
    [
        "............",
        "...######...",
        "..##....##..",
        "........##..",
        ".......##...",
        "......##....",
        ".....##.....",
        ".....##.....",
        "............",
        ".....##.....",
        ".....##.....",
        "............",
    ],
    [
        "............",
        ".....##.....",
        "..#.####.#..",
        "..########..",
        "...##..##...",
        ".###....###.",
        ".###....###.",
        "...##..##...",
        "..########..",
        "..#.####.#..",
        ".....##.....",
        "............",
    ],
    [
        "............",
        ".##########.",
        ".##########.",
        ".##########.",
        ".##########.",
        ".##########.",
        "..########..",
        "..########..",
        "...######...",
        "....####....",
        ".....##.....",
        "............",
    ],
    [
        "....####....",
        "....####....",
        "....####....",
        ".....##.....",
        "..########..",
        ".##.####.##.",
        ".##.####.##.",
        ".##.####.##.",
        "....####....",
        "....#..#....",
        "...##..##...",
        "...##..##...",
    ],
    [
        "............",
        ".#########..",
        ".##.....###.",
        ".##.....###.",
        ".##.....###.",
        ".##########.",
        ".##########.",
        ".##......##.",
        ".##......##.",
        ".##......##.",
        ".##########.",
        "............",
    ],
    [
        "............",
        "...####.....",
        "..##..##....",
        ".##....##...",
        ".##....##...",
        "..##..##....",
        "...######...",
        "......###...",
        ".......###..",
        "........###.",
        ".........##.",
        "............",
    ],
    [
        "............",
        "............",
        "..##....##..",
        "..###..###..",
        "...######...",
        "....####....",
        "....####....",
        "...######...",
        "..###..###..",
        "..##....##..",
        "............",
        "............",
    ],
    [
        "............",
        "............",
        "............",
        "............",
        ".##########.",
        "..########..",
        "...######...",
        "....####....",
        ".....##.....",
        "............",
        "............",
        "............",
    ],
    [
        "............",
        "...#####.#..",
        "..##...###..",
        ".##...####..",
        ".#..........",
        ".#........#.",
        ".#........#.",
        "..........#.",
        "..####...##.",
        "..###...##..",
        "..#.#####...",
        "............",
    ],
    [
        "............",
        "....####....",
        "....####....",
        "..#.####.#..",
        ".##.####.##.",
        "###.####.###",
        "###.####.###",
        ".##.####.##.",
        "..#.####.#..",
        "....####....",
        "....####....",
        "............",
    ],
    [
        "............",
        ".......##...",
        "......##....",
        "......##..#.",
        "......#####.",
        ".....#####..",
        "....####....",
        "...####.....",
        "..####......",
        ".####.......",
        ".###........",
        "............",
    ],
    [
        "............",
        ".#######....",
        ".#.....#....",
        ".#.....#....",
        ".#..#######.",
        ".#..#######.",
        ".#..#######.",
        ".####.#####.",
        "....#######.",
        "....#######.",
        "....#######.",
        "............",
    ],
    [
        "....####....",
        ".##########.",
        "............",
        "..########..",
        "..########..",
        "..#.#..#.#..",
        "..#.#..#.#..",
        "..#.#..#.#..",
        "..#.#..#.#..",
        "..########..",
        "...######...",
        "............",
    ],
    [
        "............",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "..###..###..",
        "............",
    ],
    [
        "............",
        "..##........",
        "..####......",
        "..######....",
        "..########..",
        "..#########.",
        "..#########.",
        "..########..",
        "..######....",
        "..####......",
        "..##........",
        "............",
    ],
    [
        "............",
        "..##.....##.",
        "..###....##.",
        "..####...##.",
        "..#####..##.",
        "..######.##.",
        "..######.##.",
        "..#####..##.",
        "..####...##.",
        "..###....##.",
        "..##.....##.",
        "............",
    ],
    [
        "............",
        ".#..####....",
        ".#.#....#...",
        ".##......#..",
        ".####.....#.",
        "..........#.",
        "..........#.",
        ".#........#.",
        "..#......#..",
        "...#....#...",
        "....####....",
        "............",
    ],
    [
        "............",
        "............",
        "...#####....",
        "..######....",
        "..##########",
        "..######....",
        "............",
        ".##########.",
        "############",
        ".##########.",
        "..########..",
        "............",
    ],
    [
        "............",
        "..#.........",
        "..##........",
        "..###.......",
        "..####......",
        "..#####.....",
        "..######....",
        "..#######...",
        "..####......",
        "..#.##......",
        ".....##.....",
        "............",
    ],
    [
        "............",
        "........##..",
        ".......####.",
        "......####..",
        ".....####...",
        "....####....",
        "...####.....",
        "..####......",
        ".####.......",
        "..##........",
        "............",
        "............",
    ],
    [
        "............",
        "....#####...",
        "...#.....#..",
        "...#......#.",
        "..#.......#.",
        "..#........#",
        ".#.........#",
        ".#........#.",
        "..##.....#..",
        "....##..#...",
        "......##....",
        "............",
    ],
    [
        "............",
        "...######...",
        "..########..",
        ".####..####.",
        ".##......##.",
        "###......###",
        "###......###",
        "............",
        "............",
        "............",
        "............",
        "............",
    ],
    [
        "............",
        ".....##.....",
        "..#..##..#..",
        ".##......##.",
        ".##..##..##.",
        "###..##..###",
        "###......###",
        "###..##..###",
        ".##..##..##.",
        "..#......#..",
        ".....##.....",
        "............",
    ],
    [
        "............",
        "............",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        ".##..##..##.",
        "............",
        "............",
    ],
    [
        "............",
        "....#.......",
        "...##.......",
        "..########..",
        ".#########..",
        "..####...##.",
        "...##.....#.",
        "....#.....#.",
        ".........##.",
        "....######..",
        "....#####...",
        "............",
    ],
    [
        "............",
        ".......#....",
        ".......##...",
        "..########..",
        "..#########.",
        ".##...####..",
        ".#.....##...",
        ".#.....#....",
        ".##.........",
        "..######....",
        "...#####....",
        "............",
    ],
    [
        "............",
        ".........##.",
        "........###.",
        ".......###..",
        "......###...",
        ".....###....",
        "...####.....",
        "..#####.....",
        "..#####.....",
        ".#####......",
        ".###........",
        "............",
    ],
    [
        "............",
        ".#..#..#..#.",
        "............",
        "............",
        ".#..#..#..#.",
        "............",
        "............",
        ".#..#..#..#.",
        "............",
        "............",
        ".#..#..#..#.",
        "............",
    ],
    [
        ".....##.....",
        ".....##.....",
        "....####....",
        "....####....",
        "############",
        ".##########.",
        "..########..",
        "...######...",
        "..########..",
        "..###..###..",
        ".##......##.",
        "............",
    ],
    [
        ".....##.....",
        ".....##.....",
        "....#..#....",
        "....#..#....",
        "#####..#####",
        ".#........#.",
        "..#......#..",
        "...#....#...",
        "..#..##..#..",
        "..#.#..#.#..",
        ".##......##.",
        "............",
    ],
    [
        "............",
        "............",
        "....##......",
        "...##.......",
        "..##........",
        ".##########.",
        ".##########.",
        "..##........",
        "...##.......",
        "....##......",
        "............",
        "............",
    ],
    [
        "............",
        "............",
        "............",
        "............",
        "....####....",
        "...######...",
        "..########..",
        ".##########.",
        "############",
        "#.#.#.#.#.#.",
        ".#.#.#.#.#.#",
        "............",
    ],
    [
        "............",
        "....####....",
        "...#....#...",
        "...#....#...",
        "...#....#...",
        "..########..",
        "..########..",
        "..###..###..",
        "..###..###..",
        "..########..",
        "..########..",
        "............",
    ],
    [
        "............",
        "............",
        "......##....",
        ".....###....",
        "....####....",
        "...#####....",
        "...#####....",
        "....####....",
        ".....###....",
        "......##....",
        "............",
        "............",
    ],
    [
        "............",
        "............",
        "....##......",
        "....###.....",
        "....####....",
        "....#####...",
        "....#####...",
        "....####....",
        "....###.....",
        "....##......",
        "............",
        "............",
    ],
];

#[derive(Resource)]
pub struct Art {
    icons: Vec<Handle<Image>>,
    /// By material id (0 = air, unused).
    swatches: Vec<Handle<Image>>,
    shells: Vec<Handle<Image>>,
    /// Small pictures of the tanks, in their order.
    tanks: Vec<Handle<Image>>,
    /// Larger ones for the levels: seen from the front, and from the side.
    cuts: Vec<[Handle<Image>; 2]>,
    /// The layer recipes cut through, in their order.
    recipes: Vec<Handle<Image>>,
    /// Parts of the body diagram: size, then condition.
    patches: Vec<[Handle<Image>; 4]>,
    /// The tank in the firing panel (see `guncard`).
    pub gun_card: Handle<Image>,
    /// Palette generation and data the pictures were made for.
    made_for: Option<(u64, GameData)>,
    /// The player's tanks as drawn in the cinematic shot, standing still: on the campaign map,
    /// the shop and the win screen that opens a gun.
    players: Vec<PlayerArt>,
    /// The campaign map's picture and its fog (see `road::paint`), and what they were made for.
    pub road: Handle<Image>,
    pub fog: Handle<Image>,
    pub road_for: Option<String>,
    /// The soft dark fade behind the main menu, in whole steps from left to right.
    pub fade: Handle<Image>,
}

/// A player's tank, from player_tanks.ron.
pub struct PlayerArt {
    pub id: String,
    /// Its size in sprite pixels, and the row it stands on.
    pub size: Vec2,
    pub ground: f32,
    pub idle: Handle<Image>,
    /// Grey and dark, for a gun that is still locked.
    pub grey: Handle<Image>,
}

impl Art {
    pub fn icon(&self, i: Icon) -> Handle<Image> {
        self.icons[i as usize].clone()
    }
    pub fn swatch(&self, m: MatId) -> Handle<Image> {
        self.swatches.get(m as usize).cloned().unwrap_or_default()
    }
    pub fn shell(&self, i: usize) -> Handle<Image> {
        self.shells.get(i).cloned().unwrap_or_default()
    }
    pub fn tank(&self, i: usize) -> Handle<Image> {
        self.tanks.get(i).cloned().unwrap_or_default()
    }
    /// The large picture of a tank.
    pub fn cut(&self, i: usize, facing: Facing) -> Handle<Image> {
        let of = self
            .cuts
            .get(i)
            .map(|c| &c[(facing == Facing::Side) as usize]);
        of.cloned().unwrap_or_default()
    }
    /// The player's tank with this id (`PlayerTank::id`), if it has a picture.
    pub fn player(&self, id: &str) -> Option<&PlayerArt> {
        self.players.iter().find(|p| p.id == id)
    }
    pub fn recipe(&self, i: usize) -> Handle<Image> {
        self.recipes.get(i).cloned().unwrap_or_default()
    }
    /// A part of the body diagram, of one of the sizes in `PATCHES`.
    pub fn patch(&self, size: (usize, usize), c: Condition) -> Handle<Image> {
        let of_size = PATCHES.iter().position(|&s| s == size);
        let all = of_size.and_then(|i| self.patches.get(i));
        all.map(|p| p[c as usize].clone()).unwrap_or_default()
    }
}

pub fn image(w: usize, h: usize, rgba: Vec<u8>) -> Image {
    let mut img = Image::new(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    img
}

fn srgb8(c: [f32; 3]) -> [u8; 4] {
    let f = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    [f(c[0]), f(c[1]), f(c[2]), 255]
}

/// Side of a swatch, in cells.
const SWATCH: usize = 14;

fn swatch(c: &MatCols) -> Image {
    let mut px = Vec::new();
    for j in 0..SWATCH {
        for i in 0..SWATCH {
            let mut v = texture(c, i, j);
            // Lit from the upper left, like a plate's edges.
            if i == 0 || j == 0 {
                v = mix(v, c.light, 0.6);
            } else if i == SWATCH - 1 || j == SWATCH - 1 {
                v = mix(v, c.dark, 0.7);
            }
            px.extend(srgb8(v));
        }
    }
    image(SWATCH, SWATCH, px)
}

/// What each place of a shell's picture shows (see `shell`).
#[derive(Clone, Copy, Debug, PartialEq)]
enum RoundPx {
    Air,
    /// A cell of this material, inside.
    Inside(MatId),
    /// On the painted outside: this paint (linear).
    Paint([f32; 3]),
    /// The tracer's compound in its cavity.
    Tracer,
}

/// A shell's layout cut along its axis, as the Rounds board draws it everywhere: the materials
/// inside, the paint on the outside to the depth of one cell at Standard (the driving band bare),
/// the tracer's compound in its cavity.
fn round_px(s: &ShellDef, data: &GameData) -> (usize, usize, Vec<RoundPx>) {
    let grid: Vec<Vec<char>> = s.layout.iter().map(|r| r.chars().collect()).collect();
    let (rows, cols) = (grid.len(), grid[0].len());
    let mat = |i: usize, j: usize| {
        s.legend_for(grid[j][i])
            .and_then(|e| data.material_id(&e.material))
    };
    let step = s.length_mm / cols as f64;
    let (a_of, r_of) = (
        |i: usize| (i as f64 + 0.5) * step,
        |j: usize| ((j as f64 + 0.5) / rows as f64 - 0.5) * s.caliber_mm,
    );
    // (The tracer's cavity opens at the base, but is the round's, not the air outside.)
    let cavity =
        |i: usize, j: usize| mat(i, j).is_none() && crate::render::in_tracer(s, a_of(i), r_of(j));
    let mat = |i: usize, j: usize| match cavity(i, j) {
        true => Some(MatId::MAX),
        false => mat(i, j),
    };
    // The air outside (from the edges in) and each solid place's distance from it, in steps.
    let mut dist = vec![usize::MAX; cols * rows];
    let mut todo = std::collections::VecDeque::new();
    for j in 0..rows {
        for i in 0..cols {
            let edge = i == 0 || j == 0 || i == cols - 1 || j == rows - 1;
            if edge && mat(i, j).is_none() {
                dist[j * cols + i] = 0;
                todo.push_back((i, j));
            }
        }
    }
    while let Some((i, j)) = todo.pop_front() {
        let d = dist[j * cols + i];
        let near =
            [(1, 0), (-1, 0), (0, 1), (0, -1)].map(|(di, dj)| (i as isize + di, j as isize + dj));
        for (x, y) in near {
            if x < 0 || y < 0 || x as usize >= cols || y as usize >= rows {
                continue;
            }
            let (x, y) = (x as usize, y as usize);
            let k = y * cols + x;
            // (Air spreads only through air; solid places count their steps in from it.)
            let solid = mat(x, y).is_some();
            let next = if solid {
                d + 1
            } else if mat(i, j).is_none() {
                0
            } else {
                continue;
            };
            if next < dist[k] {
                dist[k] = next;
                todo.push_back((x, y));
            }
        }
    }
    let depth = ((crate::render::PAINT_MM / step).round() as usize).max(1);
    let bare = s.profile.as_ref().and_then(|p| p.band).map(|b| b.ch);
    let mut px = Vec::with_capacity(cols * rows);
    for (j, row) in grid.iter().enumerate() {
        for (i, &ch) in row.iter().enumerate() {
            let k = j * cols + i;
            px.push(match mat(i, j) {
                _ if cavity(i, j) => RoundPx::Tracer,
                Some(m) => {
                    let a = a_of(i);
                    let skin = dist[k] <= depth && Some(ch) != bare;
                    match skin.then(|| crate::render::paint_at(s, a)).flatten() {
                        Some(p) => RoundPx::Paint(p),
                        None => RoundPx::Inside(m),
                    }
                }
                None => RoundPx::Air,
            });
        }
    }
    (cols, rows, px)
}

/// The shell's picture (shop, picker, gun cards): its layout as `round_px` reads it, in the
/// colours it has on the range.
fn shell(s: &ShellDef, data: &GameData, mats: &[MatCols]) -> Image {
    let (cols, rows, all) = round_px(s, data);
    let px = all.iter().enumerate().flat_map(|(k, p)| match *p {
        RoundPx::Air => [0; 4],
        RoundPx::Inside(m) => srgb8(texture(&mats[m as usize], k % cols, k / cols)),
        RoundPx::Paint(c) => srgb8(c),
        RoundPx::Tracer => srgb8(crate::render::tracer_compound()),
    });
    image(cols, rows, px.collect())
}

/// Is it the same data, but for the tank on the editor's board? (That one has no picture, and
/// changes all the time.)
fn looks_the_same(a: &GameData, b: &GameData) -> bool {
    let tanks = |d: &GameData| {
        let on_board = |t: &TankDef| t.id == crate::editor::ON_BOARD;
        d.tanks.iter().take_while(|t| !on_board(t)).count()
    };
    let (na, nb) = (tanks(a), tanks(b));
    a.materials == b.materials
        && a.shells == b.shells
        && a.crew == b.crew
        && a.recipes == b.recipes
        && a.tanks[..na] == b.tanks[..nb]
}

/// A recipe cut through, the outside at the left. Gaps stay empty.
fn recipe(r: &Recipe, data: &GameData, mats: &[MatCols]) -> Image {
    let mut px = Vec::new();
    let side = 2 * SWATCH;
    let layer = |i: usize| {
        let at = (i as f64 + 0.5) / side as f64 * r.total_mm();
        let mut reached = 0.0;
        r.layers.iter().find(|l| {
            reached += l.mm;
            at < reached
        })
    };
    for j in 0..side {
        for i in 0..side {
            let id = layer(i).and_then(|l| data.material_id(l.material.as_ref()?));
            px.extend(id.map_or([0; 4], |m| srgb8(texture(&mats[m as usize], i, j))));
        }
    }
    image(side, side, px)
}

/// Size of a tank's picture in its slot, pixels.
pub const TANK_PICTURE: (usize, usize) = (58, 34);
/// Of the large one in the levels.
pub const CUT_PICTURE: (usize, usize) = (116, 68);

/// A tank cut open, small: armor in its material's colour, modules darker.
fn tank(t: &Section, data: &GameData, mats: &[MatCols], (w, h): (usize, usize)) -> Image {
    let (lo, hi) = t.bounds().unwrap_or_default();
    let size = hi - lo;
    let mm = (size.x / (w - 2) as f64)
        .max(size.y / (h - 2) as f64)
        .max(1.0);
    let room = V2::new(w as f64 * mm, h as f64 * mm) - size;
    // (In the middle, standing at the bottom.)
    let by = V2::new(0.5 * room.x, mm) - lo;
    let solids = t.solids(data);
    let mut g = Grid::new(w, h, mm as f32);
    g.rasterize(&raster(&solids, by, |i| i as u16 + 1));
    let mut px = Vec::new();
    for j in (0..h).rev() {
        for i in 0..w {
            let k = g.idx(i, j);
            let Some(m) = Some(g.mat[k] as usize).filter(|&m| m > 0) else {
                px.extend([0; 4]);
                continue;
            };
            let armor = matches!(
                solids.get((g.owner[k] as usize).wrapping_sub(1)),
                Some(s) if matches!(s.from, Origin::Armor(_))
            );
            let c = if armor { mats[m].light } else { mats[m].dark };
            let [r, g_, b, _] = srgb8(c);
            // (Thin plates do not fill a pixel, but they are what the tank looks like.)
            let alpha = if armor {
                g.cover[k].sqrt().max(0.5)
            } else {
                0.8
            };
            px.extend([r, g_, b, (alpha * 255.0) as u8]);
        }
    }
    image(w, h, px)
}

const CONDITIONS: [Condition; 4] = [
    Condition::Fine,
    Condition::Wounded,
    Condition::Broken,
    Condition::Severed,
];

/// A part of the body diagram: whole in plain light grey, wounded hatched, broken dark and
/// cracked, severed only an outline.
fn patch((w, h): (usize, usize), condition: Condition, cols: &UiCols) -> Image {
    let (fill, marks, edge) = match condition {
        Condition::Fine => (Some(cols.fine), cols.fine, cols.outline),
        Condition::Wounded => (Some(cols.wounded), cols.hatching, cols.outline),
        Condition::Broken => (Some(cols.broken), cols.cracks, cols.outline),
        Condition::Severed => (None, cols.severed, cols.severed),
    };
    let mut marked = vec![false; w * h];
    match condition {
        Condition::Wounded => {
            for (q, m) in marked.iter_mut().enumerate() {
                *m = (q % w + q / w) % 4 == 0;
            }
        }
        Condition::Broken => {
            // One crack winds down from the top, and others leave it to both sides.
            const TURNS: [i32; 9] = [0, 1, 1, 0, -1, 1, -1, -1, 0];
            let mut x = w as i32 / 2;
            for y in 1..h - 1 {
                x = (x + TURNS[y % TURNS.len()]).clamp(1, w as i32 - 2);
                marked[y * w + x as usize] = true;
                if y % 7 == 3 {
                    let way = if y % 2 == 0 { 1 } else { -1 };
                    let (mut bx, mut by) = (x + way, y + 1);
                    while (1..w as i32 - 1).contains(&bx) && by < h - 1 {
                        marked[by * w + bx as usize] = true;
                        bx += way;
                        by += (bx % 2 == 0) as usize;
                    }
                }
            }
        }
        Condition::Fine | Condition::Severed => {}
    }
    let byte = |v: f32| (v * 255.0).round() as u8;
    let solid = |c: Rgb| [byte(c.0), byte(c.1), byte(c.2), 255];
    let px = (0..w * h).flat_map(|q| {
        let (x, y) = (q % w, q / w);
        if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
            solid(edge)
        } else if marked[q] {
            solid(marks)
        } else {
            fill.map_or([0; 4], solid)
        }
    });
    image(w, h, px.collect())
}

/// Dark on the left, clear by the right, in sixteen steps.
fn fade() -> Image {
    const STEPS: usize = 16;
    let px = (0..STEPS).flat_map(|i| {
        let left = 1.0 - i as f32 / (STEPS - 1) as f32;
        [10, 11, 12, (0.82 * left * left * 255.0).round() as u8]
    });
    image(STEPS, 1, px.collect())
}

/// The player's tanks, standing still, and their grey copies.
fn players(images: &mut Assets<Image>) -> Vec<PlayerArt> {
    let all = crate::cinematic::PlayerTank::embedded();
    let one = |t: &crate::cinematic::PlayerTank| {
        let px = t.pixels(0).ok()?;
        let (w, h) = t.size;
        let grey = px.iter().flat_map(|&[r, g, b, a]| {
            let y = (0.3 * r as f32 + 0.59 * g as f32 + 0.11 * b as f32) * 0.5;
            let y = y.round() as u8;
            [y, y, y, a]
        });
        let grey = grey.collect();
        Some(PlayerArt {
            id: t.id.clone(),
            size: Vec2::new(w as f32, h as f32),
            ground: t.ground as f32,
            idle: images.add(image(w, h, px.concat())),
            grey: images.add(image(w, h, grey)),
        })
    };
    all.iter().filter_map(one).collect()
}

pub fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let icons = ICONS
        .iter()
        .map(|rows| {
            let dots = rows.iter().flat_map(|r| r.bytes());
            let px = dots.flat_map(|b| [255, 255, 255, if b == b'#' { 255 } else { 0 }]);
            images.add(image(12, 12, px.collect()))
        })
        .collect();
    commands.insert_resource(Art {
        icons,
        swatches: Vec::new(),
        shells: Vec::new(),
        tanks: Vec::new(),
        cuts: Vec::new(),
        recipes: Vec::new(),
        patches: Vec::new(),
        gun_card: images.add(image(1, 1, vec![0; 4])),
        made_for: None,
        players: players(&mut images),
        road: images.add(image(1, 1, vec![0; 4])),
        fog: images.add(image(1, 1, vec![0; 4])),
        road_for: None,
        fade: images.add(fade()),
    });
}

/// Draw swatches and shells again when the palette or the data changes. True if so.
pub fn refresh(art: &mut Art, images: &mut Assets<Image>, pal: &Palettes, data: &GameData) -> bool {
    let same = |(g, d): &(u64, GameData)| *g == pal.generation && looks_the_same(d, data);
    if art.made_for.as_ref().is_some_and(same) {
        return false;
    }
    let mats = pal.mat_cols(data);
    art.swatches = mats.iter().map(|c| images.add(swatch(c))).collect();
    art.shells = data
        .shells
        .iter()
        .map(|s| images.add(shell(s, data, &mats)))
        .collect();
    let recipes = data.recipes.iter();
    art.recipes = recipes
        .map(|r| images.add(recipe(r, data, &mats)))
        .collect();
    let tanks = data.tanks.iter();
    art.tanks = tanks
        .clone()
        .map(|t| images.add(tank(&t.front, data, &mats, TANK_PICTURE)))
        .collect();
    let large = |s: &Section| tank(s, data, &mats, CUT_PICTURE);
    art.cuts = tanks
        .map(|t| [&t.front, &t.side].map(|s| images.add(large(s))))
        .collect();
    let cols = &pal.file.ui;
    art.patches = PATCHES
        .iter()
        .map(|&size| CONDITIONS.map(|c| images.add(patch(size, c, cols))))
        .collect();
    art.made_for = Some((pal.generation, data.clone()));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each pixel of a shell's picture is the material its layout has there.
    #[test]
    fn shell_pictures_are_sections_of_the_layout() {
        let (pal, data) = (Palettes::embedded(), GameData::embedded());
        let mats = pal.mat_cols(&data);
        for s in &data.shells {
            let img = shell(s, &data, &mats);
            let px = img.data.as_ref().unwrap();
            let (cols, _, places) = round_px(s, &data);
            assert_eq!(px.len(), cols * s.layout.len() * 4);
            let mut painted = 0;
            for (j, row) in s.layout.iter().enumerate() {
                for (i, ch) in row.chars().enumerate() {
                    let at = (j * cols + i) * 4;
                    let Some(e) = s.legend_for(ch) else {
                        if places[j * cols + i] == RoundPx::Tracer {
                            assert_eq!(px[at + 3], 255, "{}'s tracer at {i}, {j}", s.id);
                        } else {
                            assert_eq!(px[at + 3], 0, "{} is solid at {i}, {j}", s.id);
                        }
                        continue;
                    };
                    let m = data.material_id(&e.material).unwrap();
                    let want = match places[j * cols + i] {
                        RoundPx::Paint(c) => {
                            painted += 1;
                            srgb8(c)
                        }
                        RoundPx::Inside(n) => {
                            assert_eq!(n, m);
                            srgb8(texture(&mats[m as usize], i, j))
                        }
                        other => panic!("{} at {i}, {j}: {other:?}", s.id),
                    };
                    assert_eq!(px[at..at + 4], want, "{} at {i}, {j}", s.id);
                }
            }
            // (Painted rounds show their paint, and only on the outside: the middle row is inside.)
            assert_eq!(painted > 0, !s.paint.is_empty(), "{}", s.id);
            let mid = s.layout.len() / 2 * cols;
            let middle = &places[mid + cols / 3..mid + 2 * cols / 3];
            assert!(
                middle.iter().all(|p| !matches!(p, RoundPx::Paint(_))),
                "{}",
                s.id
            );
        }
    }

    /// A round with a tracer shows its compound in the cavity in its base, and nowhere else.
    #[test]
    fn the_tracer_shows_in_the_base() {
        let data = GameData::embedded();
        let s = data.shell("ap").unwrap();
        let (cols, rows, places) = round_px(s, &data);
        let tracer: Vec<usize> = (0..places.len())
            .filter(|&k| places[k] == RoundPx::Tracer)
            .collect();
        assert!(!tracer.is_empty());
        assert!(tracer.iter().all(|&k| k % cols < cols / 6), "near the base");
        let mid = |k: usize| (k / cols) as f32 - rows as f32 * 0.5;
        assert!(
            tracer.iter().all(|&k| mid(k).abs() < rows as f32 * 0.2),
            "on the axis"
        );
    }

    /// The conditions are told apart by brightness and pattern alone: nothing is coloured.
    #[test]
    fn the_body_diagram_is_grey() {
        let cols = Palettes::embedded().file.ui.clone();
        for (i, &size) in PATCHES.iter().enumerate() {
            let inside = |c: Condition| {
                let img = patch(size, c, &cols);
                let px: Vec<[u8; 4]> = (img.data.unwrap().chunks(4))
                    .map(|p| p.try_into().unwrap())
                    .collect();
                assert_eq!(px.len(), size.0 * size.1);
                assert!(px.iter().all(|p| p[0] == p[1] && p[1] == p[2]), "{c:?}");
                let (w, h) = size;
                let at =
                    move |q: &usize| (1..w - 1).contains(&(q % w)) && (1..h - 1).contains(&(q / w));
                (0..w * h).filter(at).map(|q| px[q]).collect::<Vec<_>>()
            };
            let mean =
                |px: &[[u8; 4]]| px.iter().map(|p| p[0] as f32).sum::<f32>() / px.len() as f32;
            let marks = |px: &[[u8; 4]]| {
                let top = px.iter().map(|p| p[0]).max();
                px.iter().filter(|p| Some(p[0]) != top).count() as f32 / px.len() as f32
            };
            let (fine, wounded) = (inside(Condition::Fine), inside(Condition::Wounded));
            let broken = inside(Condition::Broken);
            assert_eq!(marks(&fine), 0.0);
            assert!((0.1..0.5).contains(&marks(&wounded)), "part {i}");
            assert!((0.05..0.5).contains(&marks(&broken)), "part {i}");
            assert!(mean(&fine) > mean(&wounded) + 40.0);
            assert!(mean(&wounded) > mean(&broken) + 40.0);
            assert!(inside(Condition::Severed).iter().all(|p| p[3] == 0));
        }
    }

    #[test]
    fn icons_are_twelve_by_twelve() {
        assert_eq!(Icon::Right as usize + 1, ICONS.len());
        for (i, rows) in ICONS.iter().enumerate() {
            assert!(rows.iter().all(|r| r.len() == 12), "icon {i}");
            assert!(rows.iter().any(|r| r.contains('#')), "icon {i}");
        }
    }
}
