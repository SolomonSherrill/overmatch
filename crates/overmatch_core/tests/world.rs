//! The range is far larger than what stands in it: only what is there may cost anything.

use overmatch_core::sim::SimPhase;
use overmatch_core::{GameData, RangeSetup, Resolution, SavedSetup, Sim, SimParams};

const MB: usize = 1_000_000;

fn busy(cell_mm: f32) -> SavedSetup {
    let text = include_str!("../examples/setups/busy.ron");
    let mut s = SavedSetup::from_ron(text).unwrap();
    s.range.resolution = Resolution { cell_mm };
    s
}

#[test]
fn an_empty_range_takes_next_to_no_memory() {
    let data = GameData::embedded();
    for (cell_mm, most) in [(4.0, 2 * MB), (2.0, 4 * MB)] {
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
        };
        let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let cells = sim.grid.w * sim.grid.h;
        assert!(cells > 3_000_000, "{cells} cells");
        let bytes = sim.grid_bytes();
        assert!(bytes < most, "{cell_mm} mm: {bytes} bytes");
        assert_eq!(sim.phase(), SimPhase::Idle);
    }
}

/// A shot takes memory where it does something, and most of that comes back afterwards.
#[test]
fn chunks_are_packed_again_after_a_shot() {
    let data = GameData::embedded();
    let mut sim = busy(4.0).start(&data, SimParams::test_range()).unwrap();
    let before = sim.grid_bytes();
    let mut most = before;
    let mut quiet_since = None;
    while quiet_since.is_none_or(|t| sim.time < t + 2e-3) {
        sim.step();
        most = most.max(sim.grid_bytes());
        if sim.report.outcome.is_some() && sim.phase() != SimPhase::Impact {
            quiet_since.get_or_insert(sim.time);
        }
        assert!(sim.time < 0.5);
    }
    assert!(most > before && most < 16 * MB, "{before} to {most} bytes");
    // Twelve plates, few of them hit: the inside of the thick one is as it was.
    sim.pack();
    let (i, j) = sim.grid.cell_at(4600.0, 460.0).unwrap();
    assert_ne!(sim.grid.mat[sim.grid.idx(i, j)], overmatch_core::AIR);
    assert!(!sim.grid.is_unpacked(i, j));
    let after = sim.grid_bytes();
    assert!(
        after < before + (most - before) * 3 / 4 + MB,
        "{before}, {most}, {after}"
    );
}

/// What stands far away from a shot, and how large the range is, changes nothing about it.
#[test]
fn the_size_of_the_range_does_not_matter() {
    let data = GameData::embedded();
    let text = include_str!("../examples/setups/medium.ron");
    let mut s = SavedSetup::from_ron(text).unwrap();
    s.range.resolution = Resolution { cell_mm: 4.0 };
    let run = |params: SimParams| {
        let mut sim = s.start(&data, params).unwrap();
        while sim.report.decided_at_s.is_none_or(|t| sim.time < t + 2e-4) {
            sim.step();
        }
        let shell = sim.bodies.iter().find(|b| b.primary).unwrap();
        (
            sim.report.outcome,
            sim.report.path_mm,
            sim.report.residual_velocity,
            shell.pos,
            shell.angle,
        )
    };
    assert_eq!(run(SimParams::default()), run(SimParams::test_range()));
}
