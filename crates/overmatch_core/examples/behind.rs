//! What gets to the crew behind 60 mm of RHA, bare and with a spall liner, and how much tissue a
//! single fragment destroys. Mean per shot at 2 and 4 mm cells.
//! `behind crew [shots]`, `behind rain [shots]` (what flies past, by material) or `behind fragment`.
use overmatch_core::debris::DebrisKind;
use overmatch_core::spall::{Layer, series_shot};
use overmatch_core::{
    CrewState, DummySpec, GameData, RangeSetup, Resolution, Sim, SimParams, SimPhase, V2,
};

const LINERS: [f64; 6] = [0.0, 10.0, 20.0, 30.0, 40.0, 60.0];
const CELLS: [f32; 2] = [2.0, 4.0];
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
        (800.0, -1670.0),
        (800.0, 220.0),
        (1500.0, -1850.0),
        (1500.0, 400.0),
    ];
    for (who, people) in [
        ("beside the line", &beside[..]),
        ("in the line", &[(800.0, -1200.0)]),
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
                        window_w_mm: 4000.0,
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
                let var = runs.iter().map(|r| (r[0] - mean(0)).powi(2)).sum::<f64>();
                let sem = var.sqrt() / shots as f64;
                row.push(format!(
                    "{:7.0} ±{sem:4.0} J {:6.0} {:4.1}",
                    mean(0),
                    mean(1),
                    mean(2)
                ));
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
                        terrain: Vec::new(),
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

/// What flies past 800 mm behind the plate beside the line, by material.
fn rain(data: &GameData, shots: usize) {
    for liner in LINERS {
        for cell_mm in CELLS {
            let runs = each(shots, |k| {
                let layer = Layer {
                    material: "spall_liner",
                    thickness_mm: liner,
                    gap_mm: 0.0,
                };
                let res = Resolution { cell_mm };
                let behind = (liner > 0.0).then_some(layer);
                let (mut s, rear) = series_shot(data, res, "ap", 60.0, behind, k as u64);
                let up = V2::new(0.0, LINE - 450.0);
                s.aim = s.aim + up;
                for p in &mut s.setup.plates {
                    p.center = p.center + up;
                }
                let params = SimParams {
                    window_w_mm: 4000.0,
                    window_h_mm: 3800.0,
                    ..SimParams::default()
                };
                let mut sim = Sim::new(data, params, &s.setup, s.seed);
                sim.fire(&s.fire_command());
                let mut seen = std::collections::BTreeMap::new();
                let mut by: std::collections::BTreeMap<String, (f64, f64, usize, f64)> =
                    Default::default();
                let line = rear + 800.0;
                while sim.time < 0.03 && sim.phase() != SimPhase::Idle {
                    sim.step();
                    for d in sim.debris.iter().filter(|d| d.alive) {
                        let x = d.x as f64;
                        let was: f64 = seen.insert(d.id, x).unwrap_or(x);
                        let off = (d.y as f64 - LINE).abs();
                        if was < line && x >= line && (220.0..1700.0).contains(&off) {
                            let v2 = (d.vx as f64).powi(2) + (d.vy as f64).powi(2);
                            let name = data.materials[d.mat as usize - 1].id.clone();
                            let e = by.entry(name).or_default();
                            let j = 0.5 * d.mass as f64 * v2;
                            *e = (e.0 + j, e.1 + d.mass as f64, e.2 + 1, e.3.max(j));
                        }
                    }
                }
                let bodies: f64 = sim
                    .bodies
                    .iter()
                    .skip(1)
                    .filter(|b| b.alive)
                    .map(|b| b.mass * 0.5 * b.vel.len().powi(2))
                    .sum();
                (by, bodies)
            });
            let mut all: std::collections::BTreeMap<String, (f64, f64, usize, f64)> =
                Default::default();
            for (name, e) in runs.iter().flat_map(|r| &r.0) {
                let a = all.entry(name.clone()).or_default();
                *a = (a.0 + e.0, a.1 + e.1, a.2 + e.2, a.3.max(e.3));
            }
            let n = shots as f64;
            print!(
                "liner {liner:2} at {cell_mm} mm, bodies {:.0} J:",
                runs.iter().map(|r| r.1).sum::<f64>() / n
            );
            for (name, e) in all {
                print!(
                    "  {name} {:.0} J {:.0} g {:.0} (most {:.0} J)",
                    e.0 / n,
                    e.1 * 1e3 / n,
                    e.2 as f64 / n,
                    e.3
                );
            }
            println!();
        }
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    match a.first().map(String::as_str) {
        Some("fragment") => fragment(&data),
        Some("rain") => rain(&data, a.get(1).map_or(20, |s| s.parse().unwrap())),
        _ => crew(&data, a.get(1).map_or(20, |s| s.parse().unwrap())),
    }
}
