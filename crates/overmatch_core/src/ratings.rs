//! Ratings from 0 to 5 for materials and shells, derived from the data like prices are:
//! never typed in per item, and not relative to what else is on offer, so a new material or
//! a shell from a future builder slots in without moving the others.

use crate::calibration::{demarre_mm, penetrator_of};
use crate::data::{GameData, MaterialDef, ShellDef};
use crate::params::SimParams;

/// A name and a value from 0 to 5.
pub type Rating = (&'static str, f64);

/// Segments of a rating bar.
pub const SEGMENTS: usize = 5;

/// How many segments of the bar are filled. Only what is next to nothing shows none.
pub fn segments(value: f64) -> usize {
    (value.round() as usize).min(SEGMENTS)
}

fn share(value: f64, full: f64) -> f64 {
    5.0 * (value / full).clamp(0.0, 1.0)
}

/// Speed at which armor is judged, m/s: a typical impact.
const IMPACT_M_S: f64 = 750.0;

/// Stopping power: pressure with which it resists a shell at a typical impact speed (its
/// strength in the sim, as a shell's nose meets it, plus its inertia), per thickness of plate.
/// 5 = 10 GPa.
/// Hardness: Brinell, on a log scale as the differences are in effect. 0 = 10, 5 = 1500.
/// Toughness: how far it stretches before it breaks, helped by tensile strength.
/// Weight: density. 5 = steel.
pub fn material(m: &MaterialDef) -> [Rating; 4] {
    let params = SimParams::default();
    // (As `MatProps::shot_pa`: a ductile metal opens a cavity, anything else is pushed aside.)
    let k = if m.flow.is_some() {
        params.shot_k
    } else {
        params.resist_k
    };
    let strength = k as f64 * m.yield_mpa as f64 * 1e6;
    let inertia = 0.5 * m.density as f64 * IMPACT_M_S * IMPACT_M_S;
    let hardness = (m.hardness_bhn as f64 / 10.0).max(1.0).ln();
    let stretch = (m.elongation as f64).min(0.5) * (m.uts_mpa as f64 / 1000.0).sqrt();
    [
        ("Stopping power", share(strength + inertia, 10e9)),
        ("Hardness", share(hardness, 150f64.ln())),
        ("Toughness", share(stretch, 0.17)),
        ("Weight", share(m.density as f64, 7850.0)),
    ]
}

/// Share of its head-on penetration that a shell has left at 60 degrees in the sim: 0.36 for AP,
/// 76.2 mm wide, and 0.43 for the core of APCR, 38.5 mm (`examples/limits.rs`, mean of the cell
/// sizes); in line with those for other widths.
fn kept_at_60(width_mm: f64) -> f64 {
    (0.43 - 0.07 * (width_mm - 38.5) / (76.2 - 38.5)).clamp(0.2, 0.5)
}

/// Penetration: De Marre estimate at the muzzle, square on. 5 = 250 mm of RHA.
/// Speed: at the muzzle. 5 = 1200 m/s.
/// At angles: the same on a plate at 60 degrees, where it has about `kept_at_60` of it left in
/// the sim. 5 = 100 mm of RHA, measured through the plate.
/// Weight: of the whole shell, root scale. 5 = 25 kg.
pub fn shell(data: &GameData, s: &ShellDef) -> [Rating; 4] {
    let (width, kg) = penetrator_of(data, &s.id);
    let mm = demarre_mm(width, kg, s.muzzle_velocity);
    [
        ("Penetration", share(mm, 250.0)),
        ("Speed", share(s.muzzle_velocity, 1200.0)),
        ("At angles", share(kept_at_60(width) * mm, 100.0)),
        ("Weight", share(s.mass_kg.sqrt(), 5.0)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(data: &GameData, id: &str) -> [f64; 4] {
        material(data.mat(data.material_id(id).unwrap())).map(|r| r.1)
    }

    #[test]
    fn ratings_stay_on_the_scale_and_tell_materials_apart() {
        let data = GameData::embedded();
        for m in &data.materials {
            for (name, v) in material(m) {
                assert!((0.0..=5.0).contains(&v), "{} {name} {v}", m.id);
            }
        }
        const POWER: usize = 0;
        const HARD: usize = 1;
        const TOUGH: usize = 2;
        const WEIGHT: usize = 3;
        let [ms, rha, hhs, cast, rub, cer, liner] = [
            "mild_steel",
            "rha",
            "hhs",
            "cast_steel",
            "rubber",
            "ceramic",
            "spall_liner",
        ]
        .map(|id| of(&data, id));
        let rising = |r: usize, v: &[[f64; 4]]| v.windows(2).all(|w| w[0][r] < w[1][r]);
        assert!(rising(POWER, &[rub, liner, ms, cast, rha, hhs]));
        assert!(rising(HARD, &[rub, liner, ms, cast, rha, hhs, cer]));
        assert!(rising(TOUGH, &[cer, cast, hhs, rha]));
        assert!(rising(WEIGHT, &[rub, liner, cer, cast, rha]));
        // What tanks are filled with, against the steels.
        let [fha, fuel, powder, filler, engine] = [
            "face_hardened",
            "fuel",
            "propellant",
            "explosive",
            "engine_metal",
        ]
        .map(|id| of(&data, id));
        assert!(rising(
            POWER,
            &[fuel, powder, filler, engine, ms, rha, fha, hhs]
        ));
        assert!(rising(HARD, &[engine, rha, fha, hhs]));
        assert!(rising(TOUGH, &[engine, fha, rha]));
        assert!(rising(WEIGHT, &[fuel, powder, filler, engine, cast]));
        assert_eq!(segments(cer[TOUGH]), 0);
        assert_eq!(segments(rha[WEIGHT]), 5);
    }

    #[test]
    fn shell_ratings_show_the_trade_between_ap_and_apcr() {
        let data = GameData::embedded();
        let [ap, apcr] = ["ap", "apcr"].map(|id| shell(&data, data.shell(id).unwrap()));
        assert!(apcr[0].1 > ap[0].1, "penetration");
        assert!(apcr[1].1 > ap[1].1, "speed");
        assert!(apcr[2].1 > ap[2].1, "at angles");
        assert!(apcr[3].1 < ap[3].1, "weight");
        for (name, v) in ap.into_iter().chain(apcr) {
            assert!((0.0..=5.0).contains(&v), "{name} {v}");
        }
    }

    #[test]
    fn everything_has_a_short_description() {
        let data = GameData::embedded();
        let all = data.materials.iter().map(|m| (&m.id, &m.description));
        for (id, d) in all.chain(data.shells.iter().map(|s| (&s.id, &s.description))) {
            assert!((10..=100).contains(&d.chars().count()), "{id}: {d}");
        }
    }
}
