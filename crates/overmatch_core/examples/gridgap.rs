//! Where the two cell sizes part: exit speeds of the 120 mm rod through thick plates, and how much of
//! AP's nose is left after fast hits, at 4 and 2 mm.
//! usage: gridgap
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let data = GameData::embedded();
    let params = SimParams::default();
    let mut jobs: Vec<(String, f64, f64, f32)> = Vec::new();
    for mm in [400.0, 440.0, 480.0, 520.0] {
        for cell in [4.0f32, 2.0] {
            jobs.push(("apfsds_120".into(), mm, 1650.0, cell));
        }
    }
    for v in [900.0, 1100.0, 1300.0, 1500.0] {
        for cell in [4.0f32, 2.0] {
            jobs.push(("ap".into(), 100.0, v, cell));
        }
    }
    let out = std::sync::Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                while let Some(j) = jobs.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                    let (shell, mm, v, cell) = j;
                    let spec = ScenarioSpec::single_plate(
                        Resolution { cell_mm: *cell },
                        "rha",
                        *mm,
                        0.0,
                        shell,
                        *v,
                    );
                    let (r, _) = run_with(&data, &params, &spec);
                    out.lock().unwrap().push(format!(
                        "{shell} {mm} mm at {v} m/s, {cell} mm cells: {:?} exit {:.0} m/s path {:.0} mm left {:.2} shattered {}",
                        r.outcome, r.residual_velocity, r.path_mm, r.penetrator_mass_frac, r.shattered
                    ));
                }
            });
        }
    });
    let mut out = out.into_inner().unwrap();
    out.sort();
    for l in out {
        println!("{l}");
    }
}
