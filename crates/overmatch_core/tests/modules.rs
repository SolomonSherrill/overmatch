//! Modules: what condition they are in, what that disables, and fires and explosions in them.

use overmatch_core::data::GameData;
use overmatch_core::geom::{Shape, V2};
use overmatch_core::modules::{ModuleCondition, TankState};
use overmatch_core::tank::{
    Barrel, Facing, Lie, Load, Module, ModuleKind, RoundKind, Section, Stowage, TankDef, TankSpec,
};
use overmatch_core::{AIR, RangeSetup, Resolution, Sim, SimParams};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}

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
        rack: None,
        loaded: None,
        round: None,
        parts: Vec::new(),
        casing: None,
        critical: Vec::new(),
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
        nation: "Fictional".into(),
        description: "For tests.".into(),
        interior_paint: None,
        running_gear: None,
        side: front.clone(),
        front,
        outlines: None,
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
    for cell in cells() {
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
    for cell in cells() {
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
    for cell in cells() {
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
    assert!(guns >= cells().len() * 9, "{guns}");
}

/// Every rack holds rounds: brass cases of propellant shut in all round, by their walls and by the
/// shot in their mouth, so nothing reaches the powder without breaking one of them first; filler in
/// the shots that have it; water between them in a wet rack, air in a dry one. Every loaded gun has
/// a round in its chamber.
#[test]
fn every_ammo_rack_holds_rounds_in_their_cases() {
    let data = GameData::embedded();
    let id = |m: &str| data.material_id(m).unwrap();
    let round = [
        "brass",
        "propellant",
        "explosive",
        "ap_steel",
        "mild_steel",
        "copper",
        "aluminium",
        "tungsten_alloy",
    ]
    .map(id);
    let kinds = &data.modules.rounds.kinds;
    let has_filler = |k: &RoundKind| kinds.iter().any(|d| d.kind == *k && d.filler.is_some());
    for cell in cells() {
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
                let section = tank.section(facing);
                let g = &sim.grid;
                let stowed =
                    overmatch_core::tank::owner::of_tank(0, overmatch_core::tank::owner::STOWED);
                // Every powder cell of `owner` is shut in by its own round (case or shot) all round,
                // or by what `walls` takes.
                let shut_in = |owner: u16, walls: &dyn Fn(usize) -> bool, at: &str| {
                    let up = g.stride();
                    let powder = g
                        .solid_cells()
                        .filter(|&k| g.owner[k] == owner && g.mat[k] == id("propellant"));
                    for k in powder {
                        for q in [
                            k - 1,
                            k + 1,
                            k - up,
                            k + up,
                            k - up - 1,
                            k - up + 1,
                            k + up - 1,
                            k + up + 1,
                        ] {
                            let own = g.owner[q] == owner && round.contains(&g.mat[q]);
                            let ok = (own || walls(q)) && g.mat[q] != id("explosive");
                            assert!(
                                ok,
                                "{at}: powder at {:?} is open to {}",
                                g.ij(k),
                                data.mat(g.mat[q]).id
                            );
                        }
                    }
                };
                for m in &sim.modules[0].modules {
                    let def = &section.modules[m.index];
                    let mine: Vec<usize> =
                        g.solid_cells().filter(|&k| g.owner[k] == m.owner).collect();
                    let count = |mat: &str| mine.iter().filter(|&&k| g.mat[k] == id(mat)).count();
                    let at = format!(
                        "{} {facing:?} {:?} {} at {cell} mm",
                        tank.id, m.kind, m.index
                    );
                    let rack = def.rack.clone().unwrap_or_default();
                    match m.kind {
                        ModuleKind::AmmoRack => {
                            assert!(
                                mine.iter().all(|&k| round.contains(&g.mat[k])),
                                "{at}: not a round"
                            );
                            let powder = count("propellant") as f64 / mine.len() as f64;
                            // (Shot stowed apart from its charges has no powder and no case; a
                            // round cut across through its case shows no filler, nor a charge.)
                            let shot = rack.load == Load::Shot;
                            assert!(shot || powder > 0.2, "{at}: {powder} propellant");
                            let filled = rack.holds.iter().any(has_filler)
                                && rack.lie != Lie::Across
                                && rack.load != Load::Charge;
                            assert_eq!(count("explosive") > 0, filled, "{at}: filler");
                            assert_eq!(count("brass") > 0, rack.cased && !shot, "{at}: cases");
                            if rack.cased && !shot {
                                shut_in(m.owner, &|_| false, &at);
                            }
                            let (lo, hi) = def.shape.bbox();
                            let (lo, hi) =
                                (lo + V2::new(3000.0, 100.0), hi + V2::new(3000.0, 100.0));
                            let inside = |k: usize| {
                                let p = g.center_of(k);
                                p.x > lo.x && p.x < hi.x && p.y > lo.y && p.y < hi.y
                            };
                            let water = g
                                .solid_cells()
                                .filter(|&k| inside(k) && g.mat[k] == id("water"));
                            let water: Vec<usize> = water.collect();
                            assert_eq!(
                                !water.is_empty(),
                                rack.stowage == Stowage::Wet,
                                "{at}: water"
                            );
                            // (The tank's, so that it is solid, but not the rack's.)
                            assert!(
                                water.iter().all(|&k| g.owner[k] == stowed),
                                "{at}: water's owner"
                            );
                        }
                        ModuleKind::Breech if def.loaded.is_some() => {
                            // The round is in the bore, the tank's but not the breech's.
                            assert!(
                                mine.iter().all(|&k| !round[..3].contains(&g.mat[k])),
                                "{at}: round in the breech"
                            );
                            let chamber = |mat: &str| {
                                g.solid_cells()
                                    .filter(|&k| g.owner[k] == stowed && g.mat[k] == id(mat))
                                    .count()
                            };
                            assert!(
                                chamber("propellant") > 0 && chamber("brass") > 0,
                                "{at}: nothing in the chamber"
                            );
                            // (Its case may lie on the barrel's wall: that shuts it in as well.)
                            let gun = |q: usize| {
                                let o = g.owner[q];
                                g.mat[q] != AIR
                                    && (m.has(o)
                                        || sim.modules[0]
                                            .modules
                                            .iter()
                                            .any(|b| b.index == m.index && b.has(o)))
                            };
                            shut_in(stowed, &gun, &at);
                        }
                        ModuleKind::FuelTank => {
                            // (Fuel, and the wall round it if it has one.)
                            let wall = def.casing.as_ref().map_or(0, |c| count(&c.material));
                            let fuel = count("fuel") + count("petrol");
                            assert!(fuel > 0, "{at}: no fuel");
                            assert_eq!(fuel + wall, mine.len(), "{at}")
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    assert_eq!(AIR, 0);
}

/// A rack as letters, to look at.
#[test]
#[ignore = "prints a rack"]
fn show_a_rack() {
    let data = GameData::embedded();
    let tank = std::env::var("TANK").unwrap_or("hartmann".into());
    let cell: f32 = std::env::var("CELL").map_or(4.0, |c| c.parse().unwrap());
    let facing = if std::env::var("SIDE").is_ok() {
        Facing::Side
    } else {
        Facing::Front
    };
    let n: usize = std::env::var("N").map_or(0, |c| c.parse().unwrap());
    let spec = TankSpec {
        tank: tank.clone(),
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
    let section = data.tank(&tank).unwrap().section(facing);
    let kind = if std::env::var("BREECH").is_ok() {
        ModuleKind::Breech
    } else {
        ModuleKind::AmmoRack
    };
    let def = section
        .modules
        .iter()
        .filter(|m| m.kind == kind)
        .nth(n)
        .unwrap();
    let (lo, hi) = def.shape.bbox();
    let (lo, hi) = if kind == ModuleKind::Breech {
        let b = def.barrel.as_ref().unwrap();
        let m = b.muzzle();
        (
            V2::new(m.x.min(b.at.x), b.at.y - 80.0),
            V2::new(m.x.max(b.at.x).min(b.at.x + 100.0), b.at.y + 80.0),
        )
    } else {
        (lo, hi)
    };
    let g = &sim.grid;
    let (lo, hi) = (
        lo + V2::new(3000.0 - 20.0, 80.0),
        hi + V2::new(3000.0 + 20.0, 120.0),
    );
    let (i0, j0) = g.cell_at(lo.x, lo.y).unwrap();
    let (i1, j1) = g.cell_at(hi.x, hi.y).unwrap();
    for j in (j0..j1).rev() {
        let row: String = (i0..i1.min(i0 + 400))
            .map(|i| match g.mat[g.idx(i, j)] {
                AIR => ".",
                m => data.mat(m).id.as_str(),
            })
            .map(|id| match id {
                "." => '.',
                "brass" => 'b',
                "propellant" => 'p',
                "explosive" => 'X',
                "ap_steel" => 'S',
                "mild_steel" => 's',
                "water" => '~',
                _ => '#',
            })
            .collect();
        println!("{row}");
    }
}

/// Every stowed round the drawing is told of is where its shot's cells are and is what its rack
/// holds: at the middle of its shot, an AP or APHE round is its body, an HE or HEAT round its
/// filler, an APFSDS round its dart; rounds lying across the cut are rings of case.
#[test]
fn stowed_rounds_say_what_they_are() {
    let data = GameData::embedded();
    let id = |m: &str| data.material_id(m).unwrap();
    let mut seen = Vec::new();
    for cell_mm in cells() {
        for t in &data.tanks {
            for facing in [Facing::Front, Facing::Side] {
                let section = t.section(facing);
                let (g, at) = section.on_grid(&data, cell_mm, t.calibre()).unwrap();
                let calibre = t.calibre().unwrap_or(data.modules.rounds.calibre_mm);
                let (shots, rings) = overmatch_core::modules::stowed(&data, section, at, calibre);
                let name = format!("{} {facing:?} {cell_mm} mm", t.id);
                for s in &shots {
                    let m = &section.modules[s.module];
                    let rack = m.rack.clone().unwrap_or_default();
                    let held = rack.holds.contains(&s.kind) || m.loaded == Some(s.kind);
                    assert!(held, "{name}: {:?} in module {}", s.kind, s.module);
                    // (Every round of the stock tanks is a named real round of its kind and of
                    // the tank's nation.)
                    let named = (s.round.as_ref())
                        .and_then(|r| data.modules.rounds.named.iter().find(|n| &n.id == r));
                    let named = named.unwrap_or_else(|| panic!("{name}: {:?} unnamed", s.kind));
                    assert_eq!((named.kind, &named.nation), (s.kind, &t.nation), "{name}");
                    let mid = (s.shot[0] + s.shot[2]) * 0.5;
                    let (i, j) = g.cell_at(mid.x, mid.y).unwrap();
                    let want = match s.kind {
                        RoundKind::Ap | RoundKind::Aphe => "ap_steel",
                        RoundKind::He | RoundKind::Heat => "explosive",
                        RoundKind::Apfsds => "tungsten_alloy",
                    };
                    assert_eq!(
                        g.mat[g.idx(i, j)],
                        id(want),
                        "{name}: {:?} at {mid:?}",
                        s.kind
                    );
                    // (A HEAT round's nose is hollow.)
                    if s.kind == RoundKind::Heat {
                        let nose = (s.shot[0] + s.shot[3]) * 0.5;
                        let end = (s.shot[1] + s.shot[2]) * 0.5;
                        let p = nose + (end - nose) * 0.125;
                        let (i, j) = g.cell_at(p.x, p.y).unwrap();
                        assert_eq!(g.mat[g.idx(i, j)], AIR, "{name}: HEAT nose at {p:?}");
                    }
                    seen.push(s.kind);
                }
                for (n, o, _) in &rings {
                    let lie = section.modules[*n].rack.as_ref().map(|r| r.lie);
                    assert_eq!(lie, Some(Lie::Across), "{name}: rings at {o:?}");
                }
            }
        }
    }
    for k in RoundKind::ALL {
        assert!(seen.contains(&k), "no {k:?} stowed in any tank");
    }
}

/// Every tank says whose it is, and names the real round of every kind it stows and of the one in
/// its gun.
#[test]
fn every_tank_says_whose_it_is_and_names_its_rounds() {
    let data = GameData::embedded();
    let nations = ["France", "Germany", "USSR", "USA", "Fictional"];
    for t in &data.tanks {
        assert!(
            nations.contains(&t.nation.as_str()),
            "{}: {}",
            t.id,
            t.nation
        );
        for m in t.front.modules.iter().chain(&t.side.modules) {
            if let Some(r) = &m.rack {
                assert_eq!(r.rounds.len(), r.holds.len(), "{} {:?}", t.id, m.kind);
            }
            assert_eq!(m.round.is_some(), m.loaded.is_some(), "{} breech", t.id);
        }
    }
    // (A named round with a shell is of that shell's calibre.)
    for n in &data.modules.rounds.named {
        if let Some(s) = &n.shell {
            let s = data.shells.iter().find(|d| &d.id == s).unwrap();
            assert!(
                (s.gun_mm.unwrap_or(s.caliber_mm) - n.caliber_mm).abs() < 1.0,
                "{}",
                n.id
            );
        }
    }
}

/// Every round, named or fired, says when it entered service (for its era's colour code): a year
/// from the first tanks on, and a named round that is also a shell the same year as that shell.
#[test]
fn every_round_says_when_it_entered_service() {
    let data = GameData::embedded();
    let years = 1916..=2026;
    for s in &data.shells {
        assert!(years.contains(&s.year), "{}: {}", s.id, s.year);
    }
    for n in &data.modules.rounds.named {
        assert!(years.contains(&n.year), "{}: {}", n.id, n.year);
        if let Some(s) = &n.shell {
            assert_eq!(n.year, data.shell(s).unwrap().year, "{}", n.id);
        }
    }
}

/// Road wheels with rubber tyres show the rubber where the cut across meets them, and only those.
#[test]
fn tyred_road_wheels_show_their_rubber() {
    let data = GameData::embedded();
    let rubber = data.material_id("rubber").unwrap();
    let mut seen = 0;
    for t in &data.tanks {
        let Some(gear) = &t.running_gear else {
            continue;
        };
        let (g, at) = t.side.on_grid(&data, 4.0, t.calibre()).unwrap();
        for m in (t.side.modules.iter()).filter(|m| m.kind == ModuleKind::RoadWheel) {
            let tyres: Vec<_> = m.parts.iter().filter(|p| p.material == "rubber").collect();
            assert_eq!(!tyres.is_empty(), gear.tyre.is_some(), "{}", t.id);
            for p in tyres {
                let (lo, hi) = p.shape.bbox();
                // (On the first disc: between the discs is air.)
                let mid = V2::new(lo.x + 0.5 * gear.disc_mm, 0.5 * (lo.y + hi.y)) + at;
                let (i, j) = g.cell_at(mid.x, mid.y).unwrap();
                assert_eq!(g.mat[g.idx(i, j)], rubber, "{} at {mid:?}", t.id);
                seen += 1;
            }
        }
    }
    assert!(seen > 0);
}

/// Every round is painted in its nation's colour code of its era (decisions 18, 19 and 29), from a
/// code with a source: every shell the player fires has a nation and its paint from a code, every
/// racked round a code; shot with a burster is painted like plain shot of its code, told apart by its
/// markings. Printed for the report.
#[test]
fn every_round_is_painted_in_its_colour_code() {
    use overmatch_core::modules::{PaintClass, hex_colour};
    let data = GameData::embedded();
    let r = &data.modules.rounds;
    let hex = |(a, b, c): (f32, f32, f32)| {
        format!(
            "#{:02X}{:02X}{:02X}",
            (a * 255.0).round() as u8,
            (b * 255.0).round() as u8,
            (c * 255.0).round() as u8
        )
    };
    for s in &data.shells {
        assert!(!s.nation.is_empty(), "{}: no nation", s.id);
        let class = PaintClass::of_shell(s, r);
        let want = r.paint(&s.nation, s.year, class, s.length_mm).unwrap();
        assert_eq!(s.paint, want, "{}", s.id);
        let colours: Vec<String> = s.paint.iter().map(|p| hex(p.colour)).collect();
        println!(
            "{:12} {:8} {} {:?}: {}",
            s.id,
            s.nation,
            s.year,
            class,
            colours.join(" ")
        );
    }
    for n in &r.named {
        let p = r
            .named_paint(&n.id, 100.0)
            .unwrap_or_else(|| panic!("{}: no code", n.id));
        let colours: Vec<String> = p.iter().map(|b| hex(b.colour)).collect();
        println!(
            "{:12} {:8} {} {:?}: {}",
            n.id,
            n.nation,
            n.year,
            n.kind,
            colours.join(" ")
        );
    }
    for c in &r.codes {
        assert!(c.source.contains("http"), "{:?}: no source", c.nations);
    }
    let shell = |id: &str| data.shell(id).unwrap();
    let (ap, aphe) = (shell("ap"), shell("aphe"));
    assert_eq!(PaintClass::of_shell(aphe, r), PaintClass::Aphe);
    // (APHE black like AP, not olive: the same body, other markings.)
    assert_eq!(aphe.paint[0].colour, ap.paint[0].colour);
    assert_eq!(hex(aphe.paint[0].colour), "#1E1F22");
    assert_ne!(aphe.paint[1..], ap.paint[1..]);
    assert_eq!(PaintClass::of_shell(shell("hesh_105"), r), PaintClass::Hesh);
    assert_eq!(PaintClass::of_shell(shell("heat_105"), r), PaintClass::Heat);
    assert_eq!(PaintClass::of_shell(shell("apfsds_120"), r), PaintClass::Ap);
    // (Eras: US HE yellow before 1942 and olive drab after; HEAT olive drab in the war code and
    // black in the post-war one; Soviet rounds bare in the war, grey after it.)
    let body = |n: &str, y: u16, k: PaintClass| r.code(n, y, k).map(|p| p.body.clone());
    assert_eq!(
        body("USA", 1941, PaintClass::He).as_deref(),
        Some("#E0C040")
    );
    assert_eq!(
        body("USA", 1944, PaintClass::He).as_deref(),
        Some("#3E4434")
    );
    assert_eq!(
        body("USA", 1953, PaintClass::Heat).as_deref(),
        Some("#3E4434")
    );
    assert_eq!(
        body("USA", 1966, PaintClass::Heat).as_deref(),
        Some("#1E1F22")
    );
    assert_ne!(
        body("USSR", 1944, PaintClass::He),
        body("USSR", 1950, PaintClass::He)
    );
    assert!(hex_colour("#12345").is_err() && hex_colour("#GG0000").is_err());
}
