//! Golden runs: saved setups are run at Standard (the official game: CLAUDE.md, Resolution
//! settings) and what came of them has to be exactly what it was before, down to the last bit of
//! the state.
//!
//! A change that is meant to alter results updates the stored fingerprints with
//! `GOLDEN=update cargo test --release -p overmatch_core --test golden`
//! and says in its commit message why they moved.

use overmatch_core::scenario::finish;
use overmatch_core::setup::Fire;
use overmatch_core::{GameData, Outcome, Resolution, SavedSetup, SimParams};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use std::sync::atomic::{AtomicUsize, Ordering};

struct Run {
    file: &'static str,
    text: &'static str,
    /// How long it goes on after the outcome is decided, s.
    settle_s: f64,
    /// Size of the world, mm. Fixed here: it is part of the inputs.
    window_mm: (f32, f32),
    /// How often the shot is fired, a little higher each time, at what the one before left.
    shots: usize,
}

macro_rules! run {
    ($file:literal, $settle:expr, $window:expr) => {
        Run {
            file: $file,
            text: include_str!(concat!("../examples/setups/", $file)),
            settle_s: $settle,
            window_mm: $window,
            shots: 1,
        }
    };
}

const PLATES: (f32, f32) = (1600.0, 900.0);
const CREW: (f32, f32) = (2400.0, 2000.0);
const TANKS: (f32, f32) = (12000.0, 4500.0);
const GROUND: (f32, f32) = (3200.0, 1200.0);

/// A tank with its crew, for long enough that what comes through reaches them.
macro_rules! tank {
    ($file:literal) => {
        run!($file, 6e-3, TANKS)
    };
}

const RUNS: [Run; 40] = [
    // The benchmark suite (examples/profile.rs).
    run!("medium.ron", 5e-4, PLATES),
    run!("thick.ron", 5e-4, PLATES),
    run!("thick_apcr.ron", 5e-4, PLATES),
    run!("steep.ron", 5e-4, PLATES),
    run!("steep_thin.ron", 5e-4, PLATES),
    run!("ceramic.ron", 5e-4, PLATES),
    run!("spaced.ron", 5e-4, PLATES),
    // Long enough for those hit to fall.
    run!("crew.ron", 0.4, CREW),
    // More slopes, and the liner.
    run!("angled_45.ron", 5e-4, PLATES),
    run!("angled_back.ron", 5e-4, PLATES),
    run!("glancing.ron", 5e-4, PLATES),
    run!("angled_apcr.ron", 5e-4, PLATES),
    run!("liner.ron", 5e-4, PLATES),
    // Until most of it lies still, then again.
    Run {
        shots: 2,
        ..run!("layers.ron", 0.3, PLATES)
    },
    // Each tank's hull from the front and from the side, and its turret.
    tank!("ft_front.ron"),
    tank!("ft_side.ron"),
    tank!("hartmann_front.ron"),
    tank!("hartmann_side.ron"),
    tank!("hartmann_turret.ron"),
    tank!("zorin_front.ron"),
    tank!("zorin_side.ron"),
    tank!("zorin_turret.ron"),
    tank!("kupol_front.ron"),
    tank!("kupol_side.ron"),
    tank!("kupol_turret.ron"),
    tank!("warden_front.ron"),
    tank!("warden_side.ron"),
    tank!("warden_turret.ron"),
    tank!("sherman_front.ron"),
    tank!("sherman_side.ron"),
    tank!("tiger_front.ron"),
    tank!("tiger_side.ron"),
    tank!("is2_front.ron"),
    tank!("is2_side.ron"),
    tank!("patton_front.ron"),
    tank!("patton_side.ron"),
    tank!("kv1_front.ron"),
    tank!("kv1_side.ron"),
    tank!("panther_front.ron"),
    tank!("panther_side.ron"),
];

/// Shells beyond AP and APCR, on plates.
const SHELLS: &[Run] = &[
    run!("capped_hard_face.ron", 5e-4, PLATES),
    run!("capped_slope.ron", 5e-4, PLATES),
    run!("ballistic_cap.ron", 5e-4, PLATES),
    run!("aphe_behind.ron", 3e-3, CREW),
    run!("aphe_stuck.ron", 2e-3, PLATES),
    run!("rod_thick.ron", 5e-4, PLATES),
    run!("rod_steep.ron", 5e-4, PLATES),
    run!("rod_through.ron", 5e-4, PLATES),
];

/// Shots into the ground, long enough for what they loosen to fall.
const TERRAIN: &[Run] = &[
    run!("berm.ron", 0.05, GROUND),
    run!("sandbags.ron", 0.05, GROUND),
    run!("ground_glance.ron", 0.02, GROUND),
];

/// What came of a run. Speeds and lengths are stored exactly. The state hash catches everything,
/// but says nothing about what moved, and has to be recorded again when a field is added to a
/// body or a particle: the numbers are there to show that nothing else changed then.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Fingerprint {
    setup: String,
    cell_mm: f32,
    outcome: String,
    /// Of the shell as it left the armor, through it or off it, m/s.
    exit_speed: f64,
    path_mm: f64,
    cells_destroyed: usize,
    debris: usize,
    /// Dummies hit, and what they are now.
    crew: String,
    /// `Sim::result_hash`, hexadecimal.
    state: String,
}

const STORED: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/golden.ron");

fn fingerprint(data: &GameData, run: &Run, cell_mm: f32) -> Fingerprint {
    let mut setup = SavedSetup::from_ron(run.text).unwrap_or_else(|e| panic!("{}: {e}", run.file));
    setup.range.resolution = Resolution { cell_mm };
    let params = SimParams {
        window_w_mm: run.window_mm.0,
        window_h_mm: run.window_mm.1,
        ..Default::default()
    };
    let mut sim = setup
        .start(data, params)
        .unwrap_or_else(|e| panic!("{}: {e}", run.file));
    finish(&mut sim, run.settle_s);
    for n in 1..run.shots {
        let Fire::Direct(shot) = &setup.fire else {
            panic!("{}: only a direct shot can be fired again", run.file);
        };
        // (Beside the hole, not through it.)
        let mut cmd = shot.fire_command(&setup.shell);
        cmd.pos_mm.y += 40.0 * n as f64;
        sim.fire(&cmd);
        finish(&mut sim, run.settle_s);
    }
    let r = &sim.report;
    let exit_speed = match r.outcome {
        Some(Outcome::Penetrated) => r.residual_velocity,
        _ => r.interactions.last().map_or(0.0, |i| i.exit_speed),
    };
    Fingerprint {
        setup: run.file.trim_end_matches(".ron").into(),
        cell_mm,
        outcome: r.outcome.map_or("undecided", |o| o.label()).into(),
        exit_speed,
        path_mm: r.path_mm,
        cells_destroyed: r.cells_destroyed,
        debris: r.debris_spawned,
        crew: r
            .crew
            .iter()
            .map(|c| format!("{}:{:?}:{}", c.dummy, c.state, c.hits))
            .collect::<Vec<_>>()
            .join(" "),
        state: format!("{:016x}", sim.result_hash()),
    }
}

/// Every run at Standard, in order, a few at a time.
fn run_all() -> Vec<Fingerprint> {
    let data = GameData::embedded();
    let jobs: Vec<(&Run, f32)> = RUNS
        .iter()
        .chain(SHELLS)
        .chain(TERRAIN)
        .map(|r| (r, Resolution::DEFAULT.cell_mm))
        .collect();
    let next = AtomicUsize::new(0);
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get());
    let mut done: Vec<(usize, Fingerprint)> = std::thread::scope(|s| {
        let work = || {
            let mut mine = Vec::new();
            while let Some((r, c)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                let n = jobs.iter().position(|j| std::ptr::eq(j.0, *r) && j.1 == *c);
                mine.push((n.unwrap(), fingerprint(&data, r, *c)));
            }
            mine
        };
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    done.sort_by_key(|d| d.0);
    done.into_iter().map(|d| d.1).collect()
}

fn to_text(prints: &[Fingerprint]) -> String {
    let mut s = String::from(
        "// Fingerprints of the golden runs (tests/golden.rs, which says how to update them).\n[\n",
    );
    for p in prints {
        writeln!(s, "    {},", ron::to_string(p).unwrap()).unwrap();
    }
    s + "]\n"
}

#[test]
fn golden_runs_give_the_stored_results() {
    let now = run_all();
    if std::env::var("GOLDEN").is_ok_and(|v| v == "update") {
        std::fs::write(STORED, to_text(&now)).unwrap();
        return;
    }
    let stored: Vec<Fingerprint> =
        ron::from_str(&std::fs::read_to_string(STORED).unwrap()).expect("golden.ron");
    let names = |v: &[Fingerprint]| -> Vec<(String, f32)> {
        v.iter().map(|p| (p.setup.clone(), p.cell_mm)).collect()
    };
    assert_eq!(names(&stored), names(&now), "runs were added or removed");
    let mut wrong = String::new();
    for (was, is) in stored.iter().zip(&now) {
        if was != is {
            writeln!(wrong, "  {was:?}\n  now {is:?}").unwrap();
        }
    }
    assert!(wrong.is_empty(), "results moved:\n{wrong}");
}
