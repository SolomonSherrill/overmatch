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
    pub noise: f32,
    #[serde(default)]
    pub dark: Option<Rgb>,
    #[serde(default)]
    pub light: Option<Rgb>,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PaletteDef {
    pub id: String,
    pub name: String,
    pub background: Rgb,
    pub grid_line: Rgb,
    pub ground: Rgb,
    pub clear: Rgb,
    pub text: Rgb,
    pub text_dim: Rgb,
    pub accent: Rgb,
    pub trajectory: Rgb,
    pub materials: Vec<MatColor>,
}

/// Linear colours of one material for the painter.
#[derive(Clone, Copy, Debug)]
pub struct MatCols {
    pub base: [f32; 3],
    pub dark: [f32; 3],
    pub light: [f32; 3],
    pub noise: f32,
}

#[derive(Resource)]
pub struct Palettes {
    pub list: Vec<PaletteDef>,
    pub current: usize,
    /// Bumped on any change (cycle or reload): the canvas repaints in full.
    pub generation: u64,
}

pub const EMBEDDED: &str = include_str!("../../../assets/data/palettes.ron");

impl Palettes {
    pub fn embedded() -> Self {
        Palettes {
            list: parse(EMBEDDED).expect("embedded palettes.ron must parse"),
            current: 0,
            generation: 0,
        }
    }

    pub fn cur(&self) -> &PaletteDef {
        &self.list[self.current.min(self.list.len() - 1)]
    }

    pub fn cycle(&mut self, back: bool) {
        let n = self.list.len();
        self.current = if back {
            (self.current + n - 1) % n
        } else {
            (self.current + 1) % n
        };
        self.generation += 1;
    }

    /// Replace the list (hot reload), keeping the current palette by id.
    pub fn replace(&mut self, list: Vec<PaletteDef>) {
        let id = self.cur().id.clone();
        self.current = list.iter().position(|p| p.id == id).unwrap_or(0);
        self.list = list;
        self.generation += 1;
    }

    /// Colours per material id (index 0 = air, unused). Materials the palette does not
    /// list are drawn neutral grey.
    pub fn mat_cols(&self, data: &GameData) -> Vec<MatCols> {
        let p = self.cur();
        let mut out = vec![neutral(); data.materials.len() + 1];
        for (i, m) in data.materials.iter().enumerate() {
            if let Some(c) = p.materials.iter().find(|c| c.material == m.id) {
                out[i + 1] = cols(c);
            }
        }
        let _ = AIR;
        out
    }
}

pub fn parse(text: &str) -> Result<Vec<PaletteDef>, String> {
    let list: Vec<PaletteDef> = ron::from_str(text).map_err(|e| e.to_string())?;
    if list.is_empty() {
        return Err("no palettes".into());
    }
    Ok(list)
}

fn neutral() -> MatCols {
    cols(&MatColor {
        material: String::new(),
        base: Rgb(0.4, 0.4, 0.4),
        noise: 0.05,
        dark: None,
        light: None,
    })
}

fn cols(c: &MatColor) -> MatCols {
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
        noise: c.noise,
    }
}

#[derive(Component)]
pub struct Ground;

/// Text roles that follow the palette.
#[derive(Component, Clone, Copy)]
pub enum TextRole {
    Main,
    Dim,
    Accent,
}

/// Push palette changes to the clear colour, ground and UI text.
pub fn apply(
    pal: Res<Palettes>,
    mut seen: Local<Option<u64>>,
    mut cams: Query<&mut Camera>,
    mut ground: Query<&mut Sprite, With<Ground>>,
    mut texts: Query<(&mut TextColor, &TextRole)>,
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
    for (mut tc, role) in &mut texts {
        tc.0 = match role {
            TextRole::Main => p.text.color(),
            TextRole::Dim => p.text_dim.color(),
            TextRole::Accent => p.accent.color(),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_palettes_cover_every_material() {
        let p = Palettes::embedded();
        let data = GameData::embedded();
        assert!(p.list.len() >= 3);
        for pal in &p.list {
            for m in &data.materials {
                assert!(
                    pal.materials.iter().any(|c| c.material == m.id),
                    "palette {} has no colour for {}",
                    pal.id,
                    m.id
                );
            }
        }
    }
}
