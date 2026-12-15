//! Speed vs depth into a thick RHA block: vhist <shell> <cell> <v>
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cell: f32 = a[1].parse().unwrap();
    let v: f64 = a[2].parse().unwrap();
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let thick: f64 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(300.0);
    let spec =
        ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", thick, 0.0, &a[0], v);
    let face = spec.setup.plates[0].center.x - thick / 2.0;
    let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let mut next = 0.0;
    let mut seen_ev = 0usize;
    let mut last_destroyed = 0usize;
    let mut next_print = 0.0f64;
    for _ in 0..3_000_000 {
        sim.step();
        let Some(s) = sim.bodies.iter().find(|b| b.primary) else {
            break;
        };
        let d = s.nose_world().x - face;
        if std::env::var("OM_EV").is_ok() && d > 110.0 && d < 175.0 {
            let ev: Vec<String> = sim.events[seen_ev.min(sim.events.len())..]
                .iter()
                .map(|e| format!("{:?}", e.kind).chars().take(60).collect())
                .collect();
            seen_ev = sim.events.len();
            if !ev.is_empty()
                || (sim.report.cells_destroyed != last_destroyed)
                || s.vel.x < 45.0 && next_print < sim.time
            {
                next_print = sim.time + 20e-6;
                last_destroyed = sim.report.cells_destroyed;
                println!(
                    "  t={:.1}us d={d:.1} v={:.1} contact={} destroyed={} debris={} ev={:?}",
                    sim.time * 1e6,
                    s.vel.x,
                    s.in_contact,
                    sim.report.cells_destroyed,
                    sim.debris.len(),
                    ev
                );
            }
        }
        if d >= next {
            println!(
                "depth={d:6.1} v={:6.1} vy={:5.1} ang={:5.2} omega={:8.0} cells={} t={:.0}us",
                s.vel.x,
                s.vel.y,
                s.angle,
                s.omega,
                s.alive_cells(),
                sim.time * 1e6
            );
            next += 10.0;
            if std::env::var("OM_AHEAD").is_ok() {
                let nose = s.nose_world();
                let mut row = String::new();
                for dy in -6i32..=6 {
                    row.clear();
                    for dx in -6i32..=10 {
                        let (x, y) = (
                            nose.x + dx as f64 * cell as f64,
                            nose.y + dy as f64 * cell as f64,
                        );
                        let c = match sim.grid.cell_at(x, y) {
                            Some((i, j)) => {
                                let k = sim.grid.idx(i, j);
                                let g = &sim.grid;
                                if g.mat[k] == overmatch_core::AIR {
                                    '.'
                                } else if g.owner[k] != 1 {
                                    'r'
                                } else if g.eat[k] > 0.0 {
                                    'e'
                                } else if g.integ[k] < 0.5 {
                                    '+'
                                } else if g.crush[k] > 0.3 {
                                    'c'
                                } else if g.integ[k] < 0.99 {
                                    '='
                                } else {
                                    '#'
                                }
                            }
                            None => '?',
                        };
                        row.push(if dx == 0 && dy == 0 { 'N' } else { c });
                    }
                    println!("   {row}");
                }
                println!("   in_contact={} stopped={}", s.in_contact, s.stopped);
                let mut ps = String::new();
                let mut is = String::new();
                for dx in 0..16 {
                    if let Some((i, j)) = sim.grid.cell_at(nose.x + dx as f64 * cell as f64, nose.y)
                    {
                        let k = sim.grid.idx(i, j);
                        ps += &format!("{:6.0}", sim.grid.p[k]);
                        is += &format!("{:6.2}", sim.grid.integ[k]);
                    }
                }
                println!("   p ahead:     {ps}\n   integ ahead: {is}");
            }
        }
        if sim.report.outcome.is_some() {
            println!("end depth={d:.1} {:?}", sim.report.outcome);
            break;
        }
    }
}
