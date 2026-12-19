//! APHE broken up on plates: how many pieces it ends in, whether it went off, and how much filler
//! is still loose in a piece afterwards.
//! usage: aphe_break [cell mm] [aphe | aphe_front]
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{EventKind, GameData, Resolution, SimParams};

fn main() {
    let mut data = GameData::embedded();
    // (A variant with its filler moved forward, 170 mm from the base, so that a round snapping in
    // the middle leaves the filler on the front piece and the fuze on the rear.)
    let mut front = data.shell("aphe").unwrap().clone();
    front.id = "aphe_front".into();
    let mut p = front.profile.clone().unwrap();
    p.filler.as_mut().unwrap().from_mm = 170.0;
    front.layout = p.draw(front.length_mm, front.caliber_mm);
    front.profile = Some(p);
    data.shells.push(front);
    let shell = std::env::args().nth(2).unwrap_or("aphe".into());
    let cell: f32 = std::env::args()
        .nth(1)
        .map(|s| s.parse().unwrap())
        .unwrap_or(4.0);
    let filler = data.material_id("explosive").unwrap();
    for mat in ["rha", "hhs", "face_hardened"] {
        for thick in [60.0, 100.0, 150.0] {
            for angle in [0.0, 45.0, 60.0, 70.0] {
                for speed in [650.0, 850.0, 1000.0] {
                    let spec = ScenarioSpec::single_plate(
                        Resolution { cell_mm: cell },
                        mat,
                        thick,
                        angle,
                        &shell,
                        speed,
                    );
                    let (r, mut sim) = run_with(&data, &SimParams::default(), &spec);
                    let end = sim.time + 0.03;
                    while sim.time < end {
                        sim.step();
                    }
                    let count = |f: &dyn Fn(&EventKind) -> bool| {
                        sim.events.iter().filter(|e| f(&e.kind)).count()
                    };
                    let booms = count(&|k| matches!(k, EventKind::Explosion { .. }));
                    let shatter = count(&|k| matches!(k, EventKind::Shatter { .. }));
                    let pieces = sim
                        .bodies
                        .iter()
                        .filter(|b| b.alive && b.shell_id == shell)
                        .count();
                    let left: Vec<String> = sim
                        .bodies
                        .iter()
                        .filter(|b| b.alive && !b.exited)
                        .filter_map(|b| {
                            let kg: f64 = b
                                .cells
                                .iter()
                                .filter(|c| c.alive && c.mat == filler)
                                .map(|c| c.mass)
                                .sum();
                            (kg > 0.0).then(|| format!("body {} {:.3} kg", b.id, kg))
                        })
                        .collect();
                    println!(
                        "{mat} {thick} mm {angle} deg {speed} m/s: {:?}, shatter {shatter}, pieces {pieces}, explosions {booms}, filler left {left:?}, t {:.4}",
                        r.outcome, sim.time
                    );
                }
            }
        }
    }
}
