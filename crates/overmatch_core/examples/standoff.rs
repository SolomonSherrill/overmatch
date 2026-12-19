//! A HEAT round set off at a stand-off by a thin sheet in front of a thick block: how deep it goes.
//! usage: standoff [shell] [cell mm]
use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::{ScenarioSpec, finish};
use overmatch_core::{GameData, Resolution, Sim, SimParams, V2};

/// How deep the hole is from the face at `front`: the longest open run from the face along lines
/// within `band` mm of `y`.
pub fn hole_mm(sim: &Sim, front: f64, y: f64, band: f64, most: f64) -> f64 {
    let g = &sim.grid;
    let cell = sim.cell_mm;
    let mut best: f64 = 0.0;
    let n = (band / cell).round() as i64;
    for s in -n..=n {
        let yy = y + s as f64 * cell;
        let mut d = 0.0;
        while d < most {
            let x = front + d + 0.5 * cell;
            let solid = g
                .cell_at(x, yy)
                .is_some_and(|(i, j)| g.mat[g.idx(i, j)] != 0);
            if solid {
                break;
            }
            d += cell;
        }
        best = best.max(d);
    }
    best
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().map_or("heat_105", |s| s.as_str());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let def = data.shell(shell).unwrap();
    let (v, cd) = (def.muzzle_velocity, def.caliber_mm);
    let block = 700.0;
    let list: Vec<f64> = a.get(2).map_or(
        vec![0.0, 2.0, 3.0, 4.0, 5.0, 6.0, 8.0, 10.0, 13.0, 16.0],
        |s| s.split(',').map(|x| x.parse().unwrap()).collect(),
    );
    for cds in list {
        let mut spec =
            ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", block, 0.0, shell, v);
        spec.setup.plates[0].center.x = 1300.0 + cds * cd + 0.5 * block;
        let c = spec.setup.plates[0].center;
        let front = c.x - 0.5 * block;
        if cds > 0.0 {
            let mut sheet: PlateSpec = spec.setup.plates[0].clone();
            sheet.material = "mild_steel".into();
            sheet.thickness_mm = 8.0;
            sheet.center = V2::new(front - cds * cd, c.y);
            spec.setup.plates.push(sheet);
        }
        spec.aim.x = front - cds * cd - 600.0;
        let params = SimParams {
            window_w_mm: 4800.0,
            ..Default::default()
        };
        spec.seed = a.get(3).map_or(1, |s| s.parse().unwrap());
        let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        finish(&mut sim, 1.5e-3);
        let deep = hole_mm(&sim, front, c.y, 2.0 * cell_mm as f64, block);
        let dug = sim.jets.deepest.map_or(0.0, |(_, p)| p.x - front);
        println!(
            "{cell_mm} mm cells, sheet {cds} calibres ahead: hole {deep:.0} mm, jet dug to {dug:.0} mm ({:?})",
            sim.report.outcome
        );
    }
}
