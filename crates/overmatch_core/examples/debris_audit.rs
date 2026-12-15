//! Where does the debris that ends up behind a plate come from?
//! usage: debris_audit <shell> <thickness_mm> <angle_deg> <cell_mm> [velocity]
use overmatch_core::debris::DebrisKind;
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("ap".into());
    let th: f64 = a.get(1).map(|s| s.parse().unwrap()).unwrap_or(150.0);
    let ang: f64 = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(0.0);
    let cell: f32 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(4.0);
    let data = GameData::embedded();
    let v: f64 = a
        .get(4)
        .map(|s| s.parse().unwrap())
        .unwrap_or(data.shell(&shell).unwrap().muzzle_velocity);
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", th, ang, &shell, v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
    // Plate signed-distance along x at each row (0 deg only gives exact faces; for angled
    // plates we classify by "is the straight line from origin to here blocked by intact cells").
    // Plate faces along x (exact for 0 deg plates), from the solid cells above the ground.
    let (mut xf, mut xr) = (f32::MAX, f32::MIN);
    for j in 2..sim.grid.h {
        for i in 0..sim.grid.w {
            if sim.grid.mat[sim.grid.idx(i, j)] != 0 {
                let c = sim.grid.center_mm(i, j);
                xf = xf.min(c.x as f32 - 0.5 * cell);
                xr = xr.max(c.x as f32 + 0.5 * cell);
            }
        }
    }
    let zone = |x: f32| {
        if x < xf {
            "front"
        } else if x <= xr {
            "inside"
        } else {
            "behind"
        }
    };
    sim.fire(&spec.fire_command());
    let mut t_end = None;
    let mut violations = 0usize;
    let mut worst: Vec<String> = Vec::new();
    let key = |d: &overmatch_core::debris::Debris| d.id;
    for _ in 0..400000 {
        let before_mat = sim.grid.mat.clone();
        let before: std::collections::HashMap<_, _> = sim
            .debris
            .iter()
            .filter(|d| d.alive && !d.resting)
            .map(|d| (key(d), (d.x, d.y)))
            .collect();
        sim.step();
        // Straight segment of this step must not cross a cell that was solid before
        // the step and is still solid after it.
        for d in sim.debris.iter().filter(|d| d.alive) {
            let Some(&(x0, y0)) = before.get(&key(d)) else {
                continue;
            };
            let len = ((d.x - x0).powi(2) + (d.y - y0).powi(2)).sqrt();
            let n = (len / (0.2 * cell)).ceil().max(1.0) as usize;
            let start = sim.grid.cell_at(x0 as f64, y0 as f64);
            for s in 1..n {
                let t = s as f32 / n as f32;
                if sim
                    .grid
                    .cell_at((x0 + (d.x - x0) * t) as f64, (y0 + (d.y - y0) * t) as f64)
                    == start
                {
                    continue;
                }
                let t = s as f32 / n as f32;
                if let Some((i, j)) = sim
                    .grid
                    .cell_at((x0 + (d.x - x0) * t) as f64, (y0 + (d.y - y0) * t) as f64)
                {
                    let k = sim.grid.idx(i, j);
                    if before_mat[k] != 0 && sim.grid.mat[k] != 0 {
                        violations += 1;
                        if worst.len() < 5 {
                            worst.push(format!(
                                "t={:.1}us ({x0:.1},{y0:.1})->({:.1},{:.1}) through cell ({i},{j})",
                                sim.time * 1e6,
                                d.x,
                                d.y
                            ));
                        }
                        break;
                    }
                }
            }
        }
        if sim.report.outcome.is_some() && t_end.is_none() {
            t_end = Some(sim.time + 3e-3);
        }
        if t_end.is_some_and(|t| sim.time > t) {
            break;
        }
    }
    let g = &sim.grid;
    // Count intact plate cells along the straight segment origin -> position.
    let blocked = |x0: f32, y0: f32, x1: f32, y1: f32| -> usize {
        let len = ((x1 - x0).powi(2) + (y1 - y0).powi(2)).sqrt();
        let n = (len / (0.25 * cell)).ceil().max(1.0) as usize;
        let mut last = None;
        let mut count = 0;
        for s in 0..=n {
            let t = s as f32 / n as f32;
            if let Some(ij) = g.cell_at((x0 + (x1 - x0) * t) as f64, (y0 + (y1 - y0) * t) as f64) {
                if Some(ij) != last && g.mat[g.idx(ij.0, ij.1)] != 0 {
                    count += 1;
                }
                last = Some(ij);
            }
        }
        count
    };
    println!("step-path violations: {violations} {worst:?}");
    println!(
        "outcome {:?} at {cell} mm: {} debris spawned, {} cells destroyed",
        sim.report.outcome, sim.report.debris_spawned, sim.report.cells_destroyed
    );
    let mut rows = std::collections::BTreeMap::new();
    for d in sim.debris.iter().filter(|d| d.alive) {
        let b = blocked(d.ox, d.oy, d.x, d.y);
        let kind = match d.kind {
            DebrisKind::Spall => "spall",
            DebrisKind::Ejecta => "ejecta",
            DebrisKind::ShellFragment => "shellfrag",
        };
        let crossed = if b >= 2 {
            "crossed>=2 intact cells"
        } else {
            "clear path"
        };
        let st = if d.out_of_slice {
            "out-of-slice"
        } else if d.resting {
            "resting"
        } else {
            "moving"
        };
        let path = format!("{}->{}", zone(d.ox), zone(d.x));
        *rows.entry((kind, crossed, st, path)).or_insert(0) += 1;
        if b >= 2 && std::env::var("OM_LIST").is_ok() {
            println!(
                "  {kind} from ({:.0},{:.0}) to ({:.0},{:.0}) crossing {b} intact cells, {st}",
                d.ox, d.oy, d.x, d.y
            );
        }
    }
    for ((k, c, s, p), n) in rows {
        println!("  {n:5}  {k:10} {p:16} {c:24} {s}");
    }
}
