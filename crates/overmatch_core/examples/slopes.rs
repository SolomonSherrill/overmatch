//! The slope picture in one table: what becomes of AP and APCR on slopes, how much speed a slope
//! costs a shell against a thin and a thick plate, and how often a hard face breaks AP.
//! usage: slopes [cases|turn|overmatch|face]...
use overmatch_core::outcome::Outcome;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, ShotReport, SimParams};

const CELLS: [f32; 3] = [2.0, 4.0, 8.0];
const SHOTS: u64 = 12;

/// One of a series of slightly different shots. Did the shell come back off the front?
fn one(
    (data, params): (&GameData, &SimParams),
    (cell_mm, mat, mm, deg): (f32, &str, f64, f64),
    (shell, v): (&str, f64),
    (k, of): (u64, u64),
) -> (ShotReport, bool) {
    let mut spec = ScenarioSpec::single_plate(Resolution { cell_mm }, mat, mm, deg, shell, v);
    spec.setup.plates[0].height_mm = overmatch_core::range::LENGTH_MM.1;
    let out = spec.setup.plates[0].front_normal();
    (spec.seed, spec.yaw_deg) = (1 + k, (k as f64 + 0.5) / of as f64 - 0.5);
    spec.aim.y += 8.0 * ((k * 5 % of) as f64 / of as f64 - 0.5);
    let (r, sim) = run_with(data, params, &spec);
    let mut own = sim.bodies.iter().filter(|b| b.primary);
    let back = own.any(|b| b.vel.dot(out) > 0.0);
    (r, back)
}

fn tally(
    world: (&GameData, &SimParams),
    plate: (f32, &str, f64, f64),
    shot: (&str, f64),
) -> String {
    // (A slope breaks a core in two; a hard face takes the nose, a fifth of the shell.)
    let broken = if plate.1 == "rha" && plate.3 > 0.0 {
        0.6
    } else {
        0.85
    };
    let runs: Vec<_> = (0..SHOTS)
        .map(|k| one(world, plate, shot, (k, SHOTS)))
        .collect();
    let n = |f: &dyn Fn(&(ShotReport, bool)) -> bool| runs.iter().filter(|r| f(r)).count();
    let mean =
        |f: &dyn Fn(&ShotReport) -> f64| runs.iter().map(|r| f(&r.0)).sum::<f64>() / SHOTS as f64;
    format!(
        "{:2}/{:2}/{:2}/{:2} left {:.2} exit {:4.0}",
        n(&|r| r.0.outcome == Some(Outcome::Penetrated)),
        n(&|r| r.0.outcome == Some(Outcome::Ricochet) && r.1),
        n(&|r| r.0.outcome == Some(Outcome::Shattered)),
        n(&|r| r.0.penetrator_mass_frac < broken),
        mean(&|r| r.penetrator_mass_frac),
        mean(&|r| r.residual_velocity.max(0.0)),
    )
}

/// Speed at which half of the shots go through, m/s.
fn v50(world: (&GameData, &SimParams), plate: (f32, &str, f64, f64), shell: &str) -> f64 {
    let (mut lo, mut hi) = (100.0, 2200.0);
    for _ in 0..8 {
        let v = 0.5 * (lo + hi);
        let through = (0..5)
            .filter(|&k| {
                one(world, plate, (shell, v), (k, 5)).0.outcome == Some(Outcome::Penetrated)
            })
            .count();
        if through > 2 { hi = v } else { lo = v }
    }
    0.5 * (lo + hi)
}

fn each<T: Send>(f: impl Fn(f32) -> T + Sync) -> Vec<T> {
    std::thread::scope(|s| {
        let runs: Vec<_> = CELLS
            .map(|c| {
                s.spawn({
                    let f = &f;
                    move || f(c)
                })
            })
            .into_iter()
            .collect();
        runs.into_iter().map(|r| r.join().unwrap()).collect()
    })
}

fn main() {
    let what: Vec<String> = std::env::args().skip(1).collect();
    let on = |s: &str| what.is_empty() || what.iter().any(|w| w == s);
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let w = (&data, &params);
    let mv = |s: &str| data.shell(s).unwrap().muzzle_velocity;
    println!(
        "of {SHOTS}: through / off the front / shattered / lost 40% of the penetrator; at 2 | 4 | 8 mm"
    );
    if on("cases") {
        for (mm, deg) in [
            (40.0, 60.0),
            (40.0, 70.0),
            (20.0, 60.0),
            (20.0, 70.0),
            (60.0, 60.0),
        ] {
            for s in ["ap", "apcr"] {
                let row = each(|c| tally(w, (c, "rha", mm, deg), (s, mv(s))));
                println!("{s:5} {mm:3.0} mm {deg:2.0} deg  {}", row.join(" | "));
            }
        }
    }
    if on("turn") {
        for s in ["ap", "apcr"] {
            for deg in [30.0, 45.0, 50.0, 54.0, 58.0, 62.0, 66.0, 70.0, 75.0, 80.0] {
                let row = each(|c| tally(w, (c, "rha", 40.0, deg), (s, mv(s))));
                println!("{s:5}  40 mm {deg:2.0} deg  {}", row.join(" | "));
            }
        }
    }
    if what.iter().any(|w| w == "quick") {
        for (mm, deg) in [(40.0, 60.0), (40.0, 70.0), (20.0, 70.0)] {
            for s in ["ap", "apcr"] {
                let row = each(|c| tally(w, (c, "rha", mm, deg), (s, mv(s))));
                println!("{s:5} {mm:3.0} mm {deg:2.0} deg  {}", row.join(" | "));
            }
        }
    }
    if on("overmatch") {
        for mm in [20.0, 40.0, 80.0] {
            let v: Vec<Vec<f64>> = [0.0, 30.0, 60.0]
                .iter()
                .map(|&d| each(|c| v50(w, (c, "rha", mm, d), "ap")))
                .collect();
            let gain: Vec<f64> = (0..3).map(|i| v[2][i] / v[0][i]).collect();
            println!(
                "ap {mm:3.0} mm: speed to get through at 0 {:.0?}, 30 {:.0?}, 60 deg {:.0?}: x {gain:.2?}",
                v[0], v[1], v[2]
            );
        }
    }
    if on("face") {
        for mm in [30.0, 40.0, 60.0, 80.0, 100.0] {
            for deg in [0.0] {
                for m in ["rha", "face_hardened", "hhs"] {
                    for v in [500.0, mv("ap"), 950.0] {
                        let row = each(|c| tally(w, (c, m, mm, deg), ("ap", v)));
                        println!("{m:13} {mm:3.0} mm {v:3.0} m/s  {}", row.join(" | "));
                    }
                }
            }
        }
    }
}
