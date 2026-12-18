//! Head-on penetration against the published figures (assets/data/references.ron), at every
//! resolution preset: the head-on calibration (CLAUDE.md, Calibration). Angled, spaced and spall
//! results are never compared here: those come from the simulation as they come.
//!
//! A figure is a band, widened by `references::CRITERION` each way for the rule it was measured by,
//! and the shell passes where it perforates most of three shots at the band's lower edge and not at
//! its upper (`calibration::perforates_mostly`): its limit lies in between.

use overmatch_core::calibration::perforates_mostly;
use overmatch_core::references::{CRITERION, embedded, published_band, speed_at, trial_limits};
use overmatch_core::{GameData, Resolution, SimParams};

const RANGES: [f64; 4] = [100.0, 500.0, 1000.0, 2000.0];

/// Where the sources disagree by more than their rules explain, the firing trials win. (shell, range
/// m, why.) The shell is held to the trials in `ap_matches_its_firing_trials` instead.
const SOURCE_CONFLICTS: &[(&str, f64, &str)] = &[
    (
        "ap",
        1000.0,
        "Bird & Livingston's M79 loses half its penetration by 2000 m; with the Aberdeen limits (102 mm at \
         524-583 m/s) that needs it to strike at ~420 m/s there, a drag no pointed shot has",
    ),
    ("ap", 2000.0, "as at 1000 m"),
];

fn presets() -> Vec<Resolution> {
    let all = Resolution::PRESETS.iter();
    all.map(|&(_, cell_mm)| Resolution { cell_mm }).collect()
}

/// Is its limit at about `range_m` within the band of what was published? None where nothing was.
fn in_band(shell: &str, range_m: f64, res: Resolution) -> Option<(bool, String)> {
    let (data, refs, params) = (GameData::embedded(), embedded(), SimParams::default());
    let (lo, hi) = published_band(&data, &refs, shell, range_m)?;
    let v = speed_at(&data, shell, range_m);
    let through_lo = perforates_mostly(&data, &params, res, shell, v, lo);
    let through_hi = perforates_mostly(&data, &params, res, shell, v, hi);
    let cell = res.cell_mm;
    let line = format!(
        "{shell} at {range_m} m ({v:.0} m/s), {cell} mm cells: band {lo:.0}-{hi:.0} mm, through the \
         lower edge {through_lo}, through the upper {through_hi}"
    );
    Some((through_lo && !through_hi, line))
}

fn matches(shell: &str) {
    let mut off = Vec::new();
    let mut checked = 0;
    for res in presets() {
        for range_m in RANGES {
            if let Some((_, _, why)) = SOURCE_CONFLICTS
                .iter()
                .find(|c| c.0 == shell && c.1 == range_m)
            {
                println!("{shell} at {range_m} m: not compared ({why})");
                continue;
            }
            let Some((ok, line)) = in_band(shell, range_m, res) else {
                continue;
            };
            println!("{line}");
            checked += 1;
            if !ok {
                off.push(line);
            }
        }
    }
    assert!(checked > 0, "{shell}: nothing published to compare with");
    assert!(off.is_empty(), "outside the published bands: {off:#?}");
}

#[test]
fn ap_matches_the_published_figures() {
    matches("ap");
}

#[test]
fn apcr_matches_the_published_figures() {
    matches("apcr");
}

#[test]
fn apcbc_matches_the_published_figures() {
    matches("apcbc");
}

#[test]
fn aphe_matches_the_published_figures() {
    matches("aphe");
}

#[test]
fn long_rod_120_matches_the_published_figures() {
    matches("apfsds_120");
}

#[test]
fn long_rod_125_matches_the_published_figures() {
    matches("apfsds_125");
}

/// The firing trials of the M79 (Aberdeen 1949, Okun): each plate is perforated a little above the
/// slowest speed it was found at, and not a little below the fastest.
#[test]
fn ap_matches_its_firing_trials() {
    let (data, refs, params) = (GameData::embedded(), embedded(), SimParams::default());
    let trials = trial_limits(&data, &refs, "ap");
    assert!(trials.len() >= 2, "{trials:?}");
    let mut off = Vec::new();
    for res in presets() {
        for &(mm, slow, fast) in &trials {
            let (lo, hi) = (slow * (1.0 - CRITERION), fast * (1.0 + CRITERION));
            let through_lo = perforates_mostly(&data, &params, res, "ap", lo, mm);
            let through_hi = perforates_mostly(&data, &params, res, "ap", hi, mm);
            let line = format!(
                "{mm} mm, {} mm cells: through at {lo:.0} m/s {through_lo}, at {hi:.0} m/s {through_hi}",
                res.cell_mm
            );
            println!("{line}");
            if through_lo || !through_hi {
                off.push(line);
            }
        }
    }
    assert!(off.is_empty(), "outside the trials: {off:#?}");
}
