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
}

impl ModuleKind {
    /// What a module can be.
    pub const ALL: [ModuleKind; 6] = [
        ModuleKind::Engine,
        ModuleKind::Transmission,
        ModuleKind::Breech,
        ModuleKind::TurretRing,
        ModuleKind::AmmoRack,
        ModuleKind::FuelTank,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ModuleKind::Engine => "Engine",
            ModuleKind::Transmission => "Transmission",
            ModuleKind::Breech => "Gun breech",
            ModuleKind::TurretRing => "Turret ring",
            ModuleKind::AmmoRack => "Ammo rack",
            ModuleKind::FuelTank => "Fuel tank",
            ModuleKind::Barrel => "Gun barrel",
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
    /// Its vital parts (an engine's cylinder block and crankcase, a breech's breech block): with
    /// enough of one gone it no longer works, however much of the rest is left. Only its own cells
    /// inside them count.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub critical: Vec<Vital>,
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
}

/// How a rack keeps its rounds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stowage {
    /// In bins or clips, with air round them.
    #[default]
    Dry,
    /// In bins with water jackets: water round every round.
    Wet,
}

/// What an ammo rack holds, and how.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rack {
    /// The rounds in it, one after the other, over again as long as there is room.
    pub holds: Vec<RoundKind>,
    #[serde(default)]
    pub stowage: Stowage,
    /// A ready rack by the gun, rather than rounds stowed away.
    #[serde(default)]
    pub ready: bool,
    /// Brass cases (false: combustible ones, with nothing round the propellant).
    #[serde(default = "cased")]
    pub cased: bool,
}

fn cased() -> bool {
    true
}

impl Default for Rack {
    fn default() -> Self {
        Rack {
            holds: vec![RoundKind::Ap, RoundKind::He],
            stowage: Stowage::Dry,
            ready: false,
            cased: true,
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
    pub modules: Vec<Module>,
    pub crew: Vec<Seat>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TankDef {
    pub id: String,
    pub name: String,
    pub short: String,
    /// One line for the player.
    pub description: String,
    /// The colour the inside is painted, sRGB hex ("#RRGGBB"); only drawn (the back wall behind
    /// the cut), never simulated.
    #[serde(default)]
    pub interior_paint: Option<String>,
    /// Cut lengthwise: what a shot at its front meets.
    pub front: Section,
    /// Cut across: what a shot at its side meets.
    pub side: Section,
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
        for (name, s) in [("front", &self.front), ("side", &self.side)] {
            s.validate(data)
                .map_err(|e| format!("tank {} ({name}): {e}", self.id))?;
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
        for s in &self.crew {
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
        self.modules.iter().find_map(|m| m.barrel.as_ref().map(|b| b.bore))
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

    /// Mass for every metre across the picture, kg, measured with cells of `cell_mm`. (Where
    /// pieces overlap there is material only once, as on the range.) `calibre`: the tank's gun's,
    /// which makes its rounds (see `TankDef::calibre`).
    pub fn mass_kg(&self, data: &GameData, cell_mm: f32, calibre: Option<f64>) -> f64 {
        let Some((lo, hi)) = self.bounds() else {
            return 0.0;
        };
        let margin = 4.0 * cell_mm as f64;
        let by = V2::new(margin, margin) - lo;
        let size = hi - lo;
        let cells = |mm: f64| ((mm + 2.0 * margin) / cell_mm as f64).ceil() as usize;
        let mut g = Grid::new(cells(size.x), cells(size.y), cell_mm);
        g.rasterize(&raster(&self.solids(data), by, |i| i as u16 + 1));
        let calibre = calibre.unwrap_or(data.modules.rounds.calibre_mm);
        crate::modules::fill_racks(&mut g, data, self, by, |i| i as u16 + 1, calibre);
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
}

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
