//! What has become of a tank's modules, and what that does to the tank.
//!
//! A module is the cells that were rasterized from its shape. Its condition is the share of them
//! that is gone or broken, and nothing else: there are no hit points. This is the only place that
//! works it out, for the hover cards, the Damage view, objectives and the prediction alike. It
//! looks at cells through a function, so it works on the running sim and on a recording.

use crate::data::{AIR, GameData, MatId};
use crate::geom::{Shape, V2};
use crate::grid::Grid;
use crate::tank::{
    Barrel, Lie, Load, Module, ModuleKind, RoundKind, Section, Stowage, TankSpec, Vital, owner,
    shifted,
};
use serde::{Deserialize, Serialize};

/// modules.ron
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleRules {
    /// Shares of its cells lost from which a module is damaged and destroyed.
    pub damaged: f64,
    pub destroyed: f64,
    /// How much of a cell has to be whole still; with less it counts as broken.
    pub broken_below: f32,
    /// Share of the cells of a vital part (`Module::critical`) lost from which it is gone, and its
    /// module no longer works.
    pub vital: f64,
    pub rounds: Rounds,
    pub means: Vec<Meaning>,
    /// What it means that the barrel is cut through, however much of it is left.
    pub barrel_cut: String,
}

/// What rounds are made of and how big they are, in calibres of their gun (so the same for every
/// tank): a case of propellant with the shot in its mouth. They lie side by side along the longer
/// side of a rack, shortened alike where a rack is too short for them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rounds {
    /// Materials of the case, of the filler and of the water in a wet rack, and of the propellant
    /// in a gun's chamber. (In a rack it is the rack's own material.)
    pub case: String,
    pub propellant: String,
    pub filler: String,
    pub water: String,
    /// Round rounds stowed in a fuel tank (`Stowage::Fuel`).
    #[serde(default = "diesel")]
    pub fuel: String,
    /// The case: long and wide, calibres; its wall and its base, mm.
    pub case_long: f64,
    pub case_wide: f64,
    pub wall_mm: f64,
    pub base_mm: f64,
    /// The shot: long, and how much of that is inside the case, calibres.
    pub shot_long: f64,
    pub shot_in: f64,
    /// Room between rounds and round the edge of a rack, mm.
    pub gap_mm: f64,
    /// The real rounds the tanks stow, by name, for the drawing to paint each in its nation's
    /// colour code. (What one is made of comes from its kind, in `kinds`.)
    #[serde(default)]
    pub named: Vec<NamedRound>,
    /// Each nation's colour code for its rounds over the years, with its source: how the drawing
    /// paints the rounds in the racks and the shells the player fires (visual only).
    #[serde(default)]
    pub codes: Vec<ColourCode>,
    /// Calibre of the rounds of a tank whose gun is not in its data, mm.
    pub calibre_mm: f64,
    pub kinds: Vec<RoundDef>,
}

fn diesel() -> String {
    "fuel".into()
}

/// One kind of round.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoundDef {
    pub kind: RoundKind,
    /// Material of the shot.
    pub body: String,
    /// Its filler, if it has any: long and wide in calibres, and how far behind the nose it
    /// starts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler: Option<(f64, f64, f64)>,
    /// A part of the shot of another material, over its body and filler: a HEAT round's copper
    /// cone, the dart in an APFSDS round's sabot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub core: Option<Core>,
    /// How far behind the nose the shot is hollow inside a wall one cell thick (a HEAT round's
    /// stand-off nose), calibres.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hollow: Option<f64>,
}

/// A real round a tank stows (modules.ron's `rounds.named`): a rack or a breech names it by its id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamedRound {
    pub id: String,
    /// Its designation, as written in its army.
    pub name: String,
    /// Whose round it is (the nation whose colour code it is painted in).
    pub nation: String,
    pub kind: RoundKind,
    pub caliber_mm: f64,
    /// When it entered service (the source is noted in the data): with its nation, the colour code
    /// it is painted in.
    pub year: u16,
    /// The same round in shells.ron, where the player can fire it too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shell: Option<String>,
}

/// What a round is, as its colour code tells rounds apart: solid shot of any kind (AP, APC,
/// APCBC, APCR, APFSDS), shot with a small burster (APHE: painted like AP and told apart by its
/// markings, decision 19), high explosive, HEAT and HESH.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PaintClass {
    #[serde(rename = "AP")]
    Ap,
    #[serde(rename = "APHE")]
    Aphe,
    #[serde(rename = "HE")]
    He,
    #[serde(rename = "HEAT")]
    Heat,
    #[serde(rename = "HESH")]
    Hesh,
}

impl PaintClass {
    pub fn of_kind(k: RoundKind) -> Self {
        match k {
            RoundKind::Ap | RoundKind::Apfsds => PaintClass::Ap,
            RoundKind::Aphe => PaintClass::Aphe,
            RoundKind::He => PaintClass::He,
            RoundKind::Heat => PaintClass::Heat,
        }
    }

    /// What a shell the player fires is, from what it is made of: a squash head is HESH, a
    /// copper liner that does the work is HEAT, filler in a body of the AP rounds' steel is APHE,
    /// other filler HE, and anything without filler solid shot.
    pub fn of_shell(s: &crate::data::ShellDef, rounds: &Rounds) -> Self {
        let has = |m: &str| s.legend.iter().any(|e| e.material == m && e.penetrator);
        let ap_body = rounds.kinds.iter().find(|d| d.kind == RoundKind::Ap);
        if s.fuze.is_some_and(|f| f.squash) {
            PaintClass::Hesh
        } else if has("copper") {
            PaintClass::Heat
        } else if !has(&rounds.filler) {
            PaintClass::Ap
        } else if ap_body.is_some_and(|d| has(&d.body)) {
            PaintClass::Aphe
        } else {
            PaintClass::He
        }
    }
}

/// A nation's colour code for its rounds over some years (modules.ron's `rounds.codes`), with its
/// source. Visual only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ColourCode {
    /// Whose rounds it paints (`NamedRound::nation`, `ShellDef::nation`).
    pub nations: Vec<String>,
    /// The years of entering service it covers, both included (`NamedRound::year`).
    pub years: (u16, u16),
    /// Where it comes from, and what in it is assumed.
    pub source: String,
    pub classes: Vec<ClassPaint>,
}

/// How a code paints one class of round: its body, the stencilled markings (drawn as a band round
/// the body a little behind its middle, as on the Rounds board), and a coloured band of its own
/// nearer the nose where the code has one. "#RRGGBB", sRGB.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassPaint {
    pub class: PaintClass,
    pub body: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub marks: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub band: Option<String>,
}

/// Where the markings and the band sit on a round, shares of its length from the base.
pub const MARKS_AT: (f64, f64) = (0.51, 0.58);
pub const BAND_AT: (f64, f64) = (0.63, 0.68);

/// sRGB "#RRGGBB" as components 0..1.
pub fn hex_colour(s: &str) -> Result<(f32, f32, f32), String> {
    let h = s
        .strip_prefix('#')
        .filter(|h| h.len() == 6 && h.is_ascii())
        .ok_or(format!("{s}: not #RRGGBB"))?;
    let c = |i: usize| {
        u8::from_str_radix(&h[i..i + 2], 16)
            .map(|v| v as f32 / 255.0)
            .map_err(|_| format!("{s}: not #RRGGBB"))
    };
    Ok((c(0)?, c(2)?, c(4)?))
}

impl Rounds {
    /// The colour code a round of `nation` that entered service in `year` is painted in, for its
    /// class.
    pub fn code(&self, nation: &str, year: u16, class: PaintClass) -> Option<&ClassPaint> {
        self.codes
            .iter()
            .filter(|c| c.nations.iter().any(|n| n == nation))
            .filter(|c| (c.years.0..=c.years.1).contains(&year))
            .find_map(|c| c.classes.iter().find(|p| p.class == class))
    }

    /// The paint of such a round `length_mm` long, base to nose (the last band listed wins).
    pub fn paint(
        &self,
        nation: &str,
        year: u16,
        class: PaintClass,
        length_mm: f64,
    ) -> Option<Vec<crate::data::PaintBand>> {
        let p = self.code(nation, year, class)?;
        let band = |(a, b): (f64, f64), c: &str| {
            hex_colour(c).ok().map(|colour| crate::data::PaintBand {
                from_mm: a * length_mm,
                to_mm: b * length_mm,
                colour,
            })
        };
        let mut out = vec![band((0.0, 1.0), &p.body)?];
        out.extend(p.marks.as_deref().and_then(|c| band(MARKS_AT, c)));
        out.extend(p.band.as_deref().and_then(|c| band(BAND_AT, c)));
        Some(out)
    }

    /// The paint of the named round `id` whose shot is `length_mm` long.
    pub fn named_paint(&self, id: &str, length_mm: f64) -> Option<Vec<crate::data::PaintBand>> {
        let n = self.named.iter().find(|n| n.id == id)?;
        self.paint(&n.nation, n.year, PaintClass::of_kind(n.kind), length_mm)
    }
}

/// A part of a round's shot of a material of its own: long and wide in calibres, and how far
/// behind the nose it starts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Core {
    pub material: String,
    pub long: f64,
    pub wide: f64,
    pub from: f64,
}

/// What the condition of a module means for the tank.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Meaning {
    pub kind: ModuleKind,
    pub intact: String,
    pub damaged: String,
    pub destroyed: String,
    /// What it means that a vital part of it is gone, after its name.
    pub disabled: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModuleCondition {
    Intact,
    Damaged,
    Destroyed,
}

impl ModuleCondition {
    pub fn label(self) -> &'static str {
        match self {
            ModuleCondition::Intact => "intact",
            ModuleCondition::Damaged => "damaged",
            ModuleCondition::Destroyed => "destroyed",
        }
    }
}

impl ModuleRules {
    /// The condition of a module that has lost this share of its cells.
    pub fn condition(&self, lost: f64) -> ModuleCondition {
        match lost {
            x if x >= self.destroyed => ModuleCondition::Destroyed,
            x if x >= self.damaged => ModuleCondition::Damaged,
            _ => ModuleCondition::Intact,
        }
    }

    /// What a vital part gone means for the tank, in a few words.
    pub fn disabled(&self, kind: ModuleKind) -> &str {
        self.means
            .iter()
            .find(|m| m.kind == kind)
            .map_or("", |m| &m.disabled)
    }

    /// What that means for the tank, in a few words.
    pub fn meaning(&self, kind: ModuleKind, c: ModuleCondition) -> &str {
        let Some(m) = self.means.iter().find(|m| m.kind == kind) else {
            return "";
        };
        match c {
            ModuleCondition::Intact => &m.intact,
            ModuleCondition::Damaged => &m.damaged,
            ModuleCondition::Destroyed => &m.destroyed,
        }
    }

    pub(crate) fn validate(&self, data: &GameData) -> Result<(), String> {
        if !(0.0 < self.damaged && self.damaged <= self.destroyed && self.destroyed <= 1.0) {
            return Err("modules.ron: damaged must come before destroyed".into());
        }
        if !(0.0 < self.vital && self.vital <= 1.0) {
            return Err("modules.ron: vital must be a share".into());
        }
        let r = &self.rounds;
        let bodies = r.kinds.iter().map(|k| &k.body);
        let cores = r
            .kinds
            .iter()
            .filter_map(|k| k.core.as_ref().map(|c| &c.material));
        for m in [&r.case, &r.filler, &r.water, &r.fuel, &r.propellant]
            .into_iter()
            .chain(bodies)
            .chain(cores)
        {
            if data.material_id(m).is_none() {
                return Err(format!("modules.ron: unknown material {m}"));
            }
        }
        let sizes = [
            r.case_long,
            r.case_wide,
            r.shot_long,
            r.wall_mm,
            r.base_mm,
            r.calibre_mm,
        ];
        if !(sizes.iter().all(|&v| v > 0.0) && r.shot_in < r.shot_long && r.gap_mm >= 0.0) {
            return Err("modules.ron: rounds need a size".into());
        }
        for (i, n) in r.named.iter().enumerate() {
            if r.named[..i].iter().any(|o| o.id == n.id) {
                return Err(format!("modules.ron: two rounds named {}", n.id));
            }
            if n.caliber_mm.is_nan() || n.caliber_mm <= 0.0 || n.nation.is_empty() {
                return Err(format!(
                    "modules.ron: round {} needs a calibre and a nation",
                    n.id
                ));
            }
            if let Some(s) = &n.shell
                && !data.shells.iter().any(|d| &d.id == s)
            {
                return Err(format!("modules.ron: round {}: no shell {s}", n.id));
            }
            let class = PaintClass::of_kind(n.kind);
            if r.code(&n.nation, n.year, class).is_none() {
                return Err(format!(
                    "modules.ron: no colour code for round {} ({} {}, {class:?})",
                    n.id, n.nation, n.year
                ));
            }
        }
        for c in &r.codes {
            let what = format!("modules.ron: colour code {:?} {:?}", c.nations, c.years);
            if c.nations.is_empty() || c.years.0 > c.years.1 || c.source.trim().is_empty() {
                return Err(format!("{what}: needs nations, years and a source"));
            }
            for p in &c.classes {
                let colours = [Some(&p.body), p.marks.as_ref(), p.band.as_ref()];
                for h in colours.into_iter().flatten() {
                    hex_colour(h).map_err(|e| format!("{what}: {e}"))?;
                }
            }
            // (Decision 19: shot with a burster is painted like plain shot of its code, and told
            // apart only by its markings.)
            let of = |k| c.classes.iter().find(|p| p.class == k);
            if let (Some(ap), Some(aphe)) = (of(PaintClass::Ap), of(PaintClass::Aphe))
                && (ap.body != aphe.body || (&ap.marks, &ap.band) == (&aphe.marks, &aphe.band))
            {
                return Err(format!(
                    "{what}: APHE must be painted like AP, with other markings"
                ));
            }
        }
        for k in RoundKind::ALL {
            let Some(d) = r.kinds.iter().find(|d| d.kind == k) else {
                return Err(format!(
                    "modules.ron: nothing says what a round of {k:?} is"
                ));
            };
            if d.filler
                .is_some_and(|(long, wide, nose)| nose + long > r.shot_long || wide >= 1.0)
            {
                return Err(format!(
                    "modules.ron: the filler of {k:?} is bigger than its shot"
                ));
            }
            if d.core.as_ref().is_some_and(|c| {
                c.from + c.long > r.shot_long || c.wide > 1.0 || c.long <= 0.0 || c.wide <= 0.0
            }) {
                return Err(format!(
                    "modules.ron: the core of {k:?} is bigger than its shot"
                ));
            }
            if d.hollow.is_some_and(|h| !(0.0..r.shot_long).contains(&h)) {
                return Err(format!(
                    "modules.ron: the hollow nose of {k:?} is longer than its shot"
                ));
            }
        }
        match ModuleKind::ALL
            .iter()
            .chain(&ModuleKind::GEAR)
            .chain(&[ModuleKind::Barrel])
            .find(|k| !self.means.iter().any(|m| m.kind == **k))
        {
            Some(k) => Err(format!("modules.ron: nothing says what {k:?} means")),
            None => Ok(()),
        }
    }
}

/// A round in a rack or in a gun's chamber, as `fill_racks` lays it: which of the section's
/// modules holds it, what it is, and the corners of the box its shot fills, in the frame of the
/// grid (round it). For the drawing, which paints each shot by what it is (Rounds board). Charges
/// stowed alone have no shot and are not here; rounds lying across the cut are only rings of
/// case (`rings`).
#[derive(Clone, Debug, PartialEq)]
pub struct Stowed {
    pub module: usize,
    pub kind: RoundKind,
    /// Which real round it is: an id in modules.ron's `rounds.named` (None where the tank does not
    /// say).
    pub round: Option<String>,
    pub shot: [V2; 4],
}

/// The rounds `fill_racks` puts into `section` at `at`, for a gun of `calibre` mm (the same at
/// every cell size), and the rings of those lying across the cut, by module: middle and radius.
pub fn stowed(
    data: &GameData,
    section: &Section,
    at: V2,
    calibre: f64,
) -> (Vec<Stowed>, Vec<(usize, V2, f64)>) {
    let rounds = &data.modules.rounds;
    let Some(mats) = Mats::of(data, rounds) else {
        return Default::default();
    };
    let lay = Lay {
        mats: &mats,
        rounds,
        calibre,
    };
    let (mut shots, mut rings) = (Vec::new(), Vec::new());
    for (n, m) in section.modules.iter().enumerate() {
        // (The rounds of a rack follow its `holds`, and so its `rounds`, over and over.)
        let (laid, ring, names): (Vec<Round>, _, Vec<String>) = match m.kind {
            ModuleKind::AmmoRack => {
                let (laid, ring, rack) = lay.rack(m, at);
                (laid, ring, rack.rounds.clone())
            }
            ModuleKind::Breech => (
                lay.chamber(m, at).into_iter().collect(),
                Vec::new(),
                m.round.iter().cloned().collect(),
            ),
            _ => continue,
        };
        let name = |k: usize| (!names.is_empty()).then(|| names[k % names.len()].clone());
        let has_shot = laid.into_iter().enumerate().filter(|(_, r)| r.shot > 0.0);
        shots.extend(has_shot.map(|(k, r)| Stowed {
            module: n,
            kind: r.kind,
            round: name(k),
            shot: r.shot_box(),
        }));
        rings.extend(ring.into_iter().map(|(o, rad)| (n, o, rad)));
    }
    (shots, rings)
}

/// Put rounds into every ammo rack of a section that is on the grid, and one into the chamber of
/// every gun that is loaded. `owner` gives the number of each solid's cells; `calibre` is the
/// tank's gun's, mm. (The rounds of a rack stay the rack's; what lies between them becomes air, or
/// water in a wet rack. That water and the round in a chamber get the number `owner::STOWED`.)
pub(crate) fn fill_racks(
    grid: &mut Grid,
    data: &GameData,
    section: &Section,
    at: V2,
    owner: impl Fn(usize) -> u16,
    calibre: f64,
) {
    let rounds = &data.modules.rounds;
    let Some(mats) = Mats::of(data, rounds) else {
        return;
    };
    let mut seen = Vec::new();
    for (n, s) in section.solids(data).iter().enumerate() {
        let crate::tank::Origin::Module(m) = s.from else {
            continue;
        };
        // (A breech's first solid is the block, the barrel comes after it.)
        if seen.contains(&m) {
            continue;
        }
        seen.push(m);
        let module = &section.modules[m];
        paint_parts(grid, data, module, owner(n), at);
        let stowed = owner(crate::tank::owner::STOWED);
        let fill = Fill {
            grid: &mut *grid,
            owner: owner(n),
            stowed,
            mats: &mats,
            rounds,
            calibre,
        };
        match module.kind {
            ModuleKind::AmmoRack => fill.rack(module, s.material, at),
            ModuleKind::Breech => fill.chamber(module, at),
            _ => {}
        }
    }
}

/// Give the cells of a module that its casing and its parts cover their own material: they stay
/// the module's (number `own` on the grid), the module at `at`. The casing is as many whole cells
/// thick as its wall needs (at least one), so it weighs about the same at every cell size.
fn paint_parts(grid: &mut Grid, data: &GameData, module: &Module, own: u16, at: V2) {
    if module.parts.is_empty() && module.casing.is_none() {
        return;
    }
    let cell = grid.cell_mm as f64;
    let casing = module.casing.as_ref().and_then(|c| {
        let band = cell * (c.mm / cell).ceil().max(1.0) + 1e-6;
        Some((data.material_id(&c.material)?, band))
    });
    let parts: Vec<(MatId, &Shape)> = (module.parts.iter())
        .filter_map(|p| Some((data.material_id(&p.material)?, &p.shape)))
        .collect();
    let (lo, hi) = module.shape.bbox();
    let first = |v: f64| (v / cell).floor().max(0.0) as usize;
    let (i0, j0) = (first(lo.x + at.x), first(lo.y + at.y));
    let (i1, j1) = (
        (first(hi.x + at.x) + 1).min(grid.w),
        (first(hi.y + at.y) + 1).min(grid.h),
    );
    for j in j0..j1 {
        for i in i0..i1 {
            let k = grid.idx(i, j);
            if grid.owner[k] != own || grid.mat[k] == AIR {
                continue;
            }
            let p = grid.center_mm(i, j) - at;
            let mut mat = None;
            if let Some((m, band)) = casing
                && module.shape.clearance(p) < band
            {
                mat = Some(m);
            }
            for (m, s) in &parts {
                if s.contains(p) {
                    mat = Some(*m);
                }
            }
            if let Some(m) = mat {
                grid.set_mat(k, m);
            }
        }
    }
}

/// The materials rounds are made of.
struct Mats {
    /// (The propellant of a gun's chamber; a rack's is its own material.)
    propellant: MatId,
    case: MatId,
    filler: MatId,
    water: MatId,
    fuel: MatId,
    /// The shot of each kind, as in `Rounds::kinds`, and its core if it has one.
    bodies: Vec<(RoundKind, MatId)>,
    cores: Vec<(RoundKind, MatId)>,
}

impl Mats {
    fn of(data: &GameData, r: &Rounds) -> Option<Mats> {
        let id = |m: &str| data.material_id(m);
        let bodies = r
            .kinds
            .iter()
            .map(|k| Some((k.kind, id(&k.body)?)))
            .collect::<Option<_>>()?;
        let cores = (r.kinds.iter())
            .filter_map(|k| Some((k.kind, k.core.as_ref()?)))
            .map(|(k, c)| Some((k, id(&c.material)?)))
            .collect::<Option<_>>()?;
        Some(Mats {
            cores,
            propellant: id(&r.propellant)?,
            case: id(&r.case)?,
            filler: id(&r.filler)?,
            water: id(&r.water)?,
            fuel: id(&r.fuel)?,
            bodies,
        })
    }
}

/// One round laid out: from its nose along `dir`, `v` across it from its axis. (mm)
#[derive(Clone, Copy, Debug)]
struct Round {
    nose: V2,
    dir: V2,
    /// Lengths along it: the shot, where the case starts, where it ends.
    shot: f64,
    case_from: f64,
    case_to: f64,
    /// Half widths: the case, the shot.
    case_r: f64,
    shot_r: f64,
    /// The filler: from, to (along), half width.
    filler: Option<(f64, f64, f64)>,
    /// The core: from, to (along), half width, and its material.
    core: Option<(f64, f64, f64, MatId)>,
    /// Hollow from the nose this far back, inside a wall of one cell.
    hollow: f64,
    body: MatId,
    kind: RoundKind,
}

/// What a round has at a place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Outside,
    Body,
    Filler,
    Core(MatId),
    /// Inside a hollow nose: air.
    Hollow,
    /// The case wall, and how much of the cell it fills.
    Case(f32),
    Powder,
}

impl Round {
    /// The same, as separate loading makes it: the shot alone (no case), or the charge alone (its
    /// case from the nose on, no shot).
    fn load(self, load: Load) -> Round {
        match load {
            Load::Fixed => self,
            Load::Shot => Round {
                case_from: self.shot,
                case_to: self.shot,
                ..self
            },
            Load::Charge => Round {
                shot: 0.0,
                case_from: 0.0,
                case_to: self.case_to - self.case_from,
                filler: None,
                core: None,
                hollow: 0.0,
                ..self
            },
        }
    }

    /// The corners of the box its shot fills, round it.
    fn shot_box(&self) -> [V2; 4] {
        let side = self.dir.perp() * self.shot_r;
        let end = self.nose + self.dir * self.shot;
        [self.nose + side, end + side, end - side, self.nose - side]
    }

    /// The corners of the box round it.
    fn corners(&self) -> [V2; 4] {
        let side = self.dir.perp() * self.case_r;
        let end = self.nose + self.dir * self.case_to;
        [self.nose + side, self.nose - side, end + side, end - side]
    }

    /// What is at `p`, for a cell of `cell` mm there. The cells of the case's edge are its wall
    /// (however thin it is, the powder is shut in by whole cells), the shot closes its mouth.
    fn at(&self, p: V2, cell: f64, r: &Rounds, cased: bool) -> Part {
        let d = p - self.nose;
        let (u, v) = (d.dot(self.dir), d.dot(self.dir.perp()).abs());
        if (0.0..self.shot).contains(&u) && v < self.shot_r {
            if u < self.hollow && u > cell && v < self.shot_r - cell {
                return Part::Hollow;
            }
            if let Some((a, b, w, m)) = self.core
                && (a..b).contains(&u)
                && v < w
            {
                return Part::Core(m);
            }
            let filled = self
                .filler
                .is_some_and(|(a, b, w)| (a..b).contains(&u) && v < w);
            return if filled { Part::Filler } else { Part::Body };
        }
        if !((self.case_from..self.case_to).contains(&u) && v < self.case_r) {
            return Part::Outside;
        }
        if !cased {
            return Part::Powder;
        }
        let thin = |mm: f64| (mm / cell).min(1.0) as f32;
        // (Each band a hair wider than it should be: a cell's middle that falls right on its edge
        // must not leave the powder open.)
        let band = |mm: f64| cell * (mm / cell).ceil().max(1.0) + 1e-6;
        if self.case_to - u <= band(r.base_mm) {
            Part::Case(thin(r.base_mm))
        } else if self.case_r - v <= band(0.0) || u - self.case_from <= band(0.0) {
            Part::Case(thin(r.wall_mm))
        } else {
            Part::Powder
        }
    }
}

/// Laying rounds out, before any cell is painted.
#[derive(Clone, Copy)]
struct Lay<'a> {
    mats: &'a Mats,
    rounds: &'a Rounds,
    calibre: f64,
}

impl Lay<'_> {
    /// A round of `kind` with its nose at `nose`, pointing back along `dir`, `scale` times as
    /// long as it should be, at most `wide` across.
    fn round(&self, kind: RoundKind, nose: V2, dir: V2, scale: f64, wide: f64) -> Round {
        let (r, c) = (self.rounds, self.calibre);
        let def = r.kinds.iter().find(|d| d.kind == kind);
        let body = self
            .mats
            .bodies
            .iter()
            .find(|b| b.0 == kind)
            .map_or(self.mats.case, |b| b.1);
        let shot = r.shot_long * c * scale;
        let case_from = (r.shot_long - r.shot_in) * c * scale;
        let case_r = 0.5 * (r.case_wide * c).min(wide);
        let shot_r = (0.5 * c).min(case_r);
        let filler = def.and_then(|d| d.filler).map(|(long, w, from)| {
            let a = from * c * scale;
            (a, a + long * c * scale, (0.5 * w * c).min(shot_r))
        });
        let cored = self.mats.cores.iter().find(|m| m.0 == kind);
        let core = def.and_then(|d| d.core.as_ref()).zip(cored).map(|(k, m)| {
            let a = k.from * c * scale;
            (
                a,
                a + k.long * c * scale,
                (0.5 * k.wide * c).min(shot_r),
                m.1,
            )
        });
        let hollow = def.and_then(|d| d.hollow).map_or(0.0, |h| h * c * scale);
        Round {
            nose,
            dir,
            shot,
            case_from,
            case_to: case_from + r.case_long * c * scale,
            case_r,
            shot_r,
            filler,
            core,
            hollow,
            body,
            kind,
        }
    }

    /// Lay the rounds out in the rack, the same places at every cell size: lying along the cut, rows
    /// of them along its longer side; standing, nose up, side by side; or lying across it, cut
    /// through their cases, in rows of rings (middle and radius). At most `Rack::count`, never more
    /// than fit.
    fn rack(&self, module: &Module, at: V2) -> (Vec<Round>, Vec<(V2, f64)>, crate::tank::Rack) {
        let rack = module.rack.clone().unwrap_or_default();
        let (r, c) = (self.rounds, self.calibre);
        let (lo, hi) = module.shape.bbox();
        let (lo, hi) = (lo + at, hi + at);
        let size = hi - lo;
        let most = rack.count.map_or(usize::MAX, |n| n as usize);
        let fits = |corners: &[V2]| corners.iter().all(|&p| module.shape.contains(p - at));
        let count =
            |space: f64, each: f64| ((space - r.gap_mm) / (each + r.gap_mm)).floor().max(1.0);
        let mut all = Vec::new();
        let mut rings = Vec::new();
        if rack.lie == Lie::Across {
            // (Each ring as wide as a case; rows from the bottom up, each from the small-x end.)
            let rad = 0.5 * r.case_wide * c;
            let (nx, ny) = (count(size.x, 2.0 * rad), count(size.y, 2.0 * rad));
            let (px, py) = (size.x / nx, size.y / ny);
            for b in 0..ny as usize {
                for a in 0..nx as usize {
                    let o = lo + V2::new((a as f64 + 0.5) * px, (b as f64 + 0.5) * py);
                    let box_ = [
                        V2::new(-rad, -rad),
                        V2::new(rad, -rad),
                        V2::new(rad, rad),
                        V2::new(-rad, rad),
                    ];
                    if rings.len() < most && fits(&box_.map(|d| o + d)) {
                        rings.push((o, rad));
                    }
                }
            }
        } else {
            let along_x = rack.lie == Lie::Along && size.x >= size.y;
            let (long, wide) = if along_x {
                (size.x, size.y)
            } else {
                (size.y, size.x)
            };
            let full = match rack.load {
                Load::Fixed => r.shot_long - r.shot_in + r.case_long,
                Load::Shot => r.shot_long,
                Load::Charge => r.case_long,
            } * c;
            let room = (long - 2.0 * r.gap_mm).max(0.25 * full);
            let scale = (room / full).min(1.0);
            let thick = (r.case_wide * c).min((wide - 2.0 * r.gap_mm).max(0.5 * c));
            let (n_long, n_wide) = (count(long, full * scale), count(wide, thick));
            let pitch = |space: f64, n: f64| space / n;
            let (p_long, p_wide) = (pitch(long, n_long), pitch(wide, n_wide));
            // (Lying, noses toward small x or small y; standing, noses up.)
            let up = rack.lie == Lie::Standing;
            let (dir, across, from) = if along_x {
                (V2::new(1.0, 0.0), V2::new(0.0, 1.0), lo)
            } else if up {
                (V2::new(0.0, -1.0), V2::new(1.0, 0.0), V2::new(lo.x, hi.y))
            } else {
                (V2::new(0.0, 1.0), V2::new(1.0, 0.0), lo)
            };
            for b in 0..n_wide as usize {
                for a in 0..n_long as usize {
                    let kind = rack.holds[all.len() % rack.holds.len()];
                    let start = 0.5 * (p_long - full * scale) + a as f64 * p_long;
                    let mid = (b as f64 + 0.5) * p_wide;
                    let nose = from + dir * start + across * mid;
                    let round = self.round(kind, nose, dir, scale, thick).load(rack.load);
                    // (Only rounds that lie wholly in the rack: one cut by its edge would leave
                    // its powder open.)
                    if all.len() < most && fits(&round.corners()) {
                        all.push(round);
                    }
                }
            }
        }
        (all, rings, rack)
    }

    /// The round in the chamber of a loaded gun: in the bore, from the breech on, at most half the
    /// barrel long, its base at the breech and its nose toward the muzzle.
    fn chamber(&self, module: &Module, at: V2) -> Option<Round> {
        let (Some(kind), Some(b)) = (module.loaded, module.barrel.as_ref()) else {
            return None;
        };
        let r = self.rounds;
        let c = self.calibre.min(b.bore);
        let full = (r.shot_long - r.shot_in + r.case_long) * c;
        let scale = (0.5 * b.length / full).min(1.0);
        let dir = b.dir() * -1.0;
        let nose = b.at + at - dir * (full * scale);
        let lay = Lay {
            calibre: c,
            ..*self
        };
        Some(lay.round(kind, nose, dir, scale, b.bore))
    }
}

/// Putting rounds into one module.
struct Fill<'a> {
    grid: &'a mut Grid,
    owner: u16,
    /// For the water of a wet rack and the round in a chamber.
    stowed: u16,
    mats: &'a Mats,
    rounds: &'a Rounds,
    calibre: f64,
}

impl Fill<'_> {
    fn lay(&self) -> Lay<'_> {
        Lay {
            mats: self.mats,
            rounds: self.rounds,
            calibre: self.calibre,
        }
    }

    fn rack(self, module: &Module, powder: MatId, at: V2) {
        let (all, rings, rack) = self.lay().rack(module, at);
        let r = self.rounds;
        let (lo, hi) = module.shape.bbox();
        let (lo, hi) = (lo + at, hi + at);
        let owner = self.owner;
        let between = match rack.stowage {
            Stowage::Dry => None,
            Stowage::Wet => Some(self.mats.water),
            Stowage::Fuel => Some(self.mats.fuel),
        };
        let case_body = self.mats.case;
        self.paint(
            lo,
            hi,
            |g, k| g.owner[k] == owner && g.mat[k] == powder,
            |p, cell| {
                let ring = rings.iter().find(|(o, rad)| (p - *o).len() < *rad);
                if let Some(&(o, rad)) = ring {
                    // (The cells of its edge are its wall: the powder is shut in by whole cells.)
                    // (A cell and a half: diagonally too, no powder cell touches the air.)
                    let edge = rad - (p - o).len() <= 1.5 * cell + 1e-6;
                    let part = match (rack.cased, edge) {
                        (true, true) => Part::Case((r.wall_mm / cell).min(1.0) as f32),
                        _ => Part::Powder,
                    };
                    return Fit::Round(part, case_body);
                }
                let mut parts = all
                    .iter()
                    .map(|round| (round, round.at(p, cell, r, rack.cased)));
                match parts.find(|(_, part)| *part != Part::Outside) {
                    Some((round, part)) => Fit::Round(part, round.body),
                    None => between.map_or(Fit::Air, Fit::Between),
                }
            },
            powder,
        );
    }

    /// A round in the chamber of a loaded gun (`Lay::chamber`).
    fn chamber(self, module: &Module, at: V2) {
        let (Some(round), Some(b)) = (self.lay().chamber(module, at), module.barrel.as_ref())
        else {
            return;
        };
        let r = self.rounds;
        let fill = Fill {
            owner: self.stowed,
            ..self
        };
        let ends = [round.nose, round.nose + round.dir * round.case_to];
        let out = V2::new(0.5 * b.bore, 0.5 * b.bore);
        let lo = V2::new(ends[0].x.min(ends[1].x), ends[0].y.min(ends[1].y)) - out;
        let hi = V2::new(ends[0].x.max(ends[1].x), ends[0].y.max(ends[1].y)) + out;
        let propellant = fill.mats.propellant;
        fill.paint(
            lo,
            hi,
            |g, k| g.mat[k] == AIR && g.owner[k] == 0,
            |p, cell| match round.at(p, cell, r, true) {
                Part::Outside => Fit::Keep,
                part => Fit::Round(part, round.body),
            },
            propellant,
        );
    }

    /// Paint the cells in `lo`..`hi` that `which` takes with what `what` says is at their
    /// middle (given the cell size).
    fn paint(
        self,
        lo: V2,
        hi: V2,
        which: impl Fn(&Grid, usize) -> bool,
        what: impl Fn(V2, f64) -> Fit,
        powder: MatId,
    ) {
        let g = self.grid;
        let cell = g.cell_mm as f64;
        let first = |v: f64| (v / cell).floor().max(0.0) as usize;
        let (i0, j0) = (first(lo.x), first(lo.y));
        let (i1, j1) = ((first(hi.x) + 1).min(g.w), (first(hi.y) + 1).min(g.h));
        for j in j0..j1 {
            for i in i0..i1 {
                let k = g.idx(i, j);
                if !which(g, k) {
                    continue;
                }
                let (mat, cover, owner) = match what(g.center_mm(i, j), cell) {
                    Fit::Keep => continue,
                    Fit::Air => {
                        g.clear_cell(i, j);
                        continue;
                    }
                    Fit::Between(m) => (m, 1.0, self.stowed),
                    Fit::Round(part, body) => match part {
                        Part::Outside => continue,
                        Part::Body => (body, 1.0, self.owner),
                        Part::Filler => (self.mats.filler, 1.0, self.owner),
                        Part::Core(m) => (m, 1.0, self.owner),
                        Part::Hollow => {
                            g.clear_cell(i, j);
                            continue;
                        }
                        Part::Case(f) => (self.mats.case, f, self.owner),
                        Part::Powder => (powder, 1.0, self.owner),
                    },
                };
                g.set_mat(k, mat);
                g.owner[k] = owner;
                g.cover[k] = cover;
                g.integ[k] = 1.0;
            }
        }
        if i1 > i0 && j1 > j0 {
            let (ci, cj) = ((i0 + i1) / 2, (j0 + j1) / 2);
            g.recompute_normals(ci, cj, (i1 - i0).max(j1 - j0) / 2 + 2);
        }
    }
}

/// What a cell becomes.
enum Fit {
    Keep,
    Air,
    Between(MatId),
    Round(Part, MatId),
}

/// The cells a module was made of when it was placed.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleCells {
    pub kind: ModuleKind,
    /// What the hover card calls it.
    pub name: &'static str,
    /// Which of the section's modules.
    pub index: usize,
    /// Owner number of its cells. (A barrel has two walls: the second has the next one.)
    pub owner: u16,
    /// Only for the barrel of a gun: where that is on the range.
    tube: Option<Barrel>,
    cell_mm: f64,
    /// Box round them, with a cell to spare: first column and row, columns and rows.
    i0: usize,
    j0: usize,
    w: usize,
    h: usize,
    /// How many there were.
    total: usize,
    /// Which places in the box count: those it was made of and the ones next to them (a plate that
    /// bulges moves its cells along).
    near: Vec<bool>,
    /// Its vital parts, by the places in the box of the cells it was made of inside each.
    vitals: Vec<VitalCells>,
}

/// The cells of a vital part of a module.
#[derive(Clone, Debug, PartialEq)]
struct VitalCells {
    name: String,
    /// Places in the module's box, by number. (Only these: a part's neighbours are the rest of the
    /// module, which must not stand in for it.)
    cells: Vec<u32>,
}

/// A vital part that is gone: of which of `TankState::modules`, and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct VitalHit {
    pub module: usize,
    pub name: String,
}

/// The modules of one tank on the range.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TankModules {
    pub modules: Vec<ModuleCells>,
}

/// What is in a cell: its owner and how sound it is. None for air.
pub type CellSeen = Option<(u16, f32)>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModuleState {
    pub kind: ModuleKind,
    pub index: usize,
    /// Share of its cells that is gone or broken.
    pub lost: f64,
    pub condition: ModuleCondition,
    /// One of its vital parts is gone.
    pub vital: bool,
    /// Largest share lost of any of its vital parts (0 if it has none).
    pub vital_lost: f64,
}

impl ModuleState {
    /// It no longer works: destroyed, or a vital part is gone.
    pub fn disabled(&self) -> bool {
        self.condition == ModuleCondition::Destroyed || self.vital
    }
}

/// One module as its hover card tells about it.
#[derive(Clone, Debug, PartialEq)]
pub struct ModuleCard {
    pub name: &'static str,
    pub condition: ModuleCondition,
    /// Share of its cells that is gone or broken.
    pub lost: f64,
    /// Its vital parts that are gone, by name.
    pub vital: Vec<String>,
    pub meaning: String,
}

/// What has become of a tank's modules.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TankState {
    pub modules: Vec<ModuleState>,
    /// The barrel is no longer in one piece from the breech to the muzzle.
    pub barrel_cut: bool,
    /// The vital parts that are gone.
    pub vitals: Vec<VitalHit>,
}

impl TankState {
    /// Is any module of this kind destroyed (by the share of its cells lost)?
    pub fn destroyed(&self, kind: ModuleKind) -> bool {
        let mut all = self.modules.iter();
        all.any(|m| m.kind == kind && m.condition == ModuleCondition::Destroyed)
    }

    /// Has any module of this kind stopped working: destroyed, or a vital part gone?
    pub fn disabled(&self, kind: ModuleKind) -> bool {
        self.modules.iter().any(|m| m.kind == kind && m.disabled())
    }

    /// The tank cannot move.
    pub fn engine_disabled(&self) -> bool {
        self.disabled(ModuleKind::Engine) || self.disabled(ModuleKind::Transmission)
    }

    /// The tank cannot move: its engine or transmission is out, or where the cut across meets the
    /// running gear, a track, a road wheel or its arm. (The engine alone is what a knockout asks
    /// for.)
    pub fn immobilized(&self) -> bool {
        self.engine_disabled() || ModuleKind::GEAR.iter().any(|&k| self.disabled(k))
    }

    /// The tank cannot fire, or not aim.
    pub fn gun_disabled(&self) -> bool {
        self.disabled(ModuleKind::Breech)
            || self.disabled(ModuleKind::TurretRing)
            || self.barrel_cut
    }

    /// The names of the vital parts of module `n` that are gone.
    pub fn vitals_of(&self, n: usize) -> impl Iterator<Item = &str> {
        self.vitals
            .iter()
            .filter(move |v| v.module == n)
            .map(|v| v.name.as_str())
    }
}

impl Grid {
    /// How whole a cell is, as it is drawn: 255 = undamaged, 0 = all crushed or eaten away.
    pub(crate) fn sound_code(&self, k: usize) -> u8 {
        let whole = (self.integ[k] - self.crush[k]).clamp(0.0, 1.0);
        (whole * (1.0 - self.eat[k].clamp(0.0, 1.0)) * 255.0).round() as u8
    }

    /// What is in a cell, as module states are worked out from. (Just as it is recorded, so that
    /// the sim and what is on screen never disagree.)
    pub fn seen(&self, i: usize, j: usize) -> CellSeen {
        let k = self.idx(i, j);
        (self.mat[k] != AIR).then(|| (self.owner[k], self.sound_code(k) as f32 / 255.0))
    }
}

impl ModuleCells {
    /// Find the cells of this one on the grid, within `lo` to `hi`. None if there are none (it may
    /// all be under armor).
    fn find(mut self, grid: &Grid, (lo, hi): (V2, V2), critical: &[Vital], at: V2) -> Option<Self> {
        let c = grid.cell_mm as f64;
        let first = |a: f64| ((a / c).floor() - 2.0).max(0.0) as usize;
        let (i0, j0) = (first(lo.x), first(lo.y));
        let last = |a: f64, n: usize| ((a / c).ceil() as usize + 2).min(n);
        let (i1, j1) = (last(hi.x.max(0.0), grid.w), last(hi.y.max(0.0), grid.h));
        let (w, h) = (i1.saturating_sub(i0), j1.saturating_sub(j0));
        let mut near = vec![false; w * h];
        let mut total = 0;
        for j in 0..h {
            for i in 0..w {
                if grid.seen(i0 + i, j0 + j).is_none_or(|s| !self.has(s.0)) {
                    continue;
                }
                total += 1;
                for y in j.saturating_sub(1)..(j + 2).min(h) {
                    for x in i.saturating_sub(1)..(i + 2).min(w) {
                        near[y * w + x] = true;
                    }
                }
            }
        }
        (self.i0, self.j0, self.w, self.h) = (i0, j0, w, h);
        (self.total, self.near) = (total, near);
        self.vitals = (critical.iter())
            .map(|v| {
                let shape = shifted(&v.shape, at);
                let cells = (0..w * h).filter(|&q| {
                    let (i, j) = (i0 + q % w, j0 + q / w);
                    let mid = V2::new(i as f64 + 0.5, j as f64 + 0.5) * c;
                    let own = grid.seen(i, j).is_some_and(|s| self.has(s.0));
                    own && shape.contains(mid)
                });
                VitalCells {
                    name: v.name.clone(),
                    cells: cells.map(|q| q as u32).collect(),
                }
            })
            .collect();
        (total > 0).then_some(self)
    }

    /// Across it, mm: a barrel's outer diameter (anything else is never thinner than its box).
    pub fn width_mm(&self) -> f64 {
        self.tube
            .as_ref()
            .map_or((self.w.min(self.h)) as f64 * self.cell_mm, |b| b.outer)
    }

    /// Where its cells were looked for (they cannot be anywhere else in the grid): first column and
    /// row, columns and rows.
    pub fn place(&self) -> (usize, usize, usize, usize) {
        (self.i0, self.j0, self.w, self.h)
    }

    /// The edges of its cells in the grid as they are now (between one of them and anything else),
    /// mm: so what is gone takes its outline with it. Edges that run on are one line.
    pub fn outline(&self, seen: impl Fn(usize, usize) -> CellSeen) -> Vec<(V2, V2)> {
        let (w, h, c) = (self.w, self.h, self.cell_mm);
        let mut own = vec![false; w * h];
        for (q, o) in own.iter_mut().enumerate() {
            *o = seen(self.i0 + q % w, self.j0 + q / w).is_some_and(|s| self.has(s.0));
        }
        // A barrel is one tube: its bore is inside it where there is wall on both sides.
        if let Some(b) = &self.tube {
            let across = b.dir().perp();
            let walls = own.clone();
            let wall = |p: V2| {
                let (x, y) = (
                    (p.x / c).floor() - self.i0 as f64,
                    (p.y / c).floor() - self.j0 as f64,
                );
                let inside = x >= 0.0 && y >= 0.0 && (x as usize) < w && (y as usize) < h;
                inside && walls[y as usize * w + x as usize]
            };
            let reach = (b.outer / c).ceil() as usize;
            for (q, o) in own.iter_mut().enumerate().filter(|o| !*o.1) {
                let p = V2::new(
                    (self.i0 + q % w) as f64 + 0.5,
                    (self.j0 + q / w) as f64 + 0.5,
                ) * c;
                let side = |s: f64| (1..=reach).any(|n| wall(p + across * (s * n as f64 * c)));
                *o = side(1.0) && side(-1.0);
            }
        }
        let at = |x: usize, y: usize| V2::new((self.i0 + x) as f64, (self.j0 + y) as f64) * c;
        let mine = |x: isize, y: isize| {
            let inside = x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h;
            inside && own[y as usize * w + x as usize]
        };
        let mut out = Vec::new();
        // Along the rows (an edge below row y), then along the columns (left of column x).
        for y in 0..=h as isize {
            let mut from = None;
            for x in 0..=w as isize {
                let edge = x < w as isize && mine(x, y - 1) != mine(x, y);
                match (edge, from) {
                    (true, None) => from = Some(x),
                    (false, Some(a)) => {
                        out.push((at(a as usize, y as usize), at(x as usize, y as usize)));
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        for x in 0..=w as isize {
            let mut from = None;
            for y in 0..=h as isize {
                let edge = y < h as isize && mine(x - 1, y) != mine(x, y);
                match (edge, from) {
                    (true, None) => from = Some(y),
                    (false, Some(a)) => {
                        out.push((at(x as usize, a as usize), at(x as usize, y as usize)));
                        from = None;
                    }
                    _ => {}
                }
            }
        }
        out
    }

    /// Its vital parts: name, and how many cells of it were found in each.
    pub fn vitals(&self) -> impl Iterator<Item = (&str, usize)> {
        self.vitals.iter().map(|v| (v.name.as_str(), v.cells.len()))
    }

    /// Are the cells of this owner its?
    pub fn has(&self, owner: u16) -> bool {
        owner == self.owner || (self.tube.is_some() && owner == self.owner + 1)
    }

    /// Share of its cells that is gone or broken.
    fn lost(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> f64 {
        let mut left = 0usize;
        for (q, _) in self.near.iter().enumerate().filter(|n| *n.1) {
            let cell = seen(self.i0 + q % self.w, self.j0 + q / self.w);
            left += cell.is_some_and(|(o, sound)| self.has(o) && sound >= broken_below) as usize;
        }
        1.0 - (left as f64 / self.total as f64).min(1.0)
    }

    fn state(&self, rules: &ModuleRules, seen: &impl Fn(usize, usize) -> CellSeen) -> ModuleState {
        let lost = self.lost(seen, rules.broken_below);
        let vital_lost = self
            .vitals_lost(rules, seen)
            .map(|v| v.1)
            .fold(0.0, f64::max);
        ModuleState {
            kind: self.kind,
            index: self.index,
            lost,
            condition: rules.condition(lost),
            vital: self.vitals_gone(rules, seen).next().is_some(),
            vital_lost,
        }
    }

    /// Each of its vital parts that has any cells: its name, and the share of them gone or broken.
    fn vitals_lost<'a>(
        &'a self,
        rules: &ModuleRules,
        seen: &'a impl Fn(usize, usize) -> CellSeen,
    ) -> impl Iterator<Item = (&'a str, f64)> {
        let broken_below = rules.broken_below;
        let parts = self.vitals.iter().filter(|v| !v.cells.is_empty());
        parts.map(move |v| {
            let left = v.cells.iter().filter(|&&q| {
                let q = q as usize;
                let cell = seen(self.i0 + q % self.w, self.j0 + q / self.w);
                cell.is_some_and(|(o, sound)| self.has(o) && sound >= broken_below)
            });
            let lost = 1.0 - left.count() as f64 / v.cells.len() as f64;
            (v.name.as_str(), lost)
        })
    }

    /// Its vital parts that are gone: those that have lost `ModuleRules::vital` of their cells (or
    /// more). One that had no cells in the grid (all under armor) is never gone.
    fn vitals_gone<'a>(
        &'a self,
        rules: &ModuleRules,
        seen: &'a impl Fn(usize, usize) -> CellSeen,
    ) -> impl Iterator<Item = &'a str> {
        let share = rules.vital;
        let lost = self.vitals_lost(rules, seen);
        lost.filter_map(move |(name, lost)| (lost >= share).then_some(name))
    }

    /// If it is a barrel: is there no way left along it, through sound cells, from its breech end to
    /// its muzzle end? (It is hollow: either wall will do, and where it goes through the mantlet
    /// that holds it together too, so the cells of the whole tank count. A barrel that has come off
    /// is a loose body, and no longer in the grid.)
    fn cut(&self, seen: &impl Fn(usize, usize) -> CellSeen, broken_below: f32) -> bool {
        let Some(b) = &self.tube else {
            return false;
        };
        let (w, h) = (self.w, self.h);
        let dir = b.dir();
        let c = self.cell_mm;
        let sound = |x: usize, y: usize| {
            let cell = seen(self.i0 + x, self.j0 + y);
            cell.is_some_and(|(o, s)| owner::same_tank(o, self.owner) && s >= broken_below)
        };
        // How far along the barrel a cell is, if it is on it, mm.
        let along = |x: usize, y: usize| {
            let p = V2::new((self.i0 + x) as f64 + 0.5, (self.j0 + y) as f64 + 0.5) * c - b.at;
            (p.dot(dir.perp()).abs() <= 0.5 * b.outer + c).then(|| p.dot(dir))
        };
        // (Some of it may stick in the breech, and its ends do not lie on the edges of cells.)
        let (near, far) = (2.0 * c, b.length - 2.0 * c);
        let mut been = vec![false; w * h];
        let mut next: Vec<(usize, usize)> = Vec::new();
        for y in 0..h {
            for x in 0..w {
                if along(x, y).is_some_and(|a| a <= near) && sound(x, y) {
                    been[y * w + x] = true;
                    next.push((x, y));
                }
            }
        }
        while let Some((x, y)) = next.pop() {
            if along(x, y).is_some_and(|a| a >= far) {
                return false;
            }
            for q in y.saturating_sub(1)..(y + 2).min(h) {
                for p in x.saturating_sub(1)..(x + 2).min(w) {
                    if !been[q * w + p] && along(p, q).is_some() && sound(p, q) {
                        been[q * w + p] = true;
                        next.push((p, q));
                    }
                }
            }
        }
        true
    }

    /// Is this cell its, or was it?
    fn holds(&self, i: usize, j: usize) -> bool {
        let (Some(x), Some(y)) = (i.checked_sub(self.i0), j.checked_sub(self.j0)) else {
            return false;
        };
        x < self.w && y < self.h && self.near[y * self.w + x]
    }
}

impl TankModules {
    /// The modules of tank `t`, which has just been put on the grid.
    pub(crate) fn find(grid: &Grid, data: &GameData, t: usize, spec: &TankSpec) -> Self {
        let Some(def) = data.tank(&spec.tank) else {
            return Self::default();
        };
        let section = def.section(spec.facing);
        let solids = section.solids(data);
        let tubes = Section::first_barrel(&solids);
        let mut modules = Vec::new();
        let mut add = |n: usize, m: usize, shape: &Shape, tube: Option<Barrel>| {
            let one = ModuleCells {
                kind: match tube {
                    Some(_) => ModuleKind::Barrel,
                    None => section.modules[m].kind,
                },
                name: match tube {
                    Some(_) => ModuleKind::Barrel.label(),
                    None => section.modules[m].name(),
                },
                index: m,
                owner: owner::of_tank(t, n),
                tube,
                cell_mm: grid.cell_mm as f64,
                i0: 0,
                j0: 0,
                w: 0,
                h: 0,
                total: 0,
                near: Vec::new(),
                vitals: Vec::new(),
            };
            let (lo, hi) = shape.bbox();
            // (A barrel is not the breech: the breech's vital parts are the breech's.)
            let critical = match one.tube {
                None => section.modules[m].critical.as_slice(),
                Some(_) => &[],
            };
            modules.extend(one.find(grid, (lo + spec.at, hi + spec.at), critical, spec.at));
        };
        for (n, s) in solids.iter().enumerate() {
            let crate::tank::Origin::Module(m) = s.from else {
                continue;
            };
            if n < tubes {
                add(n, m, &s.shape, None);
            } else if s.material == AIR {
                // (The hole a barrel goes through. Its walls are the next two.)
                let tube = section.modules[m].barrel.as_ref().map(|b| Barrel {
                    at: b.at + spec.at,
                    ..b.clone()
                });
                add(n + 1, m, &s.shape, tube);
            }
        }
        TankModules { modules }
    }

    /// The tank has moved up in the numbering.
    pub(crate) fn renumber(&mut self, new: impl Fn(u16) -> u16) {
        self.modules.iter_mut().for_each(|m| m.owner = new(m.owner));
    }

    /// The state of every module, going by the cells as they are now.
    pub fn state(&self, rules: &ModuleRules, seen: impl Fn(usize, usize) -> CellSeen) -> TankState {
        let one = |m: &ModuleCells| m.state(rules, &seen);
        let vitals = self.modules.iter().enumerate().flat_map(|(n, m)| {
            let gone = m
                .vitals_gone(rules, &seen)
                .map(String::from)
                .collect::<Vec<_>>();
            gone.into_iter()
                .map(move |name| VitalHit { module: n, name })
        });
        TankState {
            modules: self.modules.iter().map(one).collect(),
            barrel_cut: (self.modules.iter()).any(|m| m.cut(&seen, rules.broken_below)),
            vitals: vitals.collect(),
        }
    }

    /// Which of `modules` is the section's number `index` at this cell: a gun is its breech and its
    /// barrel.
    pub fn at(&self, index: usize, (i, j): (usize, usize)) -> Option<usize> {
        let of = |m: &ModuleCells| m.index == index;
        let here = self.modules.iter().position(|m| of(m) && m.holds(i, j));
        here.or_else(|| self.modules.iter().position(of))
    }

    /// What there is to say about number `n` of `modules`.
    pub fn card(
        &self,
        n: usize,
        rules: &ModuleRules,
        seen: impl Fn(usize, usize) -> CellSeen,
    ) -> Option<ModuleCard> {
        let m = self.modules.get(n)?;
        let state = m.state(rules, &seen);
        let cut = m.cut(&seen, rules.broken_below);
        let vital: Vec<String> = m.vitals_gone(rules, &seen).map(String::from).collect();
        // (A vital part gone means what destroyed means, whatever the share lost.)
        let meaning = match (cut, vital.is_empty()) {
            (true, _) => rules.barrel_cut.clone(),
            (false, true) => rules.meaning(m.kind, state.condition).into(),
            (false, false) => format!(
                "{} hit. {}",
                capital(&vital.join(" and ")),
                rules.disabled(m.kind)
            ),
        };
        Some(ModuleCard {
            name: m.name,
            condition: state.condition,
            lost: state.lost,
            vital,
            meaning,
        })
    }
}

/// With a capital first letter.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl crate::sim::Sim {
    /// What has become of the modules of tank `t`.
    pub fn tank_state(&self, t: usize) -> TankState {
        self.modules.get(t).map_or_else(TankState::default, |m| {
            m.state(&self.data.modules, |i, j| self.grid.seen(i, j))
        })
    }
}
