use super::doc::*;
use super::snap::{Snap, joint};
use super::*;
use crate::overlay::Hover;
use crate::ui::act::{Act, Ctx, Dim};
use crate::ui::world_for_tests;
use bevy::ecs::system::RunSystemOnce;
use overmatch_core::tank::{Group, Outline, Piece};
use overmatch_core::{Facing, GameData, Shape};

fn plate(from: (f64, f64), to: (f64, f64), mm: f64) -> Outline {
    Outline::Plate {
        from: V2::new(from.0, from.1),
        to: V2::new(to.0, to.1),
        mm,
    }
}

fn rha() -> Fill {
    Fill::Solid("rha".into())
}

/// A document with nothing but these pieces.
fn doc(pieces: &[Outline]) -> Doc {
    let mut tank = blank("t".into(), "Test".into());
    tank.front = Section::default();
    let mut d = Doc::new(tank);
    for o in pieces {
        d.change(|d| d.add_piece(o.clone(), rha()));
        d.settle();
    }
    d
}

fn close(a: V2, b: V2) -> bool {
    (a - b).len() < 1e-6
}

/// Is there armor at this point of the cross-section?
fn solid(d: &Doc, x: f64, y: f64) -> bool {
    // (Read once: parsing every data file takes a quarter of a second, and this is asked
    // thousands of times.)
    static DATA: std::sync::LazyLock<GameData> = std::sync::LazyLock::new(GameData::embedded);
    let solids = d.section().solids(&DATA);
    solids.iter().any(|s| s.shape.contains(V2::new(x, y)))
}

#[test]
fn a_mirrored_plate_has_its_armor_inside_too() {
    // A sloped nose, its outer face to the left.
    let mut d = doc(&[plate((0.0, 400.0), (300.0, 1000.0), 80.0)]);
    d.axis = 1500.0;
    d.change(Doc::mirror);
    let armor = &d.section().armor;
    assert_eq!(armor.len(), 2);
    let faces = |p: &Piece| p.normal().unwrap();
    assert!(faces(&armor[0]).x < 0.0 && faces(&armor[1]).x > 0.0);
    assert!((faces(&armor[0]).x + faces(&armor[1]).x).abs() < 1e-9);
    assert!((faces(&armor[0]).y - faces(&armor[1]).y).abs() < 1e-9);
    // Wherever there is armor on one side there is on the other.
    for i in 0..60 {
        for j in 0..40 {
            let (x, y) = (i as f64 * 10.0 - 50.5, 350.5 + j as f64 * 20.0);
            assert_eq!(solid(&d, x, y), solid(&d, 3000.0 - x, y), "at {x}, {y}");
        }
    }
    // Twice is back where it was.
    let first = d.section().armor[0].clone();
    d.change(Doc::mirror);
    let Outline::Plate { from, to, .. } = &first.outline else {
        panic!()
    };
    let Outline::Plate { from: f, to: t, .. } = &d.section().armor[2].outline else {
        panic!()
    };
    assert!(close(*from, *f) && close(*to, *t));
}

#[test]
fn arcs_modules_and_seats_can_be_mirrored() {
    let mut d = doc(&[Outline::Arc {
        center: V2::new(500.0, 1500.0),
        radius: 600.0,
        mm: 100.0,
        start_deg: 100.0,
        end_deg: 170.0,
    }]);
    d.axis = 1000.0;
    d.change(|d| {
        d.add_module(
            ModuleKind::Engine,
            V2::new(900.0, 900.0),
            V2::new(600.0, 500.0),
        );
        d.add_seat("driver", "seated", V2::new(300.0, 420.0));
        d.picked = vec![Part::Armor(0), Part::Module(0), Part::Seat(0)];
        d.mirror();
    });
    assert_eq!(d.picked, [Part::Armor(1), Part::Module(1), Part::Seat(1)]);
    let s = d.section();
    assert_eq!(s.crew[1].at, V2::new(1700.0, 420.0));
    for (a, b) in [
        (s.armor[0].outline.shape(), s.armor[1].outline.shape()),
        (s.modules[0].shape.clone(), s.modules[1].shape.clone()),
    ] {
        assert!((a.area() - b.area()).abs() < 1.0);
        for p in a.outline() {
            let there = V2::new(2000.0 - p.x, p.y);
            let nearest = b.outline().into_iter().map(|q| (q - there).len());
            assert!(nearest.fold(f64::MAX, f64::min) < 1e-6, "{p:?}");
        }
    }
}

#[test]
fn an_array_repeats_with_the_gap_asked_for() {
    // Along the face of a sloped plate: end, gap, start.
    let mut d = doc(&[plate((0.0, 0.0), (300.0, 400.0), 40.0)]);
    let along = Array {
        count: 4,
        gap: 20.0,
        behind: false,
    };
    d.change(|d| d.array(&along));
    d.settle();
    let ends: Vec<(V2, V2)> = d
        .section()
        .armor
        .iter()
        .map(|p| match &p.outline {
            Outline::Plate { from, to, .. } => (*from, *to),
            _ => panic!(),
        })
        .collect();
    assert_eq!((ends.len(), d.picked.len()), (4, 4));
    for pair in ends.windows(2) {
        let gap = pair[1].0 - pair[0].1;
        assert!((gap.len() - 20.0).abs() < 1e-9);
        assert!(
            (pair[1].1 - pair[1].0).cross(gap).abs() < 1e-6,
            "not in line"
        );
    }
    // One step back takes all of it away.
    d.undo();
    assert_eq!(d.section().armor.len(), 1);

    // Behind: the next outer face is the thickness and the gap further in.
    d.picked = vec![Part::Armor(0)];
    let behind = Array {
        count: 3,
        gap: 60.0,
        behind: true,
    };
    d.change(|d| d.array(&behind));
    let data = GameData::embedded();
    let inward = -d.section().armor[0].normal().unwrap();
    let from = d.section().armor[0].middle() - inward * 1000.0;
    let met = d.section().armor_met(&data, from, inward);
    assert_eq!(met.len(), 3);
    assert!(met.iter().all(|m| (m.1 - 40.0).abs() < 1e-6));
    let mid = |i: usize| d.section().armor[i].middle();
    assert!((((mid(1) - mid(0)).dot(inward)) - 100.0).abs() < 1e-9);
}

#[test]
fn a_recipe_fills_whatever_thickness_the_piece_has() {
    let data = GameData::embedded();
    let recipe = data.recipe("steel_rubber_steel").unwrap();
    let mut d = doc(&[plate((0.0, 0.0), (0.0, 1000.0), 90.0)]);
    let fill = Fill::Recipe(recipe.id.clone());
    d.change(|d| d.paint(Part::Armor(0), &fill)).unwrap();
    let layers = |d: &Doc| -> Vec<(String, f64, f64)> {
        let solids = d.section().solids(&data);
        let span = |s: &Shape| (s.bbox().0.x, s.bbox().1.x);
        solids
            .iter()
            .map(|s| {
                let (a, b) = span(&s.shape);
                (data.mat(s.material).id.clone(), a, b)
            })
            .collect()
    };
    for mm in [90.0, 30.0, 240.0] {
        d.change(|d| {
            let piece = d.piece_mut().unwrap();
            let Outline::Plate { mm: now, .. } = &mut piece.outline else {
                panic!()
            };
            *now = mm;
        });
        let have = layers(&d);
        let scale = mm / recipe.total_mm();
        let mut at = 0.0;
        let mut k = 0;
        for l in &recipe.layers {
            let end = at + l.mm * scale;
            if let Some(id) = &l.material {
                assert_eq!(&have[k].0, id);
                assert!((have[k].1 - at).abs() < 1e-6 && (have[k].2 - end).abs() < 1e-6);
                k += 1;
            }
            at = end;
        }
        assert_eq!(k, have.len());
    }
    // A block has no outside, so no layers.
    let corners = [(0.0, 0.0), (100.0, 0.0), (0.0, 100.0)].map(|(x, y)| V2::new(x, y));
    let mut d = doc(&[Outline::Polygon(corners.to_vec())]);
    assert!(d.change(|d| d.paint(Part::Armor(0), &fill)).is_err());
    assert_eq!(d.section().armor[0].fill, rha());
}

#[test]
fn things_snap_to_the_grid_to_angles_and_to_corners() {
    let snap = Snap {
        grid: 10.0,
        angle: 5.0,
    };
    assert_eq!(snap.point(V2::new(12.0, -17.0)), V2::new(10.0, -20.0));
    assert_eq!(Snap::OFF.point(V2::new(12.3, 4.5)), V2::new(12.3, 4.5));
    assert_eq!((snap.mm(43.0), snap.degrees(58.0)), (45.0, 60.0));
    // A plate's end: a round angle and a round length from its other end.
    let fixed = V2::new(100.0, 400.0);
    for (x, y) in [(260.0, 700.0), (420.0, 407.0), (93.0, 120.0)] {
        let end = snap.end(fixed, V2::new(x, y));
        let d = end - fixed;
        let deg = d.angle().to_degrees() / 5.0;
        assert!((deg - deg.round()).abs() < 1e-6, "{deg}");
        assert!((d.len() / 10.0 - (d.len() / 10.0).round()).abs() < 1e-6);
        assert!((end - V2::new(x, y)).len() < 25.0);
    }
    // Corners of other pieces, the closest first, if they are close at all.
    let joints = [V2::new(0.0, 0.0), V2::new(7.0, 0.0), V2::new(500.0, 0.0)];
    assert_eq!(joint(&joints, V2::new(5.0, 1.0), 9.0), Some(joints[1]));
    assert_eq!(joint(&joints, V2::new(250.0, 0.0), 9.0), None);
    // A plate pulled to a corner ends right there, whatever the grid says.
    let mut d = doc(&[
        plate((3.0, 407.0), (3.0, 911.0), 30.0),
        plate((603.0, 1200.0), (300.0, 1200.0), 30.0),
    ]);
    let corner = joint(&d.joints(), V2::new(6.0, 915.0), 9.0);
    assert_eq!(corner, Some(V2::new(3.0, 911.0)));
    d.change(|d| d.pull(Handle::To, V2::new(6.0, 915.0), corner, &snap));
    let Outline::Plate { from, to, .. } = &d.section().armor[1].outline else {
        panic!()
    };
    assert_eq!((*from, *to), (V2::new(603.0, 1200.0), V2::new(3.0, 911.0)));
}

#[test]
fn the_outer_face_stays_when_the_thickness_is_pulled() {
    let mut d = doc(&[plate((0.0, 0.0), (300.0, 400.0), 40.0)]);
    let face = |d: &Doc| {
        let o = &d.section().armor[0].outline;
        let Outline::Plate { from, to, mm } = o else {
            panic!()
        };
        (*from, *to, *mm)
    };
    let (from, to, _) = face(&d);
    let (_, inner) = *d.handles().iter().find(|h| h.0 == Handle::Inner).unwrap();
    let inward = -d.section().armor[0].normal().unwrap();
    d.change(|d| d.pull(Handle::Inner, inner + inward * 61.0, None, &Snap::default()));
    assert_eq!(face(&d), (from, to, 100.0));
    // An arc keeps its outer radius.
    let mut d = doc(&[Outline::Arc {
        center: V2::ZERO,
        radius: 900.0,
        mm: 100.0,
        start_deg: 90.0,
        end_deg: 180.0,
    }]);
    let at = V2::from_angle(f64::to_radians(135.0)) * 700.0;
    d.change(|d| d.pull(Handle::Inner, at, None, &Snap::default()));
    let Outline::Arc { radius, mm, .. } = d.section().armor[0].outline else {
        panic!()
    };
    assert_eq!((radius, mm), (900.0, 200.0));
    // Its ends go round past 0 without turning inside out.
    let at = V2::from_angle(f64::to_radians(-100.0)) * 900.0;
    d.change(|d| d.pull(Handle::End, at, None, &Snap::default()));
    let Outline::Arc {
        start_deg, end_deg, ..
    } = d.section().armor[0].outline
    else {
        panic!()
    };
    assert_eq!((start_deg, end_deg), (90.0, 260.0));
}

#[test]
fn every_change_can_be_taken_back_and_done_again() {
    let mut d = doc(&[plate((0.0, 0.0), (0.0, 500.0), 40.0)]);
    let mut states = vec![d.tank.clone()];
    let changes: [fn(&mut Doc); 6] = [
        Doc::duplicate,
        Doc::mirror,
        |d| d.shift_picked(V2::new(30.0, 0.0)),
        |d| d.add_module(ModuleKind::Breech, V2::ZERO, V2::new(200.0, 100.0)),
        |d| d.add_seat("gunner", "seated", V2::new(600.0, 0.0)),
        Doc::remove_picked,
    ];
    for c in changes {
        d.change(c);
        d.settle();
        states.push(d.tank.clone());
    }
    // In the other cross-section too; taking it back goes there.
    d.show(Facing::Side);
    d.change(|d| d.add_piece(plate((0.0, 0.0), (0.0, 500.0), 40.0), rha()));
    d.settle();
    states.push(d.tank.clone());
    d.show(Facing::Front);

    for want in states.iter().rev().skip(1) {
        d.undo();
        assert_eq!(&d.tank, want);
        assert!(d.picked.is_empty() || d.section().armor.len() >= d.picked.len());
    }
    for want in &states[1..] {
        d.redo();
        assert_eq!(&d.tank, want);
    }
    assert_eq!(d.facing, Facing::Side);
    assert!(!d.can_redo());
    // Something new after going back: what was undone is gone.
    d.undo();
    d.undo();
    d.change(|d| d.shift_picked(V2::new(1.0, 0.0)));
    d.change(|d| d.add_seat("driver", "seated", V2::ZERO));
    d.settle();
    assert!(!d.can_redo() && d.can_undo());
    // A change that comes to nothing is no step.
    let before = d.version;
    let tank = d.tank.clone();
    d.change(|_| ());
    d.settle();
    d.undo();
    assert_ne!(d.tank, tank);
    assert!(d.version > before);
}

fn act(w: &mut World, act: Act) {
    w.run_system_once(move |mut ctx: Ctx| ctx.run(act.clone()))
        .unwrap();
}

/// What `input::mouse` does with the left button at a point of the cross-section.
fn point(w: &mut World, at: (f64, f64), down: bool, was_down: bool) {
    let p = V2::new(at.0, at.1) + ORIGIN;
    w.run_system_once(move |mut ctx: Ctx, mut hover: ResMut<Hover>| {
        hover.world = Some(v2(p));
        hover.tank = ctx.range.tank_at(p);
        let press = Press {
            down: down && !was_down,
            held: down,
            shift: false,
        };
        mouse(&mut ctx, &hover, press, 1.0);
    })
    .unwrap();
    w.run_system_once(sync).unwrap();
    w.run_system_once(|mut p: ResMut<Player>| settle(&mut p))
        .unwrap();
}

fn settle(p: &mut Player) {
    while p.computing() {
        p.advance(crate::player::Tick {
            dt: 0.0,
            speed: 0.0,
            step: false,
        });
    }
}

fn drag(w: &mut World, from: (f64, f64), to: (f64, f64)) {
    point(w, from, true, false);
    point(w, to, true, true);
    point(w, to, false, true);
}

/// From the mouse to the cells on screen and back again.
#[test]
fn a_plate_is_drawn_moved_and_painted_on_the_board() {
    let mut w = world_for_tests();
    act(&mut w, Act::Editor(true));
    w.run_system_once(sync).unwrap();
    let tool = |w: &World| w.resource::<Editor>().tool.clone();
    act(&mut w, Act::Tool(Tool::Plate));
    drag(&mut w, (1002.0, 1501.0), (1998.0, 1503.0));
    {
        let e = w.resource::<Editor>();
        let p = e.doc.piece().unwrap();
        assert_eq!(p.outline, plate((1000.0, 1500.0), (2000.0, 1500.0), 30.0));
        assert_eq!(e.tool, Tool::Plate);
    }
    // It is there in cells, under its own number.
    let there = |w: &World, at: (f64, f64)| {
        let scene = &w.resource::<Player>().scene;
        let p = v2(V2::new(at.0, at.1) + ORIGIN);
        let k = scene.cell_at(p.x, p.y).unwrap();
        (!scene.is_air(k)).then(|| scene.look(k).mat)
    };
    let data = GameData::embedded();
    let rha = data.material_id("rha");
    assert_eq!(there(&w, (1500.0, 1485.0)), rha);
    // Moved: by its middle, in steps of the grid.
    act(&mut w, Act::Tool(Tool::Select));
    drag(&mut w, (1500.0, 1485.0), (1500.0, 1693.0));
    let outline = |w: &World| w.resource::<Editor>().doc.piece().unwrap().outline.clone();
    assert_eq!(outline(&w), plate((1000.0, 1710.0), (2000.0, 1710.0), 30.0));
    assert_eq!(there(&w, (1500.0, 1485.0)), None);
    // A slider is one step, however far it goes.
    for v in [35.0, 50.0, 80.0] {
        w.run_system_once(move |mut ctx: Ctx| ctx.slide(Dim::Thickness, v, v == 80.0))
            .unwrap();
    }
    assert_eq!(outline(&w), plate((1000.0, 1710.0), (2000.0, 1710.0), 80.0));
    act(&mut w, Act::Undo);
    act(&mut w, Act::Undo);
    let last = w.resource::<Editor>().doc.section().armor.last().cloned();
    let last = last.unwrap().outline;
    assert_eq!(last, plate((1000.0, 1500.0), (2000.0, 1500.0), 30.0));
    // Painted.
    act(&mut w, Act::Part("hhs".into()));
    assert_eq!(tool(&w), Tool::Brush);
    w.run_system_once(sync).unwrap();
    w.run_system_once(|mut p: ResMut<Player>| settle(&mut p))
        .unwrap();
    point(&mut w, (1500.0, 1485.0), true, false);
    point(&mut w, (1500.0, 1485.0), false, true);
    assert_eq!(there(&w, (1500.0, 1485.0)), data.material_id("hhs"));
    let shot = w.resource::<Range>().shots;
    act(&mut w, Act::Fire);
    assert_eq!(w.resource::<Range>().shots, shot);
}

/// The test range is the same after a visit to the editor, damage and all.
#[test]
fn the_range_waits_while_the_editor_is_open() {
    let mut w = world_for_tests();
    act(&mut w, Act::Fire);
    w.run_system_once(|mut p: ResMut<Player>| settle(&mut p))
        .unwrap();
    let setup = w.resource::<Range>().setup.clone();
    let report = format!("{:?}", w.resource::<Player>().report());
    act(&mut w, Act::Editor(true));
    assert!(w.resource::<Range>().setup.plates.is_empty());
    act(&mut w, Act::Duplicate);
    act(&mut w, Act::Editor(false));
    assert_eq!(w.resource::<Range>().setup, setup);
    assert_eq!(format!("{:?}", w.resource::<Player>().report()), report);
    assert_eq!(w.resource::<Range>().data, GameData::embedded());
}

/// Keys and the edge of the window end a drag; what is done next finds nothing half done.
#[test]
fn a_drag_can_end_in_any_way() {
    let mut w = world_for_tests();
    act(&mut w, Act::Editor(true));
    w.run_system_once(sync).unwrap();
    for key in [Act::Delete, Act::Duplicate, Act::Mirror, Act::Undo] {
        act(&mut w, Act::Tool(Tool::Plate));
        drag(&mut w, (1000.0, 1600.0), (2000.0, 1600.0));
        act(&mut w, Act::Tool(Tool::Select));
        let n = w.resource::<Editor>().doc.section().armor.len();
        point(&mut w, (1500.0, 1585.0), true, false);
        point(&mut w, (1500.0, 1700.0), true, true);
        act(&mut w, key.clone());
        let now = w.resource::<Editor>().doc.section().clone();
        let want = match key {
            Act::Delete => n - 1,
            Act::Undo => n,
            _ => n + 1,
        };
        assert_eq!(now.armor.len(), want, "{key:?}");
        // The mouse goes on moving: nothing goes with it any more.
        point(&mut w, (1500.0, 1900.0), true, true);
        point(&mut w, (1500.0, 1900.0), false, true);
        assert_eq!(w.resource::<Editor>().doc.section(), &now, "{key:?}");
        while w.resource::<Editor>().doc.can_undo() {
            act(&mut w, Act::Undo);
        }
    }
    // Let go where the editor does not see it, and then a click on nothing.
    act(&mut w, Act::Tool(Tool::Plate));
    drag(&mut w, (1000.0, 1600.0), (2000.0, 1600.0));
    act(&mut w, Act::Tool(Tool::Select));
    point(&mut w, (1500.0, 1585.0), true, false);
    point(&mut w, (1500.0, 1700.0), true, true);
    point(&mut w, (-500.0, 3000.0), true, false);
    point(&mut w, (-500.0, 3100.0), true, true);
    assert!(w.resource::<Editor>().doc.picked.is_empty());
}

/// Also when they stand side on.
#[test]
fn another_tank_is_put_clear_of_the_first_one() {
    let mut w = world_for_tests();
    act(&mut w, Act::Delete);
    w.run_system_once(|mut ctx: Ctx| ctx.place_tank("warden", Vec2::new(0.0, 1000.0)))
        .unwrap();
    act(&mut w, Act::Face(Facing::Side));
    act(&mut w, Act::Duplicate);
    let r = w.resource::<Range>();
    let ends = |t: usize| {
        let (lo, hi) = r.section(t).unwrap().bounds().unwrap();
        let x = r.setup.tanks[t].at.x;
        (x + lo.x, x + hi.x)
    };
    assert_eq!(r.setup.tanks.len(), 2);
    assert_eq!(r.setup.tanks[1].facing, Facing::Side);
    assert!(ends(0).1 < ends(1).0, "{:?} {:?}", ends(0), ends(1));
}

/// A name is one change, however many letters it has.
#[test]
fn a_name_is_taken_back_as_a_whole() {
    let mut w = world_for_tests();
    act(&mut w, Act::Editor(true));
    let name = |w: &World| w.resource::<Editor>().doc.tank.name.clone();
    let was = name(&w);
    for c in ["x", "y", "z"] {
        w.run_system_once(move |mut ctx: Ctx| ctx.rename(|n| n.push_str(c)))
            .unwrap();
    }
    assert_eq!(name(&w), format!("{was}xyz"));
    act(&mut w, Act::Undo);
    assert_eq!(name(&w), was);
}

/// New data files while the editor is open: the board's tank stays on the board, and a tank that
/// does not fit any more is kept until it does.
#[test]
fn new_data_keeps_the_players_tanks() {
    let mut w = world_for_tests();
    act(&mut w, Act::Editor(true));
    w.run_system_once(sync).unwrap();
    w.resource_mut::<Editor>().doc.picked = vec![Part::Armor(0)];
    act(&mut w, Act::Recipe("steel_rubber_steel".into()));
    w.run_system_once(|mut ctx: Ctx| ctx.paint(Part::Armor(0)))
        .unwrap();
    act(&mut w, Act::SaveTank);
    let load = |w: &mut World, data: GameData| {
        w.run_system_once(
            move |mut e: ResMut<Editor>, mut r: ResMut<Range>, mut p: ResMut<Player>| {
                e.new_data(data.clone(), &mut r, &mut p)
            },
        )
        .unwrap()
    };
    let ids = |w: &World| {
        let r = w.resource::<Range>();
        let own = r.data.tanks[r.stock_tanks..].iter();
        own.map(|t| t.id.clone()).collect::<Vec<_>>()
    };
    assert!(!load(&mut w, GameData::embedded()));
    // One of them stands on the range.
    act(&mut w, Act::Editor(false));
    w.run_system_once(|mut ctx: Ctx| ctx.place_tank("own-1", Vec2::new(6000.0, 1000.0)))
        .unwrap();
    act(&mut w, Act::Editor(true));
    w.run_system_once(sync).unwrap();
    let mut broken = GameData::embedded();
    broken.recipes.retain(|r| r.id != "steel_rubber_steel");
    assert!(load(&mut w, broken));
    assert!(!ids(&w).contains(&"own-1".to_string()));
    w.run_system_once(sync).unwrap();
    assert_eq!(ids(&w), [ON_BOARD]);
    assert!(load(&mut w, GameData::embedded()));
    act(&mut w, Act::Editor(false));
    assert_eq!(ids(&w), ["own-1"]);
    // It went with its crew.
    let setup = &w.resource::<Range>().setup;
    assert!(setup.tanks.is_empty() && setup.dummies.is_empty());
}

/// Back from the board the range has the cell size chosen there, also if a tank was saved that does
/// not stand on it.
#[test]
fn a_cell_size_chosen_at_the_board_counts_on_the_range() {
    for save in [false, true] {
        let mut w = world_for_tests();
        let other = |w: &World| {
            let now = w.resource::<Range>().setup.resolution.cell_mm;
            overmatch_core::Resolution::PRESETS
                .iter()
                .position(|p| p.1 != now)
        };
        let i = other(&w).unwrap();
        act(&mut w, Act::Editor(true));
        act(&mut w, Act::OpenTank("kupol".into()));
        if save {
            act(&mut w, Act::SaveTank);
        }
        act(&mut w, Act::Resolution(i));
        act(&mut w, Act::Editor(false));
        w.run_system_once(|mut p: ResMut<Player>| settle(&mut p))
            .unwrap();
        let want = overmatch_core::Resolution::PRESETS[i].1;
        assert_eq!(w.resource::<Range>().setup.resolution.cell_mm, want);
        assert_eq!(w.resource::<Player>().scene.cell_mm, want, "saved: {save}");
    }
}

#[cfg(feature = "native")]
#[test]
fn own_tanks_are_saved_and_stand_on_the_range() {
    let dir = std::env::temp_dir().join(format!("overmatch-tanks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let start = || {
        let mut w = world_for_tests();
        let store = Store::in_folder(&dir);
        w.run_system_once(
            move |mut e: ResMut<Editor>, mut r: ResMut<Range>, mut p: ResMut<Player>| {
                e.keep_tanks_in(store.clone(), &mut r, &mut p)
            },
        )
        .unwrap()
        .unwrap();
        w
    };
    let own = |w: &World| {
        let r = w.resource::<Range>();
        r.data.tanks[r.stock_tanks..].to_vec()
    };
    let mut w = start();
    let stock = w.resource::<Range>().stock_tanks;
    assert!(own(&w).is_empty());
    act(&mut w, Act::Fire);
    let settled = |w: &mut World| {
        w.run_system_once(|mut p: ResMut<Player>| settle(&mut p))
            .unwrap();
        format!("{:?}", w.resource::<Player>().report())
    };
    let report = settled(&mut w);
    // A copy of one that comes with the game; that one stays as it is.
    act(&mut w, Act::Editor(true));
    act(&mut w, Act::OpenTank("kupol".into()));
    w.run_system_once(sync).unwrap();
    w.resource_mut::<Editor>().doc.picked = vec![Part::Armor(0)];
    act(&mut w, Act::Group(Group::Mantlet));
    act(&mut w, Act::SaveTank);
    // Leaving it with changes takes asking twice.
    act(&mut w, Act::Duplicate);
    let name = |w: &World| w.resource::<Editor>().doc.tank.name.clone();
    let copy = name(&w);
    act(&mut w, Act::NewTank);
    assert_eq!(name(&w), copy);
    act(&mut w, Act::NewTank);
    assert_ne!(name(&w), copy);
    act(&mut w, Act::SaveTank);
    act(&mut w, Act::Editor(false));
    let saved = own(&w);
    assert_eq!(saved.len(), 2);
    // Neither stands on the range: that has waited, damage and all.
    assert_eq!(settled(&mut w), report);
    assert!(w.resource::<Player>().has_shot());
    // But they can be placed there.
    let new = saved[0].id.clone();
    w.run_system_once(move |mut ctx: Ctx| ctx.place_tank(&new, Vec2::new(6000.0, 1000.0)))
        .unwrap();
    settled(&mut w);
    let scene = &w.resource::<Player>().scene;
    let full = |x: usize, y: usize| {
        let k = scene.cell_at(5000.0 + x as f32 * 20.0, y as f32 * 20.0);
        k.is_some_and(|k| !scene.is_air(k))
    };
    let met = (0..100).flat_map(|x| (0..100).map(move |y| (x, y)));
    assert!(met.filter(|p| full(p.0, p.1)).count() > 100);
    assert_eq!(saved[0].front.armor[0].group, Group::Mantlet);
    let r = w.resource::<Range>();
    assert_eq!(r.data.tanks[..stock], GameData::embedded().tanks[..]);
    assert_eq!(r.data.tanks.len(), stock + 2);

    // In the next run they are there, and can be placed.
    let mut w = start();
    assert_eq!(own(&w), saved);
    let id = saved[0].id.clone();
    let place = id.clone();
    w.run_system_once(move |mut ctx: Ctx| ctx.place_tank(&place, Vec2::new(6000.0, 1000.0)))
        .unwrap();
    let crew = w.resource::<Range>().setup.dummies.len();
    assert_eq!(crew, saved[0].front.crew.len());
    // Changed in the editor, the one on the range changes with it.
    act(&mut w, Act::Editor(true));
    act(&mut w, Act::OpenTank(id.clone()));
    w.run_system_once(|mut ctx: Ctx| {
        ctx.edit(|d| {
            d.add_seat("none", "standing", V2::new(6000.0, 0.0));
            Ok(())
        });
    })
    .unwrap();
    act(&mut w, Act::SaveTank);
    act(&mut w, Act::Editor(false));
    assert_eq!(w.resource::<Range>().setup.dummies.len(), crew + 1);
    // Deleted, it goes, crew and all.
    act(&mut w, Act::Editor(true));
    act(&mut w, Act::OpenTank(id.clone()));
    act(&mut w, Act::DeleteTank);
    act(&mut w, Act::DeleteTank);
    act(&mut w, Act::Editor(false));
    let r = w.resource::<Range>();
    assert!(r.setup.tanks.is_empty() && r.setup.dummies.is_empty());
    assert_eq!(own(&start()), saved[1..]);
    // Deleted the last one as well, its number is not given to another, also in the next run.
    let last = saved[1].id.clone();
    act(&mut w, Act::Editor(true));
    act(&mut w, Act::OpenTank(last.clone()));
    act(&mut w, Act::DeleteTank);
    act(&mut w, Act::DeleteTank);
    let mut w = start();
    assert!(own(&w).is_empty());
    act(&mut w, Act::Editor(true));
    act(&mut w, Act::SaveTank);
    act(&mut w, Act::Editor(false));
    let new = &own(&w)[0].id;
    assert!(*new != id && *new != last, "{new}");
    std::fs::remove_dir_all(&dir).unwrap();
}
