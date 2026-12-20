//! The single cost formula. Every price in the game is derived here from physical
//! parameters, never hand-picked per item, so a future shell builder can reuse it.

use crate::data::{GameData, MaterialDef, ShellDef};
use crate::params::SLICE_MM;

/// Price per kilogram of a material. Driven by how much it resists penetration
/// (flow strength) and tensile strength, with a bonus for toughness.
pub fn material_price_per_kg(m: &MaterialDef) -> f64 {
    let strength = (m.yield_mpa as f64 + 0.5 * m.uts_mpa as f64) / 1000.0;
    let toughness = 1.0 + 2.0 * (m.elongation as f64).min(0.5);
    1.0 + 4.0 * strength.powf(1.1) * toughness
}

/// Price of a plate from its material and area in the picture (mm^2).
pub fn plate_price(m: &MaterialDef, area_mm2: f64) -> f64 {
    (plate_mass_kg(m, area_mm2) * material_price_per_kg(m)).round()
}

/// Its mass: as deep as the slice, like everything.
pub fn plate_mass_kg(m: &MaterialDef, area_mm2: f64) -> f64 {
    m.density as f64 * area_mm2 * 1e-6 * SLICE_MM * 1e-3
}

/// Price of one shell: muzzle energy, plus the material value of what it is made of,
/// plus a core premium. Dense, very hard penetrator materials (tungsten) are scarce
/// and hard to work, so the premium grows with the core's mass, the cube of its
/// density relative to steel and its hardness relative to 500 BHN. An explosive filler
/// counts by the energy in it, and a fuze is a small piece of precision work. A ballistic cap is one
/// more thin part to press and to fit, the larger the wider the shell: what it weighs says nothing
/// about what it is worth.
pub fn shell_price(data: &GameData, s: &ShellDef) -> f64 {
    let energy_mj = 0.5 * s.mass_kg * s.muzzle_velocity * s.muzzle_velocity / 1e6;
    // Material value: weight each legend material by its share of layout cells.
    let mut counts = vec![0usize; s.legend.len()];
    let mut total = 0usize;
    for row in &s.layout {
        for ch in row.chars() {
            if let Some(i) = s.legend.iter().position(|e| e.ch == ch) {
                counts[i] += 1;
                total += 1;
            }
        }
    }
    let mut per_kg = 0.0;
    for (i, e) in s.legend.iter().enumerate() {
        if let Some(id) = data.material_id(&e.material) {
            let m = data.mat(id);
            per_kg += material_price_per_kg(m) * counts[i] as f64 * m.density as f64;
        }
    }
    let mut dens = 0.0;
    for (i, e) in s.legend.iter().enumerate() {
        if let Some(id) = data.material_id(&e.material) {
            dens += counts[i] as f64 * data.mat(id).density as f64;
        }
    }
    let avg_per_kg = if total > 0 && dens > 0.0 {
        per_kg / dens
    } else {
        1.0
    };
    let mut core = 0.0;
    if let Some(e) = s.legend.iter().find(|e| e.penetrator)
        && let Some(id) = data.material_id(&e.material)
    {
        let m = data.mat(id);
        // (Without the explosive in it: the filler is paid for by its energy, below.)
        let core_kg = crate::calibration::core_kg(data, &s.id)
            - crate::calibration::filler_in_core_kg(data, &s.id);
        core =
            20.0 * core_kg * (m.density as f64 / 7850.0).powi(3) * (m.hardness_bhn as f64 / 500.0);
    }
    let filler = 25.0 * crate::calibration::filler_mj(data, &s.id);
    let fuze = if s.fuze.is_some() { 40.0 } else { 0.0 };
    let screen = if s.legend.iter().any(|e| e.ballistic_cap) {
        25.0 * (s.caliber_mm / 76.2).powi(2)
    } else {
        0.0
    };
    (10.0 * energy_mj + 2.0 * s.mass_kg * avg_per_kg + core + filler + fuze + screen).round()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The better shell costs more, for what makes it better.
    #[test]
    fn a_ballistic_cap_has_its_price() {
        let data = GameData::embedded();
        let of = |id: &str| shell_price(&data, data.shell(id).unwrap());
        assert!(of("apcbc") > of("apc") + 10.0);
    }

    /// The explosive in a shell is not paid for as hard core: the core premium leaves it out (it once
    /// counted the HESH's whole 3 kg of filler as hard core), so it is paid for by its energy, and by
    /// its material value like every material in the shell.
    #[test]
    fn the_filler_is_paid_for_once() {
        let data = GameData::embedded();
        let filler = |id: &str| crate::calibration::filler_in_core_kg(&data, id);
        assert!(
            (filler("hesh_105") - 2.99).abs() < 0.05,
            "{}",
            filler("hesh_105")
        );
        assert!(
            (filler("heat_105") - 1.0).abs() < 0.05,
            "{}",
            filler("heat_105")
        );
        assert!(filler("aphe") > 0.0 && filler("ap") == 0.0);
        for s in &data.shells {
            let core = crate::calibration::core_kg(&data, &s.id);
            assert!(filler(&s.id) <= core, "{}", s.id);
        }
    }
}
