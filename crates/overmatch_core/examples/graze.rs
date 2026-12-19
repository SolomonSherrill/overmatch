//! Debug: the low shot at the Sherman's corner, step by step near first contact.
use overmatch_core::events::EventKind;
use overmatch_core::gun::Gun;
use overmatch_core::{Facing, GameData, RangeSetup, Resolution, Sim, SimParams, TankSpec, V2};

fn main() {
    let data = GameData::embedded();
    let cell: f32 = std::env::args().nth(1).map_or(4.0, |s| s.parse().unwrap());
    let setup = RangeSetup {
        resolution: Resolution { cell_mm: cell },
        plates: Vec::new(),
        tanks: vec![TankSpec {
            tank: "sherman".into(),
            facing: Facing::Front,
            at: V2::new(4000.0, 0.0),
            crew: Vec::new(),
        }],
        dummies: Vec::new(),
        terrain: Vec::new(),
    };
    let shell = data.shell("ap").unwrap();
    let mut g = Gun {
        range_m: 500.0,
        height_m: 1.5,
        aim_mm: 800.0,
        aim_x_mm: 5000.0,
        elevation_deg: 0.0,
    };
    g.solve_aim(shell);
    let params = SimParams::test_range();
    let cmd = g
        .fire_command(shell, params.window_h_mm as f64, cell as f64)
        .unwrap();
    let mut sim = Sim::new(&data, params, &setup, 1);
    for y in [790.0, 795.0, 800.0, 805.0, 810.0, 815.0, 820.0] {
        let row: String = (0..40)
            .map(|k| {
                let x = 3980.0 + k as f64 * 2.0;
                let g = &sim.grid;
                match g.cell_at(x, y) {
                    Some((i, j)) if g.mat[g.idx(i, j)] != 0 => '#',
                    _ => '.',
                }
            })
            .collect();
        println!("y {y}: {row}");
    }
    sim.fire(&cmd);
    {
        let b = &sim.bodies[0];
        println!(
            "radius {:.1} com {:?} cells {}",
            b.radius(),
            b.com_world(),
            b.cells.len()
        );
    }
    while sim.time < 0.1 {
        let dt = sim.step();
        let b = &sim.bodies[0];
        let c = b.com_world();
        if c.x > 3500.0 {
            println!(
                "t {:.1} us dt {:.2} us com {:.1},{:.1} contact {}",
                sim.time * 1e6,
                dt * 1e6,
                c.x,
                c.y,
                b.in_contact
            );
        }
        if let Some(e) = sim
            .events
            .iter()
            .find(|e| matches!(e.kind, EventKind::Impact { .. }))
        {
            println!("impact at {:?}", e.pos);
            break;
        }
    }
}
