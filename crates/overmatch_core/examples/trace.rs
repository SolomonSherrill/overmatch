//! Debug trace of one shot: prints shell state over time.
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("ap".into());
    let th: f64 = a.get(1).map(|s| s.parse().unwrap()).unwrap_or(80.0);
    let ang: f64 = a.get(2).map(|s| s.parse().unwrap()).unwrap_or(0.0);
    let cell: f32 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(4.0);
    let every: u64 = a.get(4).map(|s| s.parse().unwrap()).unwrap_or(50);
    let data = GameData::embedded();
    let v: f64 = a
        .get(5)
        .map(|s| s.parse().unwrap())
        .unwrap_or(data.shell(&shell).unwrap().muzzle_velocity);
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", th, ang, &shell, v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
    sim.fire(&spec.fire_command());
    for _ in 0..20000 {
        sim.step();
        let from: f64 = std::env::var("OM_FROM_US")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(f64::MAX);
        if sim.time * 1e6 >= from && sim.time * 1e6 < from + 12.0 {
            let s = &sim.bodies[0];
            println!(
                "  step t={:.2} v={:.1} contacts={} F={:.3e} maxP={:.2e}",
                sim.time * 1e6,
                s.vel.x,
                sim.diag.0,
                sim.diag.1,
                sim.diag.2
            );
        }
        if sim.steps.is_multiple_of(every) || sim.report.outcome.is_some() {
            for (i, s) in sim.bodies.iter().enumerate() {
                if !s.alive {
                    continue;
                }
                let c = s.com_world();
                println!(
                    "t={:7.1}us dt={:.3}us body{} prim={} com=({:6.1},{:6.1}) v=({:6.1},{:6.1}) ang={:6.2}deg w={:8.1} m={:.3} pen={:.3} contact={} peak={:.0}",
                    sim.time * 1e6,
                    sim.last_dt * 1e6,
                    i,
                    s.primary,
                    c.x,
                    c.y,
                    s.vel.x,
                    s.vel.y,
                    s.angle.to_degrees(),
                    s.omega,
                    s.mass,
                    s.pen_mass,
                    s.in_contact,
                    sim.report.peak_stress_mpa
                );
                println!(
                    "   diag contacts={} force={:.3e} maxP={:.3e}",
                    sim.diag.0, sim.diag.1, sim.diag.2
                );
            }
        }
        if let Ok(t) = std::env::var("OM_DUMP_US") {
            let t: f64 = t.parse().unwrap();
            if sim.time * 1e6 >= t && sim.time * 1e6 - sim.last_dt * 1e6 < t {
                let s = &sim.bodies[0];
                let com = s.com_world();
                let g = &sim.grid;
                let mut marks = std::collections::BTreeMap::new();
                for c in s.cells.iter().filter(|c| c.alive) {
                    let p = s.cell_world(c);
                    if let Some((i, j)) = g.cell_at(p.x, p.y) {
                        marks.insert((i, j), if c.penetrator { 'C' } else { 'c' });
                    }
                }
                let mut seen = std::collections::BTreeSet::new();
                for c in s.cells.iter().filter(|c| c.alive) {
                    let p = s.cell_world(c);
                    if let Some((i, j)) = g.cell_at(p.x, p.y) {
                        let k = g.idx(i, j);
                        if g.mat[k] != 0 {
                            let v = s.point_vel(p);
                            let n = (g.nx[k], g.ny[k]);
                            println!(
                                "contact ka={} kb={} a={:.1} b={:.1} area={:.1} cell=({},{}) n=({:.2},{:.2}) integ={:.2} cover={:.2} vx={:.0} dup={}",
                                c.ka,
                                c.kb,
                                c.a,
                                c.b,
                                c.area_mm2,
                                i,
                                j,
                                n.0,
                                n.1,
                                g.integ[k],
                                g.cover[k],
                                v.x,
                                !seen.insert(k)
                            );
                        }
                    }
                }
                let (ci, cj) = g.cell_at(com.x, com.y).unwrap();
                for j in (cj.saturating_sub(14)..cj + 14).rev() {
                    let mut line = String::new();
                    for i in ci.saturating_sub(10)..(ci + 60).min(g.w) {
                        let k = g.idx(i, j);
                        line.push(if let Some(m) = marks.get(&(i, j)) {
                            if g.mat[k] != 0 { 'X' } else { *m }
                        } else if g.mat[k] != 0 {
                            if g.integ[k] < 0.5 { '+' } else { '#' }
                        } else {
                            '.'
                        });
                    }
                    println!("{line}");
                }
            }
        }
        if sim.report.outcome.is_some() {
            println!("{:?}", sim.report.outcome);
            break;
        }
    }
}
