//! Published penetration figures of real rounds, to hold the shells up against.
//!
//! For comparison only: nothing in the game reads them and nothing is tuned to them (the
//! calibration is `calibration.rs`). They were measured by different nations against different
//! plate and by different rules, so each figure keeps its angle convention and its criterion, and
//! each is listed with its own criterion next to the band of ours: from the thickest plate every
//! one of our shots goes through to the thickest any does.

use crate::data::GameData;
use crate::flight::{fly, solve_elevation};
use crate::outcome::Outcome;
use crate::params::{Resolution, SimParams};
use crate::scenario::{ScenarioSpec, run_with};
use serde::{Deserialize, Serialize};

pub const EMBEDDED_REFERENCES: &str = include_str!("../../../assets/data/references.ron");

/// What an angle is measured from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AngleFrom {
    /// The plate's normal: 0 is square on.
    Normal,
    /// The plate's surface: 90 is square on (older Soviet and German tables).
    Surface,
    /// The source does not say. Counts as `Normal`.
    NotStated,
}

/// Which way the figure is measured through the plate.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Through {
    /// The plate's own thickness.
    Plate,
    /// Along the line of fire.
    LineOfSight,
    /// The source does not say. Counts as `Plate`.
    NotStated,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Figure {
    /// Either how far from the gun, or how fast it struck. (Neither where a source gives one figure
    /// for all ranges.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_m: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub striking_velocity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    pub angle_from: AngleFrom,
    pub mm: f64,
    pub through: Through,
    /// The plate it was fired at, as the source puts it.
    pub armor: String,
    /// It was face-hardened, not homogeneous.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub face_hardened: bool,
    /// When a shot counted as through, as the source puts it.
    pub criterion: String,
    /// What the source prints, where that was converted or says more.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub original: String,
}

impl Figure {
    /// Angle from the plate's normal, degrees.
    pub fn from_normal_deg(&self) -> Option<f64> {
        self.angle_deg.map(|deg| match self.angle_from {
            AngleFrom::Normal | AngleFrom::NotStated => deg,
            AngleFrom::Surface => 90.0 - deg,
        })
    }

    /// Thickness of the plate itself, mm.
    pub fn plate_mm(&self) -> f64 {
        let deg = self.from_normal_deg().unwrap_or(0.0);
        match self.through {
            Through::LineOfSight => self.mm * deg.to_radians().cos(),
            Through::Plate | Through::NotStated => self.mm,
        }
    }
}

/// Where the figures come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub title: String,
    pub url: String,
    /// The page itself was read, not only what a search showed of it.
    pub page_read: bool,
}

/// A real round, as one source describes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reference {
    /// The shells of ours it is compared with. (They may not be in the game yet.)
    pub stands_for: Vec<String>,
    pub round: String,
    pub gun: String,
    /// Of what flies (without sabot), where published.
    pub projectile_kg: Option<f64>,
    pub muzzle_velocity: Option<f64>,
    /// Explosive in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filler_kg: Option<f64>,
    pub figures: Vec<Figure>,
    pub source: Source,
    pub note: String,
}

pub fn from_ron(text: &str) -> Result<Vec<Reference>, String> {
    ron::from_str(text).map_err(|e| format!("references.ron: {e}"))
}

/// The file compiled into the binary.
pub fn embedded() -> Vec<Reference> {
    from_ron(EMBEDDED_REFERENCES).expect("embedded data must parse")
}

/// Speed of a shell after `range_m` of level flight, m/s.
pub fn speed_at(data: &GameData, shell: &str, range_m: f64) -> f64 {
    let s = data.shell(shell).expect("shell");
    let (v, m, d, cd) = (s.muzzle_velocity, s.mass_kg, s.caliber_mm, s.drag_cd);
    if range_m <= 0.0 {
        return v;
    }
    let up = solve_elevation(range_m, 2.0, 2.0, v, m, d, cd);
    fly(range_m, 2.0, up, v, m, d, cd).velocity.len()
}

/// Rounds are like ours if mass and muzzle velocity (where given) differ by less than this share.
pub const ALIKE: f64 = 0.1;
/// How far apart figures by different rules can lie: a band is widened by this share each way.
pub const CRITERION: f64 = 0.1;

/// Is a published round like our shell, by mass and muzzle velocity? (One of which nothing is
/// known says nothing about ours.)
pub fn alike(data: &GameData, shell: &str, r: &Reference) -> bool {
    let Some(s) = data.shell(shell) else {
        return false;
    };
    let near = |ours: f64, real: Option<f64>| real.is_none_or(|r| (r / ours - 1.0).abs() < ALIKE);
    let known = r.projectile_kg.is_some() || r.muzzle_velocity.is_some();
    known && near(s.mass_kg, r.projectile_kg) && near(s.muzzle_velocity, r.muzzle_velocity)
}

/// Figures at no more than this from the normal count as head-on, as they are: at 10 degrees a
/// plate is 1.5% thicker along the line of fire, well inside `CRITERION`.
pub const HEAD_ON_DEG: f64 = 10.0;

/// The head-on limits measured in firing trials (figures by striking speed instead of range): each
/// plate (mm) with the slowest and fastest speed it was found at (by different criteria), m/s.
pub fn trial_limits(data: &GameData, refs: &[Reference], shell: &str) -> Vec<(f64, f64, f64)> {
    let head_on = |f: &Figure| {
        f.from_normal_deg()
            .is_none_or(|deg| deg.abs() <= HEAD_ON_DEG)
    };
    let mut out: Vec<(f64, f64, f64)> = Vec::new();
    let figures = refs
        .iter()
        .filter(|r| r.stands_for.iter().any(|s| s == shell) && alike(data, shell, r))
        .flat_map(|r| &r.figures)
        .filter(|f| !f.face_hardened && head_on(f));
    for f in figures {
        let Some(v) = f.striking_velocity else {
            continue;
        };
        let mm = f.plate_mm();
        match out.iter_mut().find(|o| (o.0 - mm).abs() < 0.5) {
            Some(o) => (o.1, o.2) = (o.1.min(v), o.2.max(v)),
            None => out.push((mm, v, v)),
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}

/// What the published figures say a round like `shell` gets through head-on (an angle not given
/// is taken as head-on), in plain homogeneous armor, at about `range_m` (within a tenth): from the
/// least to the most of them, widened by `CRITERION` each way for the different rules they were
/// measured by. None where nothing was published.
pub fn published_band(
    data: &GameData,
    refs: &[Reference],
    shell: &str,
    range_m: f64,
) -> Option<(f64, f64)> {
    let near = |m: f64| (m - range_m).abs() <= 0.1 * m.max(range_m).max(1.0);
    let head_on = |f: &Figure| {
        f.from_normal_deg()
            .is_none_or(|deg| deg.abs() <= HEAD_ON_DEG)
    };
    let mm = refs
        .iter()
        .filter(|r| r.stands_for.iter().any(|s| s == shell) && alike(data, shell, r))
        .flat_map(|r| &r.figures)
        .filter(|f| !f.face_hardened && head_on(f) && f.range_m.is_some_and(near))
        .map(|f| f.plate_mm());
    let (lo, hi) = mm.fold((f64::MAX, f64::MIN), |(lo, hi), m| (lo.min(m), hi.max(m)));
    (lo <= hi).then_some((lo * (1.0 - CRITERION), hi * (1.0 + CRITERION)))
}

/// Shots at each plate.
const SHOTS: u64 = 6;

/// What a shell of ours goes through, mm of plate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Band {
    /// Up to here every shot goes through every plate.
    pub all: f64,
    /// Every plate counted for the share of the shots that goes through it.
    pub middle: f64,
    /// Beyond this none does.
    pub any: f64,
}

/// Fire `shell` at `v` m/s and `deg` from the normal at plates of `armor`, each `step` mm thicker
/// than the last. (A limit lies between two plates, so each end is taken half way to the next.)
pub fn our_band(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    (shell, armor): (&str, &str),
    (v, deg, step): (f64, f64, f64),
) -> Band {
    our_band_from(data, params, res, (shell, armor), (v, deg, step), step)
}

/// As [`our_band`], taking every plate thinner than `from_mm` as gone through by every shot
/// without firing at it (for a shell known to go through at least that much).
pub fn our_band_from(
    data: &GameData,
    params: &SimParams,
    res: Resolution,
    (shell, armor): (&str, &str),
    (v, deg, step): (f64, f64, f64),
    from_mm: f64,
) -> Band {
    let half = 0.5 * step;
    let first = (from_mm / step).floor().max(1.0) * step;
    let (mut all, mut middle, mut any) = (None, first - half, first - half);
    let (mut misses, mut mm) = (0, first);
    while misses < 3 {
        let through = (0..SHOTS).filter(|&k| {
            let mut spec = ScenarioSpec::single_plate(res, armor, mm, deg, shell, v);
            spec.seed = 1 + k;
            spec.yaw_deg = (k as f64 + 0.5) / SHOTS as f64 - 0.5;
            spec.aim.y += 8.0 * ((k * 5 % SHOTS) as f64 / SHOTS as f64 - 0.5);
            run_with(data, params, &spec).0.outcome == Some(Outcome::Penetrated)
        });
        let through = through.count() as u64;
        middle += step * through as f64 / SHOTS as f64;
        if through < SHOTS {
            all.get_or_insert(mm - half);
        }
        if through > 0 {
            (any, misses) = (mm + half, 0);
        } else {
            misses += 1;
        }
        mm += step;
    }
    Band {
        all: all.unwrap_or(any),
        middle,
        any,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calibration::ballistic_limit;

    #[test]
    fn the_references_load_and_say_where_they_come_from() {
        let all = embedded();
        for r in &all {
            let name = format!("{} ({})", r.round, r.source.title);
            assert!(!r.round.is_empty() && !r.gun.is_empty(), "{name}");
            assert!(!r.source.title.is_empty(), "{name}");
            assert!(r.source.url.starts_with("http"), "{name}: {}", r.source.url);
            assert!(
                r.projectile_kg.is_none_or(|m| (0.5..60.0).contains(&m)),
                "{name}"
            );
            let v = r.muzzle_velocity;
            assert!(v.is_none_or(|v| (200.0..2000.0).contains(&v)), "{name}");
            for f in &r.figures {
                let (range, v) = (f.range_m, f.striking_velocity);
                assert!(
                    range.is_none_or(|m| (0.0..=5000.0).contains(&m)),
                    "{name}: {f:?}"
                );
                assert!(
                    v.is_none_or(|v| (200.0..2000.0).contains(&v)),
                    "{name}: {f:?}"
                );
                let deg = f.from_normal_deg();
                assert!(
                    deg.is_none_or(|d| (0.0..=80.0).contains(&d)),
                    "{name}: {f:?}"
                );
                assert!((10.0..1200.0).contains(&f.mm), "{name}: {f:?}");
                assert!(
                    !f.criterion.is_empty() && !f.armor.is_empty(),
                    "{name}: {f:?}"
                );
            }
        }
        for shell in [
            "ap",
            "apcr",
            "apc",
            "apcbc",
            "aphe",
            "apfsds_120",
            "apfsds_125",
            "ap_37",
            "apcbc_37",
            "ap_75",
            "apcbc_75",
            "ap_90",
            "apcbc_90",
            "apcr_90",
        ] {
            let known = all
                .iter()
                .filter(|r| r.stands_for.iter().any(|s| s == shell));
            let figures: usize = known.map(|r| r.figures.len()).sum();
            assert!(figures > 0, "nothing to hold {shell} up against");
        }
    }

    /// The band lies where the calibration's ballistic limit does, and follows the speed.
    #[test]
    fn our_band_is_around_the_ballistic_limit() {
        let (data, params) = (GameData::embedded(), SimParams::default());
        let res = Resolution { cell_mm: 4.0 };
        let band = |v: f64| our_band(&data, &params, res, ("ap", "rha"), (v, 0.0, 5.0));
        let (slow, fast) = (band(570.0), band(760.0));
        for b in [slow, fast] {
            assert!(b.all <= b.middle && b.middle <= b.any, "{b:?}");
        }
        assert!(slow.middle < fast.middle, "{slow:?}, {fast:?}");
        let limit = ballistic_limit(&data, &params, res, "ap", 760.0, 50.0, 160.0, 6);
        assert!((fast.middle / limit - 1.0).abs() < 0.1, "{fast:?}, {limit}");
        assert!(speed_at(&data, "ap", 0.0) == 760.0);
        assert!(speed_at(&data, "ap", 2000.0) < speed_at(&data, "ap", 500.0));
    }

    #[test]
    fn figures_are_read_by_their_own_convention() {
        let f = |angle_deg, angle_from, through| Figure {
            range_m: Some(500.0),
            striking_velocity: None,
            angle_deg: Some(angle_deg),
            angle_from,
            mm: 100.0,
            through,
            armor: "RHA".into(),
            face_hardened: false,
            criterion: "not stated".into(),
            original: String::new(),
        };
        let soviet = f(60.0, AngleFrom::Surface, Through::Plate);
        assert_eq!(
            (soviet.from_normal_deg(), soviet.plate_mm()),
            (Some(30.0), 100.0)
        );
        let along = f(60.0, AngleFrom::Normal, Through::LineOfSight);
        assert!((along.plate_mm() - 50.0).abs() < 1e-9);
    }
}
