//! Crew dummies: what may hurt them, what it does, and that it is the same every time.

use overmatch_core::crew::{BodyPart, PARTS, PartKind, Side};
use overmatch_core::debris::DebrisKind;
use overmatch_core::dummy::CrewResult;
use overmatch_core::events::EventKind;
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
            sim.grid.integ.to_vec(),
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
