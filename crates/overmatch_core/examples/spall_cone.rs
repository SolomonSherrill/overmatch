//! Spall cone behind RHA, bare and with something behind it.
//! usage: spall_cone [shell] [mm] [shots] [cell_mm]...
use overmatch_core::rng::SimRng;
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::spall::{Caught, Layer, catch, half_angle, series_shot};
use overmatch_core::{GameData, Outcome, Resolution};
use std::sync::atomic::{AtomicU64, Ordering};

const fn layer(material: &'static str, thickness_mm: f64, gap_mm: f64) -> Option<Layer> {
    Some(Layer {
        material,
        thickness_mm,
        gap_mm,
    })
}

const CASES: [(&str, Option<Layer>); 5] = [
    ("nothing", None),
    ("liner 20", layer("spall_liner", 20.0, 0.0)),
    ("liner 40", layer("spall_liner", 40.0, 0.0)),
    ("liner 20, 50 gap", layer("spall_liner", 20.0, 50.0)),
    ("RHA 3.6 (same weight)", layer("rha", 3.57, 0.0)),
];

type Shot = (Option<Outcome>, Vec<Caught>);

/// Shots run side by side, one per core; each is deterministic by itself.
fn fire(
    data: &GameData,
    shots: u64,
    spec: impl Fn(u64) -> (ScenarioSpec, f64) + Sync,
) -> Vec<Shot> {
    let next = AtomicU64::new(0);
    let mut out: Vec<(u64, Shot)> = std::thread::scope(|s| {
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let work: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut done = Vec::new();
                    loop {
                        let k = next.fetch_add(1, Ordering::Relaxed);
                        if k >= shots {
                            return done;
                        }
                        let (spec, rear) = spec(k);
                        done.push((k, catch(data, &spec, rear)));
                    }
                })
            })
            .collect();
        work.into_iter().flat_map(|w| w.join().unwrap()).collect()
    });
    out.sort_by_key(|x| x.0);
    out.into_iter().map(|x| x.1).collect()
}

fn mass90(shots: &[&Shot]) -> f64 {
    let all: Vec<Caught> = shots.iter().flat_map(|s| s.1.iter().copied()).collect();
    half_angle(&all, 0.9).unwrap_or(f64::NAN)
}

/// 5th and 95th percentile of the cone over random resamples of the shots.
fn interval(shots: &[Shot]) -> (f64, f64) {
    let mut rng = SimRng::new(1);
    let mut v: Vec<f64> = (0..400)
        .map(|_| {
            let pick: Vec<&Shot> = (0..shots.len())
                .map(|_| &shots[(rng.f64() * shots.len() as f64) as usize])
                .collect();
            mass90(&pick)
        })
        .collect();
    v.sort_by(f64::total_cmp);
    (v[20], v[380])
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("ap".into());
    let mm: f64 = a.get(1).map_or(60.0, |s| s.parse().unwrap());
    let shots: u64 = a.get(2).map_or(96, |s| s.parse().unwrap());
    let mut cells: Vec<f32> = a.iter().skip(3).map(|s| s.parse().unwrap()).collect();
    if cells.is_empty() {
        cells = Resolution::PRESETS.iter().map(|p| p.1).collect();
    }
    let data = GameData::embedded();
    let v = data.shell(&shell).expect("shell").muzzle_velocity;
    println!("{shell} {v:.0} m/s, {mm} mm RHA at 0 deg, {shots} shots per case");
    println!("cone: half-angle holding 90% of the debris mass [5-95% range], and half of it");
    println!("open air: share of the debris mass thrown from more than 100 mm behind the armor");
    println!(
        "{:>4} {:22}{:>5}{:>8}{:>8}{:>8}{:>6}{:>14}{:>7}{:>10}",
        "cell", "behind the RHA", "perf", "pieces", "g/shot", "m/s", "cone", "", "half", "open air"
    );
    for &cell in &cells {
        for case in &CASES {
            let r = fire(&data, shots, |k| {
                let res = Resolution { cell_mm: cell };
                series_shot(&data, res, &shell, mm, case.1, k)
            });
            let perf = r
                .iter()
                .filter(|s| s.0 == Some(Outcome::Penetrated))
                .count();
            let all: Vec<Caught> = r.iter().flat_map(|s| s.1.iter().copied()).collect();
            let n = shots as f64;
            let kg: f64 = all.iter().map(|c| c.mass_kg).sum();
            let far = all.iter().filter(|c| c.born_mm > 100.0);
            let (lo, hi) = interval(&r);
            println!(
                "{cell:4} {:22}{perf:5}{:8.1}{:8.0}{:8.0}{:6.1}{:>14}{:7.1}{:9.0}%",
                case.0,
                all.len() as f64 / n,
                kg / n * 1e3,
                all.iter().map(|c| c.mass_kg * c.speed).sum::<f64>() / kg,
                mass90(&r.iter().collect::<Vec<_>>()),
                format!("[{lo:.1}-{hi:.1}]"),
                half_angle(&all, 0.5).unwrap_or(f64::NAN),
                far.map(|c| c.mass_kg).sum::<f64>() / kg * 100.0,
            );
        }
    }
}
