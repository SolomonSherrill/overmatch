//! Display palettes: background, UI and per-material colours, loaded from
//! assets/data/palettes.ron (embedded at build time, hot-reloaded on native builds).
//! Purely visual: nothing here reaches the simulation.

use bevy::prelude::*;
use overmatch_core::{AIR, GameData};
use serde::Deserialize;

/// sRGB colour, components 0..1.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct Rgb(pub f32, pub f32, pub f32);

impl Rgb {
    pub fn color(self) -> Color {
        Color::srgb(self.0, self.1, self.2)
    }
    /// Linear components (the canvas works in linear HDR).
    pub fn lin(self) -> [f32; 3] {
        let f = |v: f32| v.max(0.0).powf(2.2);
        [f(self.0), f(self.1), f(self.2)]
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct MatColor {
    pub material: String,
    pub base: Rgb,
    #[serde(default)]
    pub dark: Option<Rgb>,
    #[serde(default)]
    pub light: Option<Rgb>,
}

/// How a material's cells differ from each other.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum Pattern {
    /// Fine specks.
    Grain,
    /// Streaks along the plate.
    Rolled,
    /// Blotches with a few pits.
    Cast,
    /// Offset tiles with dark seams.
    Tiles,
    /// Threads over and under each other.
    Weave,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Texture {
    pub material: String,
    pub pattern: Pattern,
    pub amount: f32,
}

/// One mark of a tile: where `(a x + b y) mod every == at` (x, y in display blocks, y down), this
/// colour; with `top`, only along a part's top edge.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct TileMark {
    pub a: i16,
    pub b: i16,
    pub every: u16,
    #[serde(default)]
    pub at: u16,
    pub colour: String,
    #[serde(default)]
    pub top: bool,
}

/// How a material looks in the Normal view (the MaterialTiles board): its colour and marks, and
/// whether it is drawn as cut armor.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Tile {
    pub material: String,
    pub base: String,
    #[serde(default)]
    pub marks: Vec<TileMark>,
    #[serde(default)]
    pub cut: bool,
    /// The paint on the outside of a stowed round's projectile made of it (Rounds board), if any.
    #[serde(default)]
    pub stowed: Option<String>,
}

/// sRGB "#RRGGBB" as components 0..1.
pub fn hex(s: &str) -> Result<Rgb, String> {
    let s = s
        .strip_prefix('#')
        .filter(|s| s.len() == 6)
        .ok_or(format!("{s}: not #RRGGBB"))?;
    let c = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).map(|v| v as f32 / 255.0);
    let bad = |_| format!("#{s}: not #RRGGBB");
    Ok(Rgb(
        c(0).map_err(bad)?,
        c(2).map_err(bad)?,
        c(4).map_err(bad)?,
    ))
}

/// Steps of the data views, low to high.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Ramps {
    pub compression: Vec<Rgb>,
    pub tension: Vec<Rgb>,
    pub temperature: Vec<Rgb>,
    pub armor: Vec<Rgb>,
    pub other: Rgb,
    pub damage: Vec<Rgb>,
    pub gone: Rgb,
}

impl Ramps {
    /// The colours a data view paints with (none for the Normal view).
    pub fn of(&self, view: crate::state::View) -> Vec<Rgb> {
        use crate::state::View as V;
        match view {
            V::Normal => Vec::new(),
            V::Stress => [&self.compression[..], &self.tension[..]].concat(),
            V::Temperature => self.temperature.clone(),
            V::Armor => [&self.armor[..], &[self.other]].concat(),
            V::Damage => [&self.damage[..], &[self.gone]].concat(),
        }
    }
}

/// Marks of the Damage view.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Marks {
    pub whole: Rgb,
    pub hurt: Rgb,
    pub out: Rgb,
    pub track: Rgb,
}

/// Lines over the range.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct SceneCols {
    /// The range post at the edge marker: the post, its sign's face, and the frame and figures.
    pub post: Rgb,
    pub sign: Rgb,
    pub sign_ink: Rgb,
    pub tank: Rgb,
    pub tank_wheel: Rgb,
    pub flight: Rgb,
    pub hover: Rgb,
    pub spall: Rgb,
    /// The bright outer edge of cut armor where it meets the air outside.
    pub cut_edge: Rgb,
    pub warning: Rgb,
    pub label: Rgb,
    pub debug_normal: Rgb,
    pub debug_velocity: Rgb,
    pub debug_box: Rgb,
}

/// The crew dummies: a plain shape and the edges of wounds without blood; blood and bare bone;
/// and the true colours of the organs. (The greys of what they are made of are materials.)
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct CrewCols {
    pub body: Rgb,
    pub dark: Rgb,
    pub blood: Rgb,
    pub blood_dark: Rgb,
    pub bone: Rgb,
    pub brain: Rgb,
    pub spine: Rgb,
    pub heart: Rgb,
    pub lungs: Rgb,
    pub artery: Rgb,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct UiCols {
    pub panel: Rgb,
    pub button: Rgb,
    pub slot: Rgb,
    pub line: Rgb,
    pub outline: Rgb,
    pub bevel_light: Rgb,
    pub bevel_dark: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    pub brass: Rgb,
    pub brass_text: Rgb,
    pub white: Rgb,
    pub fire: Rgb,
    pub danger: Rgb,
    pub miss: Rgb,
    /// The aim marker's ring where the shot lands.
    pub sight: Rgb,
    pub miss_tag: Rgb,
    pub miss_line: Rgb,
    /// Body diagram, by condition (see `art::patch`).
    pub fine: Rgb,
    pub wounded: Rgb,
    pub hatching: Rgb,
    pub broken: Rgb,
    pub cracks: Rgb,
    pub severed: Rgb,
}

/// palettes.ron.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Colours {
    pub default: String,
    pub textures: Vec<Texture>,
    #[serde(default)]
    pub tiles: Vec<Tile>,
    pub ramps: Ramps,
    pub marks: Marks,
    pub scene: SceneCols,
    pub crew: CrewCols,
    pub ui: UiCols,
    pub palettes: Vec<PaletteDef>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PaletteDef {
    pub id: String,
    pub name: String,
    pub background: Rgb,
    pub grid_line: Rgb,
    pub ground: Rgb,
    pub clear: Rgb,
    pub materials: Vec<MatColor>,
}

/// Linear colours of one material for the painter.
#[derive(Clone, Copy, Debug)]
pub struct MatCols {
    pub base: [f32; 3],
    pub dark: [f32; 3],
    pub light: [f32; 3],
    pub pattern: Pattern,
    pub amount: f32,
    /// Its tile, if it has one (all but tissue).
    pub tile: Option<TileCols>,
}

/// The most marks a tile has.
pub const MAX_MARKS: usize = 4;
/// How a part is shaded, as on the CutawaySpec board (sRGB mixes): the block under its top edge
/// toward white, the one over its bottom edge toward black, and its outline (a darker shade of
/// its own colour) further toward black.
pub const TILE_LIT: f32 = 0.16;
pub const TILE_SHADED: f32 = 0.18;
pub const TILE_OUTLINE: f32 = 0.45;

/// Where in a part a cell is, for its shade: inside, in the band under its top edge, over its
/// bottom edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Band {
    Plain = 0,
    Lit = 1,
    Shaded = 2,
}

/// A tile in linear colours, ready to paint.
#[derive(Clone, Copy, Debug)]
pub struct TileCols {
    /// The base colour and then each mark's: plain, lit, shaded.
    pub cols: [[[f32; 3]; 3]; MAX_MARKS + 1],
    /// Each mark: a, b, every, at, top only.
    pub marks: [(i16, i16, u16, u16, bool); MAX_MARKS],
    pub n: u8,
    pub outline: [f32; 3],
    pub cut: bool,
    /// See `Tile::stowed`.
    pub stowed: Option<[f32; 3]>,
}

impl TileCols {
    fn new(t: &Tile) -> Result<Self, String> {
        if t.marks.len() > MAX_MARKS {
            return Err(format!("{}: more than {MAX_MARKS} marks", t.material));
        }
        let shades = |c: Rgb| {
            let to = |c: Rgb, w: f32, k: f32| {
                Rgb(
                    c.0 + (w - c.0) * k,
                    c.1 + (w - c.1) * k,
                    c.2 + (w - c.2) * k,
                )
            };
            [
                c.lin(),
                to(c, 1.0, TILE_LIT).lin(),
                to(c, 0.0, TILE_SHADED).lin(),
            ]
        };
        let base = hex(&t.base)?;
        let mut cols = [shades(base); MAX_MARKS + 1];
        let mut marks = [(0, 0, 1, 0, false); MAX_MARKS];
        for (k, m) in t.marks.iter().enumerate() {
            if m.every == 0 {
                return Err(format!("{}: a mark every 0", t.material));
            }
            cols[k + 1] = shades(hex(&m.colour)?);
            marks[k] = (m.a, m.b, m.every, m.at, m.top);
        }
        let k = 1.0 - TILE_OUTLINE;
        Ok(TileCols {
            cols,
            marks,
            n: t.marks.len() as u8,
            outline: Rgb(base.0 * k, base.1 * k, base.2 * k).lin(),
            cut: t.cut,
            stowed: t.stowed.as_deref().map(hex).transpose()?.map(|c| c.lin()),
        })
    }

    /// Which colour (0 the base, else 1 + a mark) is at display block (x, y), y down; `top`:
    /// on the part's top edge.
    #[inline]
    pub fn at(&self, x: i64, y: i64, top: bool) -> usize {
        for (k, &(a, b, every, at, only_top)) in self.marks[..self.n as usize].iter().enumerate() {
            let v = (a as i64 * x + b as i64 * y).rem_euclid(every as i64);
            if v == at as i64 && (top || !only_top) {
                return k + 1;
            }
        }
        0
    }

    /// The colour at display block (x, y), y down, in this band.
    #[inline]
    pub fn color(&self, x: i64, y: i64, band: Band, top: bool) -> [f32; 3] {
        self.cols[self.at(x, y, top)][band as usize]
    }
}

#[derive(Resource)]
pub struct Palettes {
    pub file: Colours,
    pub current: usize,
    /// Bumped on any change (cycle or reload): the canvas repaints in full.
    pub generation: u64,
}

pub const EMBEDDED: &str = include_str!("../../../assets/data/palettes.ron");

impl Palettes {
    pub fn embedded() -> Self {
        let file = parse(EMBEDDED).expect("embedded palettes.ron must parse");
        Palettes {
            current: index(&file, &file.default),
            file,
            generation: 0,
        }
    }

    /// The palette the game comes with.
    pub fn first(&self) -> usize {
        index(&self.file, &self.file.default)
    }

    pub fn cur(&self) -> &PaletteDef {
        &self.file.palettes[self.current.min(self.file.palettes.len() - 1)]
    }

    pub fn cycle(&mut self, back: bool) {
        let n = self.file.palettes.len();
        self.current = if back {
            (self.current + n - 1) % n
        } else {
            (self.current + 1) % n
        };
        self.generation += 1;
    }

    /// Replace all colours (hot reload), keeping the current palette by id.
    pub fn replace(&mut self, file: Colours) {
        self.current = index(&file, &self.cur().id);
        self.file = file;
        self.generation += 1;
    }

    /// Colours per material id (index 0 = air, unused). Materials the palette does not
    /// list are drawn neutral grey.
    pub fn mat_cols(&self, data: &GameData) -> Vec<MatCols> {
        let p = self.cur();
        let mut out = vec![neutral(); data.materials.len() + 1];
        for (i, m) in data.materials.iter().enumerate() {
            if let Some(t) = self.file.tiles.iter().find(|t| t.material == m.known_as()) {
                // (Checked when the file was read.)
                out[i + 1] = tiled(t).unwrap_or_else(|_| neutral());
            } else if let Some(c) = p.materials.iter().find(|c| c.material == m.known_as()) {
                let mut textures = self.file.textures.iter();
                let texture = textures.find(|t| t.material == m.known_as());
                out[i + 1] = cols(c, texture);
            }
        }
        let _ = AIR;
        out
    }
}

fn index(file: &Colours, id: &str) -> usize {
    file.palettes.iter().position(|p| p.id == id).unwrap_or(0)
}

pub fn parse(text: &str) -> Result<Colours, String> {
    let file: Colours = ron::from_str(text).map_err(|e| e.to_string())?;
    if file.palettes.is_empty() {
        return Err("no palettes".into());
    }
    let r = &file.ramps;
    for (name, ramp, steps) in [
        ("compression", &r.compression, 9),
        ("tension", &r.tension, 9),
        ("temperature", &r.temperature, 9),
        ("armor", &r.armor, 10),
        ("damage", &r.damage, 8),
    ] {
        if ramp.len() != steps {
            return Err(format!("the {name} ramp needs {steps} colours"));
        }
    }
    for t in &file.tiles {
        TileCols::new(t)?;
    }
    Ok(file)
}

/// A material drawn by its tile.
fn tiled(t: &Tile) -> Result<MatCols, String> {
    let base = hex(&t.base)?;
    let mut c = cols(
        &MatColor {
            material: t.material.clone(),
            base,
            dark: Some(Rgb(base.0 * 0.68, base.1 * 0.68, base.2 * 0.68)),
            light: None,
        },
        None,
    );
    c.tile = Some(TileCols::new(t)?);
    Ok(c)
}

fn neutral() -> MatCols {
    let grey = MatColor {
        material: String::new(),
        base: Rgb(0.4, 0.4, 0.4),
        dark: None,
        light: None,
    };
    cols(&grey, None)
}

fn cols(c: &MatColor, texture: Option<&Texture>) -> MatCols {
    let b = c.base;
    let dark = c.dark.unwrap_or(Rgb(b.0 * 0.68, b.1 * 0.68, b.2 * 0.68));
    let light = c.light.unwrap_or(Rgb(
        b.0 + (1.0 - b.0) * 0.17,
        b.1 + (1.0 - b.1) * 0.17,
        b.2 + (1.0 - b.2) * 0.17,
    ));
    MatCols {
        base: b.lin(),
        dark: dark.lin(),
        light: light.lin(),
        pattern: texture.map_or(Pattern::Grain, |t| t.pattern),
        amount: texture.map_or(0.3, |t| t.amount),
        tile: None,
    }
}

#[derive(Component)]
pub struct Ground;

/// Push palette changes to the clear colour and the ground.
pub fn apply(
    pal: Res<Palettes>,
    mut seen: Local<Option<u64>>,
    mut cams: Query<&mut Camera>,
    mut ground: Query<&mut Sprite, With<Ground>>,
) {
    if *seen == Some(pal.generation) {
        return;
    }
    *seen = Some(pal.generation);
    let p = pal.cur();
    for mut c in &mut cams {
        c.clear_color = ClearColorConfig::Custom(p.clear.color());
    }
    for mut s in &mut ground {
        s.color = p.ground.color();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_palettes_cover_every_material() {
        let p = Palettes::embedded();
        let data = GameData::embedded();
        assert!(p.file.palettes.len() >= 3);
        assert_eq!(p.cur().id, p.file.default);
        // Every material has a tile, or else (the crew's tissue) a colour in every palette and a
        // texture.
        for m in &data.materials {
            if p.file.tiles.iter().any(|t| t.material == m.known_as()) {
                continue;
            }
            for pal in &p.file.palettes {
                assert!(
                    pal.materials.iter().any(|c| c.material == m.known_as()),
                    "palette {} has no colour for {}",
                    pal.id,
                    m.id
                );
            }
            let textures = &p.file.textures;
            assert!(
                textures.iter().any(|t| t.material == m.known_as()),
                "{}",
                m.id
            );
        }
        // Only tissue goes without a tile.
        for m in &data.materials {
            let tiled = p.file.tiles.iter().any(|t| t.material == m.known_as());
            let tissue = m.category == overmatch_core::data::MaterialCategory::Tissue;
            assert!(tiled || tissue, "{} has no tile", m.id);
        }
    }

    /// A material's colour in the current palette: its tile's, or the palette's.
    fn base_of(p: &Palettes, id: &str) -> Rgb {
        if let Some(t) = p.file.tiles.iter().find(|t| t.material == id) {
            return hex(&t.base).unwrap();
        }
        let mut all = p.cur().materials.iter();
        all.find(|m| m.material == id).unwrap().base
    }

    /// Perceived difference between two colours (CIELAB; about 2 is just noticeable).
    fn difference(a: Rgb, b: Rgb) -> f32 {
        let lab = |c: Rgb| {
            let [r, g, b] = c.lin();
            let f = |v: f32| {
                if v > 0.008856 {
                    v.cbrt()
                } else {
                    7.787 * v + 16.0 / 116.0
                }
            };
            let x = f((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505);
            let y = f(0.2126 * r + 0.7152 * g + 0.0722 * b);
            let z = f((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089);
            [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
        };
        let (a, b) = (lab(a), lab(b));
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    /// The parts of a shell can be told apart from each other, and from the plates.
    #[test]
    fn shell_materials_are_distinct() {
        let p = Palettes::embedded();
        let data = GameData::embedded();
        let colour = |id: &str| base_of(&p, id);
        let mut parts: Vec<&str> = Vec::new();
        for e in data.shells.iter().flat_map(|s| &s.legend) {
            if !parts.contains(&&*e.material) {
                parts.push(&e.material);
            }
        }
        for (i, a) in parts.iter().enumerate() {
            for b in &parts[i + 1..] {
                let d = difference(colour(a), colour(b));
                assert!(d > 20.0, "{a} and {b} look alike: {d}");
            }
            for (_, m) in data.armor_materials() {
                let d = difference(colour(a), colour(&m.id));
                assert!(d > 8.0, "{a} and {} look alike: {d}", m.id);
            }
        }
    }

    /// Armor and the crew are muted; inside a tank, brass, fuel and filler may be warm and bright
    /// (the MaterialTiles board: rounds must be easy to spot).
    #[test]
    fn the_default_palette_is_muted() {
        let p = Palettes::embedded();
        let data = GameData::embedded();
        let armor = data.armor_materials().map(|(_, m)| m.id.clone());
        let crew = p.cur().materials.iter().map(|m| m.material.clone());
        for id in armor.chain(crew) {
            let Rgb(r, g, b) = base_of(&p, &id);
            let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
            assert!(hi - lo <= 0.2, "{id} is too colourful");
        }
    }

    /// The tiles follow the MaterialTiles board: a few of its colours and marks.
    #[test]
    fn tiles_follow_the_board() {
        let p = Palettes::embedded();
        let tile = |id: &str| p.file.tiles.iter().find(|t| t.material == id).unwrap();
        let rha = TileCols::new(tile("rha")).unwrap();
        assert!(rha.cut);
        // Hatched every third block along the diagonal.
        assert_eq!(rha.at(0, 0, false), 1);
        assert_eq!(rha.at(1, 0, false), 0);
        assert_eq!(rha.at(2, 1, false), 1);
        assert_eq!(tile("brass").base, "#C9A04A");
        assert_eq!(tile("glass").base, "#6F9AAE");
        // A battery's terminals only along its top edge.
        let bat = TileCols::new(tile("lead_acid")).unwrap();
        assert_ne!(bat.at(2, 0, true), 0);
        assert_eq!(bat.at(2, 0, false), 0);
        // The outline is the base 45 % of the way to black.
        let base = hex(&tile("rubber").base).unwrap();
        let want = Rgb(base.0 * 0.55, base.1 * 0.55, base.2 * 0.55).lin();
        let got = TileCols::new(tile("rubber")).unwrap().outline;
        assert!((0..3).all(|k| (got[k] - want[k]).abs() < 1e-6));
    }
}
