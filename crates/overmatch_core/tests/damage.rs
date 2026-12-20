//! What is said of a shot's damage.

use overmatch_core::crew::{Cut, DummySpec};
use overmatch_core::damage::summary;
use overmatch_core::data::GameData;
use overmatch_core::geom::{Shape, V2};
use overmatch_core::tank::{Facing, Module, ModuleKind, Section, TankDef, TankSpec};
use overmatch_core::{FireCommand, RangeSetup, Resolution, Sim, SimParams};

/// A shell through a gunner and the engine behind: both are out of action, and it says so. (The
/// engine is hardly higher than the shell: one shot does not destroy a real one.)
#[test]
fn a_shot_through_gunner_and_engine_is_put_into_words() {
    for cell_mm in overmatch_core::testing::cells() {
        let mut data = GameData::embedded();
        let points = [
            (1600.0, 1250.0),
            (1760.0, 1250.0),
            (1760.0, 1345.0),
            (1600.0, 1345.0),
        ];
        let engine = Module {
            kind: ModuleKind::Engine,
            material: "engine_metal".into(),
            shape: Shape::Polygon {
                points: points.map(|(x, y)| V2::new(x, y)).to_vec(),
            },
            barrel: None,
            rack: None,
            loaded: None,
            round: None,
            parts: Vec::new(),
            casing: None,
            critical: Vec::new(),
        };
        let front = Section {
            modules: vec![engine],
            ..Section::default()
        };
        data.tanks.push(TankDef {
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
        });
        let gunner = DummySpec {
            role: "gunner".into(),
            pose: "standing".into(),
            cut: Cut::SideOn,
            at: V2::new(1200.0, 0.0),
        };
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm },
            plates: Vec::new(),
            dummies: vec![gunner],
            tanks: vec![TankSpec {
                tank: "bench".into(),
                facing: Facing::Front,
                at: V2::new(0.0, 0.0),
                crew: vec![0],
            }],
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let says = |sim: &Sim| {
            let crew = sim.crew.dummies.iter();
            let role = |d: &DummySpec| data.crew.role(&d.role).unwrap().name.clone();
            let crew: Vec<_> = crew.map(|d| (role(&d.spec), d.state)).collect();
            summary(&[sim.tank_state(0)], &crew).unwrap()
        };
        assert_eq!(says(&sim), "nothing inside is hit");
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: V2::new(500.0, 1297.0),
            vel: V2::new(760.0, 0.0),
            yaw_deg: 0.0,
        });
        overmatch_core::scenario::finish(&mut sim, 5e-3);
        let what = format!("{cell_mm} mm: {:?}", sim.tank_state(0));
        assert_eq!(
            says(&sim),
            "engine destroyed, gunner incapacitated",
            "{what}"
        );
    }
}
