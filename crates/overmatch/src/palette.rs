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
            if let Some(c) = p.materials.iter().find(|c| c.material == m.known_as()) {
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
    Ok(file)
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
        for pal in &p.file.palettes {
            for m in &data.materials {
                assert!(
                    pal.materials.iter().any(|c| c.material == m.known_as()),
                    "palette {} has no colour for {}",
                    pal.id,
                    m.id
                );
            }
        }
        for m in &data.materials {
            let textures = &p.file.textures;
            assert!(
                textures.iter().any(|t| t.material == m.known_as()),
                "{}",
                m.id
            );
        }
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
        let colour = |id: &str| {
            let mut all = p.cur().materials.iter();
            all.find(|m| m.material == id).unwrap().base
        };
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

    #[test]
    fn the_default_palette_is_muted() {
        let p = Palettes::embedded();
        for m in &p.cur().materials {
            let Rgb(r, g, b) = m.base;
            let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
            assert!(hi - lo <= 0.2, "{} is too colourful", m.material);
        }
    }
}
