//! Vital parts of modules: an engine's cylinder block and crankcase, a gearbox's gears, a breech
//! block, a turret ring, the rounds of a rack. One of them gone stops its module, whatever share
//! of the rest is left; a bigger hit that misses them does not.

use overmatch_core::attack::{Levels, Objective, Progress};
use overmatch_core::damage::summary;
use overmatch_core::modules::{ModuleCondition, ModuleState, TankState, VitalHit};
use overmatch_core::scenario::finish;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec, default_critical};
use overmatch_core::{FireCommand, GameData, RangeSetup, Resolution, Sim, SimParams, V2};

/// Where the tank stands: far enough from the left edge that its gun is all in the window.
const AT: V2 = V2 { x: 2500.0, y: 0.0 };

/// The cell sizes (Standard alone in the quick tier).
fn sizes() -> impl Iterator<Item = f32> {
    overmatch_core::testing::cells().into_iter()
}

fn tank(id: &str, facing: Facing, cell_mm: f32) -> Sim {
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        dummies: Vec::new(),
        tanks: vec![TankSpec {
            tank: id.into(),
            facing,
            at: AT,
            crew: Vec::new(),
        }],
    };
    Sim::new(&GameData::embedded(), SimParams::test_range(), &setup, 1)
}

/// The Panzer IV, cut lengthwise, after one round of `shell` from `from` (in the tank's frame)
/// at `vel`, once all is still.
fn shot(shell: &str, cell_mm: f32, from: V2, vel: V2) -> Sim {
    let mut sim = tank("hartmann", Facing::Front, cell_mm);
    sim.fire(&FireCommand {
        shell: shell.into(),
        pos_mm: from + AT,
        vel,
        yaw_deg: 0.0,
    });
    finish(&mut sim, 0.0);
    sim
}

/// The first module of a kind: its number, and the share of it lost.
fn module(s: &TankState, kind: ModuleKind) -> (usize, f64) {
    let n = s.modules.iter().position(|m| m.kind == kind).unwrap();
    (n, s.modules[n].lost)
}

fn vitals(s: &TankState, n: usize) -> Vec<&str> {
    s.vitals_of(n).collect()
}

#[test]
fn every_tank_marks_its_vital_parts() {
    let data = GameData::embedded();
    let marked = [
        ModuleKind::Engine,
        ModuleKind::Transmission,
        ModuleKind::Breech,
        ModuleKind::TurretRing,
        ModuleKind::AmmoRack,
    ];
    for def in &data.tanks {
        for facing in [Facing::Front, Facing::Side] {
            let section = def.section(facing);
            for m in section.modules.iter().filter(|m| marked.contains(&m.kind)) {
                let what = format!("{} {facing:?} {:?}", def.id, m.kind);
                assert!(!m.critical.is_empty(), "{what}: no vital part");
                let (lo, hi) = m.shape.bbox();
                for v in &m.critical {
                    let (a, b) = v.shape.bbox();
                    let inside = a.x >= lo.x && a.y >= lo.y && b.x <= hi.x && b.y <= hi.y;
                    assert!(inside, "{what}: {} lies outside it", v.name);
                }
            }
            for cell in sizes() {
                let sim = tank(&def.id, facing, cell);
                let s = sim.tank_state(0);
                assert!(
                    s.vitals.is_empty(),
                    "{} {facing:?} {cell} mm: {:?}",
                    def.id,
                    s.vitals
                );
                for m in &sim.modules[0].modules {
                    for (name, cells) in m.vitals() {
                        let what = format!("{} {facing:?} {cell} mm {:?} {name}", def.id, m.kind);
                        assert!(cells > 0, "{what}: no cells");
                    }
                }
            }
        }
    }
}

#[test]
fn an_ap_round_through_the_engine_block_disables_the_engine() {
    let rules = GameData::embedded().modules;
    for cell in sizes() {
        // Level through the cylinder block from the fighting compartment: it stops in the engine.
        let block = shot("ap", cell, V2::new(3450.0, 905.0), V2::new(700.0, 0.0));
        let s = block.tank_state(0);
        let (n, lost) = module(&s, ModuleKind::Engine);
        assert_eq!(vitals(&s, n), ["cylinder block"], "{cell} mm");
        assert!(s.engine_disabled() && !s.gun_disabled(), "{cell} mm: {s:?}");
        // (The share lost still says how it looks.)
        assert_ne!(
            s.modules[n].condition,
            ModuleCondition::Destroyed,
            "{cell} mm"
        );
        let seen = |i, j| block.grid.seen(i, j);
        let card = block.modules[0].card(n, &rules, seen).unwrap();
        assert_eq!(card.vital, ["cylinder block"]);
        assert!(
            card.meaning.starts_with("Cylinder block hit. "),
            "{}",
            card.meaning
        );
        let said = summary([&s], &[]).unwrap();
        assert!(
            said.contains("engine disabled (cylinder block hit)"),
            "{said}"
        );
        // Along the top of the engine bay, over the block: more of the engine lost, and it runs.
        let over = shot("ap", cell, V2::new(3450.0, 1160.0), V2::new(760.0, 0.0));
        let s = over.tank_state(0);
        let (n, more) = module(&s, ModuleKind::Engine);
        assert!(
            more > lost,
            "{cell} mm: {more} over the block, {lost} through it"
        );
        assert!(vitals(&s, n).is_empty(), "{cell} mm: {:?}", s.vitals);
        assert!(!s.engine_disabled(), "{cell} mm: {s:?}");
        eprintln!("{cell} mm: engine {lost:.3} through the block, {more:.3} over it");
    }
}

#[test]
fn a_round_through_the_breech_block_disables_the_gun() {
    for cell in sizes() {
        // Level into the back of the breech, from behind it in the turret. (Slowly: at 760 m/s the
        // recalibrated shot tears up as much of the breech as the rod in front of it does.)
        let block = shot("ap", cell, V2::new(2300.0, 2060.0), V2::new(-600.0, 0.0));
        let s = block.tank_state(0);
        let (n, lost) = module(&s, ModuleKind::Breech);
        assert_eq!(vitals(&s, n), ["breech block"], "{cell} mm");
        assert!(s.gun_disabled() && !s.barrel_cut, "{cell} mm: {s:?}");
        // A rod down through its front half, through the roof: more of the breech lost, and the
        // gun still fires.
        let front = shot(
            "apfsds_120",
            cell,
            V2::new(1745.0, 2700.0),
            V2::new(0.0, -1650.0),
        );
        let s = front.tank_state(0);
        let (n, more) = module(&s, ModuleKind::Breech);
        assert!(
            more > lost,
            "{cell} mm: {more} in front, {lost} through the block"
        );
        assert!(vitals(&s, n).is_empty(), "{cell} mm: {:?}", s.vitals);
        assert!(!s.gun_disabled(), "{cell} mm: {s:?}");
        eprintln!("{cell} mm: breech {lost:.3} through the block, {more:.3} in front of it");
    }
}

/// The stock tanks' vital parts are laid out by the one rule an editor uses for a new module.
#[test]
fn the_stock_vital_parts_follow_the_rule() {
    let data = GameData::embedded();
    let hartmann = data.tank("hartmann").unwrap();
    for m in &hartmann.section(Facing::Front).modules {
        let rule = default_critical(m.kind, &m.shape, m.barrel.as_ref());
        assert_eq!(m.critical, rule, "{:?}", m.kind);
    }
}

#[test]
fn a_vital_part_outside_its_module_is_refused() {
    let data = GameData::embedded();
    let mut tank = data.tank("hartmann").unwrap().clone();
    let engine = (tank.front.modules.iter_mut())
        .find(|m| m.kind == ModuleKind::Engine)
        .unwrap();
    let mut away = engine.clone();
    away.shift(V2::new(2000.0, 0.0));
    engine.critical = away.critical;
    let err = tank.validate(&data).unwrap_err();
    assert!(err.contains("crankcase"), "{err}");
}

/// The gun and engine bars count how near a vital part is to going; a rack whose rounds are gone
/// wins an ammo hunt.
#[test]
fn objectives_see_vital_parts_coming() {
    let data = GameData::embedded();
    let rules = Levels::embedded(&data).rules;
    let modules = &data.modules;
    let one = |kind, lost: f64, vital_lost: f64| ModuleState {
        kind,
        index: 0,
        lost,
        condition: modules.condition(lost),
        vital: vital_lost >= modules.vital,
        vital_lost,
    };
    let state = |m: ModuleState| TankState {
        modules: vec![m],
        barrel_cut: false,
        vitals: match m.vital {
            true => vec![VitalHit {
                module: 0,
                name: "rounds".into(),
            }],
            false => Vec::new(),
        },
    };
    let progress = |t: &TankState| Progress::new(&rules, modules, t, false, std::iter::empty());
    // Little of the engine, but most of the way to its crankcase going.
    let near = progress(&state(one(ModuleKind::Engine, 0.02, 0.2)));
    assert!((near.engine - 0.2 / modules.vital).abs() < 1e-9, "{near:?}");
    assert!(!near.engine_out);
    let out = progress(&state(one(ModuleKind::Engine, 0.02, 0.3)));
    assert!(out.engine_out && out.engine == 1.0, "{out:?}");
    // A rack with a tenth lost, but its rounds gone.
    let rack = progress(&state(one(ModuleKind::AmmoRack, 0.1, 0.3)));
    assert!(rack.won(Objective::AmmoHunt, &rules), "{rack:?}");
    let rack = progress(&state(one(ModuleKind::AmmoRack, 0.1, 0.2)));
    assert!(!rack.won(Objective::AmmoHunt, &rules), "{rack:?}");
}
