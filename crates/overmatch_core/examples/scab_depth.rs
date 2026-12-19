//! Debug: tension and damage by depth through a plate under a squash head. usage: scab_depth [mm] [cell]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{EventKind, GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mm: f64 = a.first().map_or(60.0, |s| s.parse().unwrap());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let v = data.shell("hesh_105").unwrap().muzzle_velocity;
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, "hesh_105", v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let c = spec.setup.plates[0].center;
    let cell = cell_mm as f64;
    let cols = (mm / cell) as usize;
    let x_of = |k: usize| c.x - 0.5 * mm + (k as f64 + 0.5) * cell;
    let mut minp = vec![0.0f32; cols];
    let mut maxp = vec![0.0f32; cols];
    let mut bang = None;
    while sim.time < 2e-3 {
        sim.step();
        if bang.is_none()
            && sim
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Explosion { .. }))
        {
            bang = Some(sim.time);
            println!("bang at {:.1} us", sim.time * 1e6);
        }
        let Some(t0) = bang else { continue };
        let g = &sim.grid;
        for (k, (lo, hi)) in minp.iter_mut().zip(maxp.iter_mut()).enumerate() {
            for dy in -10..=10 {
                if let Some((i, j)) = g.cell_at(x_of(k), c.y + dy as f64 * cell) {
                    let q = g.idx(i, j);
                    if g.mat[q] != 0 {
                        *lo = lo.min(g.p[q]);
                        *hi = hi.max(g.p[q]);
                    }
                }
            }
        }
        if sim.time - t0 > 100e-6 {
            break;
        }
    }
    let g = &sim.grid;
    for k in 0..cols {
        let mut row = String::new();
        let mut least = 1.0f32;
        for dy in -20..=20 {
            let ch = match g.cell_at(x_of(k), c.y + dy as f64 * cell) {
                Some((i, j)) if g.mat[g.idx(i, j)] != 0 => {
                    let it = g.integ[g.idx(i, j)];
                    least = least.min(it);
                    if it > 0.9 {
                        '#'
                    } else if it > 0.5 {
                        '+'
                    } else {
                        '-'
                    }
                }
                _ => '.',
            };
            row.push(ch);
        }
        println!(
            "{:5.0} mm: p {:7.0}..{:7.0} MPa least {least:.2} {row}",
            (k as f64 + 0.5) * cell,
            minp[k],
            maxp[k]
        );
    }
}
