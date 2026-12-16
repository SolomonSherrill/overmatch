//! Thickness of plates that shells just defeat square on: face-hardened steel (as it is, as one even
//! material with the same mean values) against RHA and high-hardness steel.
//! cargo run --release -p overmatch_core --example face [shell speed]...
use overmatch_core::outcome::Outcome;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};

const SHOTS: u64 = 5;

fn limit(data: &GameData, cell_mm: f32, mat: &str, deg: f64, shell: &str, v: f64) -> (f64, f64) {
    let (mut lo, mut hi) = (20.0, 260.0);
    let mut broken = 0.0;
    for _ in 0..7 {
        let mm = 0.5 * (lo + hi);
        let runs: Vec<_> = (0..SHOTS)
            .map(|seed| {
                let res = Resolution { cell_mm };
                let mut spec = ScenarioSpec::single_plate(res, mat, mm, deg, shell, v);
                spec.seed = seed;
                run_with(data, &SimParams::default(), &spec).0.outcome
            })
            .collect();
        let count = |o: Outcome| runs.iter().filter(|r| **r == Some(o)).count();
        broken = count(Outcome::Shattered) as f64 / SHOTS as f64;
        if count(Outcome::Penetrated) * 2 > runs.len() {
            lo = mm;
        } else {
            hi = mm;
        }
    }
    (0.5 * (lo + hi), broken)
}

fn main() {
    let data = GameData::embedded();
    let mut even = data.clone();
    for m in &mut even.materials {
        m.grades.clear();
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shots: Vec<(String, f64)> = if args.is_empty() {
        let full = |s: &str| (s.to_string(), data.shell(s).unwrap().muzzle_velocity);
        vec![full("ap"), ("ap".into(), 570.0), full("apcr")]
    } else {
        let pair = |p: &[String]| (p[0].clone(), p[1].parse().unwrap());
        args.chunks(2).map(pair).collect()
    };
    println!(
        "{:22} {:>4} {:>14} {:>14} {:>14} {:>14}",
        "", "mm", "RHA", "FHA", "FHA, even", "HHS"
    );
    for (shell, v) in shots {
        for (_, cell) in Resolution::PRESETS {
            let row: Vec<String> = std::thread::scope(|s| {
                let of = [
                    (&data, "rha"),
                    (&data, "face_hardened"),
                    (&even, "face_hardened"),
                    (&data, "hhs"),
                ];
                let runs = of.map(|(d, m)| {
                    let shell = shell.as_str();
                    s.spawn(move || limit(d, cell, m, 0.0, shell, v))
                });
                let cell = |(mm, broken): (f64, f64)| format!("{mm:6.1} ({:3.0}%)", broken * 100.0);
                runs.map(|r| cell(r.join().unwrap())).to_vec()
            });
            println!("{shell:8} {v:8.0} m/s {cell:>6} {}", row.join(" "));
        }
    }
}
