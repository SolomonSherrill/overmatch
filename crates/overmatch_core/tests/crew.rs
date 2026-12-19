//! Crew dummies: what may hurt them, what it does, and that it is the same every time.

use overmatch_core::crew::{BodyPart, CrewDef, ORGANS, Organ, PARTS, PartKind, Side};
use overmatch_core::debris::DebrisKind;
use overmatch_core::dummy::{CrewResult, Dummy};
use overmatch_core::events::EventKind;
use overmatch_core::session::Input;
use overmatch_core::spall::{Layer, series_shot};
use overmatch_core::{
    Condition, CrewState, Cut, DummySpec, FireCommand, GameData, RangeSetup, Resolution, Session,
    Sim, SimParams, SimPhase, V2,
};

/// Standard.
fn presets() -> impl Iterator<Item = Resolution> {
    overmatch_core::testing::presets().into_iter()
}

/// Every preset (Standard alone in the quick tier): for the key trends.
fn cross_check() -> impl Iterator<Item = Resolution> {
    overmatch_core::testing::cross_check().into_iter()
}

fn dummy(role: &str, pose: &str, x: f64, y: f64) -> DummySpec {
    DummySpec {
        role: role.into(),
        pose: pose.into(),
        cut: Cut::SideOn,
        at: V2::new(x, y),
    }
}

fn part(kind: PartKind, side: Side) -> usize {
    BodyPart { kind, side }.index()
}

/// Does anything of piece `n` still lie against what it hangs from, as close as cells do at a joint?
/// Looked up cell by cell.
fn touches(d: &Dummy, n: usize, on: usize) -> bool {
    let joint = d.parts[n].motion.place.pos;
    let near = |n: usize| {
        let p = &d.parts[n];
        let there = (0..p.cells.mat.len()).filter(move |&q| p.has(q));
        let at = there.map(move |q| p.motion.place.world(p.cells.center(q)));
        at.filter(move |w| (*w - joint).len() < 150.0)
            .collect::<Vec<_>>()
    };
    let (own, other) = (near(n), near(on));
    let reach = 2.3 * d.parts[n].cells.cell_mm + 1e-3;
    own.iter()
        .any(|a| other.iter().any(|b| (*a - *b).len() <= reach))
}

/// Take limb `i` off at its joint.
fn take_off(crew: &CrewDef, d: &mut Dummy, i: usize) -> Vec<usize> {
    d.destroy(crew, i, |p| p.len() <= 120.0)
}

/// Is there anything left of piece `n` of that dummy?
fn there(d: &Dummy, n: usize) -> bool {
    let p = &d.parts[n];
    (0..p.cells.mat.len()).any(|q| p.left.get(q) > 0.0)
}

/// Where a dummy sits or stands that is put there anew, with nothing wrong with it.
fn fresh_place(
    data: &GameData,
    setup: &RangeSetup,
    spec: &DummySpec,
) -> overmatch_core::crew::Place {
    let alone = RangeSetup {
        plates: Vec::new(),
        dummies: vec![spec.clone()],
        ..setup.clone()
    };
    Sim::new(data, SimParams::test_range(), &alone, 1)
        .crew
        .places(0)[0]
}

/// A 60 mm RHA plate at chest height with a full crew behind it, and a shot that goes through.
fn crewed(res: Resolution) -> (RangeSetup, FireCommand) {
    let mut setup = RangeSetup::single_plate(res, "rha", 60.0, 0.0);
    setup.plates[0].center = V2::new(700.0, 1250.0);
    setup.dummies = vec![
        dummy("gunner", "standing", 1500.0, 0.0),
        dummy("loader", "seated", 2500.0, 0.0),
        dummy("commander", "standing", 3500.0, 0.0),
        dummy("driver", "seated", 2300.0, 1500.0),
    ];
    let cmd = FireCommand {
        shell: "ap".into(),
        pos_mm: V2::new(300.0, 1250.0),
        vel: V2::new(800.0, 0.0),
        yaw_deg: 0.0,
    };
    (setup, cmd)
}

fn settle(sim: &mut Sim, limit_s: f64) {
    while sim.time < limit_s && sim.phase() != SimPhase::Idle {
        sim.step();
    }
}

#[test]
fn the_same_shot_at_a_crew_ends_the_same() {
    let data = GameData::embedded();
    for (res, cut) in presets().flat_map(|r| [(r, Cut::SideOn), (r, Cut::FrontOn)]) {
        let (mut setup, cmd) = crewed(res);
        setup.dummies.iter_mut().for_each(|d| d.cut = cut);
        let mut a = Session::new(&data, SimParams::test_range(), &setup, 11);
        a.fire(&cmd);
        settle(&mut a.sim, 1.0);
        assert!(a.sim.crew.dummies[0].limp, "nobody was hit");
        // The dummies are part of the state, down to which cell is gone...
        let hash = a.sim.state_hash();
        let without = |n: usize| {
            let mut other = a.sim.clone();
            let d = &mut other.crew.dummies[2];
            let c = d.parts[0].cells.clone();
            let mut whole = (0..c.mat.len()).filter(|&q| d.parts[0].has(q) && c.organ[q] == 0);
            let some = c.center(whole.nth(100 + n).unwrap());
            d.destroy(&data.crew, 0, |p| (p - some).len() < 0.1);
            other.state_hash()
        };
        assert!(without(0) != hash && without(0) != without(1));
        // ...and come out the same from the inputs alone.
        let mut again = a.log.rerun(&data, a.sim.steps);
        while !again.advance(1000) {}
        assert_eq!(again.sim.state_hash(), hash);
        assert_eq!(again.sim.report, a.sim.report);
        // A copy taken in mid-fall goes on as the original does.
        let mut copy = a.sim.clone();
        settle(&mut a.sim, 1.3);
        settle(&mut copy, 1.3);
        assert_eq!(copy.state_hash(), a.sim.state_hash());
    }
}

/// A plate breaks the same whether or not somebody stands behind it.
#[test]
fn dummies_do_not_change_the_plate() {
    let data = GameData::embedded();
    let (setup, cmd) = crewed(Resolution { cell_mm: 4.0 });
    let run = |setup: &RangeSetup| {
        let mut sim = Sim::new(&data, SimParams::test_range(), setup, 3);
        sim.fire(&cmd);
        while sim.report.outcome.is_none() {
            sim.step();
        }
        (
            sim.report.outcome,
            sim.report.residual_velocity,
            sim.grid
                .solid_cells()
                .map(|k| (k, sim.grid.integ[k]))
                .collect::<Vec<_>>(),
        )
    };
    let alone = RangeSetup {
        dummies: Vec::new(),
        ..setup.clone()
    };
    assert_eq!(run(&alone), run(&setup));
}

/// A dummy holds its pose, even in the air, until it is hit; then it falls to the floor and
/// comes to rest in one piece: falling tears nothing off and hurts nobody.
#[test]
fn a_dummy_falls_only_when_hit_and_falling_is_harmless() {
    let data = GameData::embedded();
    let mut setup = crewed(Resolution { cell_mm: 4.0 }).0;
    setup.plates.clear();
    setup.dummies = vec![
        dummy("gunner", "standing", 800.0, 1500.0),
        dummy("gunner", "seated", 3800.0, 0.0),
    ];
    let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
    let before = sim.crew.places(0);
    for _ in 0..200 {
        sim.step();
    }
    assert_eq!(sim.crew.places(0), before);
    assert!(sim.phase() == SimPhase::Idle);
    // A tap that does next to no damage.
    let shin = part(PartKind::LowerLeg, Side::Left);
    let p = before[shin].world(V2::new(0.0, -200.0));
    sim.spawn_debris(
        V2::new(p.x - 60.0, p.y),
        V2::new(60.0, 0.0),
        0.012,
        data.material_id("rha").unwrap(),
        300.0,
        DebrisKind::Spall,
    );
    settle(&mut sim, 12.0);
    assert!(sim.phase() == SimPhase::Idle, "still moving after 12 s");
    let d = &sim.crew.dummies[0];
    assert!(d.limp && d.still && !sim.crew.dummies[1].limp);
    let top = sim.crew.bounds(0).1.y;
    assert!(top < 1000.0, "still {top} mm high");
    assert_eq!(d.parts.len(), PARTS);
    for (i, _) in d.body(&sim.crew.def).parts().skip(1) {
        assert!(d.parts[i].on.is_some());
    }
    // All it has lost is what the tap did: the skin is cut, and the flesh a little way in.
    let lost: f64 = d.parts.iter().map(|p| p.lost.all).sum();
    assert!(lost > 0.0 && lost < 600.0, "{lost} mm2");
    assert!(sim.report.crew[0].energy_j <= 0.5 * 0.012 * 61.0 * 61.0);
    // The joints held: every limb still starts where it hangs.
    let now = sim.crew.places(0);
    let body = d.body(&sim.crew.def);
    for (i, p) in body.parts().skip(1) {
        let on = &now[body.parent(i).unwrap()];
        let gap = (on.world(p.hinge) - now[i].pos).len();
        assert!(gap < 15.0, "{:?} is {gap} mm off its joint", p.part());
    }
}

/// A limb comes off only when something hurts it, and whatever is still on is held there by cells:
/// its own and those of what it hangs from lie against each other.
#[test]
fn limbs_hang_only_by_cells_that_touch() {
    let data = GameData::embedded();
    let mut severed = 0;
    for res in presets() {
        for seed in 0..4 {
            let (setup, mut cmd) = crewed(res);
            // (At the belly, the hips, the chest and the shoulders.)
            cmd.pos_mm.y += 100.0 * seed as f64 - 200.0;
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, seed);
            sim.fire(&cmd);
            let mut seen = 0;
            while sim.time < 0.6 {
                let before: Vec<_> = sim.crew.dummies.iter().map(|d| d.version).collect();
                sim.step();
                for e in &sim.events[seen..] {
                    if let EventKind::CrewSevered { dummy, .. } = e.kind {
                        let k = dummy as usize - 1;
                        assert_ne!(before[k], sim.crew.dummies[k].version, "no hit");
                        severed += 1;
                    }
                }
                seen = sim.events.len();
            }
            for d in &sim.crew.dummies {
                for (n, p) in d.parts.iter().enumerate() {
                    if let Some(on) = p.on {
                        assert!(touches(d, n, on), "{n} of {} hangs on nothing", p.of);
                    }
                }
            }
        }
    }
    println!("{severed} came off");
    assert!(severed > 0, "nothing came off at all");
}

/// Half a joint still holds a limb; with all of one side of it gone there is nothing to hold it, on
/// whichever side that is.
#[test]
fn half_a_joint_holds_a_limb() {
    let data = GameData::embedded();
    let crew = &data.crew;
    for res in presets() {
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let spec = DummySpec {
                cut,
                ..dummy("none", "standing", 1000.0, 0.0)
            };
            let sim = alone(res, vec![spec]);
            let whole = &sim.crew.dummies[0];
            let body = whole.body(crew);
            for (i, p) in body.parts().skip(1) {
                // (An arm seen from the side leans on the chest with only one half of its ball.)
                let holds = |way: f64| {
                    let mut d = whole.clone();
                    let off = d.destroy(crew, i, |at| at.len() < 60.0 && at.x * way > 0.0);
                    assert!(d.parts[i].lost.all > 1000.0);
                    let on = body.parent(i).unwrap();
                    assert!(d.parts[i].on.is_none() || touches(&d, i, on));
                    assert_eq!(d.parts[i].on.is_some(), off.is_empty());
                    off.is_empty()
                };
                assert!(holds(1.0) || holds(-1.0), "{:?} came off", p.part());
                let mut d = whole.clone();
                assert_eq!(take_off(crew, &mut d, i), [i], "{:?}", p.part());
                assert_eq!(d.condition(crew, i), Some(Condition::Severed));
                let mut d = whole.clone();
                let on = body.parent(i).unwrap();
                let off = d.destroy(crew, on, |at| (at - p.hinge).len() <= 130.0);
                assert!(off.contains(&i) || off == [on], "{:?}: {off:?}", p.part());
                assert_eq!(d.parts[i].on, None, "{:?}", p.part());
            }
        }
    }
}

/// Each organ is enough to put anyone out of action, once as much of it is destroyed as it takes;
/// less is a wound. And there is nothing else to it than cells.
#[test]
fn a_destroyed_organ_puts_anyone_out() {
    let data = GameData::embedded();
    let crew = &data.crew;
    for res in presets() {
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let setup = RangeSetup {
                dummies: vec![DummySpec {
                    cut,
                    ..dummy("commander", "standing", 1000.0, 0.0)
                }],
                plates: Vec::new(),
                ..crewed(res).0
            };
            let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
            let whole = &sim.crew.dummies[0];
            for o in 0..ORGANS {
                let organ = Organ::ALL[o];
                let part = if organ == Organ::Brain { 1 } else { 0 };
                let c = &whole.parts[part].cells;
                let mine: Vec<usize> = (0..c.mat.len())
                    .filter(|&q| c.organ[q] as usize == o + 1)
                    .collect();
                let mut d = whole.clone();
                let mut gone = 0.0;
                for &q in &mine {
                    let at = c.center(q);
                    d.destroy(crew, part, |p| (p - at).len() < 0.1);
                    gone += c.cell_mm2();
                    let out = gone >= crew.bodies.fails_mm2(organ);
                    assert_eq!(d.state == CrewState::Incapacitated, out, "{organ:?} {gone}");
                    if out {
                        break;
                    }
                }
                assert_eq!(
                    d.condition(crew, part),
                    Some(Condition::Broken),
                    "{organ:?}"
                );
            }
        }
    }
}

/// A fragment of `kg` at `speed` into dummy 0 at height `y`, from 300 mm in front of it.
fn throw_at(sim: &mut Sim, y: f64, kg: f32, speed: f64) {
    let x = sim.crew.dummies[0].spec.at.x - 300.0;
    let rha = sim.data.material_id("rha").unwrap();
    let v = V2::new(speed, 0.0);
    sim.spawn_debris(V2::new(x, y), v, kg, rha, 300.0, DebrisKind::Spall);
}

fn alone(res: Resolution, dummies: Vec<DummySpec>) -> Sim {
    let setup = RangeSetup {
        dummies,
        plates: Vec::new(),
        ..crewed(res).0
    };
    Sim::new(&GameData::embedded(), SimParams::test_range(), &setup, 1)
}

/// A fragment leaves a channel as wide as it is, loses there what it gives to the body, and the
/// faster it is the deeper it goes: all much the same at any cell size.
#[test]
fn a_fragment_cuts_a_channel() {
    let mut at_first: Vec<(f64, f64)> = Vec::new();
    for res in presets() {
        let mut depth = 0.0;
        for (n, speed) in [150.0, 300.0, 700.0].into_iter().enumerate() {
            let mut sim = alone(res, vec![dummy("none", "standing", 800.0, 0.0)]);
            let kg = 0.012;
            // (Into the thigh.)
            throw_at(&mut sim, 700.0, kg, speed);
            let mut out = 0.0;
            while sim.time < 0.01 {
                sim.step();
                out = sim
                    .debris
                    .first()
                    .filter(|d| d.alive)
                    .map_or(0.0, |d| d.vx as f64);
            }
            let r = &sim.report.crew[0];
            let lost = 0.5 * kg as f64 * (speed * speed - out * out);
            assert!(
                (r.energy_j - lost).abs() < 0.02 * lost,
                "{} J of {lost}",
                r.energy_j
            );
            let width = 1e3 * (kg as f64 / 7850.0).cbrt();
            let d = &sim.crew.dummies[0];
            let gone: f64 = d.parts.iter().map(|p| p.lost.all).sum();
            println!(
                "{res:?} {speed} m/s: {out:.0} after {:.0} mm, {:.0} J",
                gone / width,
                r.energy_j
            );
            assert!(gone / width > depth, "no deeper at {speed} m/s");
            depth = gone / width;
            match at_first.get(n) {
                None => at_first.push((depth, out)),
                Some(f) => {
                    assert!(
                        (depth - f.0).abs() < 0.15 * f.0 + 4.0,
                        "{depth} mm, {} mm",
                        f.0
                    );
                    assert!((out - f.1).abs() < 0.1 * speed, "{out} m/s, {} m/s", f.1);
                }
            }
        }
    }
}

/// What is nearly spent does nearly nothing, however much of it there is: cells are destroyed only
/// as far as they are paid for. And a swarm of crumbs costs about as much flesh at every cell size.
#[test]
fn a_swarm_of_crumbs_does_not_kill() {
    let mut first = None;
    for res in presets() {
        for (kg, speed) in [(2e-5, 16.0), (2e-4, 60.0)] {
            let mut sim = alone(res, vec![dummy("none", "standing", 800.0, 0.0)]);
            for n in 0..200 {
                throw_at(&mut sim, 1550.0 + n as f64, kg, speed);
            }
            settle(&mut sim, 0.05);
            let d = &sim.crew.dummies[0];
            let lost: f64 = d.parts.iter().map(|p| p.lost.all).sum();
            let j: f64 = sim.report.crew.iter().map(|c| c.energy_j).sum();
            let had = 200.0 * 0.5 * kg as f64 * speed * speed;
            println!("{res:?} 200 of {kg} kg at {speed} m/s: {lost:.0} mm2, {j:.5} of {had:.5} J");
            // (They fall a little on the way: the slow ones gain 0.6 %.)
            assert!(j <= 1.01 * had);
            if speed < 50.0 {
                assert!(d.state == CrewState::Fine && lost < 30.0, "{lost} mm2");
            } else {
                let was = *first.get_or_insert(lost);
                assert!((0.9..1.1).contains(&(lost / was)), "{lost} mm2, {was} mm2");
            }
        }
    }
}

/// A fragment that comes out of a limb at the other side of the bone has broken it: whatever its
/// size, straight or at a slant, at every cell size.
#[test]
fn what_goes_through_a_bone_breaks_it() {
    let shin = part(PartKind::LowerLeg, Side::Left);
    for res in presets() {
        let mut came_out = 0;
        for kg in [0.01, 0.03, 0.12] {
            for down in [0.0, 1.0] {
                for n in 0..8 {
                    let mut sim = alone(res, vec![dummy("loader", "standing", 800.0, 0.0)]);
                    // (At the shin, from in front of it.)
                    let y = 260.0 + 7.0 * n as f64 + 150.0 * down;
                    throw_at(&mut sim, y, kg, 1400.0);
                    let d = sim.debris.last_mut().unwrap();
                    (d.x, d.vy) = (650.0, -d.vx * down as f32);
                    let mut through = false;
                    while sim.time < 0.001 {
                        sim.step();
                        through |= sim.debris.iter().any(|d| d.alive && d.x > 1000.0);
                    }
                    let d = &sim.crew.dummies[0];
                    let what = format!("{res:?} {kg} kg, {down}, {y} mm");
                    // (Some get stuck in it.)
                    if !through {
                        continue;
                    }
                    came_out += 1;
                    let c = d.condition(&sim.crew.def, shin);
                    let hurt = [Some(Condition::Broken), Some(Condition::Severed)];
                    assert!(hurt.contains(&c), "{what}: {c:?}");
                    assert_eq!(d.state, CrewState::Incapacitated, "{what}");
                }
            }
        }
        println!("{res:?}: {came_out} of 48 came out");
        assert!(came_out > 30, "{res:?}: only {came_out} of 48 came out");
    }
}

/// One thing is one hit on each dummy it goes through, also if it gets stuck there. (Closer than
/// 700 mm there is no room for the second.)
#[test]
fn one_thing_is_one_hit() {
    for res in presets() {
        for apart in [700.0, 900.0, 1200.0] {
            let two = vec![
                dummy("gunner", "standing", 800.0, 0.0),
                dummy("loader", "standing", 800.0 + apart, 0.0),
            ];
            let mut sim = alone(res, two);
            throw_at(&mut sim, 1350.0, 0.1, 1200.0);
            settle(&mut sim, 0.01);
            let hits: Vec<u32> = sim.report.crew.iter().map(|c| c.hits).collect();
            assert_eq!(hits, [1, 1], "{res:?}, {apart} mm apart");
        }
        let mut sim = alone(res, vec![dummy("gunner", "standing", 800.0, 0.0)]);
        sim.fire(&FireCommand {
            vel: V2::new(45.0, 0.0),
            ..crewed(res).1
        });
        settle(&mut sim, 0.1);
        let r = &sim.report.crew[0];
        assert_eq!(r.hits, 1, "{res:?}");
        let told = sim.events.iter().filter_map(|e| match e.kind {
            EventKind::CrewHit { energy_j, .. } => Some(energy_j),
            _ => None,
        });
        let told: f64 = told.sum();
        assert!(told > 0.95 * r.energy_j, "{told} J of {}", r.energy_j);
    }
}

/// What goes through one dummy goes on into the next, slower: a fragment, and a shell, which then
/// still makes a hole in the plate behind them.
#[test]
fn what_goes_through_one_hits_the_next() {
    let data = GameData::embedded();
    for res in presets() {
        let two = vec![
            dummy("gunner", "standing", 800.0, 0.0),
            dummy("loader", "standing", 1500.0, 0.0),
        ];
        let mut sim = alone(res, two.clone());
        throw_at(&mut sim, 1050.0, 0.4, 900.0);
        settle(&mut sim, 0.02);
        let hits = |sim: &Sim| -> Vec<(u16, f64)> {
            let hit = |e: &overmatch_core::SimEvent| match e.kind {
                EventKind::CrewHit { dummy, speed, .. } => Some((dummy, speed)),
                _ => None,
            };
            sim.events.iter().filter_map(hit).collect()
        };
        let fastest = |h: &[(u16, f64)], k: u16| {
            let mine = h.iter().filter(|h| h.0 == k).map(|h| h.1);
            mine.fold(0.0, f64::max)
        };
        let h = hits(&sim);
        let (a, b) = (fastest(&h, 1), fastest(&h, 2));
        println!("{res:?}: fragment {a:.0} m/s, then {b:.0}");
        assert!(a > 890.0 && b > 100.0 && b < 0.9 * a, "{a} and {b} m/s");

        let mut setup = RangeSetup::single_plate(res, "mild_steel", 20.0, 0.0);
        setup.plates[0].center = V2::new(2000.0, 1250.0);
        setup.dummies = two;
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        sim.fire(&crewed(res).1);
        while sim.report.outcome.is_none() {
            sim.step();
        }
        let h = hits(&sim);
        let (a, b) = (fastest(&h, 1), fastest(&h, 2));
        println!("{res:?}: shell {a:.0} m/s, then {b:.0}");
        assert!(a >= b && b > 600.0, "{a} and {b} m/s");
        assert_eq!(sim.report.outcome.unwrap().label(), "penetrated");
        for d in &sim.crew.dummies {
            assert_eq!(d.state, CrewState::Incapacitated);
            // A hole as wide as the shell.
            let gone = d.parts[0].lost.all;
            assert!(gone > 76.0 * 150.0, "{gone} mm2");
        }
    }
}

/// A dummy lying on a shelf, limp: the whole range with nothing else in it.
fn on_a_shelf(cell_mm: f32) -> Sim {
    let data = GameData::embedded();
    let mut setup = RangeSetup::single_plate(Resolution { cell_mm }, "rha", 40.0, 90.0);
    setup.plates[0].height_mm = 2000.0;
    setup.plates[0].center = V2::new(1200.0, 900.0);
    setup.dummies = vec![dummy("gunner", "seated", 1200.0, 920.0)];
    let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
    tap(&mut sim, 0);
    sim
}

/// Let a dummy go with a tap that does next to no damage.
fn tap(sim: &mut Sim, k: usize) {
    let p = sim.crew.places(k)[0].world(V2::new(0.0, 250.0));
    let rha = sim.data.material_id("rha").unwrap();
    // (From beyond its arm.)
    let from = V2::new(p.x - 900.0, p.y);
    let v = V2::new(60.0, 0.0);
    sim.spawn_debris(from, v, 0.012, rha, 300.0, DebrisKind::Spall);
}

fn lowest(sim: &Sim, k: usize) -> f64 {
    sim.crew.bounds(k).0.y
}

/// What a limp dummy lies on is the plate as it is now: it stays on a whole one, falls through
/// a hole in it, and falls when the plate is taken away from under it.
#[test]
fn a_limp_dummy_meets_the_plate_that_is_left() {
    for res in presets() {
        let mut whole = on_a_shelf(res.cell_mm);
        settle(&mut whole, 6.0);
        assert!(whole.crew.dummies[0].limp && whole.crew.dummies[0].still);
        let low = lowest(&whole, 0);
        assert!(
            (900.0..940.0).contains(&low),
            "{res:?}: lies at {low:.0} mm"
        );

        // With the middle of the shelf shot away.
        let mut holed = on_a_shelf(res.cell_mm);
        let (w, h) = (holed.grid.w, holed.grid.h);
        for k in 0..w * h {
            let (i, j) = (k % w, k / w);
            if (holed.grid.center_mm(i, j).x - 1200.0).abs() < 750.0 {
                holed.grid.clear_cell(i, j);
            }
        }
        settle(&mut holed, 6.0);
        let low = lowest(&holed, 0);
        assert!(low < 20.0, "{res:?}: hangs at {low:.0} mm over a hole");

        // It lies still on the shelf, and then the shelf goes.
        whole.set_plate(0, None);
        assert_ne!(whole.phase(), SimPhase::Idle);
        let until = whole.time + 6.0;
        settle(&mut whole, until);
        let low = lowest(&whole, 0);
        assert!(low < 20.0, "{res:?}: hangs at {low:.0} mm in the air");
    }
}

/// The edges of the range hold a dummy, and what comes off it, however hard it is thrown.
#[test]
fn nobody_leaves_the_range() {
    let data = GameData::embedded();
    let width = SimParams::test_range().window_w_mm as f64;
    for (x, way) in [(width - 400.0, 1.0), (400.0, -1.0)] {
        let mut setup = crewed(Resolution { cell_mm: 4.0 }).0;
        setup.plates.clear();
        setup.dummies = vec![dummy("loader", "standing", x, 0.0)];
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 4);
        let rha = data.material_id("rha").unwrap();
        for y in [300.0, 800.0, 1000.0, 1200.0, 1400.0] {
            let (at, v) = (V2::new(x - 350.0 * way, y), V2::new(700.0 * way, 0.0));
            sim.spawn_debris(at, v, 0.6, rha, 300.0, DebrisKind::Spall);
        }
        let (mut far, mut fast) = (f64::MIN, 0.0f64);
        while sim.time < 6.0 && sim.phase() != SimPhase::Idle {
            sim.step();
            let (lo, hi) = sim.crew.bounds(0);
            let out = (hi.x - width).max(-lo.x);
            far = far.max(out);
            for p in &sim.crew.dummies[0].parts {
                fast = fast.max(p.motion.vel.x.abs());
            }
        }
        assert!(fast > 5.0, "hardly thrown: {fast} m/s");
        let (lo, hi) = sim.crew.bounds(0);
        println!("all stayed {:.0} mm inside, {fast:.0} m/s", -far);
        assert!(far < 20.0, "something got {far:.0} mm past the edge");
        assert!(
            lo.x > -20.0 && hi.x < width + 20.0,
            "lies at {lo:?} to {hi:?}"
        );
    }
}

/// Another role or pose leaves every wound as it was; the role only changes what they mean. What
/// has come off stays off, and where it fell.
#[test]
fn a_new_role_or_pose_heals_nothing() {
    let data = GameData::embedded();
    for res in presets() {
        let (mut setup, cmd) = crewed(res);
        setup.dummies.truncate(1);
        // (Thick enough that the forearm stays in one piece: behind 60 mm nothing is left of it. Near
        // what the shot goes through, since the real rounds' shapes about 145 mm; with this seed the
        // arm falls clear of where the body is put back seated.)
        setup.plates = RangeSetup::single_plate(res, "rha", 140.0, 0.0).plates;
        setup.plates[0].center = V2::new(700.0, 1250.0);
        let mut s = Session::new(&data, SimParams::test_range(), &setup, 1);
        s.fire(&cmd);
        settle(&mut s.sim, 0.2);
        let arm = part(PartKind::LowerArm, Side::Left);
        let hurt = |s: &Sim| -> Vec<_> {
            let parts = s.crew.dummies.iter().flat_map(|d| &d.parts);
            parts
                .map(|p| (p.left.clone(), p.lost.clone(), p.on, p.broken))
                .collect()
        };
        // (In mid-fall: a forearm comes off on top of what the shot did.)
        let d = &mut s.sim.crew.dummies[0];
        assert!(d.limp, "nobody was hit");
        take_off(&data.crew, d, arm);
        let before = hurt(&s.sim);
        let change = |s: &mut Session, role: &str, pose: &str| {
            s.input(Input::ChangeDummy {
                index: 0,
                role: role.into(),
                pose: pose.into(),
            });
            let d = &s.sim.crew.dummies[0];
            assert_eq!((&*d.spec.role, &*d.spec.pose), (role, pose));
            assert_eq!(d.state, d.overall(&data.crew));
        };
        change(&mut s, "loader", "standing");
        assert!(hurt(&s.sim) == before);
        assert!(s.sim.crew.dummies[0].limp, "a role does not lift it up");
        assert_eq!(s.sim.crew.dummies[0].state, CrewState::Incapacitated);
        let until = s.sim.time + 0.05;
        settle(&mut s.sim, until);
        let before = hurt(&s.sim);
        let fell = s.sim.crew.places(0)[arm];
        // (How its middle flies: the elbow end whirls round that.)
        let flies = |s: &Sim| {
            let m = s.crew.dummies[0].parts[arm].motion;
            m.vel + m.place.turn(V2::new(0.0, -0.168)).perp() * m.spin
        };
        let falling = flies(&s.sim);
        assert!(falling.len() > 0.3, "the arm is not falling: {falling:?}");
        // (The same world left as it was: the arm can be flying into a wall by now.)
        let mut twin = s.sim.clone();
        change(&mut s, "commander", "seated");
        assert!(hurt(&s.sim) == before);
        let d = &s.sim.crew.dummies[0];
        assert!(!d.limp && d.loose);
        let now = s.sim.crew.places(0);
        assert_eq!(now[0], fresh_place(&data, &setup, &d.spec), "it sits");
        assert!(there(d, arm), "nothing is left of the arm");
        assert_eq!(now[arm], fell, "the arm is not back on");
        let until = s.sim.time + 2e-3;
        settle(&mut s.sim, until);
        settle(&mut twin, until);
        let (on, left) = (flies(&s.sim), flies(&twin));
        assert!(
            (on - left).len() < 0.1,
            "{falling:?}, then {on:?}, left as it was {left:?}"
        );
        let until = s.sim.time + 6.0;
        settle(&mut s.sim, until);
        let after = s.sim.crew.places(0);
        assert_eq!(after[0], now[0], "it still sits");
        assert!(
            there(&s.sim.crew.dummies[0], arm),
            "nothing is left of the arm"
        );
        // (It may lean against the edge of the range, or lie on what else has come off.)
        let hand = after[arm].world(V2::new(0.0, -335.0));
        let low = after[arm].pos.y.min(hand.y);
        let d = &s.sim.crew.dummies[0];
        assert!(d.still, "{:?}", d.parts[arm].motion);
        assert!(low < 250.0, "the arm hangs at {:?}", after[arm]);
        // (What flew about may have been hit again since, and more may have come off, but
        // nothing is whole again or back on.)
        for (was, is) in before.iter().zip(hurt(&s.sim)) {
            assert!(is.1.all >= was.1.all && is.3 >= was.3 && (is.2 == was.2 || is.2.is_none()));
        }
        // Putting it there anew is what heals it.
        s.input(Input::SetDummy {
            index: 0,
            spec: Some(setup.dummies[0].clone()),
        });
        assert_eq!(s.sim.crew.dummies[0].state, CrewState::Fine);
    }
}

/// A dummy that is moved keeps its wounds, and one that was knocked out stays down.
#[test]
fn moving_a_dummy_heals_nothing() {
    let data = GameData::embedded();
    for res in presets() {
        let (mut setup, cmd) = crewed(res);
        setup.dummies.truncate(1);
        // (Out of the line of fire; with this seed nothing that flies about hits either of them
        // after the shot. Since the recalibration, with seed 2 a piece thrown up by the shot lands on
        // the loader's leg 3.7 s later at 2 mm.)
        setup.dummies.push(dummy("loader", "seated", 600.0, 2900.0));
        let mut s = Session::new(&data, SimParams::test_range(), &setup, 8);
        s.fire(&cmd);
        settle(&mut s.sim, 0.2);
        let arm = part(PartKind::LowerArm, Side::Left);
        for d in &mut s.sim.crew.dummies {
            take_off(&data.crew, d, arm);
        }
        assert!(s.sim.crew.dummies[0].limp, "nobody was hit");
        let until = s.sim.time + 4.0;
        settle(&mut s.sim, until);
        let hurt = |s: &Sim, k: usize| -> Vec<_> {
            let parts = s.crew.dummies[k].parts.iter();
            parts
                .map(|p| (p.left.clone(), p.lost.clone(), p.on, p.broken))
                .collect()
        };
        let before = [hurt(&s.sim, 0), hurt(&s.sim, 1)];
        let (state, was) = (s.sim.crew.dummies[0].state, s.sim.crew.places(0));
        assert_eq!(state, CrewState::Incapacitated);
        // It lies on the floor, and comes to lie on it elsewhere.
        s.input(Input::MoveDummy {
            index: 0,
            to: V2::new(1500.0, 0.0),
        });
        let now = s.sim.crew.places(0);
        let by = now[0].pos - was[0].pos;
        assert!(by.x.abs() > 100.0 && by.y.abs() < 30.0, "{by:?}");
        assert_eq!(now[0].angle, was[0].angle);
        assert_eq!(now[arm], was[arm], "the arm came along");
        let until = s.sim.time + 3.0;
        settle(&mut s.sim, until);
        let d = &s.sim.crew.dummies[0];
        assert!(d.limp && d.still && d.state == state && d.spec.at.x == 1500.0);
        let moved = (s.sim.crew.places(0)[0].pos - now[0].pos).len();
        assert!(
            moved < 200.0,
            "{moved} mm: {:?} to {:?}",
            now[0],
            s.sim.crew.places(0)[0]
        );
        // One that holds its pose goes on holding it.
        s.input(Input::MoveDummy {
            index: 1,
            to: V2::new(4500.0, 0.0),
        });
        let d = &s.sim.crew.dummies[1];
        assert_eq!(s.sim.crew.places(1)[0], fresh_place(&data, &setup, &d.spec));
        assert!(!d.limp && d.spec.at.x == 4500.0);
        assert!(before == [hurt(&s.sim, 0), hurt(&s.sim, 1)]);
        let steps = s.sim.steps;
        let mut again = s.log.rerun(&data, steps);
        assert_eq!(again.sim.crew.dummies.len(), 2);
        while !again.advance(1000) {}
    }
}

/// A front-on dummy loses nothing but what it has lost when it sits down, though its legs are then
/// seen end on: its organs and joints stay as they were.
#[test]
fn a_new_pose_keeps_the_wounds_of_a_dummy_seen_from_the_front() {
    let data = GameData::embedded();
    for res in presets() {
        let front = DummySpec {
            cut: Cut::FrontOn,
            ..dummy("gunner", "standing", 1000.0, 0.0)
        };
        let mut sim = alone(res, vec![front]);
        let thigh = part(PartKind::UpperLeg, Side::Right);
        let d = &mut sim.crew.dummies[0];
        // Through the heart, and through the thigh.
        d.destroy(&data.crew, 0, |p| {
            (p.y - 350.0).abs() < 20.0 && p.x.abs() < 90.0
        });
        d.destroy(&data.crew, thigh, |p| {
            (p.y + 200.0).abs() < 20.0 && p.x < 40.0
        });
        let now = |sim: &Sim| {
            let d = &sim.crew.dummies[0];
            let each = std::array::from_fn::<_, PARTS, _>(|i| d.condition(&data.crew, i));
            (d.state, each, d.parts[0].lost.all)
        };
        let before = now(&sim);
        assert_eq!(before.0, CrewState::Incapacitated);
        assert_eq!(before.1[thigh], Some(Condition::Broken));
        for pose in ["seated", "reclined", "standing"] {
            sim.change_dummy(0, "gunner".into(), pose.into());
            let after = now(&sim);
            assert_eq!((after.0, after.1), (before.0, before.1), "{pose}");
            assert_eq!(after.2, before.2, "{pose}");
        }
    }
}

/// Sitting down or getting up makes nobody better or worse, wherever the wounds are. Only a joint that
/// is cut nearly through can part as it turns: in the new pose none of the cells that are left
/// touch.
#[test]
fn no_pose_changes_what_is_wrong_with_anyone() {
    let data = GameData::embedded();
    let poses = ["standing", "seated", "reclined"];
    for res in presets() {
        let mut parted = 0;
        for n in 0..24 {
            let front = DummySpec {
                cut: Cut::FrontOn,
                ..dummy("driver", poses[n % 3], 1000.0, 0.0)
            };
            let mut sim = alone(res, vec![front]);
            let d = &mut sim.crew.dummies[0];
            // A band across each limb, somewhere, from a nick to more than it can take.
            for i in 0..PARTS {
                let at = 60.0 - 23.0 * ((n * 7 + i * 5) % 11) as f64;
                let half = 2.0 + 3.0 * ((n + i) % 6) as f64;
                d.destroy(&data.crew, i, |p| (p.y - at).abs() < half);
            }
            let now = |sim: &Sim| {
                let d = &sim.crew.dummies[0];
                let each = std::array::from_fn::<_, PARTS, _>(|i| d.condition(&data.crew, i));
                (d.state, each)
            };
            let mut was = now(&sim);
            for k in 1..4 {
                let pose = poses[(n + k) % 3];
                sim.change_dummy(0, "driver".into(), pose.into());
                let is = now(&sim);
                if is != was {
                    parted += 1;
                    let mut each = is.1.iter().zip(&was.1);
                    let off = Some(Condition::Severed);
                    let only_off = each.all(|(is, was)| is == was || *is == off);
                    assert!(only_off, "{res:?} {n}: {was:?}, {pose} {is:?}");
                }
                was = is;
            }
        }
        println!("{res:?}: a joint parted in {parted} of 72 changes of pose");
        assert!(parted <= 8, "{res:?}: {parted}");
    }
}

/// A dummy of `role` in a cut, with the bone of the parts `lost` through, but not all their flesh.
fn with_broken(role: &str, cut: Cut, lost: &[usize]) -> CrewState {
    let data = GameData::embedded();
    let spec = DummySpec {
        cut,
        ..dummy(role, "standing", 1000.0, 0.0)
    };
    let mut sim = alone(Resolution { cell_mm: 4.0 }, vec![spec]);
    let d = &mut sim.crew.dummies[0];
    for &i in lost {
        // (In the middle of it: the joints hold. The head has its brain there.)
        let at = if i == 1 { 190.0 } else { -150.0 };
        let off = d.destroy(&data.crew, i, |p| (p.y - at).abs() < 20.0 && p.x < 25.0);
        assert!(off.is_empty());
        assert_eq!(d.condition(&data.crew, i), Some(Condition::Broken));
    }
    d.state
}

/// Roles: the same wounds put one crewman out of action and not another. From the side one arm and
/// one leg stand for both.
#[test]
fn what_a_role_needs_decides_who_is_out() {
    use CrewState::*;
    let arm = part(PartKind::LowerArm, Side::Left);
    let other = part(PartKind::UpperArm, Side::Right);
    let legs = [
        part(PartKind::LowerLeg, Side::Left),
        part(PartKind::UpperLeg, Side::Right),
    ];
    let head = part(PartKind::Head, Side::Middle);
    let front = |role: &str, lost: &[usize]| with_broken(role, Cut::FrontOn, lost);
    for role in ["gunner", "loader", "driver"] {
        assert_eq!(front(role, &[]), Fine);
        assert_eq!(front(role, &[arm]), Wounded);
        assert_eq!(front(role, &[arm, other]), Incapacitated);
    }
    assert_eq!(front("commander", &[arm, other]), Wounded);
    assert_eq!(front("gunner", &legs), Wounded);
    for role in ["loader", "driver"] {
        assert_eq!(front(role, &legs), Incapacitated);
        assert_eq!(front(role, &legs[..1]), Wounded);
    }
    assert_eq!(front("commander", &[head]), Incapacitated);
    let side = |role: &str, lost: &[usize]| with_broken(role, Cut::SideOn, lost);
    for (role, without_arm, without_leg) in [
        ("commander", Wounded, Wounded),
        ("gunner", Incapacitated, Wounded),
        ("loader", Incapacitated, Incapacitated),
        ("driver", Incapacitated, Incapacitated),
    ] {
        assert_eq!(side(role, &[]), Fine);
        assert_eq!(side(role, &[arm]), without_arm, "{role}");
        assert_eq!(side(role, &legs[..1]), without_leg, "{role}");
        assert_eq!(side(role, &[head]), Incapacitated, "{role}");
    }
}

/// Two limbs gone are too many for anyone, even for a role that needs none of them.
#[test]
fn two_severed_limbs_put_anyone_out() {
    let data = GameData::embedded();
    let state = |role: &str, cut: Cut, off: &[(PartKind, Side)]| {
        let spec = DummySpec {
            cut,
            ..dummy(role, "standing", 1000.0, 0.0)
        };
        let mut sim = alone(Resolution { cell_mm: 4.0 }, vec![spec]);
        let d = &mut sim.crew.dummies[0];
        for &(kind, side) in off {
            let i = part(kind, side);
            let was = d.severed(&data.crew)[i];
            let gone = take_off(&data.crew, d, i);
            assert!(was || gone == [i]);
        }
        d.state
    };
    use PartKind::*;
    use Side::*;
    for r in &data.crew.roles {
        for a in [LowerArm, UpperArm] {
            for b in [LowerLeg, UpperLeg] {
                for (cut, other) in [
                    (Cut::SideOn, Left),
                    (Cut::FrontOn, Left),
                    (Cut::FrontOn, Right),
                ] {
                    let off = [(a, Left), (b, other)];
                    assert_eq!(
                        state(&r.id, cut, &off),
                        CrewState::Incapacitated,
                        "{}",
                        r.id
                    );
                }
            }
            let both = [(a, Left), (a, Right)];
            let now = state(&r.id, Cut::FrontOn, &both);
            assert_eq!(now, CrewState::Incapacitated, "{}", r.id);
        }
    }
    // One limb that came apart twice is one limb.
    let twice = [(UpperArm, Left), (LowerArm, Left)];
    for cut in [Cut::SideOn, Cut::FrontOn] {
        assert_eq!(state("commander", cut, &twice), CrewState::Wounded);
    }
}

/// The shot report and the events tell the same story as the dummies.
#[test]
fn the_report_says_who_was_hit_where() {
    let data = GameData::embedded();
    let (setup, cmd) = crewed(Resolution { cell_mm: 4.0 });
    let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 2);
    sim.fire(&cmd);
    settle(&mut sim, 0.5);
    assert!(!sim.report.crew.is_empty());
    for r in &sim.report.crew {
        let d = &sim.crew.dummies[r.dummy as usize - 1];
        assert_eq!(r.state, d.state);
        assert!(r.energy_j > 0.0);
        for &(p, c) in &r.parts {
            assert_eq!(Some(c), d.condition(&data.crew, p.index()));
        }
        let hit = |e: &&overmatch_core::SimEvent| matches!(e.kind, EventKind::CrewHit { dummy, .. } if dummy == r.dummy);
        assert!(sim.events.iter().filter(hit).count() >= r.hits as usize);
    }
    for (k, d) in sim.crew.dummies.iter().enumerate() {
        let listed = sim.report.crew.iter().any(|r| r.dummy as usize == k + 1);
        assert_eq!(listed, d.limp, "dummy {}", k + 1);
    }
}

/// Trend: with a spall liner on the plate, the crew beside the line of fire is hurt less, and
/// still less with a thicker one. (A
/// liner takes the wide part of the cone; who sits right behind the hole gets the dense middle
/// of it either way, and the shell.)
#[test]
fn a_liner_protects_the_crew() {
    let data = GameData::embedded();
    const SHOTS: u64 = 16;
    // The height of the shot line, and seated dummies (1450 mm high) below and above it.
    const LINE: f64 = 1900.0;
    const CREW: [(f64, f64); 4] = [
        (800.0, LINE - 220.0 - 1450.0),
        (800.0, LINE + 220.0),
        (1500.0, LINE - 400.0 - 1450.0),
        (1500.0, LINE + 400.0),
    ];
    for res in cross_check() {
        let harm = |behind: Option<Layer>| {
            let (mut joules, mut out) = (0.0, 0);
            for seed in 0..SHOTS {
                let (mut s, rear) = series_shot(&data, res, "ap", 60.0, behind, seed);
                let up = V2::new(0.0, LINE - 450.0);
                s.aim = s.aim + up;
                for p in &mut s.setup.plates {
                    p.center = p.center + up;
                }
                let crew = CREW.map(|(x, y)| dummy("none", "seated", rear + x, y));
                s.setup.dummies = crew.into();
                let params = SimParams {
                    window_w_mm: 4000.0,
                    window_h_mm: 3800.0,
                    ..SimParams::default()
                };
                let mut sim = Sim::new(&data, params, &s.setup, s.seed);
                sim.fire(&s.fire_command());
                settle(&mut sim, 0.02);
                joules += sim.report.crew.iter().map(|r| r.energy_j).sum::<f64>();
                let down = |r: &&CrewResult| r.state == CrewState::Incapacitated;
                out += sim.report.crew.iter().filter(down).count();
            }
            (joules / SHOTS as f64, out as f64 / SHOTS as f64)
        };
        let liner = |thickness_mm| {
            harm(Some(Layer {
                material: "spall_liner",
                thickness_mm,
                gap_mm: 0.0,
            }))
        };
        let (bare, thin, thick) = (harm(None), liner(20.0), liner(40.0));
        let at = format!("{} mm cells", res.cell_mm);
        println!(
            "{at}: J and crew out per shot: {bare:.1?} bare, 20 mm {thin:.1?}, 40 mm {thick:.1?}"
        );
        assert!(
            thin.0 < 0.7 * bare.0,
            "{at}: {thin:?} with a liner, {bare:?} bare"
        );
        assert!(
            thick.0 < thin.0 && thick.1 <= thin.1,
            "{at}: {thick:?} with 40 mm, {thin:?} with 20"
        );
        assert!(
            thick.0 < 0.5 * bare.0,
            "{at}: {thick:?} with 40 mm, {bare:?} bare"
        );
        assert!(
            thick.1 < bare.1,
            "{at}: {thick:?} with 40 mm, {bare:?} bare"
        );
    }
}

/// Somebody else put in a dummy's place, in another cut, has nothing to do with what the last shot
/// did there.
#[test]
fn a_new_dummy_has_not_been_hit() {
    let front = DummySpec {
        cut: Cut::FrontOn,
        ..dummy("gunner", "standing", 800.0, 0.0)
    };
    let mut sim = alone(Resolution { cell_mm: 4.0 }, vec![front.clone()]);
    throw_at(&mut sim, 1150.0, 0.012, 500.0);
    settle(&mut sim, 0.003);
    let parts = &sim.report.crew[0].parts;
    assert!(parts.iter().any(|p| p.0.side == Side::Right), "{parts:?}");
    let side = DummySpec {
        cut: Cut::SideOn,
        ..front
    };
    sim.set_dummy(0, Some(side));
    assert!(sim.report.crew.is_empty());
    throw_at(&mut sim, 1250.0, 0.012, 500.0);
    settle(&mut sim, 0.01);
    assert_eq!(sim.report.crew[0].hits, 1);
}
