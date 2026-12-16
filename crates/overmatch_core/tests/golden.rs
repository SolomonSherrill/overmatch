//! Golden runs: saved setups are run at every preset and what came of them has to be exactly
//! what it was before, down to the last bit of the state.
//!
//! A change that is meant to alter results updates the stored fingerprints with
//! `GOLDEN=update cargo test --release -p overmatch_core --test golden`
//! and says in its commit message why they moved.

use overmatch_core::scenario::finish;
use overmatch_core::{GameData, Resolution, SavedSetup, SimParams};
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
}

macro_rules! run {
    ($file:literal, $settle:expr, $window:expr) => {
        Run {
            file: $file,
            text: include_str!(concat!("../examples/setups/", $file)),
            settle_s: $settle,
            window_mm: $window,
        }
    };
}

const PLATES: (f32, f32) = (1600.0, 900.0);
const CREW: (f32, f32) = (2400.0, 2000.0);

const RUNS: [Run; 13] = [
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
];

const PRESETS: [f32; 3] = [2.0, 4.0, 8.0];

/// What came of a run. Speeds and lengths are stored exactly.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Fingerprint {
    setup: String,
    cell_mm: f32,
    outcome: String,
    exit_speed: f64,
    path_mm: f64,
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
    let r = &sim.report;
    Fingerprint {
        setup: run.file.trim_end_matches(".ron").into(),
        cell_mm,
        outcome: r.outcome.map_or("undecided", |o| o.label()).into(),
        exit_speed: r.residual_velocity,
        path_mm: r.path_mm,
        state: format!("{:016x}", sim.result_hash()),
    }
}

/// Every run at every preset, in order, a few at a time.
fn run_all() -> Vec<Fingerprint> {
    let data = GameData::embedded();
    let jobs: Vec<(&Run, f32)> = RUNS.iter().flat_map(|r| PRESETS.map(|c| (r, c))).collect();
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
