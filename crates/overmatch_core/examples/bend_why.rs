//! What becomes of a core in a slanting plate, at each cell size: averages over several
//! slightly different shots.
//! usage: bend_why [shell] [mm] [deg] [shots]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("apcr".into());
    let get = |i: usize, d: f64| a.get(i).map_or(d, |s| s.parse().unwrap());
    let (mm, deg, shots) = (get(1, 48.0), get(2, 45.0), get(3, 12.0) as u64);
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let v = data.shell(&shell).unwrap().muzzle_velocity;
    const EVERY: f64 = 15e-6;
    for (_, cell_mm) in Resolution::PRESETS {
        let res = Resolution { cell_mm };
        let mut rows = vec![[0.0f64; 8]; 18];
        let mut through = 0;
        for k in 0..shots {
            let mut spec = ScenarioSpec::single_plate(res, "rha", mm, deg, &shell, v);
            let x = (k as f64 + 0.5) / shots as f64 - 0.5;
            (spec.seed, spec.yaw_deg) = (1 + k, x);
            spec.aim.y += 8.0 * ((k * 5 % shots) as f64 / shots as f64 - 0.5);
            let mut sim = Sim::new(&data, params.clone(), &spec.setup, spec.seed);
            sim.fire(&spec.fire_command());
            let mut n = 0;
            while sim.time < 0.05 && (n < rows.len() || sim.report.decided_at_s.is_none()) {
                sim.step();
                let t0 = sim.report.first_contact_s.unwrap_or(f64::MAX);
                if n == rows.len() || sim.time < t0 + n as f64 * EVERY {
                    continue;
                }
                if let Some(b) = sim.bodies.iter().find(|b| b.primary) {
                    let live = b.cells.iter().filter(|c| c.alive && c.penetrator);
                    let (lo, hi) =
                        live.fold((f64::MAX, f64::MIN), |(l, h), c| (l.min(c.a), h.max(c.a)));
                    let len = (hi - lo + cell_mm as f64).max(0.0);
                    let now = [
                        b.vel.x,
                        b.vel.y,
                        b.angle.to_degrees().abs(),
                        b.omega.abs(),
                        b.bend_filt.abs(),
                        b.penetrator_radius(),
                        len,
                        b.pen_mass,
                    ];
                    for (r, x) in rows[n].iter_mut().zip(now) {
                        *r += x / shots as f64;
                    }
                }
                n += 1;
            }
            through += (sim.report.outcome == Some(overmatch_core::Outcome::Penetrated)) as u64;
        }
        println!("cell {cell_mm}: {shell} into {mm} mm at {deg} deg: {through} of {shots} through");
        println!("    us     vx    vy   |ang|  |omega|  |bend| Nm  radius  length  core kg");
        for (n, r) in rows.iter().enumerate() {
            println!(
                "{:6.0} {:6.0} {:5.0} {:7.1} {:8.0} {:10.0} {:7.1} {:7.0} {:8.2}",
                n as f64 * EVERY * 1e6,
                r[0],
                r[1],
                r[2],
                r[3],
                r[4],
                r[5],
                r[6],
                r[7]
            );
        }
    }
}
