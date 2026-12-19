//! Filled shells head-on into thin and medium plates of RHA at both sizes, run 10 ms on: what comes
//! of it, how much is destroyed, and what is behind the plate and how fast. Written for plain HE:
//! drafts of HE rounds (thin case, TNT, a fuze with no delay) went off with their full energy but
//! holed no plate, not even 6 mm, as a burst on the face pushes on it too little; that coupling
//! is what HE still needs.
//! usage: he_plates <shell>...
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{EventKind, GameData, Resolution, SimParams};

fn main() {
    let data = GameData::embedded();
    let params = SimParams::default();
    let shells: Vec<String> = std::env::args().skip(1).collect();
    for shell in &shells {
        let v = data.shell(shell).unwrap().muzzle_velocity;
        for cell in [4.0f32, 2.0] {
            for mm in [6.0, 10.0, 16.0, 25.0, 40.0] {
                let spec = ScenarioSpec::single_plate(
                    Resolution { cell_mm: cell },
                    "rha",
                    mm,
                    0.0,
                    shell,
                    v,
                );
                let (r, mut sim) = run_with(&data, &params, &spec);
                let end = sim.time + 0.01;
                while sim.time < end {
                    sim.step();
                }
                let booms = sim
                    .events
                    .iter()
                    .filter(|e| matches!(e.kind, EventKind::Explosion { .. }))
                    .count();
                let behind = 860.0 + 0.5 * mm;
                let fastest = sim
                    .debris
                    .iter()
                    .filter(|d| d.alive && d.x as f64 > behind)
                    .map(|d| (d.vx as f64).hypot(d.vy as f64))
                    .fold(0.0f64, f64::max);
                let n_behind = sim
                    .debris
                    .iter()
                    .filter(|d| d.alive && d.x as f64 > behind)
                    .count();
                println!(
                    "{shell} {cell} mm cells, {mm} mm: {:?}, explosions {booms}, cells destroyed {}, debris behind {n_behind} (fastest {fastest:.0} m/s), blast {:.0} kJ",
                    r.outcome,
                    sim.report.cells_destroyed,
                    sim.ledger.blast_j * 1e-3
                );
            }
        }
    }
}
