//! Depth of penetration: a tile of one material in front of a thick block of RHA, and a HEAT round
//! fired at it head-on. How deep the jet still digs into the block, against the block alone, gives
//! how much jet each mm of the tile stops compared with RHA (its thickness efficiency).
//! usage: jet_dop [material] [tile mm,...] [shell] [cell mm]
use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::{ScenarioSpec, finish};
use overmatch_core::{GameData, Resolution, Sim, SimParams, V2};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mat = a.first().map_or("ceramic", |s| s.as_str());
    let tiles: Vec<f64> = a.get(1).map_or(vec![50.0, 100.0, 150.0], |s| {
        s.split(',').map(|x| x.parse().unwrap()).collect()
    });
    let shell = a.get(2).map_or("heat_105", |s| s.as_str());
    let cell_mm: f32 = a.get(3).map_or(4.0, |s| s.parse().unwrap());
    let mut data = GameData::embedded();
    // JD=k: try another jet_defeat for the material without rebuilding.
    if let Ok(k) = std::env::var("JD") {
        let m = data
            .materials
            .iter_mut()
            .find(|m| m.id == mat)
            .expect("material");
        m.jet_defeat = Some(k.parse().unwrap());
    }
    let data = data;
    let v = data.shell(shell).unwrap().muzzle_velocity;
    let block = 800.0;
    // (Every case is set off by the same thin sheet in front, so the jet has as far to go to the
    // block whatever lies between: the tile, or air.)
    let dug = |m: &str, tile: f64, seed: u64| {
        let mut spec =
            ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", block, 0.0, shell, v);
        spec.setup.plates[0].center.x = 1600.0 + 0.5 * block;
        let c = spec.setup.plates[0].center;
        let front = c.x - 0.5 * block;
        let sheet = PlateSpec {
            material: "mild_steel".into(),
            thickness_mm: 2.0 * cell_mm as f64,
            height_mm: spec.setup.plates[0].height_mm,
            angle_deg: 0.0,
            center: V2::new(front - tile - cell_mm as f64, c.y),
        };
        spec.setup.plates.push(sheet);
        if tile > 0.0 && m != "air" {
            let t = PlateSpec {
                material: m.into(),
                thickness_mm: tile,
                height_mm: spec.setup.plates[0].height_mm,
                angle_deg: 0.0,
                center: V2::new(front - 0.5 * tile, c.y),
            };
            spec.setup.plates.push(t);
        }
        spec.aim.x = front - tile - 600.0;
        spec.seed = seed;
        let params = SimParams {
            window_w_mm: 4800.0,
            ..Default::default()
        };
        let mut sim = Sim::new(&data, params, &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        finish(&mut sim, 1.5e-3);
        sim.jets.deepest.map_or(0.0, |(_, p)| p.x - front)
    };
    let n: u64 = std::env::var("SEEDS").map_or(3, |s| s.parse().unwrap());
    let seeds: Vec<u64> = (1..=n).collect();
    let mean =
        |m: &str, t: f64| seeds.iter().map(|&s| dug(m, t, s)).sum::<f64>() / seeds.len() as f64;
    println!("{shell}, {cell_mm} mm cells:");
    for t in tiles {
        let (air, rha, it) = (mean("air", t), mean("rha", t), mean(mat, t));
        println!(
            "  {t:.0} mm: into the block behind air {air:.0} mm, behind RHA {rha:.0}, behind {mat} {it:.0}: it stops {:.2} times as much jet as RHA",
            (air - it) / (air - rha)
        );
    }
}
