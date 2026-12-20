//! Tanks as data: armor as plates, polygons and arcs, layer recipes, modules and crew seats.
//!
//! Everything is in mm on two cross-sections of the tank, one for shots at its front and one
//! for shots at its side. The gun is on the left, so the front (or the side that is hit) is at
//! small x; y is up from the ground. Nothing here knows about cells: a section turns into
//! [`Solid`]s, plain shapes of one material, and those are rasterized at whatever cell size
//! the range has.

use crate::crew::{Cut, DummySpec};
use crate::data::{AIR, GameData, MatId};
use crate::geom::{Depth, Shape, V2};
use crate::grid::Grid;
use serde::{Deserialize, Serialize};

/// What a piece of armor is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Group {
    Hull,
    Turret,
    Mantlet,
}

impl Group {
    pub const ALL: [Group; 3] = [Group::Hull, Group::Turret, Group::Mantlet];

    pub fn label(self) -> &'static str {
        match self {
            Group::Hull => "Hull",
            Group::Turret => "Turret",
            Group::Mantlet => "Mantlet",
        }
    }
}

/// One layer of a recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    /// None: a gap.
    #[serde(default)]
    pub material: Option<String>,
    pub mm: f64,
}

/// A stack of layers, from the outside in. (recipes.ron)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub id: String,
    pub name: String,
    pub short: String,
    pub description: String,
    pub layers: Vec<Layer>,
}

impl Recipe {
    pub fn total_mm(&self) -> f64 {
        self.layers.iter().map(|l| l.mm).sum()
    }
}

/// What a piece is made of.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Fill {
    Solid(String),
    /// A recipe, with its layers thicker or thinner in proportion so that they fill the piece.
    /// (Plates and arcs only: a polygon has no outside to start from.)
    Recipe(String),
}

impl Fill {
    pub fn id(&self) -> &str {
        match self {
            Fill::Solid(id) | Fill::Recipe(id) => id,
        }
    }
}

/// The outline of a piece.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Outline {
    /// A plate by its outer face. It lies to the right of the way from `from` to `to`: going
    /// round a hull clockwise, its armor is inside.
    Plate {
        from: V2,
        to: V2,
        mm: f64,
    },
    Polygon(Vec<V2>),
    /// A curved plate by its outer radius, counter-clockwise from `start_deg` to `end_deg`
    /// (0 = away from the gun, 90 = up). It is `mm` thick, inward.
    Arc {
        center: V2,
        radius: f64,
        mm: f64,
        start_deg: f64,
        end_deg: f64,
    },
}

impl Outline {
    /// Its thickness, if it has one.
    pub fn mm(&self) -> Option<f64> {
        match self {
            Outline::Plate { mm, .. } | Outline::Arc { mm, .. } => Some(*mm),
            Outline::Polygon(_) => None,
        }
    }

    /// The part of it from `a` to `b` mm under its outer face.
    fn between(&self, a: f64, b: f64) -> Shape {
        match self {
            Outline::Plate { from, to, .. } => {
                let n = into(*from, *to);
                Shape::Polygon {
                    points: vec![*from + n * a, *to + n * a, *to + n * b, *from + n * b],
                }
            }
            Outline::Polygon(points) => Shape::Polygon {
                points: points.clone(),
            },
            Outline::Arc {
                center,
                radius,
                start_deg,
                end_deg,
                ..
            } => Shape::Arc {
                center: *center,
                r_inner: (radius - b).max(0.0),
                r_outer: (radius - a).max(0.0),
                start_deg: *start_deg,
                end_deg: *end_deg,
            },
        }
    }

    /// How deep something is in the part of it from `a` to `b` mm. (A polygon has no outside.)
    fn depth(&self, a: f64, b: f64) -> Option<Depth> {
        let mm = b - a;
        match self {
            Outline::Plate { from, to, .. } => {
                let into = into(*from, *to);
                let at = *from + into * a;
                Some(Depth::Flat { at, into, mm })
            }
            Outline::Arc { center, radius, .. } => Some(Depth::Round {
                center: *center,
                radius: radius - a,
                mm,
            }),
            Outline::Polygon(_) => None,
        }
    }

    /// All of it as one shape.
    pub fn shape(&self) -> Shape {
        self.between(0.0, self.mm().unwrap_or(0.0))
    }

    /// Move it.
    pub fn shifted(&self, by: V2) -> Outline {
        let mut o = self.clone();
        match &mut o {
            Outline::Plate { from, to, .. } => {
                *from = *from + by;
                *to = *to + by;
            }
            Outline::Polygon(points) => points.iter_mut().for_each(|p| *p = *p + by),
            Outline::Arc { center, .. } => *center = *center + by,
        }
        o
    }

    /// Mirrored left to right about the line x = `x`. (A plate's ends change places, so that
    /// its armor stays on the inside.)
    pub fn mirrored(&self, x: f64) -> Outline {
        let m = |p: V2| V2::new(2.0 * x - p.x, p.y);
        match self {
            Outline::Plate { from, to, mm } => Outline::Plate {
                from: m(*to),
                to: m(*from),
                mm: *mm,
            },
            Outline::Polygon(points) => Outline::Polygon(points.iter().map(|&p| m(p)).collect()),
            Outline::Arc {
                center,
                radius,
                mm,
                start_deg,
                end_deg,
            } => Outline::Arc {
                center: m(*center),
                radius: *radius,
                mm: *mm,
                start_deg: 180.0 - end_deg,
                end_deg: 180.0 - start_deg,
            },
        }
    }
}

/// From a plate's outer face into it, given its ends.
pub fn into(from: V2, to: V2) -> V2 {
    -(to - from).norm().perp()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Piece {
    pub name: String,
    pub group: Group,
    pub outline: Outline,
    pub fill: Fill,
}

impl Piece {
    /// How much of its thickness is material, not gaps, mm. None for a polygon.
    pub fn solid_mm(&self, data: &GameData) -> Option<f64> {
        let mm = self.outline.mm()?;
        let share = match &self.fill {
            Fill::Solid(_) => 1.0,
            Fill::Recipe(r) => data.recipe(r).map_or(0.0, |r| {
                let solid = r.layers.iter().filter(|l| l.material.is_some());
                solid.map(|l| l.mm).sum::<f64>() / r.total_mm().max(1e-9)
            }),
        };
        Some(mm * share)
    }

    /// Outward normal in its middle; none for a polygon.
    pub fn normal(&self) -> Option<V2> {
        match &self.outline {
            Outline::Plate { from, to, .. } => Some(-into(*from, *to)),
            Outline::Arc {
                start_deg, end_deg, ..
            } => Some(V2::from_angle((0.5 * (start_deg + end_deg)).to_radians())),
            Outline::Polygon(_) => None,
        }
    }

    /// Line-of-sight thickness for a shot going `dir` (unit vector) through its middle, mm.
    /// (Without gaps.)
    pub fn effective_mm(&self, data: &GameData, dir: V2) -> f64 {
        match (self.solid_mm(data), self.normal()) {
            (Some(mm), Some(n)) => mm / n.dot(dir).abs().max(0.03),
            _ => {
                let shape = self.outline.shape();
                shape.chord_along(self.middle() - dir * 1e5, dir)
            }
        }
    }

    /// A point in its middle.
    pub fn middle(&self) -> V2 {
        match &self.outline {
            Outline::Plate { from, to, mm } => (*from + *to + into(*from, *to) * *mm) * 0.5,
            Outline::Arc {
                center, radius, mm, ..
            } => *center + self.normal().unwrap_or_default() * (radius - 0.5 * mm),
            Outline::Polygon(points) => {
                // (Centre of area.)
                let (mut c, mut area) = (V2::ZERO, 0.0);
                for (i, &a) in points.iter().enumerate() {
                    let b = points[(i + 1) % points.len()];
                    c = c + (a + b) * a.cross(b);
                    area += a.cross(b);
                }
                let mean = || {
                    points.iter().fold(V2::ZERO, |s, &p| s + p) * (1.0 / points.len().max(1) as f64)
                };
                if area.abs() > 1e-9 {
                    c * (1.0 / (3.0 * area))
                } else {
                    mean()
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModuleKind {
    Engine,
    Transmission,
    Breech,
    TurretRing,
    AmmoRack,
    FuelTank,
    /// The tube of the gun. Never a module of its own in the data: it is what the `barrel` of a
    /// breech becomes, with a condition of its own.
    Barrel,
    /// What it runs on, where the cut across meets it. Never in the data either: they are made
    /// from the tank's `running_gear` (see `RunningGear::across`).
    Track,
    RoadWheel,
    Suspension,
    /// The shaft from the engine to the gearbox, where it runs through the slice.
    Driveshaft,
    /// The engine's radiator and fan.
    Radiator,
    Radio,
    /// The batteries of the electrical system.
    Battery,
    /// The gunner's sight or periscope.
    Sight,
    /// An auxiliary engine or generator, with its own fuel.
    Generator,
    /// The powered traverse: pump, motor and the oil they run on.
    Traverse,
}

impl ModuleKind {
    /// What a module can be.
    pub const ALL: [ModuleKind; 13] = [
        ModuleKind::Engine,
        ModuleKind::Transmission,
        ModuleKind::Breech,
        ModuleKind::TurretRing,
        ModuleKind::AmmoRack,
        ModuleKind::FuelTank,
        ModuleKind::Driveshaft,
        ModuleKind::Radiator,
        ModuleKind::Radio,
        ModuleKind::Battery,
        ModuleKind::Sight,
        ModuleKind::Generator,
        ModuleKind::Traverse,
    ];

    /// What it runs on: made from a tank's `running_gear`, never written in its data.
    pub const GEAR: [ModuleKind; 3] = [
        ModuleKind::Track,
        ModuleKind::RoadWheel,
        ModuleKind::Suspension,
    ];

    pub fn is_gear(self) -> bool {
        Self::GEAR.contains(&self)
    }

    pub fn label(self) -> &'static str {
        match self {
            ModuleKind::Engine => "Engine",
            ModuleKind::Transmission => "Transmission",
            ModuleKind::Breech => "Gun breech",
            ModuleKind::TurretRing => "Turret ring",
            ModuleKind::AmmoRack => "Ammo rack",
            ModuleKind::FuelTank => "Fuel tank",
            ModuleKind::Barrel => "Gun barrel",
            ModuleKind::Track => "Track",
            ModuleKind::RoadWheel => "Road wheel",
            ModuleKind::Suspension => "Suspension",
            ModuleKind::Driveshaft => "Driveshaft",
            ModuleKind::Radiator => "Radiator",
            ModuleKind::Radio => "Radio",
            ModuleKind::Battery => "Batteries",
            ModuleKind::Sight => "Gun sight",
            ModuleKind::Generator => "Generator",
            ModuleKind::Traverse => "Turret traverse",
        }
    }
}

/// Something inside that the tank needs (see `modules`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Module {
    pub kind: ModuleKind,
    pub material: String,
    pub shape: Shape,
    /// The gun's, of the same material and part of the module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barrel: Option<Barrel>,
    /// Only for an ammo rack: what it holds and how. (None: `Rack::default`.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rack: Option<Rack>,
    /// Only for a breech with a barrel: the round in its chamber.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub loaded: Option<RoundKind>,
    /// Which real round that is: an id in modules.ron's `rounds.named`, of the kind `loaded`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub round: Option<String>,
    /// Parts of it of another material (an engine's cylinder heads, a gearbox's gears, the oil in a
    /// pump), each over the one before: only its own cells change, and they stay the module's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<SubPart>,
    /// A wall round it of another material, mm thick (at least a cell): the steel of a fuel tank
    /// round its fuel. Laid before `parts`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub casing: Option<Casing>,
    /// Its vital parts (an engine's cylinder block and crankcase, a breech's breech block): with
    /// enough of one gone it no longer works, however much of the rest is left. Only its own cells
    /// inside them count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub critical: Vec<Vital>,
}

/// A part of a module of a material of its own (in the same frame as the module).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SubPart {
    pub name: String,
    pub material: String,
    pub shape: Shape,
}

/// The wall round a module.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Casing {
    pub material: String,
    pub mm: f64,
}

/// A vital part of a module, by name, and where it is (in the same frame as the module).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vital {
    pub name: String,
    pub shape: Shape,
}

/// What a round in a rack or in the breech is. (The rounds of the tank's own gun, not the
/// player's: its calibre is the tank's.)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RoundKind {
    /// Solid shot.
    #[serde(rename = "AP")]
    Ap,
    /// Shot with a little filler near its base.
    #[serde(rename = "APHE")]
    Aphe,
    /// A thin-walled shell full of filler.
    #[serde(rename = "HE")]
    He,
    /// A shaped charge: a thin steel body full of filler round a copper cone.
    #[serde(rename = "HEAT")]
    Heat,
    /// A long dart of tungsten in a light-alloy sabot, with no filler.
    #[serde(rename = "APFSDS")]
    Apfsds,
}

impl RoundKind {
    pub const ALL: [RoundKind; 5] = [
        RoundKind::Ap,
        RoundKind::Aphe,
        RoundKind::He,
        RoundKind::Heat,
        RoundKind::Apfsds,
    ];
}

/// How a rack keeps its rounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stowage {
    /// In bins or clips, with air round them.
    #[default]
    Dry,
    /// In bins with water jackets: water round every round.
    Wet,
    /// In holes through a fuel tank: fuel round every round (the T-55's front tanks).
    Fuel,
}

/// What each piece of ammunition in a rack is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Load {
    /// A whole round: the shot in the mouth of its case.
    #[default]
    Fixed,
    /// Separate loading: the shot alone.
    Shot,
    /// Separate loading: the charge alone, in its case.
    Charge,
}

/// How the rounds of a rack lie.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Lie {
    /// In the plane of the cut, along the rack's longer side: each seen whole, cut along its axis.
    #[default]
    Along,
    /// Across the cut, so each is cut through its case: a ring of brass round its powder.
    Across,
    /// Upright in the plane of the cut, nose up, side by side.
    Standing,
}

/// What an ammo rack holds, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rack {
    /// The rounds in it, one after the other, over again as long as there is room.
    pub holds: Vec<RoundKind>,
    /// Which real rounds those are, one for each in `holds` and in its order: ids in
    /// modules.ron's `rounds.named` (empty: not said).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rounds: Vec<String>,
    #[serde(default)]
    pub stowage: Stowage,
    /// A ready rack by the gun, rather than rounds stowed away.
    #[serde(default)]
    pub ready: bool,
    /// Brass cases (false: combustible ones, with nothing round the propellant).
    #[serde(default = "cased")]
    pub cased: bool,
    #[serde(default, skip_serializing_if = "is_along")]
    pub lie: Lie,
    #[serde(default, skip_serializing_if = "is_fixed")]
    pub load: Load,
    /// How many rounds lie in it, as the real rack held them where a source says so (None: as
    /// many as fit). Never more than fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

fn is_along(l: &Lie) -> bool {
    *l == Lie::Along
}

fn is_fixed(l: &Load) -> bool {
    *l == Load::Fixed
}

fn cased() -> bool {
    true
}

impl Default for Rack {
    fn default() -> Self {
        Rack {
            holds: vec![RoundKind::Ap, RoundKind::He],
            rounds: Vec::new(),
            stowage: Stowage::Dry,
            ready: false,
            cased: true,
            lie: Lie::Along,
            load: Load::Fixed,
            count: None,
        }
    }
}

impl Module {
    /// Everything it is made of.
    pub fn shapes(&self) -> Vec<Shape> {
        let barrel = self.barrel.iter().flat_map(|b| b.walls());
        std::iter::once(self.shape.clone()).chain(barrel).collect()
    }

    /// What it is called: an ammo rack says whether it is a ready rack and whether it is wet.
    pub fn name(&self) -> &'static str {
        if self.kind != ModuleKind::AmmoRack {
            return self.kind.label();
        }
        let rack = self.rack.clone().unwrap_or_default();
        match (rack.ready, rack.stowage) {
            (_, Stowage::Fuel) => "Ammo rack, in a fuel tank",
            (false, Stowage::Dry) => "Ammo rack",
            (false, Stowage::Wet) => "Ammo rack, wet",
            (true, Stowage::Dry) => "Ready rack",
            (true, Stowage::Wet) => "Ready rack, wet",
        }
    }

    /// Move it.
    pub fn shift(&mut self, by: V2) {
        self.shape = shifted(&self.shape, by);
        if let Some(b) = &mut self.barrel {
            b.at = b.at + by;
        }
        for v in &mut self.critical {
            v.shape = shifted(&v.shape, by);
        }
        for p in &mut self.parts {
            p.shape = shifted(&p.shape, by);
        }
    }

    /// Its shape was `before`: vital parts laid out by `default_critical` follow it. (Ones drawn by
    /// hand stay where they are.)
    pub fn refit(&mut self, before: &Shape) {
        if self.critical == default_critical(self.kind, before, self.barrel.as_ref()) {
            self.critical = default_critical(self.kind, &self.shape, self.barrel.as_ref());
        }
    }

    /// Mirrored left to right about the line x = `x`.
    pub fn mirrored(&self, x: f64) -> Module {
        Module {
            shape: mirrored(&self.shape, x),
            barrel: self.barrel.as_ref().map(|b| b.mirrored(x)),
            critical: (self.critical.iter())
                .map(|v| Vital {
                    shape: mirrored(&v.shape, x),
                    ..v.clone()
                })
                .collect(),
            parts: (self.parts.iter())
                .map(|p| SubPart {
                    shape: mirrored(&p.shape, x),
                    ..p.clone()
                })
                .collect(),
            ..self.clone()
        }
    }
}

/// The vital parts a module of `kind` gets when nobody has drawn them, by one rule per kind over
/// the box round its shape (rounded to 5 mm): an engine's crankcase (10-90% along, 12-38% up) and
/// cylinder block (above it, to 66%); a gearbox's gears (the middle, 20-80% along, 20-70% up); a
/// breech block (the half away from the barrel, 15-85% up, or the middle 70% both ways where the
/// cut sees the gun end on); a turret ring's ring and a rack's rounds (all of it). Fuel tanks have
/// none. The stock tanks were given theirs by this rule.
pub fn default_critical(kind: ModuleKind, shape: &Shape, barrel: Option<&Barrel>) -> Vec<Vital> {
    let (lo, hi) = shape.bbox();
    let r5 = |v: f64| (v / 5.0).round() * 5.0;
    let part = |name: &str, (x0, y0): (f64, f64), (x1, y1): (f64, f64)| {
        let at = |fx: f64, fy: f64| {
            V2::new(r5(lo.x + (hi.x - lo.x) * fx), r5(lo.y + (hi.y - lo.y) * fy))
        };
        let (a, b) = (at(x0, y0), at(x1, y1));
        Vital {
            name: name.into(),
            shape: Shape::Polygon {
                points: vec![a, V2::new(b.x, a.y), b, V2::new(a.x, b.y)],
            },
        }
    };
    let all = |name: &str| Vital {
        name: name.into(),
        shape: shape.clone(),
    };
    match kind {
        ModuleKind::Engine => vec![
            part("crankcase", (0.1, 0.12), (0.9, 0.38)),
            part("cylinder block", (0.1, 0.38), (0.9, 0.66)),
        ],
        ModuleKind::Transmission => vec![part("gears", (0.2, 0.2), (0.8, 0.7))],
        ModuleKind::Breech => vec![match barrel {
            // (Toward small x, the way every barrel points from its breech, or the other way.)
            Some(b) if (b.at.x - lo.x).abs() <= (b.at.x - hi.x).abs() => {
                part("breech block", (0.5, 0.15), (1.0, 0.85))
            }
            Some(_) => part("breech block", (0.0, 0.15), (0.5, 0.85)),
            None => part("breech block", (0.15, 0.15), (0.85, 0.85)),
        }],
        ModuleKind::TurretRing => vec![all("ring")],
        ModuleKind::AmmoRack => vec![all("rounds")],
        ModuleKind::Track => vec![all("links")],
        ModuleKind::RoadWheel => vec![part("hub", (0.0, 0.3), (1.0, 0.7))],
        ModuleKind::Suspension => vec![all("arm")],
        ModuleKind::Driveshaft => vec![all("shaft")],
        ModuleKind::Radiator => vec![all("core")],
        ModuleKind::Radio => vec![all("set")],
        ModuleKind::Battery => vec![all("cells")],
        ModuleKind::Sight => vec![all("optics")],
        ModuleKind::Generator => vec![part("engine", (0.0, 0.0), (0.6, 1.0))],
        ModuleKind::Traverse => vec![part("pump", (0.0, 0.0), (0.6, 1.0))],
        ModuleKind::FuelTank | ModuleKind::Barrel => Vec::new(),
    }
}

/// A shape mirrored left to right about the line x = `x`.
pub fn mirrored(s: &Shape, x: f64) -> Shape {
    let m = |p: V2| V2::new(2.0 * x - p.x, p.y);
    match s {
        Shape::Polygon { points } => Shape::Polygon {
            points: points.iter().rev().map(|&p| m(p)).collect(),
        },
        Shape::Arc {
            center,
            r_inner,
            r_outer,
            start_deg,
            end_deg,
        } => Shape::Arc {
            center: m(*center),
            r_inner: *r_inner,
            r_outer: *r_outer,
            start_deg: 180.0 - *end_deg,
            end_deg: 180.0 - *start_deg,
        },
    }
}

/// A gun barrel seen from the side: a hollow tube, so two walls with the bore between them. It
/// goes through the armor in its way and is held by what it touches, nothing else.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Barrel {
    /// Where its axis starts, at the breech.
    pub at: V2,
    pub length: f64,
    /// Calibre, and diameter outside.
    pub bore: f64,
    pub outer: f64,
    /// 0: level, toward small x; 90: straight up.
    #[serde(default)]
    pub elevation_deg: f64,
}

impl Barrel {
    /// Unit vector from the breech to the muzzle.
    pub fn dir(&self) -> V2 {
        let e = self.elevation_deg.to_radians();
        V2::new(-e.cos(), e.sin())
    }

    pub fn muzzle(&self) -> V2 {
        self.at + self.dir() * self.length
    }

    /// The part of it from `a` to `b` mm off its axis.
    fn strip(&self, a: f64, b: f64) -> Shape {
        let (n, to) = (self.dir().perp(), self.muzzle());
        Shape::Polygon {
            points: vec![self.at + n * a, to + n * a, to + n * b, self.at + n * b],
        }
    }

    /// The tube and what is in it.
    pub fn outline(&self) -> Shape {
        self.strip(-0.5 * self.outer, 0.5 * self.outer)
    }

    /// Its two walls.
    pub fn walls(&self) -> [Shape; 2] {
        let (r, out) = (0.5 * self.bore, 0.5 * self.outer);
        [self.strip(-out, -r), self.strip(r, out)]
    }

    /// Mirrored left to right about the line x = `x`.
    pub fn mirrored(&self, x: f64) -> Barrel {
        Barrel {
            at: V2::new(2.0 * x - self.at.x, self.at.y),
            elevation_deg: 180.0 - self.elevation_deg,
            ..self.clone()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seat {
    pub role: String,
    pub pose: String,
    /// The middle of the hips (x) and the lowest point of the pose (y).
    pub at: V2,
}

/// One cross-section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Section {
    pub armor: Vec<Piece>,
    /// (Those made from the running gear come last, and are not written out: see
    /// `TankDef::fit_running_gear`.)
    #[serde(serialize_with = "authored")]
    pub modules: Vec<Module>,
    pub crew: Vec<Seat>,
    /// Crew who sit off the cut (a bow gunner beside the driver): drawn dimmed behind it, as the
    /// dummy they would be, and never simulated, so nothing hits them and they do not count
    /// toward the crew of a knockout in this cut. Checks of who is in a tank count them with the
    /// crew of either cut.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crew_behind: Vec<Seat>,
    /// What lies off the cut, behind it: drawn dimmed over the back wall (Normal view only), never
    /// simulated. Drawn in this order, each over the one before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub behind: Vec<Behind>,
    /// Where the parts of the tank join (the turret on its ring, the gun in its mount), by name,
    /// for a tank builder later; nothing reads them yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<Mount>,
}

/// Something off the cut, drawn behind it and never simulated: a seat, an extinguisher, wiring.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Behind {
    pub name: String,
    pub shape: Shape,
    /// Its colour, sRGB hex ("#RRGGBB"); drawn dimmed.
    pub paint: String,
}

/// A named point where two parts of a tank join, in the section's frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Mount {
    pub name: String,
    pub at: V2,
}

/// A tank seen from in front or behind, as flat shapes: what a gun sight shows of it at a
/// distance (the duel, later). Millimetres, x across from its middle (positive to its left as seen),
/// y up from the ground. Drawn in this order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Outlines {
    pub front: Vec<OutlinePart>,
    pub rear: Vec<OutlinePart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutlinePart {
    /// What it is: "hull", "turret", "gun", "track", or a detail.
    pub name: String,
    pub points: Vec<V2>,
}

/// The modules of a section that are in its data.
fn authored<S: serde::Serializer>(modules: &[Module], s: S) -> Result<S::Ok, S::Error> {
    s.collect_seq(modules.iter().filter(|m| !m.kind.is_gear()))
}

/// (Read through `TankFile`, so that whatever reads one, its running gear's cells are there.)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "TankFile")]
pub struct TankDef {
    pub id: String,
    pub name: String,
    pub short: String,
    /// Whose tank it is ("France", "Germany", "USSR", "USA"; "Fictional" for an invented one): the
    /// nation whose colour code its racked rounds are painted in.
    pub nation: String,
    /// One line for the player.
    pub description: String,
    /// The colour the inside is painted, sRGB hex ("#RRGGBB"); only drawn (the back wall behind
    /// the cut), never simulated.
    #[serde(default)]
    pub interior_paint: Option<String>,
    /// Tracks and wheels: drawn beside the cut lengthwise, cells in the cut across.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub running_gear: Option<RunningGear>,
    /// Cut lengthwise: what a shot at its front meets.
    pub front: Section,
    /// Cut across: what a shot at its side meets.
    pub side: Section,
    /// Seen from in front and behind (not simulated).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outlines: Option<Outlines>,
}

/// A tank as it is written: the modules of its running gear are not (they are made from it).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TankFile {
    id: String,
    name: String,
    short: String,
    // (Tanks saved before there was a nation are the player's own: none.)
    #[serde(default = "fictional")]
    nation: String,
    description: String,
    #[serde(default)]
    interior_paint: Option<String>,
    #[serde(default)]
    running_gear: Option<RunningGear>,
    front: Section,
    side: Section,
    #[serde(default)]
    outlines: Option<Outlines>,
}

fn fictional() -> String {
    "Fictional".into()
}

impl From<TankFile> for TankDef {
    fn from(f: TankFile) -> Self {
        let mut t = TankDef {
            id: f.id,
            name: f.name,
            short: f.short,
            nation: f.nation,
            description: f.description,
            interior_paint: f.interior_paint,
            running_gear: f.running_gear,
            front: f.front,
            side: f.side,
            outlines: f.outlines,
        };
        t.fit_running_gear();
        t
    }
}

/// What a tank runs on (Solomon: tracks, road wheels, the sprocket that drives the track, the
/// idler and the return rollers), as data for both cuts. Lengthwise it lies beside the cut, so
/// it is only drawn there (`outline`, `circles`) and never meets a shell. Across, the cut goes
/// through both tracks: what it meets there becomes modules of cells (`across`), placed after
/// the section's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunningGear {
    /// The track: its width across and the thickness of its links, mm, and their material.
    pub track_mm: f64,
    pub link_mm: f64,
    pub track_material: String,
    /// Road wheels, lengthwise (in the frame of `front`): where each one's middle is along the
    /// tank and its radius, mm. They stand on the track.
    pub wheels: Vec<Wheel>,
    /// Road wheels across: how wide those of one side are, all together, mm; how many discs that
    /// is, how thick each disc is and how tall the hub that joins them, mm; and their material
    /// (also that of their arms). Cut through, a wheel is its discs edge-on, joined at the hub.
    pub wheel_mm: f64,
    pub discs: u32,
    pub disc_mm: f64,
    pub hub_mm: f64,
    pub wheel_material: String,
    /// The sprocket that drives the track and the idler at the other end, lengthwise.
    pub sprocket: Roller,
    pub idler: Roller,
    /// Return rollers that carry the top of the track, lengthwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rollers: Vec<Roller>,
    /// Where along the tank the cut across is (x in the frame of `front`).
    pub cut_at: f64,
    /// Across (in the frame of `side`): the middle of the near track, and the middle of the
    /// tank, about which the far side is the near one mirrored.
    pub near_mm: f64,
    pub middle_mm: f64,
    /// Across: where the arm of the near road wheel meets the hull, and how thick it is, mm.
    pub arm_to: V2,
    pub arm_mm: f64,
    /// The tyre round the rim of each road wheel (none: steel rims).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tyre: Option<Tyre>,
}

/// A road wheel's tyre: how thick, mm, and of what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tyre {
    pub mm: f64,
    pub material: String,
}

/// A road wheel: where its middle is along the tank, and its radius, mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wheel {
    pub x: f64,
    pub r: f64,
}

/// A wheel that does not stand on the track: its middle and radius, mm.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Roller {
    pub at: V2,
    pub r: f64,
}

/// What a wheel of the running gear is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GearPart {
    RoadWheel,
    Sprocket,
    Idler,
    Roller,
}

impl RunningGear {
    /// Every wheel lengthwise: middle, radius and what it is. Road wheels first, in their order.
    pub fn circles(&self) -> Vec<(V2, f64, GearPart)> {
        let wheels = self.wheels.iter();
        let road = wheels.map(|w| (V2::new(w.x, self.link_mm + w.r), w.r, GearPart::RoadWheel));
        let ends = [
            (self.sprocket.at, self.sprocket.r, GearPart::Sprocket),
            (self.idler.at, self.idler.r, GearPart::Idler),
        ];
        let rollers = self.rollers.iter().map(|r| (r.at, r.r, GearPart::Roller));
        road.chain(ends).chain(rollers).collect()
    }

    /// The outer edge of the track lengthwise, counter-clockwise: under the road wheels, round
    /// the wheel at each end, and back over the return rollers (or over the road wheels where there
    /// are none), pulled straight between them, the thickness of a link out.
    pub fn outline(&self) -> Vec<V2> {
        self.edge(self.link_mm)
    }

    /// The inner edge of the track lengthwise, against the wheels: the outline a link in.
    pub fn inner(&self) -> Vec<V2> {
        self.edge(0.0)
    }

    /// The path of the track, `out` mm out from the wheels.
    fn edge(&self, out: f64) -> Vec<V2> {
        const STEPS: usize = 12;
        let out = |c: V2, r: f64, deg: f64| c + V2::from_angle(deg.to_radians()) * (r + out);
        let by_x = |mut v: Vec<(V2, f64)>| {
            v.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            v
        };
        let road = by_x(
            self.wheels
                .iter()
                .map(|w| (V2::new(w.x, self.link_mm + w.r), w.r))
                .collect(),
        );
        let ends = by_x(vec![
            (self.sprocket.at, self.sprocket.r),
            (self.idler.at, self.idler.r),
        ]);
        let top = match self.rollers.is_empty() {
            true => road.clone(),
            false => by_x(self.rollers.iter().map(|r| (r.at, r.r)).collect()),
        };
        let mut points: Vec<V2> = road.iter().map(|&(c, r)| out(c, r, -90.0)).collect();
        // (Round the back end from its bottom to its top, then the front one from top to bottom.)
        let (front, back) = (ends[0], ends[1]);
        points.extend(
            (0..=STEPS).map(|k| out(back.0, back.1, -90.0 + 180.0 * k as f64 / STEPS as f64)),
        );
        points.extend(top.iter().rev().map(|&(c, r)| out(c, r, 90.0)));
        points.extend(
            (0..=STEPS).map(|k| out(front.0, front.1, 90.0 + 180.0 * k as f64 / STEPS as f64)),
        );
        points
    }

    /// Bottom and top of the track's outer edge at `x` along the tank, if it reaches there.
    pub fn span_at(&self, x: f64) -> Option<(f64, f64)> {
        let o = self.outline();
        let mut ys: Vec<f64> = Vec::new();
        for (i, &a) in o.iter().enumerate() {
            let b = o[(i + 1) % o.len()];
            if (a.x <= x) != (b.x <= x) {
                ys.push(a.y + (b.y - a.y) * (x - a.x) / (b.x - a.x));
            }
        }
        let lo = ys.iter().copied().fold(f64::MAX, f64::min);
        let hi = ys.iter().copied().fold(f64::MIN, f64::max);
        (ys.len() >= 2).then_some((lo, hi))
    }

    /// Across: the middle of the track on each side, near first.
    pub fn sides(&self) -> [f64; 2] {
        [self.near_mm, 2.0 * self.middle_mm - self.near_mm]
    }

    /// What the cut across meets, as modules in the frame of `side`: on each side, near first,
    /// the bottom of the track, its top, and the road wheel the cut goes through (if one does) with
    /// the arm that holds it. A wheel is as tall there as the chord the cut makes of it.
    pub fn across(&self) -> Vec<Module> {
        let rect = |x0: f64, y0: f64, x1: f64, y1: f64| Shape::Polygon {
            points: vec![
                V2::new(x0, y0),
                V2::new(x1, y0),
                V2::new(x1, y1),
                V2::new(x0, y1),
            ],
        };
        let whole = |name: &str, shape: &Shape| {
            vec![Vital {
                name: name.into(),
                shape: shape.clone(),
            }]
        };
        let module = |kind, material: &str, shape: Shape, critical| Module {
            kind,
            material: material.into(),
            shape,
            barrel: None,
            rack: None,
            loaded: None,
            round: None,
            parts: Vec::new(),
            casing: None,
            critical,
        };
        let (half, link) = (0.5 * self.track_mm, self.link_mm);
        let wheel = (self.wheels.iter())
            .filter(|w| (w.x - self.cut_at).abs() < w.r)
            .min_by(|a, b| {
                let d = |w: &&Wheel| (w.x - self.cut_at).abs() / w.r;
                d(a).total_cmp(&d(b))
            });
        let mut out = Vec::new();
        let Some((bottom, top)) = self.span_at(self.cut_at) else {
            return out;
        };
        // (Where the track is no thicker than two links, one run of it.)
        let runs = match top - bottom < 2.0 * link {
            true => vec![(bottom, top)],
            false => vec![(bottom, bottom + link), (top - link, top)],
        };
        for (n, c) in self.sides().into_iter().enumerate() {
            let inward = if n == 0 { 1.0 } else { -1.0 };
            for &(y0, y1) in &runs {
                let shape = rect(c - half, y0, c + half, y1);
                let critical = whole("links", &shape);
                out.push(module(
                    ModuleKind::Track,
                    &self.track_material,
                    shape,
                    critical,
                ));
            }
            let Some(w) = wheel else { continue };
            let chord = (w.r * w.r - (w.x - self.cut_at).powi(2)).sqrt();
            let mid = link + w.r;
            let wide = 0.5 * self.wheel_mm;
            let hub = (0.5 * self.hub_mm).min(chord);
            let shape = self.wheel_across(c - wide, mid, chord, hub);
            let critical = vec![Vital {
                name: "hub".into(),
                shape: rect(c - wide, mid - hub, c + wide, mid + hub),
            }];
            let mut wheel_module =
                module(ModuleKind::RoadWheel, &self.wheel_material, shape, critical);
            // (The tyre: where the cut is within its thickness of the rim, round the wheel's
            // middle, `d` along the tank from the cut.)
            if let Some(tyre) = self.tyre.as_ref().filter(|t| t.mm > 0.0) {
                let d = (w.x - self.cut_at).abs();
                let inner = ((w.r - tyre.mm).max(0.0).powi(2) - d * d).max(0.0).sqrt();
                for (y0, y1) in [(mid + inner, mid + chord), (mid - chord, mid - inner)] {
                    wheel_module.parts.push(SubPart {
                        name: "tyre".into(),
                        material: tyre.material.clone(),
                        shape: rect(c - wide, y0, c + wide, y1),
                    });
                }
            }
            out.push(wheel_module);
            // The arm, from the inner face of the wheel to the hull.
            let from = c + inward * wide;
            let to = V2::new(c + inward * (self.arm_to.x - self.near_mm), self.arm_to.y);
            if (to.x - from).signum() != inward {
                continue;
            }
            let t = 0.5 * self.arm_mm.min(2.0 * chord);
            let shape = Shape::Polygon {
                points: vec![
                    V2::new(from, mid - t),
                    V2::new(to.x, to.y - t),
                    V2::new(to.x, to.y + t),
                    V2::new(from, mid + t),
                ],
            };
            let critical = whole("arm", &shape);
            out.push(module(
                ModuleKind::Suspension,
                &self.wheel_material,
                shape,
                critical,
            ));
        }
        out
    }

    /// A road wheel cut through, from `x0` across: its discs edge-on, `chord` up and down from
    /// `mid`, joined by the hub, `hub` up and down. (A comb, teeth up and down, as one outline.)
    fn wheel_across(&self, x0: f64, mid: f64, chord: f64, hub: f64) -> Shape {
        let n = self.discs.max(1) as usize;
        let t = self.disc_mm.min(self.wheel_mm / n as f64);
        let step = if n > 1 {
            (self.wheel_mm - t) / (n - 1) as f64
        } else {
            0.0
        };
        let at = |k: usize| x0 + step * k as f64;
        let mut points = Vec::new();
        for k in 0..n {
            if k > 0 {
                points.push(V2::new(at(k), mid - hub));
            }
            points.push(V2::new(at(k), mid - chord));
            points.push(V2::new(at(k) + t, mid - chord));
            if k + 1 < n {
                points.push(V2::new(at(k) + t, mid - hub));
            }
        }
        for k in (0..n).rev() {
            if k + 1 < n {
                points.push(V2::new(at(k) + t, mid + hub));
            }
            points.push(V2::new(at(k) + t, mid + chord));
            points.push(V2::new(at(k), mid + chord));
            if k > 0 {
                points.push(V2::new(at(k), mid + hub));
            }
        }
        points.dedup();
        Shape::Polygon { points }
    }

    fn validate(&self, data: &GameData) -> Result<(), String> {
        for m in [&self.track_material, &self.wheel_material] {
            if data.material_id(m).is_none() {
                return Err(format!("running gear: unknown material {m}"));
            }
        }
        let sizes = [
            self.track_mm,
            self.link_mm,
            self.wheel_mm,
            self.arm_mm,
            self.disc_mm,
            self.hub_mm,
        ];
        let radii = self.circles().into_iter().map(|c| c.1);
        if !sizes.into_iter().chain(radii).all(|v| v > 0.0) || self.wheels.is_empty() {
            return Err("running gear: needs a size".into());
        }
        if self.near_mm >= self.middle_mm {
            return Err("running gear: the near track is nearer than the middle".into());
        }
        Ok(())
    }
}

/// Which side of it faces the gun.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Facing {
    #[default]
    Front,
    Side,
}

/// A tank as placed on the range.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TankSpec {
    /// `TankDef::id`.
    pub tank: String,
    #[serde(default)]
    pub facing: Facing,
    /// Where the origin of its section is, mm.
    pub at: V2,
    /// Numbers of the dummies that came with it. (They are ordinary dummies; this is only for
    /// moving and removing them together.)
    #[serde(default)]
    pub crew: Vec<usize>,
}

/// A shape of one material: what the grid is filled with.
#[derive(Clone, Debug, PartialEq)]
pub struct Solid {
    pub shape: Shape,
    /// (`AIR`: a hole through what comes before it.)
    pub material: MatId,
    pub from: Origin,
    /// How deep something is in it, where it has an outside.
    pub depth: Option<Depth>,
}

/// What a solid is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Armor(usize),
    Module(usize),
}

impl TankDef {
    pub fn from_ron(text: &str) -> Result<Self, String> {
        ron::from_str(text).map_err(|e| e.to_string())
    }

    /// Puts the modules the cut across makes of the running gear after the section's own (again,
    /// if it had them already). Call it after changing `running_gear`.
    pub fn fit_running_gear(&mut self) {
        self.side.modules.retain(|m| !m.kind.is_gear());
        self.front.modules.retain(|m| !m.kind.is_gear());
        if let Some(g) = &self.running_gear {
            self.side.modules.extend(g.across());
        }
    }

    pub fn section(&self, f: Facing) -> &Section {
        match f {
            Facing::Front => &self.front,
            Facing::Side => &self.side,
        }
    }

    /// The calibre of its gun, mm: what its rounds are made for. (Only a cut along the gun shows
    /// its barrel.) None if neither shows one.
    pub fn calibre(&self) -> Option<f64> {
        self.front.calibre().or(self.side.calibre())
    }

    pub fn section_mut(&mut self, f: Facing) -> &mut Section {
        match f {
            Facing::Front => &mut self.front,
            Facing::Side => &mut self.side,
        }
    }

    pub fn validate(&self, data: &GameData) -> Result<(), String> {
        if let Some(g) = &self.running_gear {
            g.validate(data)
                .map_err(|e| format!("tank {}: {e}", self.id))?;
        }
        let made = self
            .running_gear
            .as_ref()
            .map_or(Vec::new(), |g| g.across());
        let gear = |s: &Section| -> Vec<Module> {
            s.modules
                .iter()
                .filter(|m| m.kind.is_gear())
                .cloned()
                .collect()
        };
        if gear(&self.side) != made || !gear(&self.front).is_empty() {
            return Err(format!(
                "tank {}: tracks and wheels come from its running gear",
                self.id
            ));
        }
        for (name, s) in [("front", &self.front), ("side", &self.side)] {
            s.validate(data)
                .map_err(|e| format!("tank {} ({name}): {e}", self.id))?;
        }
        if let Some(o) = &self.outlines {
            for (view, parts) in [("front", &o.front), ("rear", &o.rear)] {
                if parts.is_empty() || parts.iter().any(|p| p.points.len() < 3) {
                    return Err(format!("tank {}: its outline from the {view}", self.id));
                }
            }
        }
        Ok(())
    }
}

/// Solids a section can have: owner numbers are handed out by tank (see `owner`), and the last
/// one is `owner::STOWED`.
pub const MAX_SOLIDS: usize = owner::STOWED;

impl Section {
    pub fn validate(&self, data: &GameData) -> Result<(), String> {
        for p in &self.armor {
            let at = |e: &str| format!("{}: {e}", p.name);
            match &p.fill {
                Fill::Solid(m) if data.material_id(m).is_none() => {
                    return Err(at(&format!("unknown material {m}")));
                }
                Fill::Recipe(r) if data.recipe(r).is_none() => {
                    return Err(at(&format!("unknown recipe {r}")));
                }
                Fill::Recipe(_) if p.outline.mm().is_none() => {
                    return Err(at("a polygon cannot have layers"));
                }
                _ => {}
            }
            let fits = match &p.outline {
                Outline::Plate { from, to, mm } => *mm > 0.0 && (*to - *from).len() > 0.0,
                Outline::Polygon(points) => points.len() >= 3,
                Outline::Arc { radius, mm, .. } => *mm > 0.0 && mm <= radius,
            };
            if !fits {
                return Err(at("there is nothing to it"));
            }
        }
        for b in &self.behind {
            let polygon = matches!(&b.shape, Shape::Polygon { points } if points.len() >= 3);
            let paint = b.paint.len() == 7
                && b.paint.starts_with('#')
                && b.paint[1..].chars().all(|c| c.is_ascii_hexdigit());
            if !(polygon || !matches!(b.shape, Shape::Polygon { .. })) || !paint {
                return Err(format!("behind the cut: {}", b.name));
            }
        }
        for m in &self.modules {
            if m.kind == ModuleKind::Barrel {
                return Err("a barrel belongs to a breech".into());
            }
            if data.material_id(&m.material).is_none() {
                return Err(format!("{:?}: unknown material {}", m.kind, m.material));
            }
            if matches!(&m.shape, Shape::Polygon { points } if points.len() < 3) {
                return Err(format!("{:?}: there is nothing to it", m.kind));
            }
            let tube = |b: &Barrel| b.length > 0.0 && b.bore > 0.0 && b.bore < b.outer;
            if !m.barrel.as_ref().is_none_or(tube) {
                return Err(format!("{:?}: its barrel is no tube", m.kind));
            }
            if m.rack.is_some() && m.kind != ModuleKind::AmmoRack {
                return Err(format!("{:?}: only an ammo rack holds rounds", m.kind));
            }
            if m.rack.as_ref().is_some_and(|r| r.holds.is_empty()) {
                return Err("an ammo rack that holds nothing".into());
            }
            if m.loaded.is_some() && m.barrel.is_none() {
                return Err(format!("{:?}: a round is loaded only into a gun", m.kind));
            }
            // (Named rounds are real rounds of the kinds held, of the gun's calibre.)
            let named = |id: &String, kind: RoundKind| {
                let all = &data.modules.rounds.named;
                let Some(n) = all.iter().find(|n| &n.id == id) else {
                    return Err(format!("{:?}: no round named {id}", m.kind));
                };
                if n.kind != kind {
                    return Err(format!("{:?}: {id} is not {kind:?}", m.kind));
                }
                Ok(n.caliber_mm)
            };
            if let Some(r) = m.rack.as_ref().filter(|r| !r.rounds.is_empty()) {
                if r.rounds.len() != r.holds.len() {
                    return Err(format!("{:?}: name every round it holds", m.kind));
                }
                for (id, &kind) in r.rounds.iter().zip(&r.holds) {
                    let cal = named(id, kind)?;
                    if self.calibre().is_some_and(|c| (c - cal).abs() > 1.0) {
                        return Err(format!("{:?}: {id} does not fit its gun", m.kind));
                    }
                }
            }
            if let Some(id) = &m.round {
                let Some(kind) = m.loaded else {
                    return Err(format!("{:?}: names a round but holds none", m.kind));
                };
                let cal = named(id, kind)?;
                if m.barrel
                    .as_ref()
                    .is_some_and(|b| (b.bore - cal).abs() > 1.0)
                {
                    return Err(format!("{:?}: {id} does not fit its gun", m.kind));
                }
            }
            let own = (m.parts.iter().map(|p| (&p.material, p.name.as_str())))
                .chain(m.casing.iter().map(|c| (&c.material, "casing")));
            for (mat, name) in own {
                if data.material_id(mat).is_none() {
                    return Err(format!("{:?} {name}: unknown material {mat}", m.kind));
                }
            }
            if m.casing
                .as_ref()
                .is_some_and(|c| c.mm.is_nan() || c.mm <= 0.0)
            {
                return Err(format!("{:?}: a casing with no wall", m.kind));
            }
            // (A vital part outside its module has none of its cells: it could never be hit.)
            let (lo, hi) = m.shape.bbox();
            for v in &m.critical {
                let (a, b) = v.shape.bbox();
                let inside = a.x >= lo.x - 1.0 && a.y >= lo.y - 1.0;
                if v.name.is_empty() || !(inside && b.x <= hi.x + 1.0 && b.y <= hi.y + 1.0) {
                    return Err(format!(
                        "{:?}: vital part {:?} is not in it",
                        m.kind, v.name
                    ));
                }
            }
        }
        for s in self.crew.iter().chain(&self.crew_behind) {
            if data.crew.role(&s.role).is_none() {
                return Err(format!("unknown role {}", s.role));
            }
            if data.crew.pose(&s.pose).is_none() {
                return Err(format!("unknown pose {}", s.pose));
            }
        }
        let n = self.solids(data).len();
        if n > MAX_SOLIDS {
            return Err(format!("{n} parts, {MAX_SOLIDS} at most"));
        }
        Ok(())
    }

    /// Everything in it as shapes of one material each: armor first, so where a module overlaps
    /// it the armor stays, and barrels last (see `first_barrel`), each after the hole it goes
    /// through. What the data does not know is left out.
    pub fn solids(&self, data: &GameData) -> Vec<Solid> {
        let mut out = Vec::new();
        for (i, p) in self.armor.iter().enumerate() {
            let mut add = |shape: Shape, depth: Option<Depth>, material: &str| {
                if let Some(material) = data.material_id(material) {
                    out.push(Solid {
                        shape,
                        material,
                        from: Origin::Armor(i),
                        depth,
                    });
                }
            };
            match &p.fill {
                Fill::Solid(m) => {
                    let mm = p.outline.mm().unwrap_or(0.0);
                    add(p.outline.shape(), p.outline.depth(0.0, mm), m)
                }
                Fill::Recipe(r) => {
                    let (Some(r), Some(mm)) = (data.recipe(r), p.outline.mm()) else {
                        continue;
                    };
                    let scale = mm / r.total_mm().max(1e-9);
                    let mut a = 0.0;
                    for l in &r.layers {
                        let b = a + l.mm * scale;
                        if let Some(m) = &l.material {
                            add(p.outline.between(a, b), p.outline.depth(a, b), m);
                        }
                        a = b;
                    }
                }
            }
        }
        for (i, m) in self.modules.iter().enumerate() {
            if let Some(material) = data.material_id(&m.material) {
                out.push(Solid {
                    shape: m.shape.clone(),
                    material,
                    from: Origin::Module(i),
                    depth: None,
                });
            }
        }
        for (i, m) in self.modules.iter().enumerate() {
            let (Some(b), Some(material)) = (&m.barrel, data.material_id(&m.material)) else {
                continue;
            };
            let walls = b.walls().map(|w| (w, material));
            for (shape, material) in std::iter::once((b.outline(), AIR)).chain(walls) {
                out.push(Solid {
                    shape,
                    material,
                    from: Origin::Module(i),
                    depth: None,
                });
            }
        }
        out
    }

    /// Which of its solids the barrels start at: from there on there is nothing else.
    pub fn first_barrel(solids: &[Solid]) -> usize {
        solids
            .iter()
            .position(|s| s.material == AIR)
            .unwrap_or(solids.len())
    }

    /// The bore of the first barrel in it, mm.
    pub fn calibre(&self) -> Option<f64> {
        self.modules
            .iter()
            .find_map(|m| m.barrel.as_ref().map(|b| b.bore))
    }

    /// Box round everything in it but the crew.
    pub fn bounds(&self) -> Option<(V2, V2)> {
        let armor = self.armor.iter().map(|p| p.outline.shape());
        let modules = self.modules.iter().flat_map(|m| m.shapes());
        Self::around(armor.chain(modules))
    }

    /// Box round its armor: without the barrels.
    pub fn hull_bounds(&self) -> Option<(V2, V2)> {
        Self::around(self.armor.iter().map(|p| p.outline.shape()))
    }

    fn around(shapes: impl Iterator<Item = Shape>) -> Option<(V2, V2)> {
        shapes.flat_map(|s| s.outline()).fold(None, |b, p| {
            let (lo, hi) = b.unwrap_or((p, p));
            Some((
                V2::new(lo.x.min(p.x), lo.y.min(p.y)),
                V2::new(hi.x.max(p.x), hi.y.max(p.y)),
            ))
        })
    }

    /// It alone on a grid of cells of `cell_mm`, racks filled, and where its origin is on that
    /// grid, mm. Solid number i owns its cells as i + 1. (`calibre` as in `mass_kg`.)
    pub fn on_grid(
        &self,
        data: &GameData,
        cell_mm: f32,
        calibre: Option<f64>,
    ) -> Option<(Grid, V2)> {
        let (lo, hi) = self.bounds()?;
        let margin = 4.0 * cell_mm as f64;
        let by = V2::new(margin, margin) - lo;
        let size = hi - lo;
        let cells = |mm: f64| ((mm + 2.0 * margin) / cell_mm as f64).ceil() as usize;
        let mut g = Grid::new(cells(size.x), cells(size.y), cell_mm);
        g.rasterize(&raster(&self.solids(data), by, |i| i as u16 + 1));
        let calibre = calibre.unwrap_or(data.modules.rounds.calibre_mm);
        crate::modules::fill_racks(&mut g, data, self, by, |i| i as u16 + 1, calibre);
        Some((g, by))
    }

    /// Mass for every metre across the picture, kg, measured with cells of `cell_mm`. (Where
    /// pieces overlap there is material only once, as on the range.) `calibre`: the tank's gun's,
    /// which makes its rounds (see `TankDef::calibre`).
    pub fn mass_kg(&self, data: &GameData, cell_mm: f32, calibre: Option<f64>) -> f64 {
        let Some((g, _)) = self.on_grid(data, cell_mm, calibre) else {
            return 0.0;
        };
        let cell_m3 = (cell_mm as f64 * 1e-3).powi(2);
        g.solid_cells()
            .map(|k| data.mat(g.mat[k]).density as f64 * g.cover[k] as f64 * cell_m3)
            .sum()
    }

    /// Armor along a line: every piece it goes through with the length of its way in it, mm.
    /// (Of a layered piece, without the gaps.)
    pub fn line_of_sight(&self, data: &GameData, from: V2, dir: V2) -> Vec<(usize, f64)> {
        let mut out: Vec<(usize, f64)> = Vec::new();
        for s in self.solids(data) {
            let Origin::Armor(i) = s.from else { continue };
            let mm = s.shape.chord_along(from, dir);
            if mm > 0.0 {
                match out.iter_mut().find(|o| o.0 == i) {
                    Some(o) => o.1 += mm,
                    None => out.push((i, mm)),
                }
            }
        }
        out
    }

    /// As `line_of_sight`, in the order in which the line meets them.
    pub fn armor_met(&self, data: &GameData, from: V2, dir: V2) -> Vec<(usize, f64)> {
        let mut met = self.line_of_sight(data, from, dir);
        let reach = |i: usize| {
            let shape = self.armor[i].outline.shape();
            shape.ray_hit(from, dir).unwrap_or(f64::MAX)
        };
        met.sort_by(|a, b| reach(a.0).total_cmp(&reach(b.0)));
        met
    }

    /// The dummies that sit in it when its origin is at `at` and `facing` is the side it is cut for.
    pub fn dummies(&self, facing: Facing, at: V2) -> Vec<DummySpec> {
        let seat = |s: &Seat| DummySpec {
            role: s.role.clone(),
            pose: s.pose.clone(),
            cut: Cut::of(facing),
            at: s.at + at,
        };
        self.crew.iter().map(seat).collect()
    }

    /// What is drawn behind the cut, in order: `behind`, then the crew off the cut (`crew_behind`),
    /// each part of each as a shape of its own in `CREW_BEHIND_PAINT`.
    pub fn drawn_behind(&self, crew: &crate::crew::CrewDef, facing: Facing) -> Vec<Behind> {
        let men = self.crew_behind.iter().flat_map(|s| {
            let spec = DummySpec {
                role: s.role.clone(),
                pose: s.pose.clone(),
                cut: Cut::of(facing),
                at: s.at,
            };
            let parts = crew.silhouette(&spec).into_iter().enumerate();
            parts.map(move |(n, points)| Behind {
                name: format!("{} ({n})", s.role),
                shape: Shape::Polygon { points },
                paint: CREW_BEHIND_PAINT.into(),
            })
        });
        self.behind.iter().cloned().chain(men).collect()
    }
}

/// The grey of a mannequin drawn behind the cut, sRGB (dimmed when drawn, as all that is behind).
pub const CREW_BEHIND_PAINT: &str = "#9A9DA1";

/// Solids as the grid takes them, moved by `by`, with the owner number of each.
pub fn raster(solids: &[Solid], by: V2, owner: impl Fn(usize) -> u16) -> Vec<(Shape, MatId, u16)> {
    let each = solids.iter().enumerate();
    each.map(|(i, s)| (shifted(&s.shape, by), s.material, owner(i)))
        .collect()
}

pub fn shifted(s: &Shape, by: V2) -> Shape {
    match s {
        Shape::Polygon { points } => Shape::Polygon {
            points: points.iter().map(|&p| p + by).collect(),
        },
        Shape::Arc {
            center,
            r_inner,
            r_outer,
            start_deg,
            end_deg,
        } => Shape::Arc {
            center: *center + by,
            r_inner: *r_inner,
            r_outer: *r_outer,
            start_deg: *start_deg,
            end_deg: *end_deg,
        },
    }
}

/// Owner numbers of cells: 0 for loose material, then the plates from 1, then the pieces of
/// terrain, then the tanks; each piece of terrain and each tank with a block of its own for its
/// solids.
pub mod owner {
    const TERRAIN: u16 = 0x6000;
    const TANKS: u16 = 0x8000;
    pub const PER_TANK: u16 = 256;
    /// The number among a tank's that is no solid's: the round in a gun's chamber and the water
    /// round the rounds of a wet rack. They are the tank's, but no module's (so they count
    /// neither as the breech nor as a rack).
    pub const STOWED: usize = PER_TANK as usize - 1;
    /// Tanks that fit on the range.
    pub const MAX_TANKS: usize = (TANKS / PER_TANK) as usize;
    pub const PER_TERRAIN: u16 = 64;
    /// Pieces of terrain that fit on the range.
    pub const MAX_TERRAIN: usize = ((TANKS - TERRAIN) / PER_TERRAIN) as usize;

    pub fn of_plate(i: usize) -> u16 {
        i as u16 + 1
    }

    pub fn of_terrain(piece: usize, solid: usize) -> u16 {
        TERRAIN + piece as u16 * PER_TERRAIN + solid as u16
    }

    /// The piece of terrain and which of its solids.
    pub fn terrain(owner: u16) -> Option<(usize, usize)> {
        let n = owner.checked_sub(TERRAIN).filter(|_| owner < TANKS)?;
        Some(((n / PER_TERRAIN) as usize, (n % PER_TERRAIN) as usize))
    }

    pub fn without_terrain(owner: u16, i: usize) -> u16 {
        match terrain(owner) {
            Some((t, _)) if t > i => owner - PER_TERRAIN,
            _ => owner,
        }
    }

    pub fn of_tank(tank: usize, solid: usize) -> u16 {
        TANKS + tank as u16 * PER_TANK + solid as u16
    }

    /// The plate with this number.
    pub fn plate(owner: u16) -> Option<usize> {
        (owner > 0 && owner < TERRAIN).then(|| owner as usize - 1)
    }

    /// The tank and which of its solids.
    pub fn tank(owner: u16) -> Option<(usize, usize)> {
        let n = owner.checked_sub(TANKS)?;
        Some(((n / PER_TANK) as usize, (n % PER_TANK) as usize))
    }

    /// Both are of the same tank, or neither is of any.
    pub fn same_tank(a: u16, b: u16) -> bool {
        tank(a).map(|t| t.0) == tank(b).map(|t| t.0)
    }

    /// The number once plate `i` is gone and those after it have moved up.
    pub fn without_plate(owner: u16, i: usize) -> u16 {
        match plate(owner) {
            Some(p) if p > i => owner - 1,
            _ => owner,
        }
    }

    pub fn without_tank(owner: u16, i: usize) -> u16 {
        match tank(owner) {
            Some((t, _)) if t > i => owner - PER_TANK,
            _ => owner,
        }
    }
}
