//! Dummies are as solid as plates, and only their cells hold them together.

use overmatch_core::crew::{BodyPart, PartKind, Side};
use overmatch_core::debris::DebrisKind;
use overmatch_core::flesh::{crew_overlaps, particles_in_crew};
use overmatch_core::{
    Condition, CrewState, Cut, DummySpec, FireCommand, GameData, PlateSpec, RangeSetup, Resolution,
    Sim, SimParams, SimPhase, V2,
};

const CUTS: [Cut; 2] = [Cut::SideOn, Cut::FrontOn];
/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}

fn dummy(role: &str, pose: &str, cut: Cut, x: f64, y: f64) -> DummySpec {
    DummySpec {
        role: role.into(),
        pose: pose.into(),
        cut,
        at: V2::new(x, y),
    }
}

fn part(kind: PartKind, side: Side) -> usize {
    BodyPart { kind, side }.index()
}

fn range(cell_mm: f32, plates: Vec<PlateSpec>, dummies: Vec<DummySpec>) -> RangeSetup {
    RangeSetup {
        plates,
        dummies,
        ..RangeSetup::single_plate(Resolution { cell_mm }, "rha", 20.0, 0.0)
    }
}

/// Nothing shares space with a dummy: no plate, shell, chunk or other piece, and no particle.
fn check(sim: &mut Sim, what: &str) {
    let at = format!("{what}, {:.3} ms", sim.time * 1e3);
    let shared = crew_overlaps(sim);
    assert!(
        shared.is_empty(),
        "{at}: {:?}",
        &shared[..shared.len().min(4)]
    );
    assert_eq!(particles_in_crew(sim), 0, "{at}: particles inside");
    let mut crew = sim.crew.dummies.iter();
    assert!(crew.all(|d| d.outline_fits()), "{at}: outline");
}

/// Let it run until nothing moves, looking at it all the time.
fn watch(sim: &mut Sim, what: &str, limit_s: f64) {
    let mut next = 0.0;
    while sim.phase() != SimPhase::Idle && sim.time < limit_s {
        sim.step();
        if sim.time >= next || sim.steps.is_multiple_of(500) {
            check(sim, what);
            next = sim.time + 2e-3;
        }
    }
    check(sim, what);
}

/// What had to give way because something had no room, of the dummy that lost most that way, mm^2.
/// (Pieces torn off at hundreds of m/s do cost each other cells; one that only falls costs none.)
fn crushed(sim: &Sim) -> f64 {
    sim.crew
        .dummies
        .iter()
        .map(|d| d.crushed_mm2)
        .fold(0.0, f64::max)
}

/// Runs each case on a thread of its own.
fn each<T: Send>(cases: Vec<T>, run: impl Fn(T) + Sync) {
    let run = &run;
    std::thread::scope(|s| {
        for c in cases {
            s.spawn(move || run(c));
        }
    });
}

#[test]
fn nothing_is_ever_where_a_dummy_is() {
    let data = GameData::embedded();
    let cases = cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut)));
    let cases: Vec<_> = cases
        .flat_map(|(c, cut)| [("ap", 60.0, c, cut), ("apcr", 30.0, c, cut)])
        .collect();
    each(cases, |(shell, mm, cell, cut)| {
        let mut setup = range(
            cell,
            RangeSetup::single_plate(Resolution { cell_mm: cell }, "rha", mm, 0.0).plates,
            vec![
                dummy("gunner", "standing", cut, 1500.0, 0.0),
                dummy("loader", "seated", cut, 2400.0, 0.0),
                dummy("commander", "reclined", cut, 3400.0, 0.0),
            ],
        );
        setup.plates[0].center = V2::new(700.0, 1000.0);
        setup.plates[0].height_mm = 900.0;
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 5);
        let what = format!("{shell} at {cell} mm, {cut:?}");
        check(&mut sim, &what);
        sim.fire(&FireCommand {
            shell: shell.into(),
            pos_mm: V2::new(300.0, 1150.0),
            vel: V2::new(data.shell(shell).unwrap().muzzle_velocity, 0.0),
            yaw_deg: 0.0,
        });
        watch(&mut sim, &what, 2.5);
        assert!(sim.crew.dummies[0].limp, "{what}: nobody was hit");
        println!(
            "{what}: crushed {:.0} mm2 at most, {} pieces",
            crushed(&sim),
            sim.crew.dummies[0].parts.len()
        );
        assert!(crushed(&sim) < 1000.0, "{what}: crushed {}", crushed(&sim));
    });
}

/// A plate that bulges or breaks out against somebody leaning on it crushes what is in its way,
/// whether or not they still hold their pose.
#[test]
fn a_bulging_plate_gets_into_nobody() {
    let data = GameData::embedded();
    let cases = cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut)));
    each(cases.collect(), |(cell, cut)| {
        for mm in [90.0, 100.0, 110.0, 120.0] {
            // Put a little way into the plate, they move over until they touch it.
            let mut d = dummy("none", "standing", cut, 0.0, 0.0);
            let reach = data.crew.bounds(&d, &data.crew.posture(&d)).0.x;
            d.at.x = 700.0 + 0.5 * mm - reach - 4.0;
            let mut setup = range(
                cell,
                RangeSetup::single_plate(Resolution { cell_mm: cell }, "rha", mm, 0.0).plates,
                vec![d],
            );
            setup.plates[0].center = V2::new(700.0, 1100.0);
            setup.plates[0].height_mm = 880.0;
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 5);
            // At where they touch it.
            let corners = sim.crew.dummies[0]
                .look(&data.crew, None)
                .pieces
                .into_iter();
            let corners = corners.zip(sim.crew.places(0));
            let corners =
                corners.flat_map(|(p, at)| p.hull.iter().map(|&q| at.world(q)).collect::<Vec<_>>());
            let touch = corners.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
            sim.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(300.0, touch.y),
                vel: V2::new(data.shell("ap").unwrap().muzzle_velocity, 0.0),
                yaw_deg: 0.0,
            });
            let what = format!("{mm} mm at {cell} mm, {cut:?}");
            let (mut moved, mut near) = (0, f64::MAX);
            while sim.time < 4e-3 {
                sim.step();
                let (lo, _) = sim.crew.bounds(0);
                near = near.min(lo.x - (700.0 + 0.5 * mm));
                if sim.report.cells_moved > moved || sim.steps.is_multiple_of(500) {
                    moved = sim.report.cells_moved + 20;
                    check(&mut sim, &what);
                }
            }
            println!(
                "{what}: {near:.0} mm off, {moved} moved, crushed {:.0}",
                crushed(&sim)
            );
            assert!(
                near.abs() < 2.0 * cell as f64 + 2.0,
                "{what}: {near} mm from the plate"
            );
        }
    });
}

/// A limb split along its length hangs by both halves as long as both reach the joint.
#[test]
fn both_halves_of_a_split_limb_hang_on() {
    let data = GameData::embedded();
    for cell in cells() {
        let setup = range(
            cell,
            Vec::new(),
            vec![dummy("none", "standing", Cut::SideOn, 1000.0, 0.0)],
        );
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let leg = part(PartKind::UpperLeg, Side::Left);
        let def = sim.crew.def.clone();
        let d = &mut sim.crew.dummies[0];
        d.destroy(&def, leg, |p| p.x.abs() < 0.6 * cell as f64);
        let halves: Vec<_> = d.parts.iter().filter(|p| p.of == leg).collect();
        assert_eq!(halves.len(), 2, "{cell} mm");
        assert!(halves.iter().all(|p| p.on == Some(0)), "{cell} mm");
        watch(&mut sim, &format!("split leg at {cell} mm"), 1.0);
    }
}

/// Flecks too slow to hurt lie on a dummy, or fall off it, and leave no mark.
#[test]
fn slow_flecks_stay_outside() {
    let data = GameData::embedded();
    let steel = data.material_id("rha").unwrap();
    for cell in cells() {
        let setup = range(
            cell,
            Vec::new(),
            vec![dummy("none", "seated", Cut::SideOn, 1000.0, 0.0)],
        );
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        for n in 0..200 {
            let x = 500.0 + 4.0 * n as f64;
            let vel = V2::new((n % 7) as f64 - 3.0, -(n % 12) as f64);
            sim.spawn_debris(
                V2::new(x, 1600.0),
                vel,
                2e-3,
                steel,
                300.0,
                DebrisKind::Spall,
            );
        }
        let mut lay = 0;
        while sim.time < 1.0 && sim.phase() != SimPhase::Idle {
            sim.step();
            check(&mut sim, &format!("{cell} mm"));
            let on = |d: &&overmatch_core::debris::Debris| d.alive && d.resting && d.y > 50.0;
            lay = lay.max(sim.debris.iter().filter(on).count());
        }
        assert!(lay > 5, "{cell} mm: {lay} lay on it");
        assert!(!sim.crew.dummies[0].limp && sim.crew.dummies[0].state == CrewState::Fine);
    }
}

/// In every pose, and all the way down as it falls from a height or onto somebody else, no limb
/// gets into the body it belongs to or into another.
#[test]
fn a_falling_dummy_never_overlaps_itself() {
    let data = GameData::embedded();
    let poses: Vec<String> = data.crew.poses.iter().map(|p| p.id.clone()).collect();
    let cases = cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut)));
    let cases = cases
        .flat_map(|(c, cut)| poses.iter().map(move |p| (c, cut, p.clone())))
        .collect();
    each(cases, |(cell, cut, pose)| {
        let what = format!("{pose} {cut:?} at {cell} mm");
        let dummies = vec![
            dummy("none", &pose, cut, 1500.0, 1300.0),
            dummy("none", "reclined", cut, 1600.0, 0.0),
        ];
        let mut sim = Sim::new(
            &data,
            SimParams::test_range(),
            &range(cell, Vec::new(), dummies),
            1,
        );
        check(&mut sim, &what);
        let steel = data.material_id("rha").unwrap();
        let (lo, hi) = sim.crew.bounds(0);
        for n in 1..8 {
            let y = lo.y + (hi.y - lo.y) * n as f64 / 8.0;
            let from = V2::new(lo.x - 30.0, y);
            sim.spawn_debris(
                from,
                V2::new(300.0, 0.0),
                0.02,
                steel,
                300.0,
                DebrisKind::Spall,
            );
        }
        watch(&mut sim, &what, 4.0);
        assert!(sim.crew.dummies[0].limp, "{what}");
        let fell = sim.crew.bounds(0).1.y;
        assert!(fell < hi.y - 300.0, "{what}: its top is at {fell}");
        println!("{what}: crushed {:.0} mm2", crushed(&sim));
        // (Next to nothing, where the fragments throw one limb against another.)
        assert!(crushed(&sim) < 200.0, "{what}: crushed {}", crushed(&sim));
    });
}

/// Set up one dummy that is let go in the air, after `harm`.
fn harmed(cell: f32, cut: Cut, harm: impl Fn(&mut overmatch_core::dummy::Dummy, &GameData)) -> Sim {
    let data = GameData::embedded();
    let dummies = vec![dummy("gunner", "standing", cut, 1500.0, 300.0)];
    let mut sim = Sim::new(
        &data,
        SimParams::test_range(),
        &range(cell, Vec::new(), dummies),
        1,
    );
    harm(&mut sim.crew.dummies[0], &data);
    sim.crew.dummies[0].limp = true;
    sim
}

/// The least distance between cells of two pieces that are hinged together, over all of them, mm.
fn widest_gap(sim: &Sim) -> f64 {
    let (d, places) = (&sim.crew.dummies[0], sim.crew.places(0));
    let cells = |n: usize| {
        let c = &d.parts[n].cells;
        let there = (0..c.mat.len()).filter(move |&q| d.parts[n].has(q));
        let places = &places;
        there
            .map(move |q| places[n].world(c.center(q)))
            .collect::<Vec<_>>()
    };
    let gap = |n: usize| {
        let on = d.parts[n].on?;
        let joint = places[n].pos;
        let near = |p: &V2| (*p - joint).len() < 120.0;
        let (a, b) = (cells(n), cells(on));
        let b: Vec<V2> = b.into_iter().filter(near).collect();
        let each = a
            .into_iter()
            .filter(near)
            .flat_map(|p| b.iter().map(move |q| (*q - p).len()));
        Some(each.fold(f64::MAX, f64::min))
    };
    (0..d.parts.len()).filter_map(gap).fold(0.0, f64::max)
}

#[test]
fn a_torso_cut_in_half_comes_apart() {
    for (cell, cut) in cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut))) {
        let what = format!("{cell} mm, {cut:?}");
        let mut sim = harmed(cell, cut, |d, data| {
            d.destroy(&data.crew, 0, |p| (p.y - 260.0).abs() < 12.0);
        });
        let d = &sim.crew.dummies[0];
        let halves: Vec<usize> = (0..d.parts.len()).filter(|&n| d.parts[n].of == 0).collect();
        assert_eq!(halves.len(), 2, "{what}");
        assert_eq!(d.state, CrewState::Incapacitated, "{what}");
        // Each half takes along what hangs from it.
        let (high, low) = (
            part(PartKind::Head, Side::Middle),
            part(PartKind::UpperLeg, Side::Left),
        );
        assert!(
            d.parts[high].on.is_some() && d.parts[low].on.is_some(),
            "{what}"
        );
        assert_ne!(d.parts[high].on, d.parts[low].on, "{what}");
        // Nothing but air is between them: they go their own ways.
        let before = sim.crew.places(0);
        sim.crew.pushes_for_tests(0, halves[0], V2::new(40.0, 0.0));
        watch(&mut sim, &what, 1.5);
        let now = sim.crew.places(0);
        let apart = (now[halves[0]].pos - now[halves[1]].pos).len();
        let was = (before[halves[0]].pos - before[halves[1]].pos).len();
        assert!(apart > was + 50.0, "{what}: still {apart} mm apart");
    }
}

#[test]
fn a_forearm_shot_through_drops_the_hand() {
    for (cell, cut) in cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut))) {
        let what = format!("{cell} mm, {cut:?}");
        let arm = part(PartKind::LowerArm, Side::Left);
        let mut sim = harmed(cell, cut, |d, data| {
            let off = d.destroy(&data.crew, arm, |p| (p.y + 180.0).abs() < 10.0);
            assert_eq!(off, [arm], "{cell} mm, {cut:?}");
        });
        let d = &sim.crew.dummies[0];
        assert_eq!(
            d.condition(&sim.crew.def, arm),
            Some(Condition::Severed),
            "{what}"
        );
        // The stump still hangs from the elbow, the hand from nothing.
        assert!(d.parts[arm].on.is_some(), "{what}");
        let hand = (0..d.parts.len())
            .find(|&n| d.parts[n].of == arm && n != arm)
            .unwrap();
        assert_eq!(d.parts[hand].on, None, "{what}");
        // From the side that was the arm a gunner needs; from the front there is another.
        let out = d.state == CrewState::Incapacitated;
        assert_eq!(out, cut == Cut::SideOn, "{what}");
        sim.crew.pushes_for_tests(0, hand, V2::new(0.0, -6.0));
        watch(&mut sim, &what, 1.5);
        let place = sim.crew.places(0);
        let cut_at = V2::new(0.0, -180.0);
        let apart = (place[hand].world(cut_at) - place[arm].world(cut_at)).len();
        assert!(apart > 20.0, "{what}: {apart} mm apart");
    }
}

/// Wherever cells are destroyed, what stays linked is linked by cells that touch.
#[test]
fn nothing_hangs_across_a_gap() {
    for (cell, cut) in cells().into_iter().flat_map(|c| CUTS.map(|cut| (c, cut))) {
        for (kind, r) in [
            (PartKind::Head, 60.0),
            (PartKind::UpperArm, 56.0),
            (PartKind::LowerArm, 48.0),
            (PartKind::UpperLeg, 88.0),
            (PartKind::LowerLeg, 66.0),
        ] {
            let side = if kind == PartKind::Head {
                Side::Middle
            } else {
                Side::Left
            };
            let limb = part(kind, side);
            let what = format!("{kind:?}, {cell} mm, {cut:?}");
            // Nibble away at the end of the limb, ring by ring.
            let mut inner = r + 20.0;
            let mut off = false;
            while inner > 0.0 {
                inner -= 10.0;
                let sim = harmed(cell, cut, |d, data| {
                    d.destroy(&data.crew, limb, |p| p.len() > inner && p.len() < r + 20.0);
                });
                let gap = widest_gap(&sim);
                assert!(
                    gap <= 2.3 * cell as f64 + 1e-6,
                    "{what}: hangs across {gap} mm"
                );
                off |= sim.crew.dummies[0].parts[limb].on.is_none();
            }
            assert!(off, "{what} never came off");
        }
    }
}

/// A chunk of steel dropped on somebody comes to rest on them, not in them.
#[test]
fn a_chunk_lies_on_a_dummy() {
    let data = GameData::embedded();
    each(cells().to_vec(), |cell| {
        let dummies = vec![dummy("none", "seated", Cut::SideOn, 1500.0, 0.0)];
        let block = PlateSpec {
            material: "rha".into(),
            thickness_mm: 80.0,
            height_mm: 80.0,
            angle_deg: 0.0,
            center: V2::new(1120.0, 900.0),
        };
        let mut sim = Sim::new(
            &data,
            SimParams::test_range(),
            &range(cell, vec![block], dummies),
            1,
        );
        sim.drop_plate_for_tests();
        let what = format!("{cell} mm");
        watch(&mut sim, &what, 3.0);
        println!(
            "{what}: chunk at {:?}, crushed {:.0} mm2",
            sim.bodies[0].com_world(),
            crushed(&sim)
        );
        assert!(crushed(&sim) < 50.0, "{what}");
    });
}
