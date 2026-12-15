//! Which particles are born faster than anything that could have thrown them, and what the
//! bodies were doing just before. usage: fast_debris <shell> <material> <mm> <deg> <cell_mm> [list]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let num = |i: usize, d: f64| a.get(i).map_or(d, |s| s.parse().unwrap());
    let shell = a.first().cloned().unwrap_or("ap".into());
    let mat = a.get(1).cloned().unwrap_or("rha".into());
    let (mm, deg, cell) = (num(2, 60.0), num(3, 0.0), num(4, 4.0));
    let list = num(5, 0.0) as usize;
    let data = GameData::embedded();
    let v = data.shell(&shell).unwrap().muzzle_velocity;
    let res = Resolution {
        cell_mm: cell as f32,
    };
    let spec = ScenarioSpec::single_plate(res, &mat, mm, deg, &shell, v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
    sim.fire(&spec.fire_command());
    let (mut seen, mut fast, mut worst, mut printed) = (0u32, 0, 0.0f32, 0);
    let mut by_kind = std::collections::BTreeMap::new();
    let mut body_worst = (0.0f64, 0.0f64);
    while sim.time < 0.02 && sim.report.decided_at_s.is_none_or(|t| sim.time < t + 4e-3) {
        let before: Vec<_> = sim
            .bodies
            .iter()
            .filter(|b| b.alive && !b.exited)
            .map(|b| {
                (
                    b.kind,
                    b.alive_cells(),
                    b.mass,
                    b.speed(),
                    b.omega,
                    b.radius(),
                    b.in_contact,
                )
            })
            .collect();
        sim.step();
        for b in sim.bodies.iter().filter(|b| b.alive && !b.exited) {
            body_worst.0 = body_worst.0.max(b.speed());
            body_worst.1 = body_worst.1.max(b.omega.abs() * b.radius() * 1e-3);
        }
        for d in sim.debris.iter().filter(|d| d.id > seen) {
            let s = d.speed();
            worst = worst.max(s);
            if s as f64 > 1.1 * v {
                fast += 1;
                *by_kind.entry(format!("{:?}", d.kind)).or_insert(0) += 1;
                if printed < list {
                    printed += 1;
                    println!(
                        "t={:.1}us {:?} {:.0} m/s {:.4} kg at ({:.0},{:.0}) dt={:.2e}",
                        sim.time * 1e6,
                        d.kind,
                        s,
                        d.mass,
                        d.ox,
                        d.oy,
                        sim.last_dt
                    );
                    for b in &before {
                        if b.3 > 1.05 * v || b.4.abs() * b.5 * 1e-3 > 300.0 {
                            println!(
                                "    {:?} cells {} {:.4} kg v {:.0} omega {:.0} r {:.0} mm contact {}",
                                b.0, b.1, b.2, b.3, b.4, b.5, b.6
                            );
                        }
                    }
                }
            }
        }
        seen = seen.max(sim.report.debris_spawned as u32);
    }
    println!(
        "{shell} {mat} {mm} mm {deg} deg @{cell}: {:?} {seen} particles, {fast} above 1.1x muzzle {by_kind:?}, fastest {worst:.0} m/s; bodies: fastest {:.0} m/s, fastest rim {:.0} m/s",
        sim.report.outcome, body_worst.0, body_worst.1
    );
}
