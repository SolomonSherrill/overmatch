//! Crew dummies: what may hurt them, what it does, and that it is the same every time.

use overmatch_core::crew::{BodyPart, PARTS, PartKind, Side};
use overmatch_core::debris::DebrisKind;
use overmatch_core::dummy::CrewResult;
use overmatch_core::events::EventKind;
use overmatch_core::session::Input;
use overmatch_core::spall::{Layer, series_shot};
use overmatch_core::{
    Condition, CrewState, DummySpec, FireCommand, GameData, RangeSetup, Resolution, Session, Sim,
    SimParams, SimPhase, V2,
};

fn presets() -> impl Iterator<Item = Resolution> {
    Resolution::PRESETS
        .into_iter()
        .map(|(_, cell_mm)| Resolution { cell_mm })
}

fn dummy(role: &str, pose: &str, x: f64, y: f64) -> DummySpec {
    DummySpec {
        role: role.into(),
        pose: pose.into(),
        at: V2::new(x, y),
    }
}

fn part(kind: PartKind, side: Side) -> usize {
    BodyPart { kind, side }.index()
}

/// An 80 mm RHA plate at chest height with a full crew behind it, and a shot that goes through.
fn crewed(res: Resolution) -> (RangeSetup, FireCommand) {
    let mut setup = RangeSetup::single_plate(res, "rha", 60.0, 0.0);
    setup.plates[0].center = V2::new(700.0, 1250.0);
    setup.dummies = vec![
        dummy("gunner", "standing", 1150.0, 0.0),
        dummy("loader", "seated", 1600.0, 0.0),
        dummy("commander", "standing", 2000.0, 0.0),
        dummy("driver", "seated", 1100.0, 1400.0),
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
    for res in presets() {
        let (setup, cmd) = crewed(res);
        let mut a = Session::new(&data, SimParams::test_range(), &setup, 11);
        a.fire(&cmd);
        settle(&mut a.sim, 1.0);
        assert!(a.sim.crew.dummies[0].limp, "nobody was hit");
        // The dummies are part of the state...
        let hash = a.sim.state_hash();
        let mut moved = a.sim.clone();
        moved.crew.dummies[2].parts[3].joint_left -= 1e-9;
        assert_ne!(moved.state_hash(), hash);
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
    let mut setup = crewed(Resolution { cell_mm: 8.0 }).0;
    setup.plates.clear();
    setup.dummies = vec![
        dummy("gunner", "standing", 800.0, 1500.0),
        dummy("gunner", "seated", 1700.0, 0.0),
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
    sim.debris[0].leave_dist = 1e9;
    settle(&mut sim, 12.0);
    assert!(sim.phase() == SimPhase::Idle, "still moving after 12 s");
    let d = &sim.crew.dummies[0];
    assert!(d.limp && d.still && !sim.crew.dummies[1].limp);
    let top = sim.crew.def.bounds(&sim.crew.places(0)).1.y;
    assert!(top < 1000.0, "still {top} mm high");
    assert!(d.parts.iter().all(|p| p.attached));
    // All it has lost is what the tap did.
    let lost = |(i, p): (usize, &overmatch_core::dummy::Part)| {
        let full = &sim.crew.def.part(BodyPart::ALL[i]).hp_j;
        full.skin - p.left.skin + full.flesh - p.left.flesh + full.bone - p.left.bone
    };
    let lost: f64 = d.parts.iter().enumerate().map(lost).sum();
    assert!(lost > 0.0 && lost < 0.5 * 0.012 * 61.0 * 61.0, "{lost} J");
    // The joints held: every limb still starts where it hangs.
    let now = sim.crew.places(0);
    for i in 1..PARTS {
        let j = sim.crew.def.part(BodyPart::ALL[i]).joint.as_ref().unwrap();
        let on = &now[sim.crew.def.parent(i).unwrap()];
        let gap = (on.world(V2::new(j.at.0, j.at.1)) - now[i].pos).len();
        assert!(
            gap < 15.0,
            "{:?} is {gap} mm off its joint",
            BodyPart::ALL[i]
        );
    }
}

/// Every limb that comes off had a joint that took more damage than it could, and the damage
/// done to a body is at least what its severed joints were worth.
#[test]
fn limbs_come_off_only_through_damage() {
    let data = GameData::embedded();
    let mut severed = 0;
    for res in presets() {
        let (setup, cmd) = crewed(res);
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 5);
        sim.fire(&cmd);
        let mut seen = 0;
        while sim.time < 0.6 {
            let before: Vec<_> = sim.crew.dummies.iter().map(|d| d.version).collect();
            sim.step();
            for e in &sim.events[seen..] {
                if let EventKind::CrewSevered { dummy, .. } = e.kind {
                    let k = dummy as usize - 1;
                    assert_ne!(before[k], sim.crew.dummies[k].version, "no hit");
                }
            }
            seen = sim.events.len();
        }
        for (k, d) in sim.crew.dummies.iter().enumerate() {
            let mut worth = 0.0f64;
            for (i, p) in d.parts.iter().enumerate() {
                assert_eq!(p.attached, i == 0 || p.joint_left > 0.0);
                if !p.attached {
                    severed += 1;
                    let j = data.crew.part(BodyPart::ALL[i]).joint.as_ref();
                    worth = worth.max(j.unwrap().hp_j);
                }
            }
            let mut crew = sim.report.crew.iter();
            let took = crew.find(|r| r.dummy as usize == k + 1);
            let took = took.map_or(0.0, |r| r.energy_j);
            assert!(
                took >= worth,
                "{took} J tore off a limb that takes {worth} J"
            );
        }
    }
    assert!(severed > 0, "nothing came off at all");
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
    let from = V2::new(p.x - 250.0, p.y);
    let v = V2::new(60.0, 0.0);
    sim.spawn_debris(from, v, 0.012, rha, 300.0, DebrisKind::Spall);
    sim.debris.last_mut().unwrap().leave_dist = 1e9;
}

fn lowest(sim: &Sim, k: usize) -> f64 {
    sim.crew.def.bounds(&sim.crew.places(k)).0.y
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
        let mut setup = crewed(Resolution { cell_mm: 8.0 }).0;
        setup.plates.clear();
        setup.dummies = vec![dummy("loader", "standing", x, 0.0)];
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 4);
        let rha = data.material_id("rha").unwrap();
        for y in [300.0, 800.0, 1000.0, 1200.0, 1400.0] {
            let (at, v) = (V2::new(x - 350.0 * way, y), V2::new(700.0 * way, 0.0));
            sim.spawn_debris(at, v, 0.6, rha, 300.0, DebrisKind::Spall);
            sim.debris.last_mut().unwrap().leave_dist = 1e9;
        }
        let (mut far, mut fast) = (f64::MIN, 0.0f64);
        while sim.time < 6.0 && sim.phase() != SimPhase::Idle {
            sim.step();
            for p in &sim.crew.dummies[0].parts {
                let x = p.motion.place.pos.x;
                far = far.max(x - width).max(-x);
                fast = fast.max(p.motion.vel.x.abs());
            }
        }
        assert!(fast > 5.0, "hardly thrown: {fast} m/s");
        let (lo, hi) = sim.crew.def.bounds(&sim.crew.places(0));
        println!("joints stayed {:.0} mm inside, {fast:.0} m/s", -far);
        assert!(far < 0.0, "a joint got {far:.0} mm past the edge");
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
    let (mut setup, cmd) = crewed(Resolution { cell_mm: 8.0 });
    setup.dummies.truncate(1);
    let mut s = Session::new(&data, SimParams::test_range(), &setup, 5);
    s.fire(&cmd);
    settle(&mut s.sim, 0.2);
    let arm = part(PartKind::LowerArm, Side::Left);
    let hurt = |s: &Sim| -> Vec<_> {
        let parts = s.crew.dummies.iter().flat_map(|d| &d.parts);
        parts
            .map(|p| (p.left, p.joint_left, p.attached, p.wounds.clone()))
            .collect()
    };
    // (In mid-fall: a forearm comes off on top of what the shot did.)
    let d = &mut s.sim.crew.dummies[0];
    assert!(d.limp, "nobody was hit");
    (d.parts[arm].attached, d.parts[arm].joint_left) = (false, 0.0);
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
    let falling = s.sim.crew.dummies[0].parts[arm].motion.vel;
    assert!(falling.len() > 0.3, "the arm is not falling: {falling:?}");
    change(&mut s, "commander", "seated");
    assert!(hurt(&s.sim) == before);
    let d = &s.sim.crew.dummies[0];
    assert!(!d.limp && d.loose);
    let posture = data.crew.posture(&d.spec);
    let now = s.sim.crew.places(0);
    assert_eq!(now[0], posture[0], "it sits");
    assert_eq!(now[arm], fell, "the arm is not back on");
    let until = s.sim.time + 2e-3;
    settle(&mut s.sim, until);
    let on = s.sim.crew.dummies[0].parts[arm].motion.vel;
    assert!((on - falling).len() < 0.1, "{falling:?}, then {on:?}");
    let until = s.sim.time + 6.0;
    settle(&mut s.sim, until);
    let after = s.sim.crew.places(0);
    assert_eq!(after[0], posture[0], "it still sits");
    // (It may lean against the edge of the range.)
    let hand = after[arm].world(V2::new(0.0, -335.0));
    let low = after[arm].pos.y.min(hand.y);
    assert!(low < 60.0, "the arm hangs at {:?}", after[arm]);
    assert!(hurt(&s.sim) == before);
    // Putting it there anew is what heals it.
    s.input(Input::SetDummy {
        index: 0,
        spec: Some(setup.dummies[0].clone()),
    });
    assert_eq!(s.sim.crew.dummies[0].state, CrewState::Fine);
}

/// A dummy that is moved keeps its wounds, and one that was knocked out stays down.
#[test]
fn moving_a_dummy_heals_nothing() {
    let data = GameData::embedded();
    let (mut setup, cmd) = crewed(Resolution { cell_mm: 8.0 });
    setup.dummies.truncate(1);
    // (Out of the line of fire.)
    setup
        .dummies
        .push(dummy("loader", "seated", 2500.0, 2500.0));
    let mut s = Session::new(&data, SimParams::test_range(), &setup, 5);
    s.fire(&cmd);
    settle(&mut s.sim, 0.2);
    let arm = part(PartKind::LowerArm, Side::Left);
    for d in &mut s.sim.crew.dummies {
        (d.parts[arm].attached, d.parts[arm].joint_left) = (false, 0.0);
    }
    assert!(s.sim.crew.dummies[0].limp, "nobody was hit");
    let until = s.sim.time + 4.0;
    settle(&mut s.sim, until);
    let hurt = |s: &Sim, k: usize| -> Vec<_> {
        let parts = s.crew.dummies[k].parts.iter();
        parts
            .map(|p| (p.left, p.joint_left, p.attached, p.wounds.clone()))
            .collect()
    };
    let before = [hurt(&s.sim, 0), hurt(&s.sim, 1)];
    let (state, was) = (s.sim.crew.dummies[0].state, s.sim.crew.places(0));
    assert_eq!(state, CrewState::Incapacitated);
    // It lies on the floor, and comes to lie on it elsewhere.
    s.input(Input::MoveDummy {
        index: 0,
        to: V2::new(1800.0, 0.0),
    });
    let now = s.sim.crew.places(0);
    let by = now[0].pos - was[0].pos;
    assert!(by.x.abs() > 100.0 && by.y.abs() < 30.0, "{by:?}");
    assert_eq!(now[0].angle, was[0].angle);
    assert_eq!(now[arm], was[arm], "the arm came along");
    let until = s.sim.time + 3.0;
    settle(&mut s.sim, until);
    let d = &s.sim.crew.dummies[0];
    assert!(d.limp && d.state == state && d.spec.at.x == 1800.0);
    assert!((s.sim.crew.places(0)[0].pos - now[0].pos).len() < 200.0);
    // One that holds its pose goes on holding it.
    s.input(Input::MoveDummy {
        index: 1,
        to: V2::new(3000.0, 0.0),
    });
    let d = &s.sim.crew.dummies[1];
    assert_eq!(s.sim.crew.places(1)[0], data.crew.posture(&d.spec)[0]);
    assert!(!d.limp && d.spec.at.x == 3000.0);
    assert!(before == [hurt(&s.sim, 0), hurt(&s.sim, 1)]);
    let steps = s.sim.steps;
    let mut again = s.log.rerun(&data, steps);
    assert_eq!(again.sim.crew.dummies.len(), 2);
    while !again.advance(1000) {}
}

/// Roles: the same wounds put one crewman out of action and not another.
#[test]
fn what_a_role_needs_decides_who_is_out() {
    let data = GameData::embedded();
    let state = |role: &str, lost: &[usize]| {
        let setup = RangeSetup {
            dummies: vec![dummy(role, "standing", 1000.0, 0.0)],
            plates: Vec::new(),
            ..crewed(Resolution { cell_mm: 8.0 }).0
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let d = &mut sim.crew.dummies[0];
        for &i in lost {
            d.parts[i].left.bone = 0.0;
            assert_eq!(d.condition(&data.crew, i), Condition::Broken);
        }
        d.overall(&data.crew)
    };
    use CrewState::*;
    let arm = part(PartKind::LowerArm, Side::Left);
    let other = part(PartKind::UpperArm, Side::Right);
    let legs = [
        part(PartKind::LowerLeg, Side::Left),
        part(PartKind::UpperLeg, Side::Right),
    ];
    let head = part(PartKind::Head, Side::Middle);
    assert_eq!(state("gunner", &[]), Fine);
    assert_eq!(state("gunner", &[arm]), Wounded);
    assert_eq!(state("gunner", &[arm, other]), Incapacitated);
    assert_eq!(state("loader", &[arm]), Incapacitated);
    assert_eq!(state("commander", &[arm, other]), Wounded);
    assert_eq!(state("driver", &legs), Incapacitated);
    assert_eq!(state("driver", &legs[..1]), Wounded);
    assert_eq!(state("commander", &[head]), Incapacitated);
}

/// Two limbs gone are too many for anyone, even for a role that needs none of them.
#[test]
fn two_severed_limbs_put_anyone_out() {
    let data = GameData::embedded();
    let state = |role: &str, off: &[(PartKind, Side)]| {
        let setup = RangeSetup {
            dummies: vec![dummy(role, "standing", 1000.0, 0.0)],
            plates: Vec::new(),
            ..crewed(Resolution { cell_mm: 8.0 }).0
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let d = &mut sim.crew.dummies[0];
        for &(kind, side) in off {
            d.parts[part(kind, side)].attached = false;
        }
        d.overall(&data.crew)
    };
    use PartKind::*;
    use Side::*;
    for r in &data.crew.roles {
        for a in [LowerArm, UpperArm] {
            for b in [LowerLeg, UpperLeg] {
                for off in [[(a, Left), (b, Left)], [(a, Left), (b, Right)]] {
                    assert_eq!(state(&r.id, &off), CrewState::Incapacitated, "{}", r.id);
                }
            }
            let both = [(a, Left), (a, Right)];
            assert_eq!(state(&r.id, &both), CrewState::Incapacitated, "{}", r.id);
        }
    }
    // One limb that came apart twice is one limb.
    let twice = [(UpperArm, Left), (LowerArm, Left)];
    assert_eq!(state("commander", &twice), CrewState::Wounded);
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
            assert_eq!(c, d.condition(&data.crew, p.index()));
        }
        let hit = |e: &&overmatch_core::SimEvent| matches!(e.kind, EventKind::CrewHit { dummy, .. } if dummy == r.dummy);
        assert!(sim.events.iter().filter(hit).count() >= r.hits as usize);
    }
    for (k, d) in sim.crew.dummies.iter().enumerate() {
        let listed = sim.report.crew.iter().any(|r| r.dummy as usize == k + 1);
        assert_eq!(listed, d.limp, "dummy {}", k + 1);
    }
}

/// Trend: with a spall liner on the plate, the crew beside the line of fire is hurt less. (A
/// liner takes the wide part of the cone; who sits right behind the hole gets the dense middle
/// of it either way, and the shell.)
#[test]
fn a_liner_protects_the_crew() {
    let data = GameData::embedded();
    const SHOTS: u64 = 10;
    // The height of the shot line, and seated dummies (1450 mm high) below and above it.
    const LINE: f64 = 1900.0;
    const CREW: [(f64, f64); 4] = [
        (300.0, LINE - 220.0 - 1450.0),
        (300.0, LINE + 220.0),
        (750.0, LINE - 400.0 - 1450.0),
        (750.0, LINE + 400.0),
    ];
    for res in presets() {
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
            thick.0 < 0.5 * bare.0,
            "{at}: {thick:?} with 40 mm, {bare:?} bare"
        );
        assert!(
            thick.1 < bare.1,
            "{at}: {thick:?} with 40 mm, {bare:?} bare"
        );
    }
}

/// Fragments thin out behind a plate as they would in 3D: a cone of them hits a dummy about as
/// often as one whose fragments leave evenly all round the line of fire, at any distance, though
/// here they all fly in one plane.
#[test]
fn fragments_thin_out_as_in_three_dimensions() {
    let data = GameData::embedded();
    let line = V2::new(100.0, 1250.0);
    // Spread over the angles of a real spray.
    let angles: Vec<f64> = (0..36)
        .map(|n| f64::to_radians(n as f64 * 2.0 - 35.0))
        .collect();
    let mut last = f64::MAX;
    for dist in [500.0, 1000.0, 2000.0] {
        let setup = RangeSetup {
            plates: Vec::new(),
            dummies: vec![dummy("none", "standing", line.x + dist, 0.0)],
            ..crewed(Resolution { cell_mm: 8.0 }).0
        };
        let (mut hits, mut solid) = (0, 0.0);
        for seed in 0..40 {
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, seed);
            let rha = data.material_id("rha").unwrap();
            for a in angles.iter().skip(seed as usize % 4).step_by(4) {
                let v = V2::from_angle(*a) * 400.0;
                sim.spawn_debris(line, v, 0.01, rha, 300.0, DebrisKind::Spall);
                if seed < 4 {
                    let round = (0..72).map(|n| f64::to_radians(n as f64 * 5.0 + 2.5));
                    let t = a.tan().abs();
                    let hit = |q: &f64| sim.crew.on_the_line(0, line, t * q.cos(), t * q.sin());
                    solid += round.filter(hit).count() as f64 / 72.0;
                }
            }
            settle(&mut sim, 0.01);
            hits += sim.report.crew.iter().map(|r| r.hits).sum::<u32>();
        }
        let slice = hits as f64 / 10.0;
        println!("{dist} mm: {slice:.1} hits of 36, {solid:.1} in 3D");
        assert!(
            (0.7..1.4).contains(&(slice / solid)),
            "{slice} against {solid}"
        );
        assert!(slice < last);
        last = slice;
    }
}
