//! What the range costs: memory and time for an empty one, and for a full one before, during
//! and after a shot.
//! usage: world [SETUP.ron] (default: examples/setups/busy.ron)
use overmatch_core::recording::{Batch, Recorder};
use overmatch_core::{GameData, RangeSetup, Resolution, SavedSetup, Sim, SimParams};
use std::time::Instant;

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1e3
}

fn mb(bytes: usize) -> f64 {
    bytes as f64 / 1e6
}

fn still(sim: &Sim) -> bool {
    sim.phase() == overmatch_core::sim::SimPhase::Idle
}

fn main() {
    let data = GameData::embedded();
    let text = match std::env::args().nth(1) {
        Some(f) => std::fs::read_to_string(f).expect("setup file"),
        None => include_str!("setups/busy.ron").into(),
    };
    let mut setup = SavedSetup::from_ron(&text).expect("setup");
    let params = SimParams::test_range();
    for cell_mm in [4.0, 2.0] {
        let resolution = Resolution { cell_mm };
        let empty = RangeSetup {
            terrain: Vec::new(),
            resolution,
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
        };
        let t = Instant::now();
        let mut sim = Sim::new(&data, params.clone(), &empty, 1);
        let made = ms(t);
        let t = Instant::now();
        for _ in 0..100 {
            sim.step();
        }
        println!(
            "{cell_mm} mm, {} x {} cells\n  empty:  {:6.2} MB   made in {made:.1} ms, a step takes {:.1} us",
            sim.grid.w,
            sim.grid.h,
            mb(sim.grid_bytes()),
            ms(t) * 10.0
        );
        setup.range.resolution = resolution;
        let t = Instant::now();
        let mut sim = setup.start(&data, params.clone()).expect("setup");
        let made = ms(t);
        println!(
            "  {}\n  before: {:6.2} MB   made in {made:.1} ms, {} cells",
            setup.name,
            mb(sim.grid_bytes()),
            sim.grid.solid_cells().count()
        );
        // As the game runs it: recorded, and cut into display frames at 1x.
        let mut recorder = Recorder::new(&sim, 0);
        let mut recorded = 0;
        let (mut most, mut n) = (0, 0u64);
        let mut frames: Vec<(f64, f64)> = Vec::new();
        let mut batch = Batch::default();
        while sim.time < 3.0 && (sim.time < 0.05 || !still(&sim)) {
            let t = Instant::now();
            let from = recorder.screen_s();
            while recorder.screen_s() < from + 1.0 / 120.0 {
                sim.step();
                recorder.observe(&sim, &mut batch);
                n += 1;
                if n.is_multiple_of(64) {
                    most = most.max(sim.grid_bytes());
                }
                if still(&sim) {
                    break;
                }
            }
            recorded += std::mem::take(&mut batch).bytes();
            frames.push((ms(t), sim.time));
        }
        let of = |mut v: Vec<f64>, q: f64| {
            v.sort_by(f64::total_cmp);
            v.get(((v.len().max(1) - 1) as f64 * q) as usize)
                .copied()
                .unwrap_or(0.0)
        };
        let all: Vec<f64> = frames.iter().map(|f| f.0).collect();
        println!(
            "  during: {:6.2} MB at most\n  a display frame at 1x takes {:.2} ms (median), {:.2} (p95), {:.2} (max); {} frames until all is still at {:.2} s; recording {:.0} MB",
            mb(most),
            of(all.clone(), 0.5),
            of(all.clone(), 0.95),
            of(all.clone(), 1.0),
            all.len(),
            sim.time,
            mb(recorded),
        );
        sim.pack();
        let t = Instant::now();
        let copy = sim.clone();
        let copied = ms(t);
        let t = Instant::now();
        let hash = copy.state_hash();
        println!(
            "  after:  {:6.2} MB   copied in {copied:.1} ms, hashed in {:.1} ms ({hash:016x}); {:?}",
            mb(sim.grid_bytes()),
            ms(t),
            sim.report.outcome
        );
    }
}
