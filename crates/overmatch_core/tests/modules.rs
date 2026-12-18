//! Modules: what condition they are in, what that disables, and fires and explosions in them.

use overmatch_core::data::GameData;
use overmatch_core::geom::{Shape, V2};
use overmatch_core::modules::{ModuleCondition, TankState};
use overmatch_core::tank::{Barrel, Facing, Module, ModuleKind, Section, TankDef, TankSpec};
use overmatch_core::{AIR, RangeSetup, Resolution, Sim, SimParams};

const CELLS: [f32; 2] = [2.0, 4.0];

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Shape {
    Shape::Polygon {
        points: vec![
            V2::new(x0, y0),
            V2::new(x1, y0),
            V2::new(x1, y1),
            V2::new(x0, y1),
        ],
    }
}

fn module(kind: ModuleKind, material: &str, shape: Shape) -> Module {
    Module {
        kind,
        material: material.into(),
        shape,
        barrel: None,
    }
}

/// A test-only tank of nothing but modules: one of each, with a barrel that sticks out to the left
/// of the breech.
fn bench_tank() -> TankDef {
    use ModuleKind::{Breech, Engine, Transmission, TurretRing};
    let modules = vec![
        module(Engine, "engine_metal", rect(1600.0, 100.0, 1800.0, 300.0)),
        module(
            Transmission,
            "engine_metal",
            rect(1300.0, 100.0, 1500.0, 300.0),
        ),
        module(TurretRing, "rha", rect(1000.0, 100.0, 1200.0, 200.0)),
        Module {
            barrel: Some(Barrel {
                at: V2::new(1000.0, 580.0),
                length: 800.0,
                bore: 40.0,
                outer: 88.0,
                elevation_deg: 0.0,
            }),
            ..module(Breech, "rha", rect(1000.0, 480.0, 1200.0, 680.0))
        },
    ];
    let front = Section {
        modules,
        ..Section::default()
    };
    TankDef {
        id: "bench".into(),
        name: "Bench".into(),
        short: "B".into(),
        description: "For tests.".into(),
        side: front.clone(),
        front,
    }
}

fn with_tank(tank: TankDef, cell_mm: f32) -> Sim {
    with_tank_facing(tank, cell_mm, Facing::Front)
}

fn with_tank_facing(tank: TankDef, cell_mm: f32, facing: Facing) -> Sim {
    let mut data = GameData::embedded();
    data.tanks.retain(|t| t.id != tank.id);
    let (lo, _) = tank.section(facing).bounds().unwrap();
    let spec = TankSpec {
        tank: tank.id.clone(),
        facing,
        at: V2::new(400.0 - lo.x, 100.0),
        crew: Vec::new(),
    };
    data.tanks.push(tank);
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        dummies: Vec::new(),
        tanks: vec![spec],
    };
    Sim::new(&data, SimParams::test_range(), &setup, 1)
}

/// Take away everything in a box given in the tank's own mm.
fn cut(sim: &mut Sim, x0: f64, y0: f64, x1: f64, y1: f64) {
    let at = sim.tanks[0].at;
    let cells: Vec<usize> = sim.grid.solid_cells().collect();
    for k in cells {
        let p = sim.grid.center_of(k) - at;
        if p.x > x0 && p.x < x1 && p.y > y0 && p.y < y1 {
            let (i, j) = sim.grid.ij(k);
            sim.grid.clear_cell(i, j);
        }
    }
}

fn condition(s: &TankState, kind: ModuleKind) -> (ModuleCondition, f64) {
    let m = s.modules.iter().find(|m| m.kind == kind).unwrap();
    (m.condition, m.lost)
}

#[test]
fn a_module_is_as_damaged_as_its_cells() {
    use ModuleCondition::*;
    for cell in CELLS {
        for (share, want) in [
            (0.0, Intact),
            (0.02, Intact),
            (0.1, Damaged),
            (0.45, Damaged),
            (0.55, Destroyed),
            (1.0, Destroyed),
        ] {
            let mut sim = with_tank(bench_tank(), cell);
            // (A little over the edge: what lies on it belongs to it.)
            let top = if share == 1.0 { 500.0 } else { 200.0 * share };
            cut(&mut sim, 1550.0, 50.0, 1850.0, 100.0 + top);
            let (is, lost) = condition(&sim.tank_state(0), ModuleKind::Engine);
            assert_eq!(is, want, "{cell} mm: {share} taken, {lost} lost");
            assert!(
                (lost - share).abs() < 0.025,
                "{cell} mm: {share} taken, {lost} lost"
            );
        }
        // Broken cells that are still there count as well.
        let mut sim = with_tank(bench_tank(), cell);
        let owner = sim.modules[0].modules[0].owner;
        let mine: Vec<usize> = sim.grid.solid_cells().collect();
        for k in mine {
            if sim.grid.owner[k] == owner {
                sim.grid.integ[k] = 0.1;
            }
        }
        assert_eq!(
            condition(&sim.tank_state(0), ModuleKind::Engine),
            (Destroyed, 1.0)
        );
    }
}

/// The thresholds themselves, as the data have them.
#[test]
fn conditions_begin_at_their_thresholds() {
    use ModuleCondition::*;
    let rules = GameData::embedded().modules;
    let just_below = |x: f64| x - 1e-9;
    assert_eq!(rules.condition(0.0), Intact);
    assert_eq!(rules.condition(just_below(rules.damaged)), Intact);
    assert_eq!(rules.condition(rules.damaged), Damaged);
    assert_eq!(rules.condition(just_below(rules.destroyed)), Damaged);
    assert_eq!(rules.condition(rules.destroyed), Destroyed);
    assert_eq!((rules.damaged, rules.destroyed), (0.05, 0.5));
}

#[test]
fn an_engine_or_a_transmission_gone_disables_the_engine() {
    let fresh = with_tank(bench_tank(), 4.0);
    let s = fresh.tank_state(0);
    assert!(!s.engine_disabled() && !s.gun_disabled(), "{s:?}");
    for (what, x0, x1) in [("engine", 1590.0, 1810.0), ("transmission", 1290.0, 1510.0)] {
        let mut sim = fresh.clone();
        cut(&mut sim, x0, 90.0, x1, 160.0);
        assert!(!sim.tank_state(0).engine_disabled(), "{what} only damaged");
        cut(&mut sim, x0, 90.0, x1, 240.0);
        let s = sim.tank_state(0);
        assert!(s.engine_disabled() && !s.gun_disabled(), "{what}: {s:?}");
    }
}

#[test]
fn a_breech_or_a_turret_ring_gone_disables_the_gun() {
    let fresh = with_tank(bench_tank(), 4.0);
    for (what, x0, y0, x1, y1) in [
        ("turret ring", 990.0, 90.0, 1140.0, 210.0),
        // (The back of it: the barrel stays on.)
        ("breech", 1060.0, 470.0, 1210.0, 690.0),
    ] {
        let mut sim = fresh.clone();
        cut(&mut sim, x0, y0, x1, y1);
        let s = sim.tank_state(0);
        assert!(s.gun_disabled() && !s.engine_disabled(), "{what}: {s:?}");
        assert!(!s.barrel_cut, "{what}");
    }
}

#[test]
fn a_barrel_cut_through_disables_the_gun() {
    for cell in CELLS {
        let fresh = with_tank(bench_tank(), cell);
        // One wall gone: it still holds together along the other.
        let mut sim = fresh.clone();
        cut(&mut sim, 500.0, 590.0, 600.0, 640.0);
        assert!(!sim.tank_state(0).gun_disabled(), "{cell} mm");
        // Both gone, in the same place or in different ones that are joined by nothing.
        cut(&mut sim, 700.0, 520.0, 760.0, 570.0);
        let s = sim.tank_state(0);
        assert!(s.barrel_cut && s.gun_disabled(), "{cell} mm: {s:?}");
        // A hole is not a cut.
        let mut sim = fresh.clone();
        cut(&mut sim, 500.0, 540.0, 600.0, 550.0);
        cut(&mut sim, 500.0, 590.0, 600.0, 640.0);
        assert!(!sim.tank_state(0).barrel_cut, "{cell} mm");
        // Come off and fallen away.
        let mut sim = fresh.clone();
        cut(&mut sim, 100.0, 500.0, 990.0, 700.0);
        assert!(sim.tank_state(0).gun_disabled(), "{cell} mm");
    }
}

/// The same on every tank that has a barrel, however it points: whole as it is placed, and cut
/// once a slice is out of it ahead of the mantlet.
#[test]
fn the_barrel_of_every_tank_can_be_cut() {
    let data = GameData::embedded();
    let mut guns = 0;
    for cell in CELLS {
        for tank in &data.tanks {
            for facing in [Facing::Front, Facing::Side] {
                let section = tank.section(facing).clone();
                let guns_here = section.modules.iter().filter_map(|m| m.barrel.clone());
                for b in guns_here {
                    guns += 1;
                    let what = format!("{} {facing:?} at {cell} mm", tank.id);
                    let mut sim = with_tank_facing(tank.clone(), cell, facing);
                    let s = sim.tank_state(0);
                    assert!(!s.barrel_cut && !s.gun_disabled(), "{what}: {s:?}");
                    let (fine, lost) = condition(&s, ModuleKind::Barrel);
                    assert_eq!((fine, lost), (ModuleCondition::Intact, 0.0), "{what}");
                    let mid = b.muzzle() - b.dir() * (0.2 * b.length);
                    let r = b.outer;
                    cut(&mut sim, mid.x - 30.0, mid.y - r, mid.x + 30.0, mid.y + r);
                    let s = sim.tank_state(0);
                    assert!(s.barrel_cut && s.gun_disabled(), "{what}: {s:?}");
                    assert_eq!(condition(&s, ModuleKind::Breech).0, ModuleCondition::Intact);
                }
            }
        }
    }
    assert!(guns >= CELLS.len() * 9, "{guns}");
}

#[test]
fn every_ammo_rack_holds_propellant_and_filler() {
    let data = GameData::embedded();
    let id = |m: &str| data.material_id(m).unwrap();
    for cell in CELLS {
        for tank in &data.tanks {
            for facing in [Facing::Front, Facing::Side] {
                let spec = TankSpec {
                    tank: tank.id.clone(),
                    facing,
                    at: V2::new(3000.0, 100.0),
                    crew: Vec::new(),
                };
                let setup = RangeSetup {
                    terrain: Vec::new(),
                    resolution: Resolution { cell_mm: cell },
                    plates: Vec::new(),
                    dummies: Vec::new(),
                    tanks: vec![spec],
                };
                let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
                for m in &sim.modules[0].modules {
                    let share = |mat: &str| {
                        let cells = sim.grid.solid_cells();
                        let mine: Vec<usize> =
                            cells.filter(|&k| sim.grid.owner[k] == m.owner).collect();
                        let of = mine.iter().filter(|&&k| sim.grid.mat[k] == id(mat)).count();
                        of as f64 / mine.len() as f64
                    };
                    let at = format!("{} {facing:?} {:?} at {cell} mm", tank.id, m.kind);
                    match m.kind {
                        ModuleKind::AmmoRack => {
                            let (filler, powder) = (share("explosive"), share("propellant"));
                            assert!(filler > 0.02 && filler < 0.3, "{at}: {filler} filler");
                            assert!((filler + powder - 1.0).abs() < 1e-9, "{at}");
                        }
                        ModuleKind::FuelTank => assert_eq!(share("fuel"), 1.0, "{at}"),
                        _ => {}
                    }
                }
            }
        }
    }
    assert_eq!(AIR, 0);
}
