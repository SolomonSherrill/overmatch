//! Where a squash head's scab comes from: the plate behind the hit, every few microseconds.
//! usage: scab_map [plate mm] [cell mm]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{EventKind, GameData, Resolution, Sim, SimParams, V2};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mm: f64 = a.first().map_or(100.0, |s| s.parse().unwrap());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let every: f64 = std::env::var("EVERY").map_or(20.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let shell = std::env::var("SHELL").unwrap_or("hesh_105".into());
    let v = data.shell(&shell).unwrap().muzzle_velocity;
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, &shell, v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let c = spec.setup.plates[0].center;
    let cell = cell_mm as f64;
    let mut next = 0.0;
    let mut bang = None;
    let n = (mm / cell) as usize;
    let mut peak = vec![(0.0f32, 0.0f32); n];
    let mut early = vec![0.0f32; n];
    while sim.time < 1.2e-3 {
        sim.step();
        if let Some(t0) = bang {
            if sim.time - t0 < 60e-6 {
                let g = &sim.grid;
                for (q, pk) in peak.iter_mut().enumerate() {
                    let x = c.x - 0.5 * mm + (q as f64 + 0.5) * cell;
                    if let Some((i, j)) = g.cell_at(x, c.y) {
                        let p = g.p[g.idx(i, j)];
                        *pk = (pk.0.max(p), pk.1.min(p));
                        let x_mm = (q as f64 + 0.5) * cell;
                        if std::env::var("SERIES")
                            .is_ok_and(|s| s.parse::<f64>().unwrap() == x_mm.round())
                        {
                            println!("series {:6.2} us {p:8.0} MPa", (sim.time - t0) * 1e6);
                        }
                        if (sim.time - t0) * 5.9e6 < 2.0 * mm - x_mm - 3.0 * cell {
                            early[q] = early[q].min(p);
                        }
                    }
                }
            } else if std::env::var("PEAK").is_ok() {
                for (q, pk) in peak.iter().enumerate() {
                    println!(
                        "{:5.0} mm deep: peak {:7.0} MPa, tension {:7.0} MPa, before the echo {:7.0}",
                        (q as f64 + 0.5) * cell,
                        pk.0,
                        pk.1,
                        early[q]
                    );
                }
                return;
            }
        }
        if bang.is_none()
            && sim
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Explosion { .. }))
        {
            bang = Some(sim.time);
            next = sim.time;
        }
        let Some(t0) = bang else { continue };
        if sim.time < next {
            continue;
        }
        next += every * 1e-6;
        let g = &sim.grid;
        if std::env::var("BODIES").is_ok() {
            for b in sim.bodies.iter().filter(|b| b.alive && !b.primary) {
                let p = b.com_world() - c;
                println!(
                    "  body {:.2} kg at ({:.0}, {:.0}) mm from the plate's middle, moving ({:.0}, {:.0}) m/s",
                    b.mass, p.x, p.y, b.vel.x, b.vel.y
                );
            }
            let fwd = sim
                .debris
                .iter()
                .filter(|d| d.alive && (d.x as f64) > c.x + 0.5 * mm)
                .count();
            let back = sim
                .debris
                .iter()
                .filter(|d| d.alive && (d.x as f64) < c.x - 0.5 * mm)
                .count();
            println!("  debris: {back} in front of the plate, {fwd} behind it");
        }
        println!(
            "t {:.1} us after the bang; bodies {}, debris {}",
            (sim.time - t0) * 1e6,
            sim.bodies.iter().filter(|b| b.alive).count(),
            sim.debris.iter().filter(|d| d.alive).count()
        );
        let rows = (300.0 / cell) as i64;
        let cols = ((mm + 60.0) / cell) as i64;
        for r in (-rows / 2..rows / 2).rev().step_by(2) {
            let mut line = String::new();
            for q in 0..cols {
                let x = c.x - 0.5 * mm - 20.0 + (q as f64 + 0.5) * cell;
                let y = c.y + (r as f64 + 0.5) * cell;
                let ch = match g.cell_at(x, y).map(|(i, j)| g.idx(i, j)) {
                    Some(k) if g.mat[k] != 0 => {
                        let p = g.p[k];
                        if g.integ[k] < 0.5 {
                            'x'
                        } else if g.integ[k] < 0.99 {
                            'o'
                        } else if p < -500.0 {
                            '-'
                        } else if p > 500.0 {
                            '+'
                        } else {
                            '#'
                        }
                    }
                    _ => {
                        if sim.bodies.iter().any(|b| {
                            b.alive && !b.primary && (b.com_world() - V2::new(x, y)).len() < cell
                        }) {
                            'B'
                        } else {
                            '.'
                        }
                    }
                };
                line.push(ch);
            }
            println!("{line}");
        }
    }
}
