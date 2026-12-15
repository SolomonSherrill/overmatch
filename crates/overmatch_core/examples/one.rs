//! One shot: one <shell> <material> <mm> <angle> <cell> [velocity]. Env OM_SHF / OM_HF
//! override the shell / plate heat fractions.
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let f = |i: usize| a[i].parse::<f64>().unwrap();
    let v = a.get(5).map(|s| s.parse().unwrap()).unwrap_or(760.0);
    let data = GameData::embedded();
    let mut params = SimParams::default();
    if let Ok(x) = std::env::var("OM_SHF") {
        params.shell_heat_fraction = x.parse().unwrap();
    }
    if let Ok(x) = std::env::var("OM_HF") {
        params.heat_fraction = x.parse().unwrap();
    }
    let spec = ScenarioSpec::single_plate(
        Resolution {
            cell_mm: f(4) as f32,
        },
        &a[1],
        f(2),
        f(3),
        &a[0],
        v,
    );
    let seed = std::env::var("OM_SEED")
        .map(|s| s.parse().unwrap())
        .unwrap_or(spec.seed);
    let mut sim = Sim::new(&data, params, &spec.setup, seed);
    sim.fire(&spec.fire_command());
    let mut until = f64::MAX;
    let mut next = 0.0;
    let trace = std::env::var("OM_TRACE").is_ok();
    while sim.time < until && sim.time < 0.05 {
        sim.step();
        if let Some(tc) = sim.report.first_contact_s
            && trace
            && sim.time >= next
        {
            next = sim.time + 40e-6;
            if let Some(b) = sim.bodies.iter().find(|b| b.primary) {
                let n = b.nose_world();
                println!(
                    "t+{:4.0}us nose ({:6.1},{:6.1}) v=({:5.0},{:5.0}) ang={:6.2} omega={:8.0} incontact={} mass={:.3} debris={}",
                    (sim.time - tc) * 1e6,
                    n.x,
                    n.y,
                    b.vel.x,
                    b.vel.y,
                    b.angle.to_degrees(),
                    b.omega,
                    b.in_contact,
                    b.mass,
                    sim.debris.iter().filter(|d| d.alive).count()
                );
            }
            if sim.time - tc > 2500e-6 {
                next = f64::MAX;
            }
        }
        if let Some(t) = sim.report.decided_at_s {
            until = until.min(t + 3e-3);
        }
    }
    let r = &sim.report;
    println!(
        "{:?} resid {:.0} m/s pen_frac {:.2} shattered {} heat {:.0} kJ of KE lost {:.0} kJ",
        r.outcome,
        r.residual_velocity,
        r.penetrator_mass_frac,
        r.shattered,
        r.heat_j / 1e3,
        (r.ke_fired_j - sim.kinetic_energy_j()) / 1e3
    );
}
