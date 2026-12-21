//! The tank format, and the tanks that come with the game.

use overmatch_core::geom::Shape;
use overmatch_core::outcome::InteractionKind;
use overmatch_core::shell::{Body, BodyKind};
use overmatch_core::sim::SimPhase;
use overmatch_core::tank::{Fill, Origin, Outline, Section, TankDef, owner};
use overmatch_core::{
    AIR, Facing, FireCommand, GameData, RangeSetup, Resolution, SavedSetup, Session, Sim,
    SimParams, TankSpec, V2,
};

const FACINGS: [Facing; 2] = [Facing::Front, Facing::Side];

fn on_range(data: &GameData, tank: &str, facing: Facing, cell_mm: f32) -> RangeSetup {
    // (Room for the longest gun in front of it.)
    let at = V2::new(4000.0, 0.0);
    let section = data.tank(tank).unwrap().section(facing);
    let dummies = section.dummies(facing, at);
    RangeSetup {
        terrain: Vec::new(),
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

/// A tank stands where its data puts it, wherever it is put (a level puts it by its own bounds, the
/// test range wherever it is let go, neither on a cell or chunk boundary), and stays there while
/// nothing is fired: every cell lies in its shape (give or take an edge cell), nothing comes loose
/// and nothing moves in two seconds.
#[test]
fn a_tank_stands_where_its_data_puts_it() {
    use overmatch_core::attack::Levels;
    let data = GameData::embedded();
    let mut template = Levels::embedded(&data).levels[0].clone();
    // (Where a level without terrain puts it.)
    template.terrain.clear();
    let mut tried = 0;
    for t in &data.tanks {
        for facing in FACINGS {
            let mut level = template.clone();
            (level.tank, level.facing) = (t.id.clone(), facing);
            let places = [
                level.place(&data).unwrap(),
                V2::new(3001.3, 0.0),
                V2::new(2777.7, 0.0),
            ];
            for cell_mm in overmatch_core::testing::cells() {
                for at in places {
                    let mut setup = on_range(&data, &t.id, facing, cell_mm);
                    let by = at - setup.tanks[0].at;
                    setup.tanks[0].at = at;
                    setup.dummies.iter_mut().for_each(|d| d.at = d.at + by);
                    let label = format!("{} {facing:?} {cell_mm} mm at {at:?}", t.id);
                    let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
                    let solids = t.section(facing).solids(&data);
                    let g = &sim.grid;
                    let mut cells = 0;
                    for k in g.solid_cells() {
                        // (The rounds of the chambers and the water of wet racks are no solid's.)
                        let Some((0, s)) = owner::tank(g.owner[k]).filter(|o| o.1 != owner::STOWED)
                        else {
                            continue;
                        };
                        cells += 1;
                        let p = g.center_of(k) - at;
                        let shape = &solids[s].shape;
                        let off = if shape.contains(p) {
                            0.0
                        } else {
                            shape.clearance(p).abs()
                        };
                        assert!(
                            off <= 0.75 * cell_mm as f64,
                            "{label}: cell {:?} is {off:.1} mm out of solid {s}",
                            g.ij(k)
                        );
                    }
                    assert!(cells > 1000, "{label}");
                    let look = |sim: &Sim| {
                        let g = &sim.grid;
                        let all = g
                            .solid_cells()
                            .map(|k| (k, g.mat[k], g.owner[k], g.integ[k].to_bits()));
                        all.collect::<Vec<_>>()
                    };
                    let (before, crew) = (
                        look(&sim),
                        (0..sim.crew.dummies.len())
                            .map(|k| sim.crew.places(k))
                            .collect::<Vec<_>>(),
                    );
                    let end = sim.time + 2.0;
                    while sim.time < end {
                        sim.step();
                    }
                    assert!(look(&sim) == before, "{label}: cells changed");
                    assert!(
                        sim.bodies.iter().all(|b| !b.alive),
                        "{label}: something came loose"
                    );
                    for (k, was) in crew.iter().enumerate() {
                        let now = sim.crew.places(k);
                        let moved = now
                            .iter()
                            .zip(was)
                            .map(|(a, b)| (a.pos - b.pos).len())
                            .fold(0.0, f64::max);
                        assert!(moved < 0.5, "{label}: dummy {k} moved {moved:.2} mm");
                    }
                    tried += 1;
                }
            }
        }
    }
    let sizes = overmatch_core::testing::cells().len();
    assert_eq!(tried, data.tanks.len() * 2 * sizes * 3);
}

/// Outlines of modules are drawn from their cells as they are: whole, they go round the module's
/// shape; a barrel shot off takes its outline along, and what is left in the gun is outlined as it
/// is now.
#[test]
fn a_module_outline_goes_with_its_cells() {
    use overmatch_core::recording::{Recording, Scene};
    use overmatch_core::tank::ModuleKind;
    let data = GameData::embedded();
    let t = data.tank("hartmann").unwrap();
    let b = t
        .front
        .modules
        .iter()
        .find_map(|m| m.barrel.as_ref())
        .unwrap();
    for cell_mm in overmatch_core::testing::cells() {
        let mut setup = on_range(&data, &t.id, Facing::Front, cell_mm);
        (setup.dummies, setup.tanks[0].crew) = (Vec::new(), Vec::new());
        let at = setup.tanks[0].at;
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let scene = |sim: &Sim| {
            let rec = Recording::still(sim);
            let mut s = Scene::default();
            s.switch(&rec);
            s.show(&rec, 0, 0.0);
            s
        };
        let around = |lines: &[(V2, V2)]| {
            let all = lines.iter().flat_map(|l| [l.0, l.1]);
            all.fold(None, |b: Option<(V2, V2)>, p| {
                let (lo, hi) = b.unwrap_or((p, p));
                Some((
                    V2::new(lo.x.min(p.x), lo.y.min(p.y)),
                    V2::new(hi.x.max(p.x), hi.y.max(p.y)),
                ))
            })
        };
        let whole = scene(&sim);
        let parts = whole.module_parts(0).to_vec();
        assert!(parts.len() >= 4);
        let barrel = parts
            .iter()
            .position(|p| p.kind == ModuleKind::Barrel)
            .unwrap();
        for (n, p) in parts.iter().enumerate() {
            let m = &t.front.modules[p.index];
            let shape = match p.kind {
                ModuleKind::Barrel => m.barrel.as_ref().unwrap().outline(),
                _ => m.shape.clone(),
            };
            let (lo, hi) = shape.bbox();
            let lines = whole.part_outline(0, n);
            let (a, z) = around(&lines).unwrap();
            // (Armor over a module hides that part of it.)
            let near = |p: V2, q: V2| (p.x - q.x).abs() <= 8.0 && (p.y - q.y).abs() <= 8.0;
            let inside = a.x >= lo.x + at.x - 8.0 && a.y >= lo.y + at.y - 8.0;
            assert!(
                inside && z.x <= hi.x + at.x + 8.0 && z.y <= hi.y + at.y + 8.0,
                "{:?} {n}: {a:?} {z:?}",
                p.kind
            );
            if p.kind == ModuleKind::Barrel {
                assert!(
                    near(z, hi + at),
                    "the barrel's outline ends at its muzzle: {z:?}"
                );
                // One tube: nothing is drawn along its bore.
                let c = cell_mm as f64;
                for (u, v) in &lines {
                    let mid = (*u + *v) * 0.5 - (at + b.at);
                    let (along, off) = (mid.dot(b.dir()), mid.dot(b.dir().perp()).abs());
                    if along > 4.0 * c && along < b.length - 4.0 * c {
                        assert!(
                            off >= 0.5 * b.outer - 1.5 * c,
                            "{cell_mm} mm: a line in the bore, {off:.1} mm off its axis"
                        );
                    }
                }
            }
            assert!(whole.part_loose_outline(0, n).is_empty());
        }
        let cut = at + b.muzzle() - b.dir() * 500.0;
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: cut + V2::new(0.0, 0.5 * b.outer + 250.0),
            vel: V2::new(0.0, -760.0),
            yaw_deg: 0.0,
        });
        overmatch_core::scenario::finish(&mut sim, 5e-3);
        let shot = scene(&sim);
        // What is left in the gun ends where it was cut.
        let along = |p: V2| (p - cut).dot(b.dir());
        let stump = shot.part_outline(0, barrel);
        let end = stump
            .iter()
            .map(|l| along(l.0).max(along(l.1)))
            .fold(f64::MIN, f64::max);
        assert!(end < 60.0, "the stump reaches {end:.0} mm past the cut");
        // The piece that came off has its outline where its cells are (round its walls, and across
        // the ends of its bore).
        let loose = shot.part_loose_outline(0, barrel);
        assert!(loose.len() > 20, "{}", loose.len());
        let cells: Vec<V2> = sim
            .bodies
            .iter()
            .filter(|b| b.alive && !b.exited)
            .flat_map(|b| {
                let fr = b.frame();
                let mine = b
                    .cells
                    .iter()
                    .filter(|c| c.alive && parts[barrel].has(c.owner));
                mine.map(|c| fr.world(c)).collect::<Vec<_>>()
            })
            .collect();
        for (p, q) in loose {
            let mid = (p + q) * 0.5;
            let by = cells
                .iter()
                .map(|c| (*c - mid).len())
                .fold(f64::MAX, f64::min);
            let most = 0.5 * b.outer;
            assert!(
                by <= most,
                "{cell_mm} mm: an edge {by:.1} mm from the nearest cell of the barrel"
            );
        }
    }
}

/// Written out and read again, a tank is the same.
#[test]
fn tanks_survive_a_round_trip() {
    let data = GameData::embedded();
    assert_eq!(data.tanks.len(), 12);
    for t in &data.tanks {
        let pretty = ron::ser::PrettyConfig::default();
        let text = ron::ser::to_string_pretty(t, pretty).unwrap();
        assert_eq!(&TankDef::from_ron(&text).unwrap(), t, "{}", t.id);
        assert!(text.contains("armor"), "{text}");
        // However it is read (a replay's inputs, the player's own tanks): the cells of its
        // running gear are made again, though they are not written out.
        let plain: TankDef = ron::from_str(&ron::to_string(t).unwrap()).unwrap();
        assert_eq!(&plain, t, "{}", t.id);
        assert!(!text.contains("RoadWheel"), "{}: gear written out", t.id);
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
    for c in overmatch_core::testing::cells() {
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
            let [fine, mid] = [2.0, 4.0].map(|c| s.mass_kg(&data, c, t.calibre()));
            assert!(
                (mid / fine - 1.0).abs() < 0.01,
                "{} {f:?}: {mid:.0} kg at 4 mm, {fine:.0} at 2 mm",
                t.id
            );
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
            let (lo, hi) = s.hull_bounds().unwrap();
            assert!(!s.crew.is_empty(), "{} {f:?} has no crew", t.id);
            for (seat, d) in s.crew.iter().zip(s.dummies(f, V2::ZERO)) {
                let places = crew.posture(&d);
                let (a, b) = crew.bounds(&d, &places);
                let inside = a.x > lo.x && a.y > lo.y && b.x < hi.x && b.y < hi.y;
                assert!(inside, "{} {f:?}: the {} sticks out", t.id, seat.role);
            }
            // Who has no room is moved when the range is set up: nobody is.
            for cell_mm in overmatch_core::testing::cells() {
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
        "ft_front",
        "ft_side",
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
        "warden_turret",
        "sherman_front",
        "sherman_side",
        "tiger_front",
        "tiger_side",
        "is2_front",
        "is2_side",
        "patton_front",
        "patton_side",
        "kv1_front",
        "kv1_side",
        "panther_front",
        "panther_side"
    ] {
        let s: SavedSetup = ron::from_str(text).unwrap();
        for t in &s.range.tanks {
            let seats = data.tank(&t.tank).unwrap().section(t.facing);
            let have: Vec<_> = t.crew.iter().map(|&k| s.range.dummies[k].clone()).collect();
            assert_eq!(have, seats.dummies(t.facing, t.at), "{name}");
        }
    }
}

/// The tanks added after the first five, with the number of men each has. (Not all of them are in
/// either cut: the loader stands beside the gun, in the way of nobody only in the cut across.)
const LATER: [(&str, usize); 8] = [
    ("ft", 2),
    ("kv1", 5),
    ("kv1e", 5),
    ("sherman", 5),
    ("tiger", 5),
    ("panther", 5),
    ("is2", 4),
    ("patton", 4),
];

/// Cell by cell at every size: nothing inside a tank takes the place of something else, plates
/// share no more than their corners, and no cell of the tank is where a man sits. Each of the men
/// has the arms and legs his role needs, and there are as many as the real one had.
#[test]
fn the_later_tanks_fit_together() {
    let data = GameData::embedded();
    let mut wrong = Vec::new();
    for (id, men) in LATER {
        let t = data.tank(id).unwrap();
        // (Crew off both cuts, drawn behind them, count too.)
        let all = [&t.front, &t.side]
            .into_iter()
            .flat_map(|s| s.crew.iter().chain(&s.crew_behind));
        let roles: std::collections::BTreeSet<&str> = all.map(|s| s.role.as_str()).collect();
        assert_eq!(roles.len(), men, "{id}: {roles:?}");
        for f in FACINGS {
            let s = t.section(f);
            let solids = s.solids(&data);
            let names: Vec<String> = solids
                .iter()
                .map(|s| match s.from {
                    Origin::Armor(i) => t.section(f).armor[i].name.clone(),
                    Origin::Module(i) => format!("{:?} {i}", t.section(f).modules[i].kind),
                })
                .collect();
            let built = Section::first_barrel(&solids);
            for c in overmatch_core::testing::cells() {
                let setup = on_range(&data, id, f, c);
                let at = setup.tanks[0].at;
                let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
                let g = &sim.grid;
                let men: Vec<_> = (setup.dummies.iter())
                    .map(|d| (d, data.crew.body(d), data.crew.posture(d)))
                    .collect();
                for (n, a) in men.iter().enumerate() {
                    for b in &men[n + 1..] {
                        let (lo, hi) = data.crew.bounds(a.0, &a.2);
                        let mut both = 0;
                        let mut p = lo;
                        while p.y < hi.y {
                            p.x = lo.x;
                            while p.x < hi.x {
                                let at = |m: &(_, &overmatch_core::crew::BodyDef, _)| {
                                    m.1.part_at(&m.2, p).is_some()
                                };
                                both += usize::from(at(a) && at(b));
                                p.x += 5.0;
                            }
                            p.y += 5.0;
                        }
                        if both > 0 && c == 4.0 {
                            let (a, b) = (&a.0.role, &b.0.role);
                            wrong.push(format!("{id} {f:?}: {a} and {b} share {both}"));
                        }
                    }
                }
                let mut cells = vec![0usize; built];
                let mut shared = std::collections::BTreeMap::new();
                let mut hurt = std::collections::BTreeSet::new();
                for k in g.solid_cells() {
                    let p = g.center_of(k);
                    for m in men.iter().filter(|m| m.1.part_at(&m.2, p).is_some()) {
                        if hurt.insert(&m.0.role) {
                            wrong.push(format!("{id} {f:?} {c} mm: {} at {:?}", m.0.role, p - at));
                        }
                    }
                    let Some((_, n)) = owner::tank(g.owner[k]).filter(|o| o.1 != owner::STOWED)
                    else {
                        continue;
                    };
                    if n >= built {
                        // (A barrel goes through the plates in front of its breech, but nothing
                        // else in there.)
                        let in_the_way = (0..built).find(|&o| {
                            let module = matches!(solids[o].from, Origin::Module(_));
                            module
                                && solids[o].from != solids[n].from
                                && solids[o].shape.contains(p - at)
                        });
                        if let Some(o) = in_the_way {
                            wrong.push(format!("{id} {f:?} {c} mm: a barrel in {}", names[o]));
                        }
                        continue;
                    }
                    let here: Vec<usize> = (0..built)
                        .filter(|&n| solids[n].shape.contains(p - at))
                        .collect();
                    for (i, &a) in here.iter().enumerate() {
                        cells[a] += 1;
                        for &b in &here[i + 1..] {
                            *shared.entry((a, b)).or_insert(0usize) += 1;
                        }
                    }
                }
                for (n, &count) in cells.iter().enumerate() {
                    if count == 0 {
                        wrong.push(format!("{id} {f:?} {c} mm: no {}", names[n]));
                    }
                }
                for ((a, b), n) in shared {
                    // (A corner is as big as both are thick, and more where they meet at a slant.)
                    let thick = [a, b].map(|i| match solids[i].from {
                        Origin::Armor(i) => s.armor[i].outline.mm().unwrap_or(0.0),
                        Origin::Module(_) => 0.0,
                    });
                    let most = 1.5 * thick[0] * thick[1] / (c as f64 * c as f64);
                    if n as f64 > most {
                        let of = cells[a].min(cells[b]);
                        let (a, b) = (&names[a], &names[b]);
                        wrong.push(format!("{id} {f:?} {c} mm: {a} and {b} share {n} of {of}"));
                    }
                }
                for (k, d) in setup.dummies.iter().enumerate() {
                    use overmatch_core::crew::PartKind::{self, *};
                    let role = data.crew.role(&d.role).unwrap();
                    let body = data.crew.body(d);
                    let made = &sim.crew.dummies[k].parts;
                    let count = |kind: PartKind| {
                        let parts = body.parts().filter(|p| p.1.kind == kind);
                        parts
                            .filter(|p| (0..made[p.0].cells.mat.len()).any(|q| made[p.0].has(q)))
                            .count()
                    };
                    assert!(count(Torso) == 1 && count(Head) == 1, "{id}: {}", d.role);
                    for (kinds, needs) in [
                        ([UpperArm, LowerArm], role.arms),
                        ([UpperLeg, LowerLeg], role.legs),
                    ] {
                        assert!(kinds.iter().all(|&k| count(k) >= needs), "{id}: {}", d.role);
                    }
                    let fine = overmatch_core::dummy::CrewState::Fine;
                    let state = sim.crew.dummies[k].overall(&data.crew);
                    assert_eq!(state, fine, "{id} {f:?}: {}", d.role);
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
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
    // Terrain has a block of its own, between the plates and the tanks.
    let g = owner::of_terrain(5, 63);
    assert_eq!(owner::terrain(g), Some((5, 63)));
    assert_eq!((owner::plate(g), owner::tank(g)), (None, None));
    assert_eq!(
        (owner::terrain(owner::of_plate(7)), owner::terrain(o)),
        (None, None)
    );
    let last = owner::of_terrain(owner::MAX_TERRAIN - 1, 63);
    assert_eq!(owner::terrain(last), Some((owner::MAX_TERRAIN - 1, 63)));
    assert!(last < owner::of_tank(0, 0));
    assert_eq!(owner::without_terrain(g, 2), owner::of_terrain(4, 63));
    assert_eq!(owner::without_terrain(g, 5), g);
    assert_eq!(owner::without_terrain(o, 0), o);
    assert_eq!(owner::without_plate(g, 0), g);
    assert_eq!(owner::without_tank(g, 0), g);
}

/// Placing, moving and removing a tank leaves the rest alone, and what it leaves is air.
#[test]
fn a_tank_comes_and_goes_as_a_whole() {
    let data = GameData::embedded();
    let mut setup = RangeSetup::single_plate(Resolution { cell_mm: 4.0 }, "rha", 60.0, 0.0);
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
    let setup = on_range(data, "hartmann", facing, 4.0);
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

/// In its level, no round but a long rod gets through the modern tank's front or touches anyone
/// behind it: fired as the level fires them (its range, the arrival that gives), every 80 mm from
/// belly to roof with two seeds, and with eight where it is most likely (the top of the glacis under
/// the turret's chin, the edges of the blocks, the thinner lower turret front). Every round in the
/// game counts, whether a shop sells it yet or not: every one with a charge (a shaped charge, a
/// squash head, a burster) but plain high explosive, of which the one with the most filler (if it
/// cannot, a smaller burst cannot), and, of the plain shot, the two that go through the most.
/// (Eight seeds at every height of the sweep as well take a quarter of an hour, too long for the
/// test tiers: `examples/front_holds warden_front <every round> 8` does that before the Warden or
/// the physics of its front change. That a long rod still wins there is
/// `every_stored_solution_wins` and `the_warden_rod_zone_is_wide` in attack.rs.)
#[test]
fn the_modern_front_holds() {
    use overmatch_core::attack::{Aimed, Levels};
    let data = GameData::embedded();
    let levels = Levels::embedded(&data).levels;
    let level = levels.iter().find(|l| l.tank == "warden").unwrap();
    // A long rod: a dart many times longer than it is wide.
    let rod = |s: &&overmatch_core::data::ShellDef| s.length_mm >= 8.0 * s.caliber_mm;
    let others: Vec<_> = data.shells.iter().filter(|s| !rod(s)).collect();
    // (Of the plain shot, the two that go through the most: if they cannot, the rest cannot either.)
    let mut shot: Vec<(f64, &str)> = others
        .iter()
        .filter(|s| s.fuze.is_none())
        .map(|s| (overmatch_core::ratings::shell(&data, s)[0].1, s.id.as_str()))
        .collect();
    shot.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(b.1)));
    // (Plain high explosive: a fuze with no delay, no liner. Of it, the one with the most filler.)
    let plain_he = |s: &&&overmatch_core::data::ShellDef| {
        s.fuze.is_some_and(|f| f.delay_ms <= 0.0)
            && !overmatch_core::penetration::has_liner(&data, s)
    };
    let filler = |s: &overmatch_core::data::ShellDef| -> f64 {
        let kg = s.legend.iter().filter(|e| e.material == "explosive");
        kg.filter_map(|e| e.kg).sum()
    };
    let biggest_he = (others.iter().filter(plain_he))
        .max_by(|a, b| filler(a).total_cmp(&filler(b)).then(b.id.cmp(&a.id)));
    let charged = (others.iter())
        .filter(|s| s.fuze.is_some() && !plain_he(s))
        .chain(biggest_he);
    let rounds: Vec<&str> = (shot.iter().take(2).map(|r| r.1))
        .chain(charged.map(|s| s.id.as_str()))
        .collect();
    assert!(rounds.len() >= 4, "{rounds:?}");
    println!("{rounds:?}");
    let front = data.tank("warden").unwrap().front.bounds().unwrap().0.x;
    // (Heights, each with its seeds.)
    let every_80 = (0..27).map(|n| (440.0 + n as f64 * 80.0, 2));
    let edges = [
        700.0, 850.0, 1150.0, 1300.0, 1380.0, 1400.0, 1420.0, 1440.0, 1460.0, 1480.0, 1560.0,
        1580.0, 1625.0, 1700.0, 1750.0, 1775.0, 1950.0, 2150.0, 2280.0, 2400.0,
    ];
    let heights: Vec<(f64, u64)> = every_80.chain(edges.map(|y| (y, 8))).collect();
    // (Every shot side by side; at Standard, the size levels are played at.)
    let res = Resolution::DEFAULT;
    let shots = rounds.iter().flat_map(|&r| {
        (heights.iter()).flat_map(move |&(y, seeds)| (1..=seeds).map(move |seed| (r, y, seed)))
    });
    overmatch_core::testing::par_map(shots.collect(), |(shell, y, seed)| {
        let data = &data;
        let params = SimParams::test_range();
        let aimed = Aimed {
            shell: shell.into(),
            at: V2::new(front, y),
            gun_height_m: level.gun_height_m,
        };
        let what = format!("{shell} at {y} mm, {} m, seed {seed}", level.range_m);
        let Some(cmd) = level.fire_command(data, &params, res, &aimed) else {
            panic!("{what}: never arrives");
        };
        let setup = level.setup(data, res).unwrap();
        let mut sim = Sim::new(data, params, &setup, seed);
        sim.fire(&cmd);
        overmatch_core::scenario::finish(&mut sim, 3e-3);
        if let Some(outcome) = sim.report.outcome {
            assert_ne!(outcome.label(), "penetrated", "{what}");
        }
        for d in &sim.crew.dummies {
            assert_eq!(d.state, overmatch_core::CrewState::Fine, "{what}");
        }
        let hit: f64 = sim.report.crew.iter().map(|c| c.energy_j).sum();
        assert_eq!(hit, 0.0, "{what}");
    });
}

/// A shell that goes through the Panzer IV-like side and knocks out the crew has penetrated,
/// whatever it glances off or sticks in once it is in there.
#[test]
fn a_shell_that_gets_in_has_penetrated() {
    let data = GameData::embedded();
    for cell_mm in overmatch_core::testing::cells() {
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

/// Every gun has a barrel with its calibre inside, and in the picture barrel and breech are one
/// piece: going from cell to cell of the gun alone, the muzzle leads to the breech and back out
/// along the other wall.
#[test]
fn a_barrel_is_one_piece_with_its_gun() {
    let data = GameData::embedded();
    for t in &data.tanks {
        let guns = |f: Facing| {
            t.section(f)
                .modules
                .iter()
                .filter(|m| m.barrel.is_some())
                .count()
        };
        assert_eq!(
            (guns(Facing::Front), guns(Facing::Side)),
            (1, 0),
            "{}",
            t.id
        );
        for (f, c) in FACINGS.into_iter().flat_map(|f| {
            overmatch_core::testing::cells()
                .into_iter()
                .map(move |c| (f, c))
        }) {
            let setup = on_range(&data, &t.id, f, c);
            let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
            let g = &sim.grid;
            for (i, m) in t.section(f).modules.iter().enumerate() {
                let Some(b) = &m.barrel else { continue };
                let what = format!("{} {f:?} at {c} mm", t.id);
                let at = setup.tanks[0].at;
                let solids = t.section(f).solids(&data);
                let of_gun = |k: usize| {
                    let n = owner::tank(g.owner[k])
                        .map(|o| o.1)
                        .filter(|&n| n != owner::STOWED);
                    g.mat[k] != AIR && n.is_some_and(|n| solids[n].from == Origin::Module(i))
                };
                // The bore is open all the way, but for the round in its chamber.
                let stowed = owner::of_tank(0, owner::STOWED);
                let mut along = c as f64;
                while along < b.length {
                    let p = at + b.at + b.dir() * along;
                    let (i, j) = g.cell_at(p.x, p.y).unwrap();
                    let k = g.idx(i, j);
                    assert!(
                        g.mat[k] == AIR || (m.loaded.is_some() && g.owner[k] == stowed),
                        "{what}: the bore is blocked at {along}"
                    );
                    along += 5.0;
                }
                let cells: Vec<usize> = g.solid_cells().filter(|&k| of_gun(k)).collect();
                let mut seen = std::collections::BTreeSet::from([cells[0]]);
                let mut next = vec![cells[0]];
                while let Some(k) = next.pop() {
                    let up = g.stride();
                    for q in [k - 1, k + 1, k - up, k + up] {
                        if of_gun(q) && seen.insert(q) {
                            next.push(q);
                        }
                    }
                }
                assert_eq!(seen.len(), cells.len(), "{what}: the gun is in pieces");
                let reach = cells.iter().map(|&k| g.center_of(k).x);
                let reach = reach.fold(f64::MAX, f64::min);
                let muzzle = (at + b.muzzle()).x;
                assert!(
                    (reach - muzzle).abs() <= 2.0 * c as f64,
                    "{what}: {reach} {muzzle}"
                );
            }
        }
    }
}

/// A shot across a barrel, between its muzzle and the hull, cuts it, and what is in front of the
/// cut falls. Nothing of it is left hanging in the air, and the gun behind the cut stays.
#[test]
fn a_shot_cuts_a_barrel_off() {
    let data = GameData::embedded();
    for t in &data.tanks {
        let b = t
            .front
            .modules
            .iter()
            .find_map(|m| m.barrel.as_ref())
            .unwrap();
        let mut setup = on_range(&data, &t.id, Facing::Front, 4.0);
        // (Nobody for it to lean on.)
        setup.dummies.clear();
        setup.tanks[0].crew.clear();
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let solids = t.front.solids(&data);
        let first = Section::first_barrel(&solids);
        let barrel = |o: u16| owner::tank(o).is_some_and(|o| o.1 >= first && o.1 != owner::STOWED);
        // (How far behind the muzzle the shot crosses it, mm.)
        const CUT_MM: f64 = 500.0;
        let cut = setup.tanks[0].at + b.muzzle() - b.dir() * CUT_MM;
        let count = |sim: &Sim, ahead: bool| {
            let mine = sim
                .grid
                .solid_cells()
                .filter(|&k| barrel(sim.grid.owner[k]));
            let here = mine.filter(|&k| (sim.grid.center_of(k).x < cut.x) == ahead);
            here.count()
        };
        let before = (count(&sim, true), count(&sim, false));
        sim.fire(&FireCommand {
            shell: "ap".into(),
            pos_mm: cut + V2::new(0.0, 0.5 * b.outer + 250.0),
            vel: V2::new(0.0, -760.0),
            yaw_deg: 0.0,
        });
        overmatch_core::scenario::finish(&mut sim, 5e-3);
        let after = (count(&sim, true), count(&sim, false));
        let what = format!("{}: {before:?} cells, then {after:?}", t.id);
        // (Crumbs that stick to each other or to the stump may still be there.)
        assert!(after.0 * 20 < before.0, "{what}");
        // The stump keeps all but a tenth of itself; on a short gun (the Renault FT's stump is
        // under 300 mm long), all but about the width of the shot that cut it.
        let lost_mm =
            before.1.saturating_sub(after.1) as f64 / before.1 as f64 * (b.length - CUT_MM);
        let width = data.shell("ap").unwrap().caliber_mm;
        assert!(after.1 * 10 > before.1 * 9 || lost_mm < width, "{what}");
        let pieces = sim
            .bodies
            .iter()
            .filter(|b| b.alive && b.kind == BodyKind::Chunk);
        // (Rubble may cling to them.)
        let long = |b: &&Body| {
            let live: Vec<bool> = (b.cells.iter().filter(|c| c.alive))
                .map(|c| barrel(c.owner))
                .collect();
            b.radius() > 150.0 && live.iter().filter(|&&b| b).count() * 10 > live.len() * 9
        };
        let falling: Vec<&Body> = pieces.filter(long).collect();
        let all = sim.bodies.iter().filter(|b| b.alive);
        let all: Vec<_> = all
            .map(|b| (b.kind, b.radius(), b.cells.len(), b.vel))
            .collect();
        assert!(!falling.is_empty(), "{what}: nothing fell: {all:?}");
        // (Nothing flicks it away: its ends move far slower than the shell that cut it.)
        for b in &falling {
            let tip = b.vel.len() + b.omega.abs() * b.radius() * 1e-3;
            assert!(tip < 100.0, "{what}: {tip:.0} m/s");
        }
        // It does not stop in the air: it comes to lie on the ground or on the tank, held on both
        // sides of its centre of mass, or leaves the range.
        let ids: Vec<u32> = falling.iter().map(|b| b.id).collect();
        let on_its_way = |b: &&Body| ids.contains(&b.id) && b.alive && !b.exited;
        while sim.time < 5.0 && sim.bodies.iter().filter(on_its_way).any(|b| !b.asleep) {
            sim.step();
        }
        for b in sim.bodies.iter().filter(on_its_way) {
            let com = b.com_world();
            assert!(b.asleep, "{what}: still moving at {com:?}");
            let fr = b.frame();
            let others = sim.bodies.iter().filter(|o| o.id != b.id && o.alive);
            let others: Vec<_> = others.map(|o| (o, o.frame())).collect();
            let held = |p: V2| {
                let reach = [(0.0, 0.0), (4.0, 0.0), (-4.0, 0.0), (0.0, 4.0), (0.0, -4.0)];
                reach.iter().map(|&(x, y)| p + V2::new(x, y)).any(|p| {
                    let grid = sim.grid.cell_at(p.x, p.y);
                    p.y < 8.0
                        || grid.is_some_and(|(i, j)| sim.grid.mat[sim.grid.idx(i, j)] != AIR)
                        || others.iter().any(|(o, f)| o.covers(f, p))
                })
            };
            let cells = b.cells.iter().filter(|c| c.alive).map(|c| fr.world(c));
            let at: Vec<f64> = cells.filter(|&p| held(p)).map(|p| p.x - com.x).collect();
            let left = at.iter().any(|&x| x < 4.0);
            let right = at.iter().any(|&x| x > -4.0);
            assert!(left && right, "{what}: at rest at {com:?}, held at {at:?}");
        }
    }
}

/// The running gear is cells only where the cut across meets it: on each side the track (resting on
/// the ground) and, where the cut goes through one, a road wheel and its arm, none of them in
/// anything else or anyone. Lengthwise it is only drawn: the same shot goes the same way without it.
#[test]
fn running_gear_is_cells_only_across() {
    use overmatch_core::tank::ModuleKind;
    let data = GameData::embedded();
    let mut wrong = Vec::new();
    for t in &data.tanks {
        let Some(gear) = &t.running_gear else {
            wrong.push(format!("{}: no running gear", t.id));
            continue;
        };
        assert!(
            !t.front.modules.iter().any(|m| m.kind.is_gear()),
            "{}",
            t.id
        );
        let s = &t.side;
        let solids = s.solids(&data);
        let is_gear =
            |n: usize| matches!(solids[n].from, Origin::Module(i) if s.modules[i].kind.is_gear());
        let made = s.modules.iter().filter(|m| m.kind.is_gear()).count();
        assert_eq!(made, gear.across().len(), "{}", t.id);
        for c in overmatch_core::testing::cells() {
            let setup = on_range(&data, &t.id, Facing::Side, c);
            let at = setup.tanks[0].at;
            let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
            let g = &sim.grid;
            let what = format!("{} at {c} mm", t.id);
            let mut cells = vec![0usize; solids.len()];
            let mut low_track = false;
            for k in g.solid_cells() {
                let p = g.center_of(k);
                let Some((_, n)) = owner::tank(g.owner[k]).filter(|o| o.1 < solids.len()) else {
                    continue;
                };
                cells[n] += 1;
                let kind = match solids[n].from {
                    Origin::Module(i) => Some(s.modules[i].kind),
                    Origin::Armor(_) => None,
                };
                // (The bottom row is kept empty: the ground is the row above it.)
                low_track |= kind == Some(ModuleKind::Track) && p.y < 2.0 * c as f64;
                let here: Vec<usize> = (0..solids.len())
                    .filter(|&o| solids[o].shape.contains(p - at))
                    .collect();
                if here.len() > 1 && here.iter().any(|&o| is_gear(o)) {
                    wrong.push(format!("{what}: {here:?} meet at {:?}", p - at));
                }
                let crew = setup.dummies.iter().filter(|d| {
                    data.crew
                        .body(d)
                        .part_at(&data.crew.posture(d), p)
                        .is_some()
                });
                if is_gear(n) && crew.count() > 0 {
                    wrong.push(format!(
                        "{what}: someone is in the running gear at {:?}",
                        p - at
                    ));
                }
            }
            for n in (0..solids.len()).filter(|&n| is_gear(n) && cells[n] == 0) {
                wrong.push(format!(
                    "{what}: solid {n} of the running gear has no cells"
                ));
            }
            if !low_track {
                wrong.push(format!("{what}: the track is not on the ground"));
            }
        }
    }
    wrong.dedup();
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // Lengthwise, with and without it.
    let mut bare = data.clone();
    for t in &mut bare.tanks {
        t.running_gear = None;
        t.fit_running_gear();
    }
    let run = |data: &GameData| {
        let setup = on_range(data, "tiger", Facing::Front, 4.0);
        let mut sim = Sim::new(data, SimParams::test_range(), &setup, 3);
        sim.fire(&shot(V2::new(0.0, 700.0)));
        overmatch_core::scenario::finish(&mut sim, 3e-3);
        // (What happened: the data it was given differs.)
        sim.result_hash()
    };
    assert_eq!(run(&data), run(&bare));
}

/// A shot through the road wheel the cut across meets leaves the tank unable to move, with its
/// engine untouched.
#[test]
fn a_shot_through_a_road_wheel_immobilizes() {
    let data = GameData::embedded();
    for c in overmatch_core::testing::cells() {
        let setup = on_range(&data, "tiger", Facing::Side, c);
        let gear = data.tank("tiger").unwrap().running_gear.clone().unwrap();
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        assert!(!sim.tank_state(0).immobilized(), "{c} mm");
        let hub = gear.link_mm + gear.wheels[0].r;
        sim.fire(&shot(V2::new(0.0, setup.tanks[0].at.y + hub)));
        overmatch_core::scenario::finish(&mut sim, 5e-3);
        let s = sim.tank_state(0);
        assert!(s.immobilized() && !s.engine_disabled(), "{c} mm: {s:?}");
    }
}
