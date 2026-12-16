//! Do moving bodies and plate material share space? Fires a shot and, every step, adds up for
//! each grid cell a moving body reaches the share the body covers and the share still solid.
//! usage: overlap [shell] [material] [mm] [deg] [cell_mm]
use overmatch_core::overlap::{Overlap, overlaps};
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let text = |i: usize, d: &str| a.get(i).cloned().unwrap_or(d.into());
    let num = |i: usize, d: f64| a.get(i).map_or(d, |s| s.parse().unwrap());
    let (shell, mat) = (text(0, "ap"), text(1, "rha"));
    let (mm, deg) = (num(2, 120.0), num(3, 0.0));
    let data = GameData::embedded();
    let v = data.shell(&shell).expect("shell").muzzle_velocity;
    for cell in a
        .get(4)
        .map_or(vec![2.0, 4.0, 8.0], |s| vec![s.parse().unwrap()])
    {
        let res = Resolution { cell_mm: cell };
        let spec = ScenarioSpec::single_plate(res, &mat, mm, deg, &shell, v);
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
        sim.fire(&spec.fire_command());
        let mut hist = [[0u64; 11]; 2];
        let mut worst = [(0.0, String::new()), (0.0, String::new())];
        let (mut steps, mut sum) = (0, [0.0; 2]);
        while sim.report.decided_at_s.is_none_or(|t| sim.time < t + 2e-4) {
            sim.step();
            steps += 1;
            for Overlap {
                body,
                at,
                cut,
                excess,
            } in overlaps(&mut sim)
            {
                let w = cut as usize;
                if excess > std::env::var("OM_OVER").map_or(9.0, |s| s.parse().unwrap()) {
                    let g = &sim.grid;
                    let (i, j) = g.cell_at(at.x, at.y).unwrap();
                    let k = g.idx(i, j);
                    let b = &sim.bodies[body];
                    let (la, lb) = b.frame().local(at);
                    println!(
                        "t={:.2} body {body} {:?} cut={cut} excess={excess:.2} cover={:.2} eat={:.2} integ={:.2} owner={} local=({la:.1},{lb:.1}) nose_a={:.1} v={:.0} w={:.0} n=({:.2},{:.2}) angle={:.1} vdir={:.1}",
                        sim.time * 1e6,
                        b.kind,
                        g.cover[k],
                        g.eat[k],
                        g.integ[k],
                        g.owner[k],
                        b.extent.nose_a,
                        b.speed(),
                        b.omega,
                        g.nx[k],
                        g.ny[k],
                        b.angle.to_degrees(),
                        b.vel.angle().to_degrees()
                    );
                }
                sum[w] += excess;
                hist[w][((excess * 10.0) as usize).min(10)] += 1;
                if excess > worst[w].0 {
                    worst[w] = (
                        excess,
                        format!(
                            "body {body} at {:.0},{:.0} t={:.1} us v={:.0}",
                            at.x,
                            at.y,
                            sim.time * 1e6,
                            sim.bodies[body].speed()
                        ),
                    );
                }
            }
        }
        println!(
            "{shell} into {mm} mm {mat} at {deg} deg, {cell} mm cells, {:?}",
            sim.report.outcome.unwrap()
        );
        for (w, name) in ["whole cells", "being cut"].iter().enumerate() {
            println!(
                "  {name:12} overlap 0-.1 .. 1: {:?}  mean {:.3} cells per step, worst {:.2}: {}",
                hist[w],
                sum[w] / steps as f64,
                worst[w].0,
                worst[w].1
            );
        }
    }
}
