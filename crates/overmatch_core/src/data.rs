//! Material, shell and crew data, loaded from RON.
//!
//! The game loads the same RON text through Bevy's asset system; core tests and headless
//! runs use the copies embedded at compile time by [`GameData::embedded`].

use crate::crew::CrewDef;
use crate::modules::ModuleRules;
use crate::predict::Spread;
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
    /// What the crew dummies are made of. Not offered as plates.
    Tissue,
    /// A layer of a graded one. Made from that, never in the data.
    Grade,
    /// Ground and what is heaped up from it: soil, sand, rock, sandbags. Offered as terrain.
    Terrain,
    /// What crushed brittle material pours out as once it has room (`MaterialDef::crumbles_to`).
    /// Never offered.
    Rubble,
}

/// How loose grains behave: soil and sand. A grain with nothing under it falls; a loose one also
/// slides off a slope steeper than its angle of repose. Packed ground (as it is laid down, or
/// pressed together by a hit) only falls where it is undercut. See `terrain.rs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Granular {
    /// Steepest slope a loose heap of it keeps, degrees.
    pub repose_deg: f32,
    /// How fast it falls or slides, m/s. (One cell at a time: the speed sets how often.)
    pub fall_m_s: f32,
    /// What is left of its strength when it lies loose (fallen, spilled or thrown up), as a share
    /// of packed. A hit that presses it hard enough packs it again.
    pub loose: f32,
    /// Pressure that packs loose grains, MPa.
    pub packs_mpa: f32,
    /// How wide a gap packed ground still bridges, mm: a cell of it with nothing under it holds while
    /// it is joined, along its row, to a cell with something under it no further away than this.
    /// (Damp packed earth stands over a hole a shell has bored; dry sand runs into it.)
    #[serde(default)]
    pub span_mm: f32,
}

/// Strength against strain rate and temperature, after G. R. Johnson and W. H. Cook (1983):
///     Y = Y0 (1 + rate_c ln(rate / 1 per s)) (1 - T*^soften_m),  T* = (T - ambient)/(melt - ambient)
/// Y0 is the strength in the data (measured slowly, at room temperature). A shell's nose deforms
/// plate at about its speed over its radius, some ten thousand times a second, which makes steel a
/// little stronger; the work of cutting heats it, which makes it weaker. Given for the ductile metals,
/// which also resist a shell's nose as metals do (`SimParams::shot_k`).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    pub rate_c: f32,
    pub soften_m: f32,
}

/// One layer of a material that is not the same all through.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Grade {
    /// Of the thickness.
    pub share: f32,
    pub hardness_bhn: f32,
    pub yield_mpa: f32,
    pub uts_mpa: f32,
    pub elongation: f32,
}

/// How something burns.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Burns {
    /// Catches fire by itself at this temperature, K. (Below `melt_k`, or it never gets there.)
    pub ignition_k: f32,
    /// ...or when one fragment or shell leaves more than this in it, J. None: no blow sets it
    /// alight, however hard.
    #[serde(default)]
    pub ignition_j: Option<f32>,
    /// ...or when a fragment hotter than that brings at least this much heat with it, J.
    pub pilot_j: f32,
    pub energy_mj_kg: f32,
    /// How long one spot burns, s, and by how much of that it varies.
    pub burn_s: f32,
    pub varies: f32,
    /// How fast the fire spreads through it, m/s.
    pub spreads_m_s: f32,
    /// Temperature of the flame, K.
    pub flame_k: f32,
    /// Share of the energy that pushes on what is around. (What the rest heats follows from the
    /// temperature of the flame and how long it burns: most of it leaves with the gas.)
    pub push_share: f32,
}

/// How something goes off.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Detonates {
    /// Goes off by itself at this temperature, K.
    pub ignition_k: f32,
    /// ...or when one fragment or shell leaves more than this in it, J.
    pub ignition_j: f32,
    /// Less than this in one piece only burns away, kg.
    pub least_kg: f32,
    /// ...or after burning propellant has been next to it for this long, s, more or less.
    pub beside_fire_s: f32,
    pub varies: f32,
    pub energy_mj_kg: f32,
    /// Share of the energy that goes into the motion of gas and case (Gurney); the rest is heat.
    pub push_share: f32,
    /// How much hotter than before the pieces of its case are, K.
    pub case_heat_k: f32,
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
    /// A cloth: what is cut out of it hangs on by its threads, so no rubble of it flies about.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub woven: bool,
    /// For armor that is harder outside than inside: its layers from the face to the back. The
    /// values above are then their mean, which is what ratings and prices go by, and polygons
    /// (which have no outside) consist of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub grades: Vec<Grade>,
    /// For such a layer: the material it is one of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub burns: Option<Burns>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detonates: Option<Detonates>,
    /// As the liner of a shaped charge, it becomes a jet (see `jet`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jet: Option<JetDef>,
    /// How many times as much of a shaped charge's jet a millimetre of it uses up as the fluid
    /// model of the jet says (see `jet`). None: just that (1). For composite armor, which breaks
    /// a jet up in ways finer than a cell: its channel is ragged and its crushed walls flow back
    /// into the jet behind the tip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jet_defeat: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub granular: Option<Granular>,
    /// How its strength changes with how fast and how hot it is deformed (Johnson and Cook): none
    /// if not given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Flow>,
    /// For brittle material: the loose grains (a granular material, as heavy) its crushed rubble
    /// becomes once open air lies beside it, to pour out from there. Rubble that is boxed in stays
    /// as it is and still resists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crumbles_to: Option<String>,
}

impl MaterialDef {
    /// The material it is known as.
    pub fn known_as(&self) -> &str {
        self.grade_of.as_deref().unwrap_or(&self.id)
    }

    /// Its layers as materials of their own.
    fn layers(&self) -> impl Iterator<Item = MaterialDef> {
        self.grades.iter().enumerate().map(|(i, g)| MaterialDef {
            id: format!("{}/{}", self.id, i + 1),
            category: MaterialCategory::Grade,
            hardness_bhn: g.hardness_bhn,
            yield_mpa: g.yield_mpa,
            uts_mpa: g.uts_mpa,
            elongation: g.elongation,
            grades: Vec::new(),
            grade_of: Some(self.id.clone()),
            ..self.clone()
        })
    }

    /// Do its values agree with those of its layers?
    fn check_grades(&self) -> Result<(), String> {
        if self.grades.is_empty() {
            return Ok(());
        }
        let mean = |f: fn(&Grade) -> f32| self.grades.iter().map(|g| g.share * f(g)).sum::<f32>();
        for (what, is, should) in [
            ("shares", 1.0, mean(|_| 1.0)),
            ("hardness_bhn", self.hardness_bhn, mean(|g| g.hardness_bhn)),
            ("yield_mpa", self.yield_mpa, mean(|g| g.yield_mpa)),
            ("uts_mpa", self.uts_mpa, mean(|g| g.uts_mpa)),
            ("elongation", self.elongation, mean(|g| g.elongation)),
        ] {
            if (is - should).abs() > 0.01 * should.abs() {
                let id = &self.id;
                return Err(format!(
                    "material {id}: {what} {is}, but its grades make {should}"
                ));
            }
        }
        Ok(())
    }
}

/// How the jet of a liner of this material breaks up (placeholders).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct JetDef {
    /// The jet breaks into particles this long after it forms, per mm of the charge's width,
    /// microseconds. (Bigger charges make thicker jets, that last longer.)
    pub breakup_us_per_mm: f32,
    /// Each piece of the jet goes this much off the axis, to one side or the other, m/s (the liner
    /// and the charge are never quite even), once the jet has broken up: while it is whole, its
    /// pieces cannot wander apart.
    pub drift_m_s: f32,
    /// Once it has broken up, each particle wanders off sideways by about this share of its own
    /// speed (seeded): far from the plate they land beside the hole, each making a shallow one of
    /// its own.
    pub scatter: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LegendEntry {
    pub ch: char,
    pub material: String,
    pub penetrator: bool,
    /// A cap over the nose: it is driven on by the penetrator behind it, and meets a hard face first
    /// and in its place.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cap: bool,
    /// A ballistic cap: a thin pointed screen ahead of everything else, for less drag. Only its price
    /// goes by this: what it does in the air is in `drag_cd`, and on a plate it is what it is made of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ballistic_cap: bool,
    /// What this part of the real round weighs, kg, where the slice would get it wrong. (Each strip
    /// of the slice stands for the whole depth of the round there, and takes the material on the
    /// centre line: a thin case round a filler would come out as almost all filler.) The other parts
    /// share what is left of `mass_kg`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kg: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShellDef {
    pub id: String,
    pub name: String,
    pub short: String,
    /// One line for the player: what it is good and bad at.
    pub description: String,
    /// When the real round it stands for entered service (the source is noted in the data), for
    /// the colour code it is painted in.
    pub year: u16,
    /// Whose round it stands for: with `year`, the colour code it is painted in
    /// (modules.ron's `rounds.codes`), where it has no `paint` of its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub nation: String,
    pub caliber_mm: f64,
    /// Bore of the gun that fires it, mm, where that is not its own width (a rod whose sabot
    /// falls away at the muzzle).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gun_mm: Option<f64>,
    pub length_mm: f64,
    pub mass_kg: f64,
    pub muzzle_velocity: f64,
    pub drag_cd: f64,
    /// What sets off the explosive in it, if it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fuze: Option<Fuze>,
    pub legend: Vec<LegendEntry>,
    /// The shape of the real round, from which `layout` is drawn when the data are read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<crate::round::RoundProfile>,
    /// Longitudinal section: rows across the calibre, columns tail -> nose. (Drawn from `profile`
    /// where there is one.)
    #[serde(default)]
    pub layout: Vec<String>,
    /// How the outside of the round is painted, base to nose (visual only).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paint: Vec<PaintBand>,
}

/// A band of paint round a shell (visual only): from and to, mm from the base, and its colour.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaintBand {
    pub from_mm: f64,
    pub to_mm: f64,
    pub colour: (f32, f32, f32),
}

/// The fuze in the base of a shell.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fuze {
    /// From first touching something until it goes off, ms.
    pub delay_ms: f64,
    /// The shell breaks into pieces of about this size, mm. (Not a number of cells, or there would be
    /// more and lighter fragments on a fine grid.)
    pub fragment_mm: f64,
    /// The filler is soft (a squash head): what is crushed against the armor stays there as a pad on
    /// its face, and goes off with the rest.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub squash: bool,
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
    pub modules: ModuleRules,
    pub prediction: Spread,
    /// Those that come with the game, then the player's own.
    pub tanks: Vec<TankDef>,
    /// The player's guns in the campaign, in the order they unlock.
    pub guns: Vec<GunDef>,
}

/// One of the player's guns in the campaign (guns.ron): the rounds it fires, and the tank that
/// carries it (only drawn, in the cinematic shot).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GunDef {
    pub id: String,
    pub name: String,
    pub caliber_mm: f64,
    /// When it went into service on its tank.
    pub year: u32,
    /// The player's tank that carries it: its id in player_tanks.ron, and its name.
    pub tank: String,
    pub tank_name: String,
    /// Height of the middle of its muzzle over the ground on that tank, gun level, m: where every
    /// shot it fires starts, in levels and in the test range.
    pub muzzle_height_m: f64,
    /// What its shop sells: `ShellDef::id`s.
    pub rounds: Vec<String>,
}

/// The text of every data file.
#[derive(Clone, Copy, Debug)]
pub struct Texts<'a> {
    pub materials: &'a str,
    pub shells: &'a str,
    pub crew: &'a str,
    pub bodies: &'a str,
    pub recipes: &'a str,
    pub modules: &'a str,
    pub prediction: &'a str,
    pub guns: &'a str,
    /// File name and text of each tank.
    pub tanks: &'a [(&'a str, &'a str)],
}

pub const EMBEDDED_MATERIALS: &str = include_str!("../../../assets/data/materials.ron");
pub const EMBEDDED_SHELLS: &str = include_str!("../../../assets/data/shells.ron");
pub const EMBEDDED_CREW: &str = include_str!("../../../assets/data/crew.ron");
pub const EMBEDDED_BODIES: &str = include_str!("../../../assets/data/bodies.ron");
pub const EMBEDDED_RECIPES: &str = include_str!("../../../assets/data/recipes.ron");
pub const EMBEDDED_MODULES: &str = include_str!("../../../assets/data/modules.ron");
pub const EMBEDDED_PREDICTION: &str = include_str!("../../../assets/data/prediction.ron");
pub const EMBEDDED_GUNS: &str = include_str!("../../../assets/data/guns.ron");
/// The tanks that come with the game, in the order they are offered.
pub const EMBEDDED_TANKS: &[(&str, &str)] = &[
    ("ft.ron", include_str!("../../../assets/data/tanks/ft.ron")),
    (
        "hartmann.ron",
        include_str!("../../../assets/data/tanks/hartmann.ron"),
    ),
    (
        "zorin.ron",
        include_str!("../../../assets/data/tanks/zorin.ron"),
    ),
    (
        "kv1.ron",
        include_str!("../../../assets/data/tanks/kv1.ron"),
    ),
    (
        "kv1e.ron",
        include_str!("../../../assets/data/tanks/kv1e.ron"),
    ),
    (
        "sherman.ron",
        include_str!("../../../assets/data/tanks/sherman.ron"),
    ),
    (
        "tiger.ron",
        include_str!("../../../assets/data/tanks/tiger.ron"),
    ),
    (
        "panther.ron",
        include_str!("../../../assets/data/tanks/panther.ron"),
    ),
    (
        "is2.ron",
        include_str!("../../../assets/data/tanks/is2.ron"),
    ),
    (
        "kupol.ron",
        include_str!("../../../assets/data/tanks/kupol.ron"),
    ),
    (
        "patton.ron",
        include_str!("../../../assets/data/tanks/patton.ron"),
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
        materials.iter().try_for_each(|m| m.check_grades())?;
        // The layers of graded materials come in front of the tissues, and what follows those in the
        // file stays behind them: what is added there, all before keep their numbers.
        let tissue = |m: &MaterialDef| m.category == MaterialCategory::Tissue;
        let mut materials = materials;
        let first = materials.iter().position(tissue);
        let later = materials.split_off(first.unwrap_or(materials.len()));
        let layers: Vec<_> = materials.iter().flat_map(|m| m.layers()).collect();
        materials.extend(layers);
        let layers: Vec<_> = later.iter().flat_map(|m| m.layers()).collect();
        materials.extend(later);
        materials.extend(layers);
        let mut shells: Vec<ShellDef> =
            ron::from_str(t.shells).map_err(|e| format!("shells.ron: {e}"))?;
        for s in &mut shells {
            if let Some(p) = &s.profile {
                if !s.layout.is_empty() {
                    return Err(format!("shell {}: a profile and a layout", s.id));
                }
                s.layout = p.draw(s.length_mm, s.caliber_mm);
                // (The band is a thin ring: as a strip of the slice it would stand for a solid
                // disc. It weighs what the ring does.)
                if let Some(b) = p.band {
                    let r = 0.5 * s.caliber_mm;
                    let ring =
                        std::f64::consts::PI * (r * r - (r - b.depth_mm).powi(2)) * b.width_mm;
                    let entry = s.legend.iter_mut().find(|e| e.ch == b.ch);
                    if let Some(e) = entry.filter(|e| e.kg.is_none()) {
                        let rho = materials
                            .iter()
                            .find(|m| m.id == e.material)
                            .map(|m| m.density as f64)
                            .ok_or_else(|| format!("shell {}: unknown material", s.id))?;
                        e.kg = Some(rho * ring * 1e-9);
                    }
                }
            }
        }
        let mut crew: CrewDef = ron::from_str(t.crew).map_err(|e| format!("crew.ron: {e}"))?;
        crew.bodies = ron::from_str(t.bodies).map_err(|e| format!("bodies.ron: {e}"))?;
        let number = |id: &str| materials.iter().position(|m| m.id == id);
        crew.bodies
            .link(|id| number(id).map(|i| ((i + 1) as MatId, &materials[i])))?;
        crew.validate()?;
        let recipes: Vec<Recipe> =
            ron::from_str(t.recipes).map_err(|e| format!("recipes.ron: {e}"))?;
        let modules: ModuleRules =
            ron::from_str(t.modules).map_err(|e| format!("modules.ron: {e}"))?;
        // (Visual only: a shell is painted in its nation's colour code of its year.)
        for s in shells
            .iter_mut()
            .filter(|s| s.paint.is_empty() && !s.nation.is_empty())
        {
            let class = crate::modules::PaintClass::of_shell(s, &modules.rounds);
            s.paint = modules
                .rounds
                .paint(&s.nation, s.year, class, s.length_mm)
                .ok_or_else(|| {
                    format!(
                        "shell {}: no colour code for {} in {} ({class:?})",
                        s.id, s.nation, s.year
                    )
                })?;
        }
        let prediction: Spread =
            ron::from_str(t.prediction).map_err(|e| format!("prediction.ron: {e}"))?;
        let guns: Vec<GunDef> = ron::from_str(t.guns).map_err(|e| format!("guns.ron: {e}"))?;
        let mut tanks = Vec::new();
        for (file, text) in t.tanks {
            tanks.push(TankDef::from_ron(text).map_err(|e| format!("{file}: {e}"))?);
        }
        let data = GameData {
            materials,
            shells,
            crew,
            recipes,
            modules,
            prediction,
            tanks,
            guns,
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
            bodies: EMBEDDED_BODIES,
            recipes: EMBEDDED_RECIPES,
            modules: EMBEDDED_MODULES,
            prediction: EMBEDDED_PREDICTION,
            guns: EMBEDDED_GUNS,
            tanks: EMBEDDED_TANKS,
        }
    }

    fn validate(&self) -> Result<(), String> {
        if self.materials.len() >= 255 {
            return Err("too many materials (max 254)".into());
        }
        for m in &self.materials {
            let Some(to) = &m.crumbles_to else { continue };
            let t = self.materials.iter().find(|t| &t.id == to);
            let Some(t) = t else {
                return Err(format!("material {}: crumbles to unknown {to}", m.id));
            };
            if t.granular.is_none()
                || t.category != MaterialCategory::Rubble
                || t.density != m.density
            {
                return Err(format!(
                    "material {}: {to} must be granular rubble as heavy as it",
                    m.id
                ));
            }
        }
        for (n, g) in self.guns.iter().enumerate() {
            if self.guns[..n].iter().any(|o| o.id == g.id) {
                return Err(format!("guns.ron: two guns {}", g.id));
            }
            for id in &g.rounds {
                let Some(s) = self.shell(id) else {
                    return Err(format!("guns.ron: {}: unknown round {id}", g.id));
                };
                if (s.gun_mm.unwrap_or(s.caliber_mm) - g.caliber_mm).abs() > 0.05 {
                    return Err(format!("guns.ron: {}: {id} is for another gun", g.id));
                }
            }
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
            if s.legend.iter().filter(|e| e.cap).count() > 1
                || s.legend.iter().any(|e| e.cap && e.penetrator)
            {
                return Err(format!("shell {}: one cap at most, no penetrator", s.id));
            }
            if s.legend
                .iter()
                .any(|e| e.ballistic_cap && (e.cap || e.penetrator))
            {
                return Err(format!("shell {}: a ballistic cap is only that", s.id));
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
        self.modules.validate(self)?;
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

    /// The layers of a graded material: how deep each goes, as a share of the thickness, and its
    /// number. None for others.
    pub fn grades(&self, id: MatId) -> Vec<(f64, MatId)> {
        let m = self.mat(id);
        let mut deep = 0.0;
        let layer = |(i, g): (usize, &Grade)| {
            deep += g.share as f64;
            Some((deep, self.material_id(&format!("{}/{}", m.id, i + 1))?))
        };
        m.grades.iter().enumerate().filter_map(layer).collect()
    }

    /// Material for a non-air id.
    pub fn mat(&self, id: MatId) -> &MaterialDef {
        &self.materials[id as usize - 1]
    }

    pub fn shell(&self, id: &str) -> Option<&ShellDef> {
        self.shells.iter().find(|s| s.id == id)
    }

    /// The muzzle height of the player's tank whose gun is nearest this calibre (2 m without guns).
    pub fn muzzle_height_m(&self, caliber_mm: f64) -> f64 {
        let near = |g: &&GunDef| (g.caliber_mm - caliber_mm).abs();
        let gun = self.guns.iter().min_by(|a, b| near(a).total_cmp(&near(b)));
        gun.map_or(2.0, |g| g.muzzle_height_m)
    }

    pub fn gun(&self, id: &str) -> Option<&GunDef> {
        self.guns.iter().find(|g| g.id == id)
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
