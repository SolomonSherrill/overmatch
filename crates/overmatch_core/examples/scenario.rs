//! Headless shot at a single plate, or at a saved setup. Examples:
//! cargo run -p overmatch_core --example scenario -- --material rha --thickness 80 --angle 60 --shell ap --velocity 800
//! cargo run -p overmatch_core --example scenario -- --setup crates/overmatch_core/examples/setups/spaced.ron --cell 4

use overmatch_core::range::RangeSetup;
use overmatch_core::scenario::finish;
use overmatch_core::setup::{DirectShot, Fire};
use overmatch_core::{GameData, Resolution, SavedSetup, SimParams};

const HELP: &str = "\
--material ID --thickness MM --angle DEG --shell ID --velocity M/S --yaw DEG
--setup FILE.ron    (instead of the above)
--cell MM --seed N --settle S";

fn main() {
    let mut material = "rha".to_string();
    let mut thickness = 80.0;
    let mut angle = 0.0;
    let mut shell = "ap".to_string();
    let mut velocity: Option<f64> = None;
    let mut yaw = 0.0;
    let mut file: Option<String> = None;
    let mut cell: Option<f32> = None;
    let mut seed: Option<u64> = None;
    let mut settle = 0.0005;
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Options a setup file already decides.
    let mut single = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let v = args.get(i + 1).cloned().unwrap_or_default();
        match args[i].as_str() {
            "--material" => material = v,
            "--thickness" => thickness = v.parse().expect("thickness"),
            "--angle" => angle = v.parse().expect("angle"),
            "--shell" => shell = v,
            "--velocity" => velocity = Some(v.parse().expect("velocity")),
            "--yaw" => yaw = v.parse().expect("yaw"),
            "--setup" => file = Some(v),
            "--cell" => cell = Some(v.parse().expect("cell")),
            "--seed" => seed = Some(v.parse().expect("seed")),
            "--settle" => settle = v.parse().expect("settle"),
            "-h" | "--help" => {
                println!("{HELP}");
                return;
            }
            other => panic!("unknown argument {other}"),
        }
        if !matches!(
            args[i].as_str(),
            "--setup" | "--cell" | "--seed" | "--settle"
        ) {
            single.push(args[i].clone());
        }
        i += 2;
    }
    let data = GameData::embedded();
    let mut setup = match file {
        Some(f) => {
            assert!(single.is_empty(), "{single:?} cannot be used with --setup");
            let text = std::fs::read_to_string(&f).unwrap_or_else(|e| panic!("{f}: {e}"));
            SavedSetup::from_ron(&text).unwrap_or_else(|e| panic!("{f}: {e}"))
        }
        None => {
            let range = RangeSetup::single_plate(Resolution::DEFAULT, &material, thickness, angle);
            let muzzle = data.shell(&shell).map(|s| s.muzzle_velocity);
            SavedSetup {
                name: "single plate".into(),
                fire: Fire::Direct(DirectShot {
                    velocity: velocity.or(muzzle).unwrap_or_default(),
                    direction_deg: 0.0,
                    yaw_deg: yaw,
                    aim: range.plates[0].center,
                }),
                range,
                shell,
                seed: 1,
            }
        }
    };
    if let Some(c) = cell {
        setup.range.resolution = Resolution { cell_mm: c };
    }
    setup.seed = seed.unwrap_or(setup.seed);
    let mut sim = setup
        .start(&data, SimParams::default())
        .unwrap_or_else(|e| panic!("{e}"));
    finish(&mut sim, settle);
    let r = &sim.report;
    let outcome = r.outcome.map(|o| o.label()).unwrap_or("undecided");
    let def = data.shell(&setup.shell).unwrap();
    println!(
        "shell        {} ({}) at {:.0} m/s, {} mm cells",
        def.name, def.short, r.impact_velocity, sim.cell_mm
    );
    for p in &setup.range.plates {
        println!(
            "plate        {} {:.0} mm at {:.0} deg (line of sight {:.0} mm)",
            p.material,
            p.thickness_mm,
            p.angle_deg,
            p.thickness_mm / p.angle_deg.to_radians().cos()
        );
    }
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
