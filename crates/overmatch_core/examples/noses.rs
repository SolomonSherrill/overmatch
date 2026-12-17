//! How often a hit breaks the nose of a shell: 12 slightly different shots head on, at every cell
//! size. usage: noses [shell,shell...]
use overmatch_core::range::LENGTH_MM;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Outcome, Resolution, SimParams};

const SHOTS: u64 = 12;

fn main() {
    let shells = std::env::args().nth(1).unwrap_or("ap,apcr".into());
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    println!(
        "of {SHOTS}, at 2/4 mm cells: noses broken (penetrator below 85%), through, left of it"
    );
    for shell in shells.split(',') {
        let mut cases = Vec::new();
        for mat in ["rha", "cast_steel", "mild_steel"] {
            for mm in [40.0, 60.0, 80.0, 100.0] {
                for v in [500.0, 760.0, 950.0] {
                    cases.push((mat, mm, v));
                }
            }
        }
        for (mm, v) in [
            (30.0, 760.0),
            (80.0, 300.0),
            (80.0, 500.0),
            (80.0, 760.0),
            (80.0, 950.0),
            (60.0, 950.0),
            (100.0, 760.0),
            (100.0, 950.0),
        ] {
            cases.push(("face_hardened", mm, v));
        }
        let next = std::sync::atomic::AtomicUsize::new(0);
        let jobs: Vec<(usize, f32)> = (0..cases.len())
            .flat_map(|n| Resolution::PRESETS.map(|(_, c)| (n, c)))
            .collect();
        let mut got: Vec<(usize, (usize, usize, f64))> = std::thread::scope(|s| {
            let work = || {
                let mut mine = Vec::new();
                loop {
                    let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(&(case, cell_mm)) = jobs.get(n) else {
                        return mine;
                    };
                    let (mat, mm, v) = cases[case];
                    let res = Resolution { cell_mm };
                    let runs: Vec<_> = (0..SHOTS)
                        .map(|k| {
                            let mut spec = ScenarioSpec::single_plate(res, mat, mm, 0.0, shell, v);
                            spec.setup.plates[0].height_mm = LENGTH_MM.1;
                            (spec.seed, spec.yaw_deg) =
                                (1 + k, (k as f64 + 0.5) / SHOTS as f64 - 0.5);
                            spec.aim.y += 8.0 * ((k * 5 % SHOTS) as f64 / SHOTS as f64 - 0.5);
                            run_with(&data, &params, &spec).0
                        })
                        .collect();
                    let broken = runs.iter().filter(|r| r.penetrator_mass_frac < 0.85);
                    let through = runs
                        .iter()
                        .filter(|r| r.outcome == Some(Outcome::Penetrated));
                    let left: f64 = runs.iter().map(|r| r.penetrator_mass_frac).sum();
                    mine.push((n, (broken.count(), through.count(), left / SHOTS as f64)));
                }
            };
            let all: Vec<_> = (0..6).map(|_| s.spawn(work)).collect();
            all.into_iter().flat_map(|t| t.join().unwrap()).collect()
        });
        got.sort_by_key(|g| g.0);
        for (n, (mat, mm, v)) in cases.iter().enumerate() {
            let [a, b] = [0, 1].map(|q| got[2 * n + q].1);
            println!(
                "{shell:5} {mat:13} {mm:3.0} mm {v:3.0} m/s  broken {:2}/{:2}  through {:2}/{:2}  left {:.2}/{:.2}",
                a.0, b.0, a.1, b.1, a.2, b.2
            );
        }
    }
}
