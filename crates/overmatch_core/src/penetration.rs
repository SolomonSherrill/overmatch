//! What each shell gets through head-on, as the sim itself measures it (not a formula): shown on
//! the gun-unlock screen. The figures are in assets/data/penetration.ron, made by the example
//! "penetration" from [`references::our_band`] at Standard; tests/references.rs checks that the sim
//! still gives them, so a physics change that moves one fails until the file is made again.

use serde::{Deserialize, Serialize};

use crate::references::our_band_from;
use crate::scenario::{ScenarioSpec, finish};
use crate::{GameData, Resolution, Sim, SimParams};

pub const EMBEDDED_PENETRATION: &str = include_str!("../../../assets/data/penetration.ron");

/// One shell's head-on figure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub shell: String,
    /// Mm of plain armor ("rha") it goes through head-on at its muzzle velocity: for a shell
    /// that goes through itself, the middle of its band (every plate counted for the share of six
    /// shots that went through it); for a shaped charge, how deep its jet digs into a thick block,
    /// on average over three seeds. (A squash head, which scabs and never pierces, has none.)
    pub mm: f64,
}

/// Armor the figures are measured against.
pub const ARMOR: &str = "rha";

pub fn from_ron(text: &str) -> Result<Vec<Measured>, String> {
    ron::from_str(text).map_err(|e| format!("penetration.ron: {e}"))
}

pub fn embedded() -> Vec<Measured> {
    from_ron(EMBEDDED_PENETRATION).expect("embedded penetration.ron")
}

/// Plates this far apart, mm, for a shell expected to get through about `mm`.
pub fn step_for(mm: f64) -> f64 {
    (mm / 25.0).round().max(2.0)
}

/// The thick block a jet digs into, mm, and where its face is.
const BLOCK_MM: f64 = 900.0;
const FACE_MM: f64 = 1300.0;

/// How deep the jet of `shell` digs head-on into a thick block of armor, mm; none if it makes no
/// jet.
fn jet_depth(data: &GameData, shell: &str, seed: u64) -> Option<f64> {
    let v = data.shell(shell)?.muzzle_velocity;
    let mut spec = ScenarioSpec::single_plate(Resolution::DEFAULT, ARMOR, BLOCK_MM, 0.0, shell, v);
    spec.setup.plates[0].center.x = FACE_MM + 0.5 * BLOCK_MM;
    spec.aim.x = FACE_MM - 600.0;
    spec.seed = seed;
    let params = SimParams {
        window_w_mm: (FACE_MM + BLOCK_MM + 600.0) as f32,
        ..Default::default()
    };
    let mut sim = Sim::new(data, params, &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    finish(&mut sim, 1.5e-3);
    let deepest = sim.jets.deepest?;
    Some((deepest.1.x - FACE_MM).max(0.0))
}

/// Measure `shell` head-on at its muzzle velocity, at Standard (see [`Measured::mm`]); a
/// round that pierces by itself is fired at plates from about two thirds of `guess` mm on.
pub fn measure(data: &GameData, shell: &str, guess: f64) -> Option<f64> {
    let def = data.shell(shell).expect("a shell");
    if def.fuze.is_some_and(|f| f.squash) {
        return None;
    }
    if jet_depth(data, shell, 1).is_some() {
        let all: Vec<f64> = (1..=3).filter_map(|s| jet_depth(data, shell, s)).collect();
        return Some(all.iter().sum::<f64>() / all.len() as f64);
    }
    let step = step_for(guess);
    let params = SimParams::test_range();
    let band = |from: f64| {
        let v = def.muzzle_velocity;
        our_band_from(
            data,
            &params,
            Resolution::DEFAULT,
            (shell, ARMOR),
            (v, 0.0, step),
            from,
        )
    };
    let first = band(guess * 0.66);
    // (Not every shot went through the first plate: the guess was too high; start from nothing.)
    Some(
        match first.all < (guess * 0.66 / step).floor().max(1.0) * step {
            true => band(step).middle,
            false => first.middle,
        },
    )
}
