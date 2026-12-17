//! What shots do to the crew behind a plate: fires a series at RHA with a dummy behind it, bare
//! and with liners, and prints how the dummy fares. `crew [shell] [plate mm] [shots] [line]`: `line` is how high the
//! shot passes, mm (1200 is chest height).

use overmatch_core::spall::{Layer, series_shot};
use overmatch_core::{CrewState, DummySpec, GameData, Resolution, Sim, SimParams, SimPhase, V2};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shell = args.first().map_or("ap", |s| s);
    let mm: f64 = args.get(1).map_or(60.0, |s| s.parse().unwrap());
    let shots: u64 = args.get(2).map_or(4, |s| s.parse().unwrap());
    let line: f64 = args.get(3).map_or(1200.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let liner = |thickness_mm| Layer {
        material: "spall_liner",
        thickness_mm,
        gap_mm: 0.0,
    };
    for (_, cell_mm) in Resolution::PRESETS {
        for behind in [None, Some(liner(20.0)), Some(liner(40.0))] {
            let (mut joules, mut hits, mut out) = (0.0, 0, 0);
            let t = Instant::now();
            for k in 0..shots {
                let (mut s, rear) =
                    series_shot(&data, Resolution { cell_mm }, shell, mm, behind, k);
                for p in &mut s.setup.plates {
                    p.center.y += line - 450.0;
                }
                s.aim.y += line - 450.0;
                // One in the line of fire, one seated beyond it.
                for (pose, x, y) in [("standing", 500.0, 0.0), ("seated", 1100.0, 0.0)] {
                    s.setup.dummies.push(DummySpec {
                        role: "gunner".into(),
                        pose: pose.into(),
                        cut: Default::default(),
                        at: V2::new(rear + x, y),
                    });
                }
                let mut sim = Sim::new(&data, SimParams::test_range(), &s.setup, s.seed);
                sim.fire(&s.fire_command());
                let (mut fell, mut wall, mut falling) = (0.0, 0.0, 0.0);
                while sim.time < 8.0
                    && (sim.report.outcome.is_none() || sim.phase() != SimPhase::Idle)
                {
                    let (t, s) = (Instant::now(), sim.time);
                    sim.step();
                    if sim.crew.moving() {
                        fell = sim.time;
                        if s > 0.1 {
                            wall += t.elapsed().as_secs_f64();
                            falling += sim.time - s;
                        }
                    }
                }
                // (At 1x, a frame at 120 fps shows 4.2 ms of a fall.)
                println!(
                    "    falling: {:.3} ms per frame",
                    wall / falling.max(1e-9) * 0.0042 * 1e3
                );
                for r in &sim.report.crew {
                    joules += r.energy_j;
                    hits += r.hits;
                    out += (r.state == CrewState::Incapacitated) as u32;
                    let parts: Vec<String> = r
                        .parts
                        .iter()
                        .filter(|p| p.1 as u8 > 0)
                        .map(|(p, c)| format!("{:?}{:?} {}", p.side, p.kind, c.label()))
                        .collect();
                    let low = sim.crew.places(r.dummy as usize - 1)[0].pos;
                    println!(
                        "    {cell_mm} mm #{k} dummy {}: {} hits, {:.0} J, {} | {} | hips at {:.0},{:.0} still after {fell:.2} s",
                        r.dummy,
                        r.hits,
                        r.energy_j,
                        r.state.label(),
                        parts.join(", "),
                        low.x,
                        low.y,
                    );
                }
            }
            let n = shots as f64;
            println!(
                "{cell_mm} mm, {:?} liner: {:.0} J, {:.1} hits, {:.2} out per shot ({:.2} s each)",
                behind.map(|l| l.thickness_mm),
                joules / n,
                hits as f64 / n,
                out as f64 / n,
                t.elapsed().as_secs_f64() / n,
            );
        }
    }
}
