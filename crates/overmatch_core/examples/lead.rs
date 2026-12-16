//! How far recording runs ahead of steady playback, and what it costs.
//! cargo run --release -p overmatch_core --features native --example lead [setup]...
//! (THREADS=1: without threads in the stress solver.)
//!
//! Plays each saved setup at 1x on paper: every frame has the wall time at which it was
//! recorded and the display time at which it is due. The margin is the gap between the two.
use overmatch_core::recording::{Batch, Motion, Recording, Run};
use overmatch_core::{GameData, SavedSetup, SimParams};
use std::time::Instant;

fn main() {
    let data = GameData::embedded();
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/examples/setups");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    files.sort();
    let only: Vec<String> = std::env::args().skip(1).collect();
    files.retain(|f| {
        let name = f.file_stem().unwrap().to_string_lossy();
        only.is_empty() || only.iter().any(|o| name.contains(o.as_str()))
    });
    #[cfg(feature = "native")]
    if let Ok(n) = std::env::var("THREADS") {
        overmatch_core::share::limit::set(n.parse().unwrap());
    }
    println!(
        "{:34} {:>4} {:>7} {:>8} {:>6} {:>6} {:>8} {:>9} {:>6} {:>8} {:>7}",
        "setup",
        "cell",
        "frames",
        "shown s",
        "run s",
        "bare s",
        "lead ms",
        "behind ms",
        "MB",
        "impact s",
        "gap ms"
    );
    for f in files {
        let setup = SavedSetup::from_ron(&std::fs::read_to_string(&f).unwrap()).unwrap();
        for cell in [2.0f32, 4.0, 8.0] {
            let mut setup = setup.clone();
            setup.range.resolution.cell_mm = cell;
            let s = setup.session(&data, SimParams::test_range()).unwrap();
            // Without recording.
            let mut bare = s.clone();
            let mut run = Run::new(s, 0);
            let mut rec = Recording::new(&run.session.sim);
            let t = Instant::now();
            let mut at = Vec::new();
            while !run.done() {
                let mut b = Batch::default();
                run.advance(8, &mut b);
                rec.extend(b);
                at.resize(rec.frames.len(), t.elapsed().as_secs_f64());
            }
            let wall = t.elapsed().as_secs_f64();
            let steps = run.session.sim.steps;
            let t = Instant::now();
            while bare.sim.steps < steps {
                bare.sim.step();
            }
            let bare_s = t.elapsed().as_secs_f64();
            // The smallest head start once contact begins, how long it was behind, and the
            // longest wait for the next frame while something fast happens.
            let (mut lead, mut behind, mut gap) = (f64::MAX, 0.0f64, 0.0f64);
            let mut impact = 0.0;
            for (w, (f, t)) in rec.frames.iter().zip(&at).enumerate().skip(1) {
                let wait = f.screen_s - rec.frames[w - 1].screen_s;
                behind = behind.max(t - f.screen_s);
                if f.motion == Motion::Impact {
                    lead = lead.min(f.screen_s - t);
                    impact += wait;
                }
                if matches!(f.motion, Motion::Impact | Motion::Flight | Motion::Settling) {
                    gap = gap.max(wait);
                }
            }
            println!(
                "{:34} {:4} {:7} {:8.2} {:6.2} {:6.2} {:8.0} {:9.1} {:6.1} {:8.2} {:7.1}",
                setup.name,
                cell,
                rec.frames.len(),
                rec.frames.last().unwrap().screen_s,
                wall,
                bare_s,
                lead * 1e3,
                behind * 1e3,
                rec.bytes as f64 / 1e6,
                impact,
                gap * 1e3
            );
        }
    }
}
