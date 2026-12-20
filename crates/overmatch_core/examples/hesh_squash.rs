//! How a squash head squashes onto a plate, step by step: the shell's speed, the filler still in
//! it, the pad on the face (its mass and how far across it reaches) and when it goes off.
//! usage: hesh_squash [plate mm] [cell mm] [m/s]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{EventKind, GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mm: f64 = a.first().map_or(100.0, |s| s.parse().unwrap());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let def = data.shell("hesh_105").unwrap();
    let v: f64 = a.get(2).map_or(def.muzzle_velocity, |s| s.parse().unwrap());
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, "hesh_105", v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let filler = data.material_id("plastic_explosive").unwrap();
    let mut last = -1.0;
    while sim.time < 1.5e-3 {
        sim.step();
        let Some(t0) = sim.report.first_contact_s else {
            continue;
        };
        let us = (sim.time - t0) * 1e6;
        let bang = sim
            .events
            .iter()
            .any(|e| matches!(e.kind, EventKind::Explosion { .. }));
        let every = std::env::var("EVERY").map_or(25.0, |s| s.parse().unwrap());
        if us - last < every && !bang {
            continue;
        }
        last = us;
        let shell = sim.bodies.iter().find(|b| b.primary && b.alive);
        let (speed, left) = shell.map_or((0.0, 0.0), |b| {
            let kg = b
                .cells
                .iter()
                .filter(|c| c.alive && c.mat == filler)
                .map(|c| c.mass)
                .sum();
            (b.speed(), kg)
        });
        let ys: Vec<f64> = sim.fuzes.pad_bits().map(|p| p.0.y).collect();
        let pads = sim.fuzes.pads_now(cell_mm as f64);
        let across = pads.iter().map(|p| p.1).fold(0.0, f64::max);
        let pad_kg: f64 = pads.iter().map(|p| p.2).sum();
        let face = spec.setup.plates[0].center.x - 0.5 * mm;
        let tip = shell.map_or(0.0, |b| {
            b.cells
                .iter()
                .filter(|c| c.alive)
                .map(|c| b.cell_world(c).x)
                .fold(f64::MIN, f64::max)
                - face
        });
        let n = shell.map_or(0, |b| b.cells.iter().filter(|c| c.alive).count());
        print!("tip {tip:6.1} mm past the face, {n:5} cells; ");
        println!(
            "{us:7.1} us: shell {speed:6.1} m/s, filler in it {left:5.2} kg, pad {:4} bits {pad_kg:4.2} kg {:5.1} mm across ({:.2} calibres){}",
            ys.len(),
            across,
            across / def.caliber_mm,
            if bang { "  BANG" } else { "" }
        );
        if bang {
            break;
        }
    }
}
