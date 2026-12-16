//! What becomes of a shell on steep plates: outcomes, exit speeds and path over several
//! slightly different shots, at each cell size.
//! usage: steep [shell] [shots] [mm]... -- [deg]...
use overmatch_core::outcome::Outcome;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("ap".into());
    let shots: u64 = a.get(1).map_or(8, |s| s.parse().unwrap());
    let rest: Vec<&String> = a.iter().skip(2).collect();
    let cut = rest.iter().position(|s| *s == "--").unwrap_or(rest.len());
    let nums = |s: &[&String], d: &[f64]| -> Vec<f64> {
        if s.is_empty() {
            d.to_vec()
        } else {
            s.iter().map(|x| x.parse().unwrap()).collect()
        }
    };
    let mms = nums(&rest[..cut], &[40.0]);
    let degs = nums(
        rest.get(cut + 1..).unwrap_or(&[]),
        &[60.0, 65.0, 70.0, 75.0, 80.0],
    );
    let data = GameData::embedded();
    let v = data.shell(&shell).unwrap().muzzle_velocity;
    let mut params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let len: f64 = std::env::var("LEN")
        .ok()
        .map_or(600.0, |s| s.parse().unwrap());
    (params.window_w_mm, params.window_h_mm) = (
        1600f32.max(len as f32 + 800.0),
        900f32.max(len as f32 * 0.6 + 400.0),
    );
    println!(
        "{shell} at {v} m/s, {shots} shots: through / ricochet / other, mean exit speed, turn"
    );
    for &mm in &mms {
        for &deg in &degs {
            let cols: Vec<String> = std::thread::scope(|s| {
                let cells: Vec<f32> = std::env::var("CELLS").map_or(vec![2.0, 4.0, 8.0], |s| {
                    s.split(',').map(|x| x.parse().unwrap()).collect()
                });
                let hs: Vec<_> = cells
                    .into_iter()
                    .map(|cell_mm| {
                        let (data, params, shell) = (&data, &params, &shell);
                        s.spawn(move || {
                            let (mut thr, mut ric, mut oth, mut exit, mut turn) =
                                (0, 0, 0, 0.0, 0.0);
                            for k in 0..shots {
                                let mut spec = ScenarioSpec::single_plate(
                                    Resolution { cell_mm },
                                    "rha",
                                    mm,
                                    deg,
                                    shell,
                                    v,
                                );
                                spec.setup.plates[0].height_mm = len;
                                let n = spec.setup.plates[0].front_normal();
                                let x = (k as f64 + 0.5) / shots as f64 - 0.5;
                                (spec.seed, spec.yaw_deg) = (1 + k, x);
                                spec.aim.y += 8.0 * ((k * 5 % shots) as f64 / shots as f64 - 0.5);
                                let (r, sim) = run_with(data, params, &spec);
                                match r.outcome {
                                    Some(Outcome::Penetrated) => thr += 1,
                                    Some(Outcome::Ricochet)
                                        if sim
                                            .bodies
                                            .iter()
                                            .any(|b| b.primary && b.vel.dot(n) > 0.0) =>
                                    {
                                        ric += 1
                                    }
                                    _ => oth += 1,
                                }
                                if let Some(b) = sim.bodies.iter().find(|b| b.primary) {
                                    exit += b.speed() / shots as f64;
                                    turn += b.vel.angle().to_degrees() / shots as f64;
                                }
                            }
                            format!(
                                "{cell_mm:.0} mm {thr}/{ric}/{oth} {exit:4.0} m/s {turn:4.0} deg"
                            )
                        })
                    })
                    .collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            println!("{mm:4.0} mm {deg:3.0} deg: {}", cols.join("   "));
        }
    }
}
