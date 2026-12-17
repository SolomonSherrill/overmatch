//! What gets to the crew behind 60 mm of RHA, bare and with a spall liner, and how much tissue a
//! single fragment destroys. Mean per shot at 2, 4 and 8 mm cells.
//! `behind crew [shots]` or `behind fragment`.
use overmatch_core::debris::DebrisKind;
use overmatch_core::spall::{Layer, series_shot};
use overmatch_core::{
    CrewState, DummySpec, GameData, RangeSetup, Resolution, Sim, SimParams, SimPhase, V2,
};

const CELLS: [f32; 3] = [2.0, 4.0, 8.0];
/// The height of the shot line.
const LINE: f64 = 1900.0;

fn dummy(pose: &str, x: f64, y: f64) -> DummySpec {
    DummySpec {
        role: "none".into(),
        pose: pose.into(),
        cut: Default::default(),
        at: V2::new(x, y),
    }
}

fn settle(sim: &mut Sim, limit_s: f64) {
    while sim.time < limit_s && sim.phase() != SimPhase::Idle {
        sim.step();
    }
}

/// Tissue gone from everyone, mm^2.
fn lost(sim: &Sim) -> f64 {
    let parts = sim.crew.dummies.iter().flat_map(|d| &d.parts);
    parts.map(|p| p.lost.all).sum()
}

/// Runs `f` for 0..n side by side, results in order.
fn each<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let work = || {
            let mut done = Vec::new();
            loop {
                let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if k >= n {
                    return done;
                }
                done.push((k, f(k)));
            }
        };
        let work: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        work.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    all.sort_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}

fn crew(data: &GameData, shots: usize) {
    // Two beside the line near the plate, two further off; or one in the line.
    let beside = [
        (300.0, -1670.0),
        (300.0, 220.0),
        (750.0, -1850.0),
        (750.0, 400.0),
    ];
    for (who, people) in [
        ("beside the line", &beside[..]),
        ("in the line", &[(500.0, -1200.0)]),
    ] {
        println!("{who}: J, mm^2 of tissue, crew out per shot");
        for liner in [0.0, 20.0, 40.0] {
            let mut row = Vec::new();
            for cell_mm in CELLS {
                let runs = each(shots, |k| {
                    let layer = Layer {
                        material: "spall_liner",
                        thickness_mm: liner,
                        gap_mm: 0.0,
                    };
                    let behind = (liner > 0.0).then_some(layer);
                    let res = Resolution { cell_mm };
                    let (mut s, rear) = series_shot(data, res, "ap", 60.0, behind, k as u64);
                    let up = V2::new(0.0, LINE - 450.0);
                    s.aim = s.aim + up;
                    for p in &mut s.setup.plates {
                        p.center = p.center + up;
                    }
                    let pose = if people.len() > 1 {
                        "seated"
                    } else {
                        "standing"
                    };
                    let at = |&(x, y): &(f64, f64)| dummy(pose, rear + x, LINE + y);
                    s.setup.dummies = people.iter().map(at).collect();
                    let params = SimParams {
                        window_h_mm: 3800.0,
                        ..SimParams::default()
                    };
                    let mut sim = Sim::new(data, params, &s.setup, s.seed);
                    sim.fire(&s.fire_command());
                    settle(&mut sim, 0.02);
                    let j: f64 = sim.report.crew.iter().map(|r| r.energy_j).sum();
                    let out = |r: &&overmatch_core::dummy::CrewResult| {
                        r.state == CrewState::Incapacitated
                    };
                    let out = sim.report.crew.iter().filter(out).count() as f64;
                    [j, lost(&sim), out]
                });
                let mean = |q: usize| runs.iter().map(|r| r[q]).sum::<f64>() / shots as f64;
                row.push(format!("{:7.0} J {:6.0} {:4.1}", mean(0), mean(1), mean(2)));
            }
            println!("  liner {liner:2} mm  {}", row.join(" | "));
        }
    }
}

fn fragment(data: &GameData) {
    println!("tissue a steel fragment destroys, mm^2 (mean of 24 heights on torso and legs)");
    let rha = data.material_id("rha").unwrap();
    for kg in [0.001, 0.004, 0.012] {
        for speed in [30.0, 60.0, 120.0, 250.0, 500.0] {
            let row = CELLS.map(|cell_mm| {
                let runs = each(24, |n| {
                    let setup = RangeSetup {
                        resolution: Resolution { cell_mm },
                        plates: Vec::new(),
                        tanks: Vec::new(),
                        dummies: vec![dummy("standing", 800.0, 0.0)],
                    };
                    let mut sim = Sim::new(data, SimParams::test_range(), &setup, 1);
                    let at = V2::new(300.0, 300.0 + n as f64 * 51.3);
                    let v = V2::new(speed, 0.0);
                    sim.spawn_debris(at, v, kg, rha, 300.0, DebrisKind::Spall);
                    settle(&mut sim, 0.03);
                    lost(&sim)
                });
                format!("{:6.0}", runs.iter().sum::<f64>() / 24.0)
            });
            println!(
                "  {:4.0} g at {speed:3.0} m/s: {}",
                kg * 1e3,
                row.join(" | ")
            );
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    match a.first().map(String::as_str) {
        Some("fragment") => fragment(&data),
        _ => crew(&data, a.get(1).map_or(20, |s| s.parse().unwrap())),
    }
}
