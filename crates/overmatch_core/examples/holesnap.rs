//! What sits inside a shell's footprint over time: holesnap <shell> <plate mm> <cell>
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{AIR, GameData, Resolution, Sim, SimParams};
const AMBIENT_K: f32 = 293.15;
use std::collections::BTreeSet;
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t: f64 = a[1].parse().unwrap();
    let cell: f32 = a[2].parse().unwrap();
    let ang: f64 = a.get(3).map(|s| s.parse().unwrap()).unwrap_or(0.0);
    let data = GameData::embedded();
    let spec =
        ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", t, ang, &a[0], 760.0);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let mut prev: std::collections::BTreeMap<u32, (f32, f32)> = Default::default();
    let mut next_snap = None;
    for _ in 0..2_000_000 {
        sim.step();
        let Some(tc) = sim.report.first_contact_s else {
            continue;
        };
        let ns = *next_snap.get_or_insert(tc);
        if sim.time < ns {
            continue;
        }
        next_snap = Some(ns + 40e-6);
        let g = &sim.grid;
        let Some(s) = sim.bodies.iter().find(|b| b.primary) else {
            break;
        };
        let mut foot = BTreeSet::new();
        for c in s.cells.iter().filter(|c| c.alive) {
            let p = s.cell_world(c);
            if let Some((i, j)) = g.cell_at(p.x, p.y) {
                foot.insert(g.idx(i, j));
            }
        }
        let (mut solid, mut rubble, mut partial, mut hot_solid) = (0, 0, 0, 0);
        for &k in &foot {
            if g.mat[k] != AIR {
                solid += 1;
                if g.owner[k] == 0 {
                    rubble += 1;
                }
                if g.integ[k] < 0.999 || g.eat[k] > 0.0 {
                    partial += 1;
                }
                if g.temp[k] > 700.0 {
                    hot_solid += 1;
                }
            }
        }
        let air_warm = (0..g.h)
            .flat_map(|j| (0..g.w).map(move |i| g.idx(i, j)))
            .filter(|&k| g.mat[k] == AIR && g.temp[k] != AMBIENT_K)
            .count();
        let (mut deb_in, mut deb_in_hot, mut deb_in_still) = (0, 0, 0);
        let mut cur = std::collections::BTreeMap::new();
        for d in sim.debris.iter().filter(|d| d.alive) {
            cur.insert(d.id, (d.x, d.y));
            if let Some((i, j)) = g.cell_at(d.x as f64, d.y as f64)
                && foot.contains(&g.idx(i, j))
            {
                deb_in += 1;
                if d.temp > 700.0 {
                    deb_in_hot += 1;
                }
                if let Some(&(px, py)) = prev.get(&d.id)
                    && (px - d.x).abs() < 0.01
                    && (py - d.y).abs() < 0.01
                {
                    deb_in_still += 1;
                }
            }
        }
        prev = cur;
        let mut by: std::collections::BTreeMap<String, usize> = Default::default();
        for d in sim.debris.iter().filter(|d| d.alive) {
            if let Some((i, j)) = g.cell_at(d.x as f64, d.y as f64)
                && foot.contains(&g.idx(i, j))
            {
                *by.entry(format!(
                    "{}/{:?}/{}/{}/age{}us",
                    data.mat(d.mat).id,
                    d.kind,
                    if d.temp > 700.0 { "hot" } else { "cool" },
                    if d.out_of_slice {
                        "OUT"
                    } else if d.resting {
                        "RESTING"
                    } else {
                        "moving"
                    },
                    ((d.age * 1e6) as i32 / 100) * 100
                ))
                .or_default() += 1;
            }
        }
        println!(
            "t+{:5.0}us nose_x={:6.1} v={:5.0} footprint={} plate-grid cells under shell: {solid} (rubble {rubble}, partial {partial}, >700K {hot_solid}) | air cells with temp != ambient: {air_warm} | debris inside shell: {deb_in} (>700K {deb_in_hot}, not moved in 40us {deb_in_still})",
            (sim.time - tc) * 1e6,
            s.nose_world().x,
            s.vel.x,
            foot.len()
        );
        println!("        inside by material/kind: {by:?}");
        if sim.time - tc > 700e-6 {
            break;
        }
    }
}
