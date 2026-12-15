//! Headless shot at a single plate. Example:
//! cargo run -p overmatch_core --example scenario -- --material rha --thickness 80 --angle 60 --shell ap --velocity 800

use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let mut material = "rha".to_string();
    let mut thickness = 80.0;
    let mut angle = 0.0;
    let mut shell = "ap".to_string();
    let mut velocity: Option<f64> = None;
    let mut cell = Resolution::DEFAULT.cell_mm;
    let mut seed = 1u64;
    let mut yaw = 0.0;
    let mut settle = 0.0005;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--material" => material = v,
            "--thickness" => thickness = v.parse().expect("thickness"),
            "--angle" => angle = v.parse().expect("angle"),
            "--shell" => shell = v,
            "--velocity" => velocity = Some(v.parse().expect("velocity")),
            "--cell" => cell = v.parse().expect("cell"),
            "--seed" => seed = v.parse().expect("seed"),
            "--yaw" => yaw = v.parse().expect("yaw"),
            "--settle" => settle = v.parse().expect("settle"),
            "-h" | "--help" => {
                println!(
                    "--material ID --thickness MM --angle DEG --shell ID --velocity M/S --cell MM --seed N --yaw DEG --settle S"
                );
                return;
            }
            other => panic!("unknown argument {other}"),
        }
        i += 2;
    }
    let data = GameData::embedded();
    let def = data
        .shell(&shell)
        .unwrap_or_else(|| panic!("unknown shell {shell}"));
    let velocity = velocity.unwrap_or(def.muzzle_velocity);
    let mut spec = ScenarioSpec::single_plate(
        Resolution { cell_mm: cell },
        &material,
        thickness,
        angle,
        &shell,
        velocity,
    );
    spec.seed = seed;
    spec.yaw_deg = yaw;
    spec.settle_s = settle;
    let (r, sim) = run_with(&data, &SimParams::default(), &spec);
    let outcome = r.outcome.map(|o| o.label()).unwrap_or("undecided");
    println!(
        "shell        {} ({}) at {:.0} m/s, {} mm cells",
        def.name, def.short, velocity, cell
    );
    println!(
        "plate        {} {:.0} mm at {:.0} deg (line of sight {:.0} mm)",
        material,
        thickness,
        angle,
        thickness / angle.to_radians().cos()
    );
    println!("outcome      {outcome}");
    println!("residual     {:.0} m/s", r.residual_velocity);
    println!("path length  {:.1} mm", r.path_mm);
    println!(
        "penetrator   {:.0}% of mass left{}",
        r.penetrator_mass_frac * 100.0,
        if r.shattered { " (shattered)" } else { "" }
    );
    println!(
        "debris       {} spawned, {} left the slice",
        r.debris_spawned, r.debris_left_slice
    );
    println!("peak stress  {:.0} MPa", r.peak_stress_mpa);
    println!(
        "cells        {} destroyed, {} moved (bulge)",
        r.cells_destroyed, r.cells_moved
    );
    println!(
        "substeps     {} during impact, {} total, sim time {:.3} ms",
        r.impact_substeps,
        sim.steps,
        sim.time * 1e3
    );
    println!("state hash   {:016x}", sim.state_hash());
    for it in &r.interactions {
        println!(
            "  plate {} {:?}: exit {:.0} m/s, path {:.1} mm",
            it.owner, it.kind, it.exit_speed, it.path_mm
        );
    }
}
