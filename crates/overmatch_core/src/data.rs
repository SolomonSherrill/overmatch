//! Material, shell and crew data, loaded from RON.
//!
//! The game loads the same RON text through Bevy's asset system; core tests and headless
//! runs use the copies embedded at compile time by [`GameData::embedded`].

use crate::crew::CrewDef;
use crate::tank::{Recipe, TankDef};
use serde::{Deserialize, Serialize};

/// Index into [`GameData::materials`] plus one. `0` is air (empty cell).
pub type MatId = u8;
pub const AIR: MatId = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MaterialCategory {
    /// Offered for plates and tanks.
    Armor,
    /// What tanks are filled with: modules, fuel, ammunition. Not offered as plates.
    Internal,
    /// Only used inside shells.
    Projectile,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaterialDef {
    pub id: String,
    pub name: String,
    pub short: String,
    /// One line for the player: what it is good and bad at.
    pub description: String,
    pub category: MaterialCategory,
    /// kg/m^3
    pub density: f32,
    pub hardness_bhn: f32,
    /// Flow / compressive strength resisting penetration, MPa.
    pub yield_mpa: f32,
    /// Tensile strength, MPa.
    pub uts_mpa: f32,
    /// Failure strain (0.15 = 15%).
    pub elongation: f32,
    /// Longitudinal wave speed, m/s.
    pub wave_speed: f32,
    /// J/(kg K)
    pub heat_capacity: f32,
    /// W/(m K)
    pub conductivity: f32,
    /// Extra stress-wave damping, 1/us.
    pub damping: f32,
    /// Melting (or decomposition) temperature, K.
    pub melt_k: f32,
    /// Heat of fusion, kJ/kg.
    pub fusion_kj_kg: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegendEntry {
    pub ch: char,
    pub material: String,
    pub penetrator: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShellDef {
    pub id: String,
    pub name: String,
    pub short: String,
    /// One line for the player: what it is good and bad at.
    pub description: String,
    pub caliber_mm: f64,
    pub length_mm: f64,
    pub mass_kg: f64,
    pub muzzle_velocity: f64,
    pub drag_cd: f64,
    pub legend: Vec<LegendEntry>,
    /// Longitudinal section: rows across the calibre, columns tail -> nose.
    pub layout: Vec<String>,
}

impl ShellDef {
    pub fn legend_for(&self, ch: char) -> Option<&LegendEntry> {
        self.legend.iter().find(|e| e.ch == ch)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct GameData {
    pub materials: Vec<MaterialDef>,
    pub shells: Vec<ShellDef>,
    pub crew: CrewDef,
    pub recipes: Vec<Recipe>,
    /// Those that come with the game, then the player's own.
    pub tanks: Vec<TankDef>,
}

/// The text of every data file.
#[derive(Clone, Copy, Debug)]
pub struct Texts<'a> {
    pub materials: &'a str,
    pub shells: &'a str,
    pub crew: &'a str,
    pub recipes: &'a str,
    /// File name and text of each tank.
    pub tanks: &'a [(&'a str, &'a str)],
}

pub const EMBEDDED_MATERIALS: &str = include_str!("../../../assets/data/materials.ron");
pub const EMBEDDED_SHELLS: &str = include_str!("../../../assets/data/shells.ron");
pub const EMBEDDED_CREW: &str = include_str!("../../../assets/data/crew.ron");
pub const EMBEDDED_RECIPES: &str = include_str!("../../../assets/data/recipes.ron");
/// The tanks that come with the game, in the order they are offered.
pub const EMBEDDED_TANKS: &[(&str, &str)] = &[
    (
        "mule.ron",
        include_str!("../../../assets/data/tanks/mule.ron"),
    ),
    (
        "hartmann.ron",
        include_str!("../../../assets/data/tanks/hartmann.ron"),
    ),
    (
        "zorin.ron",
        include_str!("../../../assets/data/tanks/zorin.ron"),
    ),
    (
        "kupol.ron",
        include_str!("../../../assets/data/tanks/kupol.ron"),
    ),
    (
        "warden.ron",
        include_str!("../../../assets/data/tanks/warden.ron"),
    ),
];

impl GameData {
    pub fn from_ron(t: Texts) -> Result<Self, String> {
        let materials: Vec<MaterialDef> =
            ron::from_str(t.materials).map_err(|e| format!("materials.ron: {e}"))?;
        let shells: Vec<ShellDef> =
            ron::from_str(t.shells).map_err(|e| format!("shells.ron: {e}"))?;
        let crew: CrewDef = ron::from_str(t.crew).map_err(|e| format!("crew.ron: {e}"))?;
        crew.validate()?;
        let recipes: Vec<Recipe> =
            ron::from_str(t.recipes).map_err(|e| format!("recipes.ron: {e}"))?;
        let mut tanks = Vec::new();
        for (file, text) in t.tanks {
            tanks.push(TankDef::from_ron(text).map_err(|e| format!("{file}: {e}"))?);
        }
        let data = GameData {
            materials,
            shells,
            crew,
            recipes,
            tanks,
        };
        data.validate()?;
        Ok(data)
    }

    /// The data files compiled into the binary.
    pub fn embedded() -> Self {
        Self::from_ron(Self::embedded_texts()).expect("embedded data must parse")
    }

    pub fn embedded_texts() -> Texts<'static> {
        Texts {
            materials: EMBEDDED_MATERIALS,
            shells: EMBEDDED_SHELLS,
            crew: EMBEDDED_CREW,
            recipes: EMBEDDED_RECIPES,
            tanks: EMBEDDED_TANKS,
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.materials.len() >= 255 {
            return Err("too many materials (max 254)".into());
        }
        for s in &self.shells {
            if s.layout.is_empty() {
                return Err(format!("shell {} has an empty layout", s.id));
            }
            let w = s.layout[0].chars().count();
            for row in &s.layout {
                if row.chars().count() != w {
                    return Err(format!("shell {}: layout rows differ in length", s.id));
                }
                for ch in row.chars() {
                    if ch != '.' && s.legend_for(ch).is_none() {
                        return Err(format!("shell {}: layout char '{ch}' not in legend", s.id));
                    }
                }
            }
            for e in &s.legend {
                if self.material_id(&e.material).is_none() {
                    return Err(format!("shell {}: unknown material {}", s.id, e.material));
                }
            }
        }
        for r in &self.recipes {
            let known = |m: &String| self.material_id(m).is_some();
            if let Some(m) = r
                .layers
                .iter()
                .filter_map(|l| l.material.as_ref())
                .find(|m| !known(m))
            {
                return Err(format!("recipe {}: unknown material {m}", r.id));
            }
            if !r.layers.iter().all(|l| l.mm > 0.0) || r.layers.iter().all(|l| l.material.is_none())
            {
                return Err(format!("recipe {}: every layer needs a thickness", r.id));
            }
        }
        for t in &self.tanks {
            if self.tanks.iter().filter(|o| o.id == t.id).count() > 1 {
                return Err(format!("tank {} is there twice", t.id));
            }
            t.validate(self)?;
        }
        Ok(())
    }

    pub fn material_id(&self, id: &str) -> Option<MatId> {
        self.materials
            .iter()
            .position(|m| m.id == id)
            .map(|i| (i + 1) as MatId)
    }

    /// Material for a non-air id.
    pub fn mat(&self, id: MatId) -> &MaterialDef {
        &self.materials[id as usize - 1]
    }

    pub fn shell(&self, id: &str) -> Option<&ShellDef> {
        self.shells.iter().find(|s| s.id == id)
    }

    pub fn recipe(&self, id: &str) -> Option<&Recipe> {
        self.recipes.iter().find(|r| r.id == id)
    }

    pub fn tank(&self, id: &str) -> Option<&TankDef> {
        self.tanks.iter().find(|t| t.id == id)
    }

    pub fn armor_materials(&self) -> impl Iterator<Item = (MatId, &MaterialDef)> {
        self.materials
            .iter()
            .enumerate()
            .filter(|(_, m)| m.category == MaterialCategory::Armor)
            .map(|(i, m)| ((i + 1) as MatId, m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn embedded_data_parses() {
        let d = GameData::embedded();
        assert!(d.material_id("rha").is_some());
        assert!(d.shell("ap").is_some());
        assert!(d.shell("apcr").is_some());
    }
}
