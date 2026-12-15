//! Pictures for the UI, made at run time: icons from pixel drawings, material swatches with
//! the same texture as the plates, and shells from their cell layouts.

use crate::palette::{MatCols, Palettes};
use crate::render::{mix, texture};
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use overmatch_core::{GameData, MatId, ShellDef};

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
}

/// In the order of `Icon`.
const ICONS: [[&str; 12]; 19] = [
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
];

#[derive(Resource)]
pub struct Art {
    icons: Vec<Handle<Image>>,
    /// By material id (0 = air, unused).
    swatches: Vec<Handle<Image>>,
    shells: Vec<Handle<Image>>,
    /// Palette generation and data the pictures were made for.
    made_for: Option<(u64, GameData)>,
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
}

fn image(w: usize, h: usize, rgba: Vec<u8>) -> Image {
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

/// The shell cut open along its axis: its cell layout, in the colours it has on the range.
/// Hollow parts stay empty.
fn shell(s: &ShellDef, data: &GameData, mats: &[MatCols]) -> Image {
    let rows = s.layout.len();
    let cols = s.layout[0].chars().count();
    let mut px = Vec::new();
    for (j, row) in s.layout.iter().enumerate() {
        for (i, ch) in row.chars().enumerate() {
            let mat = s.legend_for(ch).and_then(|e| data.material_id(&e.material));
            px.extend(mat.map_or([0; 4], |m| srgb8(texture(&mats[m as usize], i, j))));
        }
    }
    image(cols, rows, px)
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
        made_for: None,
    });
}

/// Draw swatches and shells again when the palette or the data changes. True if so.
pub fn refresh(art: &mut Art, images: &mut Assets<Image>, pal: &Palettes, data: &GameData) -> bool {
    let same = |(g, d): &(u64, GameData)| *g == pal.generation && d == data;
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
            let cols = s.layout[0].len();
            assert_eq!(px.len(), cols * s.layout.len() * 4);
            for (j, row) in s.layout.iter().enumerate() {
                for (i, ch) in row.chars().enumerate() {
                    let at = (j * cols + i) * 4;
                    let Some(e) = s.legend_for(ch) else {
                        assert_eq!(px[at + 3], 0, "{} is solid at {i}, {j}", s.id);
                        continue;
                    };
                    let m = data.material_id(&e.material).unwrap();
                    let want = srgb8(texture(&mats[m as usize], i, j));
                    assert_eq!(px[at..at + 4], want, "{} at {i}, {j}", s.id);
                }
            }
        }
    }

    #[test]
    fn icons_are_twelve_by_twelve() {
        assert_eq!(Icon::Replay as usize + 1, ICONS.len());
        for (i, rows) in ICONS.iter().enumerate() {
            assert!(rows.iter().all(|r| r.len() == 12), "icon {i}");
            assert!(rows.iter().any(|r| r.contains('#')), "icon {i}");
        }
    }
}
