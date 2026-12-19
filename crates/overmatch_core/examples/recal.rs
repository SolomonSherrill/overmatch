//! Head-on penetration of our shells against the published bands (assets/data/references.ron) at
//! 100, 500, 1000 and 2000 m, at every resolution preset: the 50% limit of each, as
//! `calibration::ballistic_limit` finds it.
//! cargo run --release -p overmatch_core --example recal [shell]...
use overmatch_core::calibration::{ballistic_limit, empirical_mm};
use overmatch_core::references::{embedded, published_band, speed_at};
use overmatch_core::{GameData, Resolution, SimParams};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const SHELLS: [&str; 14] = [
    "ap",
    "apcr",
    "apc",
    "apcbc",
    "aphe",
    "apfsds_120",
    "apfsds_125",
    "ap_37",
    "apcbc_37",
    "ap_75",
    "apcbc_75",
    "ap_90",
    "apcbc_90",
    "apcr_90",
];
const RANGES: [f64; 4] = [100.0, 500.0, 1000.0, 2000.0];
const THREADS: usize = 3;

/// `recal speeds <shell> <cell mm> <v>...`: the limit at each striking speed, and what a shot at
/// that speed does to a 400 mm block (depth, share of the penetrator left, shattered).
fn speeds(args: &[String]) {
    let (data, params) = (GameData::embedded(), tried());
    let shell = args[0].as_str();
    let res = Resolution {
        cell_mm: args[1].parse().unwrap(),
    };
    let vs: Vec<f64> = args[2..].iter().map(|v| v.parse().unwrap()).collect();
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                while let Some(&v) = vs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let guess = empirical_mm(&data, shell, v);
                    let mm =
                        ballistic_limit(&data, &params, res, shell, v, 0.3 * guess, 2.4 * guess, 8);
                    let spec = overmatch_core::scenario::ScenarioSpec::single_plate(
                        res, "rha", 400.0, 0.0, shell, v,
                    );
                    let (r, _) = overmatch_core::scenario::run_with(&data, &params, &spec);
                    done.lock().unwrap().push((
                        v,
                        mm,
                        guess,
                        r.path_mm,
                        r.penetrator_mass_frac,
                        r.shattered,
                    ));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by(|a, b| a.0.total_cmp(&b.0));
    println!("v | limit mm | formula mm | depth in 400 mm | penetrator left | shattered");
    for (v, mm, f, depth, left, sh) in done {
        println!("{v:.0} | {mm:.0} | {f:.0} | {depth:.0} | {left:.2} | {sh}");
    }
}

/// The default parameters, or with SHOT_K, ROD_K or NOSE_BEARS to try others.
fn tried() -> SimParams {
    let mut params = SimParams::default();
    if let Some(k) = std::env::var("SHOT_K").ok().and_then(|k| k.parse().ok()) {
        params.shot_k = k;
    }
    if let Some(k) = std::env::var("ROD_K").ok().and_then(|k| k.parse().ok()) {
        params.rod_k = k;
    }
    params
}

/// `recal shatter <cell mm>`: noses of AP broken out of 12 shots on the plates the trend tests use,
/// and its limit at 747 m/s, with the parameters `tried` gives.
fn shatter(args: &[String]) {
    let data = GameData::embedded();
    let res = Resolution {
        cell_mm: args[0].parse().unwrap(),
    };
    let mut params = tried();
    if let Some(k) = std::env::var("NOSE_BEARS")
        .ok()
        .and_then(|k| k.parse().ok())
    {
        params.nose_bears = k;
    }
    let shell = args.get(1).map_or("ap", |s| s.as_str());
    let cases: Vec<(&str, f64, f64)> = if shell != "ap" {
        vec![
            ("face_hardened", 80.0, 760.0),
            ("face_hardened", 80.0, 950.0),
            ("face_hardened", 100.0, 760.0),
            ("rha", 100.0, 950.0),
        ]
    } else {
        vec![
            ("rha", 40.0, 950.0),
            ("rha", 80.0, 950.0),
            ("rha", 100.0, 950.0),
            ("rha", 100.0, 760.0),
            ("rha", 100.0, 500.0),
            ("face_hardened", 80.0, 760.0),
            ("face_hardened", 80.0, 950.0),
            ("face_hardened", 100.0, 760.0),
            ("face_hardened", 30.0, 760.0),
            ("face_hardened", 80.0, 300.0),
            ("rha", 150.0, 747.0),
        ]
    };
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                while let Some(&(mat, mm, v)) = cases.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let mut broken = 0;
                    for k in 0..12u64 {
                        let mut spec = overmatch_core::scenario::ScenarioSpec::single_plate(
                            res, mat, mm, 0.0, shell, v,
                        );
                        spec.setup.plates[0].height_mm = overmatch_core::range::LENGTH_MM.1;
                        spec.seed = 1 + k;
                        spec.yaw_deg = (k as f64 + 0.5) / 12.0 - 0.5;
                        spec.aim.y += 8.0 * ((k * 5 % 12) as f64 / 12.0 - 0.5);
                        let (r, _) = overmatch_core::scenario::run_with(&data, &params, &spec);
                        broken += (r.penetrator_mass_frac < 0.85) as u32;
                    }
                    done.lock()
                        .unwrap()
                        .push(format!("{mat} {mm} mm at {v} m/s: {broken} of 12 broken"));
                }
            });
        }
    });
    let lim = ballistic_limit(&data, &params, res, shell, 747.0, 80.0, 220.0, 7);
    for l in done.into_inner().unwrap() {
        println!("{l}");
    }
    println!("limit at 747 m/s: {lim:.0} mm");
}

/// `recal steep <cell mm> <shell> <mat> <mm> <deg>`: each of 12 shots (as the trend tests fire them).
fn steep(args: &[String]) {
    let data = GameData::embedded();
    let res = Resolution {
        cell_mm: args[0].parse().unwrap(),
    };
    let (shell, mat) = (args[1].as_str(), args[2].as_str());
    let (mm, deg): (f64, f64) = (args[3].parse().unwrap(), args[4].parse().unwrap());
    let v = data.shell(shell).unwrap().muzzle_velocity;
    for k in 0..12u64 {
        let mut spec =
            overmatch_core::scenario::ScenarioSpec::single_plate(res, mat, mm, deg, shell, v);
        spec.setup.plates[0].height_mm = overmatch_core::range::LENGTH_MM.1;
        spec.seed = 1 + k;
        spec.yaw_deg = (k as f64 + 0.5) / 12.0 - 0.5;
        spec.aim.y += 8.0 * ((k * 5 % 12) as f64 / 12.0 - 0.5);
        let (r, _) = overmatch_core::scenario::run_with(&data, &tried(), &spec);
        println!(
            "{k}: {:?} left {:.2} out at {:.0} m/s path {:.0} mm",
            r.outcome, r.penetrator_mass_frac, r.residual_velocity, r.path_mm
        );
    }
}

/// `recal tank <tank> <cell mm> <shell> <y mm>...`: a shot at the muzzle's speed into the front of a
/// tank, as tests/tanks.rs fires them, and what came of it.
fn tank(args: &[String]) {
    use overmatch_core::{Facing, FireCommand, RangeSetup, Sim, TankSpec, V2};
    let data = GameData::embedded();
    let (id, cell_mm, shell) = (
        args[0].as_str(),
        args[1].parse::<f32>().unwrap(),
        args[2].as_str(),
    );
    for y in args[3..].iter().map(|y| y.parse::<f64>().unwrap()) {
        let at = V2::new(4000.0, 0.0);
        let section = data.tank(id).unwrap().section(Facing::Front);
        let dummies = section.dummies(Facing::Front, at);
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm },
            plates: Vec::new(),
            tanks: vec![TankSpec {
                tank: id.into(),
                facing: Facing::Front,
                at,
                crew: (0..dummies.len()).collect(),
            }],
            dummies,
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let v = data.shell(shell).unwrap().muzzle_velocity;
        sim.fire(&FireCommand {
            shell: shell.into(),
            pos_mm: V2::new(1200.0, y),
            vel: V2::new(v, 0.0),
            yaw_deg: 0.0,
        });
        overmatch_core::scenario::finish(&mut sim, 3e-3);
        let r = &sim.report;
        let pen = sim
            .bodies
            .iter()
            .find(|b| b.primary)
            .map(|b| (b.com_world(), b.vel.len()));
        println!(
            "{shell} at {y}: {:?} path {:.0} mm out {:.0} m/s left {:.2} shell at {pen:?}",
            r.outcome, r.path_mm, r.residual_velocity, r.penetrator_mass_frac
        );
    }
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    if only.first().is_some_and(|a| a == "tank") {
        return tank(&only[1..]);
    }
    if only.first().is_some_and(|a| a == "steep") {
        return steep(&only[1..]);
    }
    if only.first().is_some_and(|a| a == "shatter") {
        return shatter(&only[1..]);
    }
    if only.first().is_some_and(|a| a == "speeds") {
        return speeds(&only[1..]);
    }
    let (data, refs, params) = (GameData::embedded(), embedded(), tried());
    let mut jobs = Vec::new();
    let named: Vec<&str> = only.iter().map(|s| s.as_str()).collect();
    for shell in if named.is_empty() {
        SHELLS.to_vec()
    } else {
        named
    }
    .iter()
    {
        for range in RANGES {
            for &(_, cell_mm) in Resolution::PRESETS.iter() {
                jobs.push((*shell, range, Resolution { cell_mm }));
            }
        }
    }
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..THREADS {
            s.spawn(|| {
                while let Some(&(shell, range, res)) =
                    jobs.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    let v = speed_at(&data, shell, range);
                    let guess = empirical_mm(&data, shell, v);
                    let mm =
                        ballistic_limit(&data, &params, res, shell, v, 0.4 * guess, 1.8 * guess, 8);
                    done.lock()
                        .unwrap()
                        .push((shell, range, res.cell_mm, v, mm, guess));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    let order = |s: &str| SHELLS.iter().position(|x| *x == s).unwrap_or(99);
    done.sort_by(|a, b| {
        (order(a.0), a.1 as u32, (a.2 * 10.0) as u32).cmp(&(
            order(b.0),
            b.1 as u32,
            (b.2 * 10.0) as u32,
        ))
    });
    println!(
        "shell | range m | v m/s | cells mm | ours mm | formula mm | published band mm | in band"
    );
    for (shell, range, cell, v, mm, formula) in done {
        let band = published_band(&data, &refs, shell, range);
        let (text, ok) = match band {
            Some((lo, hi)) => (
                format!("{lo:.0}-{hi:.0}"),
                if (lo..=hi).contains(&mm) { "yes" } else { "NO" },
            ),
            None => ("none".to_string(), "-"),
        };
        println!("{shell} | {range:.0} | {v:.0} | {cell} | {mm:.0} | {formula:.0} | {text} | {ok}");
    }
}
