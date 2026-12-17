//! The tank format, and the tanks that come with the game.

use overmatch_core::geom::Shape;
use overmatch_core::outcome::InteractionKind;
use overmatch_core::sim::SimPhase;
use overmatch_core::tank::{Fill, Outline, TankDef, owner};
use overmatch_core::{
    AIR, Facing, FireCommand, GameData, RangeSetup, Resolution, SavedSetup, Session, Sim,
    SimParams, TankSpec, V2,
};

const FACINGS: [Facing; 2] = [Facing::Front, Facing::Side];

fn on_range(data: &GameData, tank: &str, facing: Facing, cell_mm: f32) -> RangeSetup {
    let at = V2::new(1500.0, 0.0);
    let section = data.tank(tank).unwrap().section(facing);
    let dummies = section.dummies(facing, at);
    RangeSetup {
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        tanks: vec![TankSpec {
            tank: tank.into(),
            facing,
            at,
            crew: (0..dummies.len()).collect(),
        }],
        dummies,
    }
}

fn shot(at: V2) -> FireCommand {
    FireCommand {
        shell: "ap".into(),
        pos_mm: V2::new(1200.0, at.y),
        vel: V2::new(760.0, 0.0),
        yaw_deg: 0.0,
    }
}

/// Written out and read again, a tank is the same.
#[test]
fn tanks_survive_a_round_trip() {
    let data = GameData::embedded();
    assert_eq!(data.tanks.len(), 5);
    for t in &data.tanks {
        let pretty = ron::ser::PrettyConfig::default();
        let text = ron::ser::to_string_pretty(t, pretty).unwrap();
        assert_eq!(&TankDef::from_ron(&text).unwrap(), t, "{}", t.id);
        assert!(text.contains("armor"), "{text}");
    }
}

/// Every file says what its numbers are worth before anything else, and so does the game.
#[test]
fn tank_files_say_they_are_approximate() {
    for (file, text) in overmatch_core::data::EMBEDDED_TANKS {
        let first = text.lines().next().unwrap().to_lowercase();
        let says = first.starts_with("//") && first.contains("approximate");
        assert!(says && first.contains("inspired by"), "{file}: {first}");
    }
    for t in &GameData::embedded().tanks {
        let says = "Armor values are approximate and simplified for the game.";
        assert!(t.description.ends_with(says), "{}", t.description);
    }
}

/// Face-hardened armor is hard on the outside, whichever way it faces, and soft at the back.
#[test]
fn graded_armor_has_its_hard_face_outside() {
    let mut data = GameData::embedded();
    let fha = data.material_id("face_hardened").unwrap();
    let layers = data.grades(fha);
    assert!(layers.len() > 2 && layers.last().unwrap().0 > 0.999);
    for c in [2.0, 4.0, 8.0] {
        let solid = || Fill::Solid("face_hardened".into());
        let t = data.tanks.iter_mut().find(|t| t.id == "kupol").unwrap();
        t.front.armor.iter_mut().for_each(|p| p.fill = solid());
        let mut setup = on_range(&data, "kupol", Facing::Front, c);
        setup.plates.push(overmatch_core::PlateSpec {
            material: "face_hardened".into(),
            thickness_mm: 80.0,
            height_mm: 400.0,
            angle_deg: 40.0,
            center: V2::new(800.0, 1200.0),
        });
        let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let hard = |p: V2| {
            let (i, j) = sim.grid.cell_at(p.x, p.y).unwrap();
            let m = sim.grid.mat[sim.grid.idx(i, j)];
            (m != AIR).then(|| data.mat(m).hardness_bhn)
        };
        // A thin plate keeps its hardest layer, though it is thinner than one cell there.
        for deg in [0.0, 25.0, 40.0] {
            let mut thin = setup.clone();
            thin.plates[0].thickness_mm = 30.0;
            thin.plates[0].angle_deg = deg;
            let sim = Sim::new(&data, SimParams::test_range(), &thin, 1);
            let (plate, along) = (&thin.plates[0], thin.plates[0].front_normal().perp());
            for y in (-10..=10).map(|y| y as f64 * 7.0) {
                let mut at = plate.center + along * y + plate.front_normal() * 30.0;
                let first = loop {
                    let (i, j) = sim.grid.cell_at(at.x, at.y).unwrap();
                    let k = sim.grid.idx(i, j);
                    if sim.grid.mat[k] != AIR && sim.grid.cover[k] > 0.1 {
                        break data.mat(sim.grid.mat[k]).hardness_bhn;
                    }
                    at = at - plate.front_normal();
                };
                assert_eq!(
                    first,
                    data.mat(layers[0].1).hardness_bhn,
                    "{c} mm, {deg} deg, {y}"
                );
            }
        }
        // In from the outside at the middle of every piece (where nothing else lies over it).
        let plate = &setup.plates[0];
        let half = 0.5 * plate.thickness_mm;
        let normal = plate.front_normal();
        let mut ways = vec![(plate.center + normal * half, -normal, plate.thickness_mm)];
        for p in &data.tank("kupol").unwrap().front.armor {
            if let (Some(n), Some(mm)) = (p.normal(), p.outline.mm())
                && mm > 6.0 * c as f64
                && ["Glacis", "Nose, lower", "Dome, front"].contains(&&*p.name)
            {
                let mid = p.middle() + setup.tanks[0].at;
                ways.push((mid + n * (0.5 * mm), -n, mm));
            }
        }
        assert!(ways.len() >= 3, "{}", ways.len());
        for (at, into, mm) in ways {
            let c = c as f64;
            let n = ((mm - 2.0 * c) / c) as usize;
            let depths = (0..=n).map(|k| at + into * (c + k as f64 * c));
            let met: Vec<f32> = depths.filter_map(hard).collect();
            assert!(met.windows(2).all(|w| w[0] >= w[1]), "{c} mm: {met:?}");
            let (face, back) = (met[0], met[met.len() - 1]);
            assert!(face > 400.0 && back < 300.0, "{c} mm: {met:?}");
        }
    }
}

#[test]
fn what_does_not_fit_the_data_is_an_error() {
    let data = GameData::embedded();
    let good = data.tanks[1].clone();
    assert_eq!(good.validate(&data), Ok(()));
    let mut t = good.clone();
    t.front.armor[0].fill = Fill::Solid("cheese".into());
    assert!(t.validate(&data).unwrap_err().contains("cheese"));
    let mut t = good.clone();
    t.side.armor[0].fill = Fill::Recipe("pie".into());
    assert!(t.validate(&data).unwrap_err().contains("pie"));
    let mut t = good.clone();
    t.front.modules[0].material = "gravy".into();
    assert!(t.validate(&data).unwrap_err().contains("gravy"));
    let mut t = good.clone();
    t.front.crew[0].role = "cook".into();
    assert!(t.validate(&data).unwrap_err().contains("cook"));
    let mut t = good.clone();
    t.front.armor[0].outline = Outline::Polygon(vec![V2::ZERO, V2::new(1.0, 1.0)]);
    assert!(t.validate(&data).is_err());
}

/// The same tank weighs the same at every cell size, within 1 %.
#[test]
fn a_tank_weighs_the_same_at_every_cell_size() {
    let data = GameData::embedded();
    for t in &data.tanks {
        for f in FACINGS {
            let s = t.section(f);
            let [fine, mid, coarse] = [2.0, 4.0, 8.0].map(|c| s.mass_kg(&data, c));
            for (c, kg) in [(4, mid), (8, coarse)] {
                let off = (kg / fine - 1.0).abs();
                assert!(
                    off < 0.01,
                    "{} {f:?}: {kg:.0} kg at {c} mm, {fine:.0} at 2 mm",
                    t.id
                );
            }
        }
    }
}

/// Nobody sits inside armor, a module or somebody else, and everyone is inside the tank.
#[test]
fn the_crew_has_room() {
    let data = GameData::embedded();
    let crew = &data.crew;
    for t in &data.tanks {
        for f in FACINGS {
            let s = t.section(f);
            let (lo, hi) = s.bounds().unwrap();
            assert!(!s.crew.is_empty(), "{} {f:?} has no crew", t.id);
            for (seat, d) in s.crew.iter().zip(s.dummies(f, V2::ZERO)) {
                let places = crew.posture(&d);
                let (a, b) = crew.bounds(&d, &places);
                let inside = a.x > lo.x && a.y > lo.y && b.x < hi.x && b.y < hi.y;
                assert!(inside, "{} {f:?}: the {} sticks out", t.id, seat.role);
            }
            // Who has no room is moved when the range is set up: nobody is.
            for (_, cell_mm) in Resolution::PRESETS {
                let place = |setup: &RangeSetup, k: usize| {
                    let sim = Sim::new(&data, SimParams::test_range(), setup, 1);
                    sim.crew.places(k)[0].pos
                };
                let setup = on_range(&data, &t.id, f, cell_mm);
                for (k, d) in setup.dummies.iter().enumerate() {
                    let alone = RangeSetup {
                        tanks: Vec::new(),
                        dummies: vec![d.clone()],
                        ..setup.clone()
                    };
                    let moved = (place(&setup, k) - place(&alone, 0)).len();
                    let who = format!("{} {f:?} at {cell_mm} mm: the {}", t.id, d.role);
                    assert!(moved < 0.01, "{who} has no room, moved {moved:.0} mm");
                }
            }
        }
    }
}

/// The saved tank setups have everyone where the tank has their seat.
#[test]
fn saved_crews_sit_in_their_seats() {
    let data = GameData::embedded();
    macro_rules! saved {
        ($($name:literal),*) => {
            [$(($name, include_str!(concat!("../examples/setups/", $name, ".ron")))),*]
        };
    }
    for (name, text) in saved![
        "busy",
        "mule_front",
        "mule_side",
        "mule_turret",
        "hartmann_front",
        "hartmann_side",
        "hartmann_turret",
        "zorin_front",
        "zorin_side",
        "zorin_turret",
        "kupol_front",
        "kupol_side",
        "kupol_turret",
        "warden_front",
        "warden_side",
        "warden_turret"
    ] {
        let s: SavedSetup = ron::from_str(text).unwrap();
        for t in &s.range.tanks {
            let seats = data.tank(&t.tank).unwrap().section(t.facing);
            let have: Vec<_> = t.crew.iter().map(|&k| s.range.dummies[k].clone()).collect();
            assert_eq!(have, seats.dummies(t.facing, t.at), "{name}");
        }
    }
}

/// Layers fill a piece from the outside in, in proportion, with the gaps left empty.
#[test]
fn recipes_fill_a_plate_layer_by_layer() {
    let data = GameData::embedded();
    let recipe = data.recipe("spaced").unwrap();
    let total = recipe.total_mm();
    let mut t = data.tanks[1].clone();
    let mut piece = t.front.armor[0].clone();
    // Upright, so that x is the depth; twice as thick as the recipe.
    piece.outline = Outline::Plate {
        from: V2::ZERO,
        to: V2::new(0.0, 500.0),
        mm: 2.0 * total,
    };
    piece.fill = Fill::Recipe("spaced".into());
    t.front.armor = vec![piece.clone()];
    t.front.modules.clear();
    let solids = t.front.solids(&data);
    let mut x = 0.0;
    let mut n = 0;
    for l in &recipe.layers {
        let (a, b) = (x, x + 2.0 * l.mm);
        x = b;
        let mid = V2::new(0.5 * (a + b), 250.0);
        let Some(m) = &l.material else {
            assert!(
                !solids.iter().any(|s| s.shape.contains(mid)),
                "the gap is filled"
            );
            continue;
        };
        assert_eq!(data.material_id(m), Some(solids[n].material));
        assert!((solids[n].shape.area() - 500.0 * (b - a)).abs() < 1e-6);
        assert!(solids[n].shape.contains(mid));
        n += 1;
    }
    assert_eq!(n, solids.len());
    // What a level shot goes through: the layers without the gap.
    let los = t
        .front
        .line_of_sight(&data, V2::new(-100.0, 250.0), V2::new(1.0, 0.0));
    let solid_mm: f64 = recipe
        .layers
        .iter()
        .filter(|l| l.material.is_some())
        .map(|l| l.mm)
        .sum();
    assert_eq!(los.len(), 1);
    assert!((los[0].1 - 2.0 * solid_mm).abs() < 1e-6);
    // Round a bend: each layer is a ring inside the one before.
    piece.outline = Outline::Arc {
        center: V2::ZERO,
        radius: 600.0,
        mm: total,
        start_deg: 90.0,
        end_deg: 180.0,
    };
    t.front.armor = vec![piece];
    let mut outer = 600.0;
    for s in t.front.solids(&data) {
        let Shape::Arc {
            r_inner, r_outer, ..
        } = s.shape
        else {
            panic!("not an arc");
        };
        assert!(r_outer <= outer + 1e-9 && r_inner < r_outer);
        outer = r_inner;
    }
    assert!((outer - (600.0 - total)).abs() < 1e-9);
}

/// Owner numbers of plates and tanks do not get in each other's way.
#[test]
fn owners_are_told_apart() {
    assert_eq!((owner::plate(0), owner::tank(0)), (None, None));
    assert_eq!(owner::plate(owner::of_plate(7)), Some(7));
    let o = owner::of_tank(3, 250);
    assert_eq!((owner::plate(o), owner::tank(o)), (None, Some((3, 250))));
    assert_eq!(
        owner::without_plate(owner::of_plate(7), 2),
        owner::of_plate(6)
    );
    assert_eq!(owner::without_plate(o, 2), o);
    assert_eq!(owner::without_tank(o, 1), owner::of_tank(2, 250));
    assert_eq!(
        owner::without_tank(owner::of_tank(1, 9), 1),
        owner::of_tank(1, 9)
    );
    assert_eq!(
        owner::without_tank(owner::of_plate(7), 0),
        owner::of_plate(7)
    );
}

/// Placing, moving and removing a tank leaves the rest alone, and what it leaves is air.
#[test]
fn a_tank_comes_and_goes_as_a_whole() {
    let data = GameData::embedded();
    let mut setup = RangeSetup::single_plate(Resolution { cell_mm: 8.0 }, "rha", 60.0, 0.0);
    setup.plates[0].center = V2::new(500.0, 600.0);
    let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
    let count = |s: &Sim| s.grid.solid_cells().count();
    let plate = count(&sim);
    let spec = |tank: &str, x: f64| TankSpec {
        tank: tank.into(),
        facing: Facing::Side,
        at: V2::new(x, 0.0),
        crew: Vec::new(),
    };
    sim.set_tank(0, Some(spec("zorin", 1500.0)));
    let one = count(&sim);
    sim.set_tank(1, Some(spec("kupol", 5000.0)));
    let two = count(&sim);
    assert!(one > plate && two > one);
    // Moving the first one does not change how much there is.
    sim.set_tank(0, Some(spec("zorin", 1504.0 + 400.0)));
    assert!(count(&sim).abs_diff(two) < one / 50);
    sim.set_tank(0, None);
    assert_eq!(count(&sim), two - one + plate);
    // The second one is the first now, and the plate is still plate 1.
    let owners: Vec<u16> = sim.grid.solid_cells().map(|k| sim.grid.owner[k]).collect();
    assert!(
        owners
            .iter()
            .all(|&o| owner::plate(o) == Some(0) || owner::tank(o).is_some_and(|t| t.0 == 0))
    );
    sim.set_plate(0, None);
    sim.set_tank(0, None);
    assert_eq!(count(&sim), 0);
    assert!(
        sim.grid
            .mat
            .run(sim.grid.idx(0, 10))
            .iter()
            .all(|&m| m == AIR)
    );
    sim.step();
    assert_eq!(sim.phase(), SimPhase::Idle);
}

/// A shot at a tank with its crew runs again to the same state from its log, through text.
#[test]
fn a_shot_at_a_tank_runs_again_the_same() {
    let data = GameData::embedded();
    for facing in [Facing::Front, Facing::Side] {
        runs_again_the_same(&data, facing);
    }
}

fn runs_again_the_same(data: &GameData, facing: Facing) {
    let setup = on_range(data, "hartmann", facing, 8.0);
    let mut s = Session::new(data, SimParams::test_range(), &setup, 11);
    s.fire(&shot(V2::new(1500.0, 900.0)));
    while s.sim.report.outcome.is_none() {
        s.sim.step();
        assert!(s.sim.time < 0.1, "nothing comes of it");
    }
    s.input(overmatch_core::Input::SetTank {
        index: 0,
        spec: None,
    });
    for _ in 0..100 {
        s.sim.step();
    }
    let text = ron::to_string(&s.log).unwrap();
    let log: overmatch_core::InputLog = ron::from_str(&text).unwrap();
    assert_eq!(log, s.log);
    let mut again = log.rerun(data, s.sim.steps);
    while !again.advance(100) {}
    assert_eq!(again.sim.state_hash(), s.sim.state_hash());
}

/// Nothing in the game so far gets through the modern tank's front or touches anyone behind it:
/// every 80 mm from belly to roof at 8 mm cells, and at the finer ones where it is most likely (the
/// slot under the turret, the edges of the blocks).
#[test]
fn the_modern_front_holds() {
    let data = GameData::embedded();
    let every_80: Vec<f64> = (0..27).map(|n| 440.0 + n as f64 * 80.0).collect();
    for (cell_mm, heights) in [
        (8.0, &every_80[..]),
        (
            4.0,
            &[
                700.0, 850.0, 1150.0, 1300.0, 1440.0, 1560.0, 1580.0, 1750.0, 1950.0, 2150.0,
                2280.0, 2400.0,
            ],
        ),
        (2.0, &[850.0, 1200.0, 1560.0, 1950.0, 2200.0]),
    ] {
        let shots = heights.iter().flat_map(|&y| [(y, "ap"), (y, "apcr")]);
        std::thread::scope(|threads| {
            for (y, shell) in shots {
                let data = &data;
                threads.spawn(move || {
                    let setup = on_range(data, "warden", Facing::Front, cell_mm);
                    let mut sim = Sim::new(data, SimParams::test_range(), &setup, 1);
                    // (At the muzzle's speed: faster than it ever arrives.)
                    let v = data.shell(shell).unwrap().muzzle_velocity;
                    sim.fire(&FireCommand {
                        shell: shell.into(),
                        vel: V2::new(v, 0.0),
                        ..shot(V2::new(0.0, y))
                    });
                    overmatch_core::scenario::finish(&mut sim, 3e-3);
                    let what = format!("{shell} at {y} mm, {cell_mm} mm cells");
                    let outcome = sim.report.outcome.unwrap();
                    assert_ne!(outcome.label(), "penetrated", "{what}");
                    for d in &sim.crew.dummies {
                        assert_eq!(d.state, overmatch_core::CrewState::Fine, "{what}");
                    }
                    let hit: f64 = sim.report.crew.iter().map(|c| c.energy_j).sum();
                    assert_eq!(hit, 0.0, "{what}");
                });
            }
        });
    }
}

/// A shell that goes through the Panzer IV-like side and knocks out the crew has penetrated,
/// whatever it glances off or sticks in once it is in there.
#[test]
fn a_shell_that_gets_in_has_penetrated() {
    let data = GameData::embedded();
    for cell_mm in [2.0, 4.0, 8.0] {
        for y in [1200.0, 1300.0] {
            let setup = on_range(&data, "hartmann", Facing::Side, cell_mm);
            let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
            sim.fire(&shot(V2::new(0.0, y)));
            overmatch_core::scenario::finish(&mut sim, 3e-3);
            let what = format!("at {y} mm, {cell_mm} mm cells");
            let mut crew = sim.crew.dummies.iter();
            let down = crew.any(|d| d.state == overmatch_core::CrewState::Incapacitated);
            assert!(down, "{what}");
            assert_eq!(sim.report.outcome.unwrap().label(), "penetrated", "{what}");
            assert!(sim.report.residual_velocity > 100.0, "{what}");
            let mut hits = sim.report.interactions.iter();
            assert!(
                hits.any(|i| i.kind == InteractionKind::Perforated),
                "{what}"
            );
        }
    }
}
