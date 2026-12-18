//! Crushed brittle material (ceramic rubble) resists the nose only while it is boxed in; with open
//! air beside it, it comes loose and pours out as grains, layer by layer from the free surface
//! (CLAUDE.md, Other decisions). At every resolution preset.

use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::sim::RUBBLE_INTEG;
use overmatch_core::{GameData, Resolution, ShotReport, Sim, SimParams, V2};

fn presets() -> Vec<Resolution> {
    let all = Resolution::PRESETS.iter();
    all.map(|&(_, cell_mm)| Resolution { cell_mm }).collect()
}

/// `ceramic_mm` of ceramic in front of `steel_mm` of RHA, face to face, hit head on.
fn tile(res: Resolution, (ceramic_mm, steel_mm): (f64, f64), shell: &str, v: f64) -> ScenarioSpec {
    let mut spec = ScenarioSpec::single_plate(res, "ceramic", ceramic_mm, 0.0, shell, v);
    let front = spec.setup.plates[0].clone();
    let x = front.center.x + 0.5 * (ceramic_mm + steel_mm);
    let back = PlateSpec {
        material: "rha".into(),
        thickness_mm: steel_mm,
        center: V2::new(x, front.center.y),
        ..front
    };
    spec.setup.plates.push(back);
    spec
}

/// The data, with ceramic rubble that never comes loose (as before it could).
fn stays_put() -> GameData {
    let mut data = GameData::embedded();
    for m in data.materials.iter_mut().filter(|m| m.id == "ceramic") {
        m.crumbles_to = None;
    }
    data
}

/// Every cell of the grid but its border.
fn cells(sim: &Sim) -> impl Iterator<Item = usize> + '_ {
    let g = &sim.grid;
    (1..g.h - 1).flat_map(move |j| (1..g.w - 1).map(move |i| g.idx(i, j)))
}

/// Crushed ceramic cells with air beside them that no body fills.
fn exposed(sim: &Sim) -> usize {
    let (g, data) = (&sim.grid, GameData::embedded());
    let ceramic = data.material_id("ceramic").unwrap();
    let up = g.stride();
    let in_body = |k: usize| {
        let (i, j) = g.ij(k);
        let c = g.center_mm(i, j);
        let reach = |r: f64| r + 2.0 * g.cell_mm as f64;
        sim.bodies
            .iter()
            .any(|b| b.alive && (b.com_world() - c).len() <= reach(b.radius()))
    };
    cells(sim)
        .filter(|&k| g.mat[k] == ceramic && g.integ[k] <= RUBBLE_INTEG + 0.05)
        .filter(|&k| {
            [k - 1, k + 1, k - up, k + up]
                .iter()
                .any(|&q| g.mat[q] == 0 && !in_body(q))
        })
        .count()
}

/// Once things have settled, no crushed ceramic is left standing in the open: it has poured out
/// as grains. (A rod through 60 mm of ceramic on 30 mm of steel, which leaves a hole lined with it.)
#[test]
fn no_crushed_ceramic_is_left_in_the_open() {
    for res in presets() {
        let mut spec = tile(res, (60.0, 30.0), "apfsds_120", 1500.0);
        spec.settle_s = 0.25;
        let (_, sim) = run_with(&GameData::embedded(), &SimParams::default(), &spec);
        let poured = GameData::embedded().material_id("ceramic_rubble").unwrap();
        let grains = cells(&sim).filter(|&k| sim.grid.mat[k] == poured).count();
        let (before, _) = {
            let mut spec = spec.clone();
            spec.settle_s = 0.25;
            let (_, sim) = run_with(&stays_put(), &SimParams::default(), &spec);
            (exposed(&sim), ())
        };
        let left = exposed(&sim);
        println!(
            "{res:?}: exposed crushed cells {left} (without pouring {before}), grains of it {grains}"
        );
        assert!(before > 0, "{res:?}: the shot crushed nothing in the open");
        assert!(grains > 0, "{res:?}: nothing poured out");
        assert_eq!(
            left, 0,
            "{res:?}: crushed ceramic left standing in the open"
        );
    }
}

/// Pouring takes as long as falling does, milliseconds, so it leaves the shot itself alone: the
/// dwell on the steel-backed ceramic face and what gets through are as they were.
#[test]
fn pouring_leaves_the_dwell_alone() {
    for res in presets() {
        for (v, layers) in [(760.0, (40.0, 60.0)), (900.0, (30.0, 40.0))] {
            let spec = tile(res, layers, "ap", v);
            let run =
                |data: &GameData| -> ShotReport { run_with(data, &SimParams::default(), &spec).0 };
            let (now, was) = (run(&GameData::embedded()), run(&stays_put()));
            println!(
                "{res:?} {v} m/s {layers:?}: {:?} {:.0} mm {:.0} m/s, was {:?} {:.0} mm {:.0} m/s",
                now.outcome,
                now.path_mm,
                now.residual_velocity,
                was.outcome,
                was.path_mm,
                was.residual_velocity
            );
            assert_eq!(now.outcome, was.outcome, "{res:?} {v}");
            assert!(
                (now.path_mm - was.path_mm).abs() <= 0.02 * was.path_mm.max(10.0),
                "{res:?} {v}"
            );
            assert!(
                (now.residual_velocity - was.residual_velocity).abs()
                    <= 0.02 * was.residual_velocity.max(50.0)
            );
        }
    }
}

/// The same shot comes out the same, grain for grain.
#[test]
fn pouring_is_deterministic() {
    for res in presets() {
        let mut spec = tile(res, (60.0, 30.0), "apfsds_120", 1500.0);
        spec.settle_s = 0.1;
        let hash = || {
            run_with(&GameData::embedded(), &SimParams::default(), &spec)
                .1
                .state_hash()
        };
        assert_eq!(hash(), hash(), "{res:?}");
    }
}
