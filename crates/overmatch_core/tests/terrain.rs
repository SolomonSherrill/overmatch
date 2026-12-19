//! Ground: shells in soil, shells off flat ground, and grains that fall, slide and hold.

use overmatch_core::attack::Levels;
use overmatch_core::scenario::finish;
use overmatch_core::session::{Input, Session};
use overmatch_core::{
    FireCommand, GameData, Outcome, RangeSetup, Resolution, Sim, SimParams, SimPhase, Terrain, V2,
};

fn ground(cell_mm: f32, terrain: Vec<Terrain>) -> RangeSetup {
    RangeSetup {
        terrain,
        plates: Vec::new(),
        ..RangeSetup::single_plate(Resolution { cell_mm }, "rha", 10.0, 0.0)
    }
}

fn block(material: &str, x0: f64, y0: f64, x1: f64, y1: f64) -> Terrain {
    Terrain::Berm {
        material: material.into(),
        points: vec![
            V2::new(x0, y0),
            V2::new(x1, y0),
            V2::new(x1, y1),
            V2::new(x0, y1),
        ],
    }
}

fn params(w: f32, h: f32) -> SimParams {
    SimParams {
        window_w_mm: w,
        window_h_mm: h,
        ..Default::default()
    }
}

/// AP at 760 m/s, level, into a block of soil `mm` thick from x = 600. Speed it left with and
/// how far its nose got.
fn into_soil(cell_mm: f32, mm: f64) -> (Option<Outcome>, f64, f64) {
    let setup = ground(cell_mm, vec![block("soil", 600.0, 0.0, 600.0 + mm, 1000.0)]);
    let mut sim = Sim::new(&GameData::embedded(), params(3600.0, 1400.0), &setup, 1);
    sim.fire(&FireCommand {
        shell: "ap".into(),
        pos_mm: V2::new(300.0, 500.0),
        vel: V2::new(760.0, 0.0),
        yaw_deg: 0.0,
    });
    finish(&mut sim, 0.0);
    let b = sim.bodies.iter().find(|b| b.primary).unwrap();
    let r = &sim.report;
    let left = if r.outcome == Some(Outcome::Penetrated) {
        r.residual_velocity
    } else {
        0.0
    };
    (r.outcome, left, b.nose_world().x - 600.0)
}

#[test]
fn more_soil_leaves_a_shell_slower() {
    for cell_mm in overmatch_core::testing::cells() {
        let speeds: Vec<f64> = [300.0, 600.0, 900.0]
            .iter()
            .map(|&mm| into_soil(cell_mm, mm).1)
            .collect();
        assert!(
            speeds[0] > 0.0,
            "{cell_mm} mm: 300 mm of soil stops it: {speeds:?}"
        );
        assert!(
            speeds.windows(2).all(|w| w[0] > w[1]),
            "{cell_mm} mm: {speeds:?}"
        );
    }
}

/// 76.2 mm AP at 760 m/s is stopped by at most about 2 m of packed soil.
#[test]
fn two_metres_of_packed_soil_stop_ap() {
    for cell_mm in overmatch_core::testing::cells() {
        let (outcome, left, depth) = into_soil(cell_mm, 2000.0);
        assert_ne!(
            outcome,
            Some(Outcome::Penetrated),
            "{cell_mm} mm: {left} m/s left"
        );
        assert!(
            depth < 2000.0 && depth > 800.0,
            "{cell_mm} mm: {depth:.0} mm deep"
        );
    }
}

/// Glancing shots off flat ground: at 6 degrees more of them than at 25.
#[test]
fn flat_ground_glances_a_shallow_shot_more_than_a_steep_one() {
    let data = GameData::embedded();
    for cell_mm in overmatch_core::testing::cells() {
        let glances = |deg: f64| {
            (0..4)
                .filter(|&n| {
                    let setup = ground(cell_mm, vec![block("soil", 0.0, 0.0, 4000.0, 400.0)]);
                    let mut sim = Sim::new(&data, params(4000.0, 1500.0), &setup, 1 + n);
                    let d = V2::from_angle(-deg.to_radians());
                    let hit = V2::new(1200.0 + 37.0 * n as f64, 400.0);
                    sim.fire(&FireCommand {
                        shell: "ap".into(),
                        pos_mm: hit - d * 300.0,
                        vel: d * 760.0,
                        yaw_deg: 0.6 * (n as f64 - 1.5),
                    });
                    finish(&mut sim, 0.0);
                    sim.report.outcome == Some(Outcome::Ricochet)
                })
                .count()
        };
        let (shallow, steep) = (glances(6.0), glances(25.0));
        assert!(
            shallow >= 3 && steep <= 1,
            "{cell_mm} mm: {shallow} of 4 at 6 degrees, {steep} at 25"
        );
    }
}

/// Run until nothing moves, at most `s` seconds.
fn settle(sim: &mut Sim, s: f64) {
    sim.step();
    while sim.phase() != SimPhase::Idle && sim.time < s {
        sim.step();
    }
}

/// Mass of all the cells of material `m`, in cells.
fn cells_of(sim: &Sim, m: u8) -> f64 {
    let g = &sim.grid;
    g.solid_cells()
        .filter(|&k| g.mat[k] == m)
        .map(|k| g.cover[k] as f64)
        .sum()
}

/// Steepness of the left side of a heap, degrees: from where it is a quarter as high as at its top
/// to where it is three quarters as high.
fn flank_deg(sim: &Sim, m: u8) -> f64 {
    let g = &sim.grid;
    let top = |i: usize| {
        (1..g.h)
            .rev()
            .find(|&j| g.mat[g.idx(i, j)] == m)
            .unwrap_or(0)
    };
    let tops: Vec<usize> = (0..g.w).map(top).collect();
    let high = *tops.iter().max().unwrap() as f64;
    let peak = tops.iter().position(|&t| t as f64 == high).unwrap();
    let at = |share: f64| {
        (0..=peak)
            .find(|&i| tops[i] as f64 >= share * high)
            .unwrap() as f64
    };
    let (a, b) = (at(0.25), at(0.75));
    (0.5 * high / (b - a).max(0.5)).atan().to_degrees()
}

/// A block of sand dropped from the air lands loose and runs into a heap at about its angle of
/// repose (32 degrees), the same at every cell size, with not a grain lost.
#[test]
fn dropped_sand_heaps_up_at_its_angle_of_repose() {
    let data = GameData::embedded();
    let sand = data.material_id("sand").unwrap();
    let mut angles = Vec::new();
    for cell_mm in overmatch_core::testing::cells() {
        let setup = ground(cell_mm, vec![block("sand", 950.0, 100.0, 1050.0, 400.0)]);
        let mut sim = Sim::new(&data, params(2000.0, 1000.0), &setup, 1);
        let before = cells_of(&sim, sand);
        settle(&mut sim, 5.0);
        assert_eq!(sim.phase(), SimPhase::Idle, "{cell_mm} mm: still moving");
        let after = cells_of(&sim, sand);
        assert!(
            (after - before).abs() < 1e-3 * before,
            "{cell_mm} mm: {before} -> {after}"
        );
        let deg = flank_deg(&sim, sand);
        assert!(
            (24.0..=40.0).contains(&deg),
            "{cell_mm} mm: {deg:.1} degrees"
        );
        angles.push(deg);
    }
    let spread = angles
        .iter()
        .fold(0.0f64, |m, a| m.max((a - angles[0]).abs()));
    assert!(spread < 8.0, "{angles:?}");
}

/// Packed soil bridges a gap a little wider than a shell, but not one of half a metre: there the
/// middle comes down.
#[test]
fn packed_soil_spans_a_narrow_gap_and_falls_into_a_wide_one() {
    let data = GameData::embedded();
    let soil = data.material_id("soil").unwrap();
    for cell_mm in overmatch_core::testing::cells() {
        let lowest_soil = |gap: f64| {
            let (a, b) = (1000.0 - 0.5 * gap, 1000.0 + 0.5 * gap);
            let setup = ground(
                cell_mm,
                vec![
                    block("rock", 500.0, 0.0, a, 300.0),
                    block("rock", b, 0.0, 1500.0, 300.0),
                    block("soil", 500.0, 300.0, 1500.0, 500.0),
                ],
            );
            let mut sim = Sim::new(&data, params(2000.0, 800.0), &setup, 1);
            settle(&mut sim, 3.0);
            let g = &sim.grid;
            let i = g.cell_at(1000.0, 10.0).unwrap().0;
            let low = (1..g.h).find(|&j| g.mat[g.idx(i, j)] == soil);
            (low.unwrap_or(g.h) as f64 * cell_mm as f64, sim.grains.moved)
        };
        let (narrow, moved) = lowest_soil(120.0);
        assert!(
            narrow >= 290.0 && moved == 0,
            "{cell_mm} mm: down to {narrow} mm, {moved} moved"
        );
        let (wide, _) = lowest_soil(500.0);
        assert!(
            wide < 50.0,
            "{cell_mm} mm: soil only down to {wide} mm in the wide gap"
        );
    }
}

/// A sandbag holds its sand until its cloth is cut.
#[test]
fn sand_runs_out_of_a_cut_sandbag() {
    let data = GameData::embedded();
    let cloth = data.material_id("burlap").unwrap();
    for cell_mm in overmatch_core::testing::cells() {
        let setup = ground(
            cell_mm,
            vec![Terrain::Sandbags {
                at: V2::new(500.0, 200.0),
                across: 2,
                high: 1,
            }],
        );
        let mut sim = Sim::new(&data, params(2000.0, 800.0), &setup, 1);
        settle(&mut sim, 1.0);
        assert_eq!(sim.grains.moved, 0, "{cell_mm} mm: the bags leak");
        // Cut the bottom of the first bag.
        let g = &sim.grid;
        let cut: Vec<(usize, usize)> = g
            .solid_cells()
            .filter(|&k| g.mat[k] == cloth)
            .map(|k| g.ij(k))
            .filter(|&(i, j)| {
                let p = g.center_mm(i, j);
                p.y < 215.0 && (640.0..810.0).contains(&p.x)
            })
            .collect();
        assert!(!cut.is_empty());
        for (i, j) in cut {
            sim.grid.clear_cell(i, j);
        }
        settle(&mut sim, 3.0);
        assert!(
            sim.grains.moved > 50,
            "{cell_mm} mm: {} moved",
            sim.grains.moved
        );
        let g = &sim.grid;
        let spilled = g
            .solid_cells()
            .filter(|&k| g.center_of(k).y < 190.0 && g.mat[k] != cloth)
            .count();
        assert!(
            spilled > 20,
            "{cell_mm} mm: {spilled} cells of sand under the bag"
        );
    }
}

/// A hit on a berm, with terrain added and taken away between shots, runs again from its log to
/// the same state.
#[test]
fn a_shot_into_the_ground_replays_exactly() {
    let data = GameData::embedded();
    for cell_mm in overmatch_core::testing::cells() {
        let setup = ground(cell_mm, vec![block("soil", 600.0, 0.0, 1400.0, 600.0)]);
        let mut s = Session::new(&data, params(2000.0, 1000.0), &setup, 7);
        let cmd = FireCommand {
            shell: "ap".into(),
            pos_mm: V2::new(300.0, 300.0),
            vel: V2::new(760.0, 0.0),
            yaw_deg: 0.0,
        };
        s.fire(&cmd);
        for _ in 0..3000 {
            s.sim.step();
        }
        s.input(Input::SetTerrain {
            index: 1,
            spec: Some(block("sand", 1500.0, 400.0, 1700.0, 700.0)),
        });
        for _ in 0..3000 {
            s.sim.step();
        }
        s.input(Input::SetTerrain {
            index: 0,
            spec: None,
        });
        for _ in 0..500 {
            s.sim.step();
        }
        assert!(s.sim.grains.moved > 0);
        let log: overmatch_core::InputLog =
            ron::from_str(&ron::to_string(&s.log).unwrap()).unwrap();
        let mut again = log.rerun(&data, s.sim.steps);
        while !again.advance(100) {}
        assert_eq!(again.sim.state_hash(), s.sim.state_hash(), "{cell_mm} mm");
    }
}

/// Levels can put terrain in front of the tank, in the tank's own drawing.
#[test]
fn a_level_puts_its_terrain_where_its_tank_is() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    let mut level = levels.levels[0].clone();
    level.terrain = vec![
        Terrain::berm("soil", -900.0, 200.0, 700.0, 300.0),
        Terrain::Sandbags {
            at: V2::new(-1500.0, 0.0),
            across: 2,
            high: 2,
        },
    ];
    let text = ron::to_string(&level).unwrap();
    let back: overmatch_core::attack::Level = ron::from_str(&text).unwrap();
    assert_eq!(back, level);
    let setup = level.setup(&data, Resolution::DEFAULT).unwrap();
    let at = setup.tanks[0].at;
    assert_eq!(setup.terrain[0], level.terrain[0].shifted(at));
    let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
    let soil = data.material_id("soil").unwrap();
    let k = {
        let g = &sim.grid;
        let (i, j) = g.cell_at(at.x - 350.0, 300.0).unwrap();
        g.idx(i, j)
    };
    assert_eq!(sim.grid.mat[k], soil);
}

/// Ground nothing has touched lies still: no grain moves, and nothing is left to look at.
#[test]
fn an_untouched_berm_lies_still() {
    let data = GameData::embedded();
    for cell_mm in overmatch_core::testing::cells() {
        let berm = Terrain::berm("soil", 600.0, 2600.0, 700.0, 500.0);
        let sand = block("sand", 2800.0, 0.0, 3200.0, 300.0);
        let setup = ground(cell_mm, vec![berm, sand]);
        let mut sim = Sim::new(&data, params(3600.0, 1200.0), &setup, 1);
        for _ in 0..200 {
            sim.step();
        }
        assert_eq!(sim.grains.moved, 0, "{cell_mm} mm");
        assert!(
            !sim.grid.grains.any(),
            "{cell_mm} mm: chunks still looked at"
        );
        assert_eq!(sim.phase(), SimPhase::Idle, "{cell_mm} mm");
    }
}

/// A hedgerow bank: packed soil with roots in its upper part and brush along its top, the same
/// every time, lying still until something hits it. Brush hides but stops next to nothing: a
/// shell through it alone keeps nearly all its speed.
#[test]
fn a_hedgerow_is_soil_held_by_roots_under_brush() {
    let data = GameData::embedded();
    let ids = ["soil", "roots", "brush"].map(|m| data.material_id(m).unwrap());
    let bank = Terrain::Hedgerow {
        points: vec![
            V2::new(600.0, 0.0),
            V2::new(2600.0, 0.0),
            V2::new(2200.0, 900.0),
            V2::new(1000.0, 900.0),
        ],
        brush_mm: 450.0,
    };
    for cell_mm in overmatch_core::testing::cells() {
        let setup = ground(cell_mm, vec![bank.clone()]);
        let mut sim = Sim::new(&data, params(3600.0, 1800.0), &setup, 1);
        let g = &sim.grid;
        let ys = |m| -> Vec<f64> {
            let of = g.solid_cells().filter(|&k| g.mat[k] == m);
            of.map(|k| g.center_of(k).y).collect()
        };
        let [soil, roots, brush] = ids.map(ys);
        assert!(!soil.is_empty() && !roots.is_empty() && !brush.is_empty());
        let top = soil.iter().fold(0.0f64, |m, &y| m.max(y));
        let c = cell_mm as f64;
        assert!((top - 900.0).abs() < 2.0 * c, "{cell_mm} mm: top at {top}");
        let deep = overmatch_core::terrain::ROOTS_MM;
        assert!(roots.iter().all(|&y| y > top - deep - c && y < top + c));
        assert!(brush.iter().all(|&y| y > top - c && y < top + 450.0 + c));
        // (The same every time.)
        let again = Sim::new(&data, params(3600.0, 1800.0), &setup, 1);
        let same = g.solid_cells().all(|k| again.grid.mat[k] == g.mat[k]);
        assert!(same, "{cell_mm} mm");
        for _ in 0..200 {
            sim.step();
        }
        assert_eq!(sim.grains.moved, 0, "{cell_mm} mm");
        // Through the brush alone, level.
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: V2::new(300.0, 900.0 + 100.0),
            vel: V2::new(760.0, 0.0),
            yaw_deg: 0.0,
        });
        while sim
            .bodies
            .iter()
            .find(|b| b.primary)
            .unwrap()
            .nose_world()
            .x
            < 2800.0
        {
            sim.step();
        }
        let b = sim.bodies.iter().find(|b| b.primary).unwrap();
        println!("{cell_mm} mm: through the brush at {:.0} m/s", b.vel.x);
        assert!(b.vel.x > 0.95 * 760.0, "{cell_mm} mm: {:.0} m/s", b.vel.x);
    }
}

/// Sand that has fallen lies loose; a shell through it packs what it pushes aside.
#[test]
fn a_hit_packs_loose_sand() {
    let data = GameData::embedded();
    for cell_mm in overmatch_core::testing::cells() {
        // (Dropped a little, so that every grain of it has fallen.)
        let setup = ground(cell_mm, vec![block("sand", 900.0, 20.0, 1500.0, 420.0)]);
        let mut sim = Sim::new(&data, params(2400.0, 1000.0), &setup, 1);
        let sand = data.material_id("sand").unwrap();
        let packed = |sim: &Sim| {
            let g = &sim.grid;
            let packed = |&k: &usize| g.mat[k] == sand && g.integ[k] >= 0.75;
            g.solid_cells().filter(packed).count()
        };
        while sim.time < 0.2 {
            sim.step();
        }
        assert_eq!(packed(&sim), 0, "{cell_mm} mm: some sand never fell");
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: V2::new(600.0, 150.0),
            vel: V2::new(760.0, 0.0),
            yaw_deg: 0.0,
        });
        finish(&mut sim, 0.0);
        let n = packed(&sim);
        // (A channel of the shell's width packed on both sides at least a cell deep.)
        let along = (400.0 / cell_mm) as usize;
        assert!(n >= along, "{cell_mm} mm: only {n} cells packed");
    }
}
