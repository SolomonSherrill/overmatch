//! The energy ledger. For every kind of event (a shell's contact, a fragment's hit, a blast, a
//! fire, a cook-off, an APHE burst) the energy in the sim never grows past what came in: the
//! fired shell's kinetic energy, the chemical energy set free (`Sim::ledger`) and whatever moved
//! or was hot at the start. What is counted is measured from the state itself, never from what
//! the code says it did: the kinetic energy of every moving cell (and the strain of the stress
//! waves), loose piece, particle and dummy piece, and the heat in every cell, piece and particle
//! above the air's temperature; plus the energy wounds took from fragments (`CrewResult::energy_j`),
//! which has left the state. Plastic work, heat of melting, smoke and cooling leave the state too
//! and are not counted, so they show as the share that is unaccounted. Every case runs at every
//! preset. And momentum: a charge going off in empty space, with nothing anchored, leaves the total
//! momentum of everything at about zero.

use overmatch_core::crew::{Cut, DummySpec};
use overmatch_core::debris::DebrisKind;
use overmatch_core::geom::V2;
use overmatch_core::grid::AMBIENT_K;
use overmatch_core::params::SLICE_MM;
use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::session::Session;
use overmatch_core::setup::DirectShot;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{EventKind, GameData, RangeSetup, Resolution, SavedSetup, Sim, SimParams};

/// The cell sizes (Standard alone in the quick tier).
fn cells() -> Vec<f32> {
    overmatch_core::testing::cells()
}
/// How far out may exceed in: rounding in the solvers.
const SLACK: f64 = 0.01;

/// Where the energy is, J.
#[derive(Clone, Copy, Debug, Default)]
struct Books {
    /// Moving cells and the strain of the stress waves.
    waves: f64,
    /// Heat in cells.
    cells_heat: f64,
    /// Loose pieces: moving, and their heat.
    bodies: f64,
    bodies_heat: f64,
    particles: f64,
    particles_heat: f64,
    /// Dummy pieces moving.
    dummies: f64,
    /// Taken by wounds.
    wounds: f64,
}

impl Books {
    fn total(&self) -> f64 {
        self.waves
            + self.cells_heat
            + self.bodies
            + self.bodies_heat
            + self.particles
            + self.particles_heat
            + self.dummies
            + self.wounds
    }
}

fn books(sim: &Sim) -> Books {
    let cell_m3 = (sim.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3;
    let (mut waves, mut cells_heat) = (0.0, 0.0);
    for k in sim.grid.solid_cells() {
        let (i, j) = sim.grid.ij(k);
        let p = sim.prop(sim.grid.mat[k]);
        let m = p.rho as f64 * cell_m3 * sim.grid.cover[k] as f64;
        let (vx, vy) = sim.grid.cell_vel(i, j);
        let mpa = sim.grid.p[k] as f64;
        let strain = if p.bulk_mpa > 0.0 {
            0.5 * mpa * mpa / p.bulk_mpa as f64 * 1e6 * cell_m3 * sim.grid.cover[k] as f64
        } else {
            0.0
        };
        waves += 0.5 * m * (vx * vx + vy * vy) as f64 + strain;
        cells_heat += m * p.cp as f64 * (sim.grid.temp[k] - AMBIENT_K) as f64;
    }
    let mut bodies_heat = 0.0;
    for b in sim.bodies.iter().filter(|b| b.alive) {
        for c in b.cells.iter().filter(|c| c.alive) {
            let cp = sim.prop(c.mat).cp as f64;
            bodies_heat += c.mass * cp * (c.temp - AMBIENT_K) as f64;
        }
    }
    let (mut particles, mut particles_heat) = (0.0, 0.0);
    for d in sim.debris.iter().filter(|d| d.alive) {
        let m = d.mass as f64;
        particles += 0.5 * m * (d.speed() as f64).powi(2);
        particles_heat += m * sim.prop(d.mat).cp as f64 * (d.temp - AMBIENT_K) as f64;
    }
    Books {
        waves,
        cells_heat,
        bodies: sim.kinetic_energy_j(),
        bodies_heat,
        particles,
        particles_heat,
        dummies: sim.crew.kinetic_energy_j(),
        wounds: sim.report.crew.iter().map(|c| c.energy_j).sum(),
    }
}

/// What came in since the start, J, given what there was then.
fn came_in(sim: &Sim, start: &Books) -> f64 {
    start.total() + sim.report.ke_fired_j + sim.ledger.chemical_j()
}

/// Chemical energy in everything that burns or goes off, J: what a fire or a blast can set free
/// at most.
fn fuel_j(sim: &Sim) -> f64 {
    let per_kg = |m: u8| {
        let def = sim.data.mat(m);
        let burns = def.burns.as_ref().map(|b| b.energy_mj_kg);
        let goes_off = def.detonates.as_ref().map(|d| d.energy_mj_kg);
        burns.or(goes_off).unwrap_or(0.0) as f64 * 1e6
    };
    let cell_m3 = (sim.cell_mm * 1e-3).powi(2) * SLICE_MM * 1e-3;
    let cells: f64 = sim
        .grid
        .solid_cells()
        .map(|k| {
            let m = sim.grid.mat[k];
            sim.prop(m).rho as f64 * cell_m3 * sim.grid.cover[k] as f64 * per_kg(m)
        })
        .sum();
    let bodies = sim.bodies.iter().filter(|b| b.alive);
    let bodies: f64 = bodies
        .flat_map(|b| b.cells.iter().filter(|c| c.alive))
        .map(|c| c.mass * per_kg(c.mat))
        .sum();
    cells + bodies
}

/// What a run may not get past: the chemical energy there is (a charge set off by hand counts
/// too), and, where nothing burns or goes off, the heat contact work made.
struct Limits {
    fuel_j: f64,
    /// Every bit of heat is made by contact work (`ShotReport::heat_j`): the cells, pieces and
    /// particles never hold more than that. (A cell once warmed only a thin layer of itself, and a
    /// narrow rod a strip narrower than the slice: each held more heat than it was given.)
    heat_from_contact: bool,
}

fn heat_held(b: &Books) -> f64 {
    b.cells_heat + b.bodies_heat + b.particles_heat
}

/// Runs `sim` for `seconds`, checking the books as it goes, and returns the worst share of what
/// came in that the books held (with the books at that moment), and the books at the end.
fn audit(
    what: &str,
    sim: &mut Sim,
    start: &Books,
    seconds: f64,
    limits: Limits,
) -> (f64, Books, Books) {
    let end = sim.time + seconds;
    let (mut worst, mut at_worst) = (0.0f64, Books::default());
    let mut next = sim.time;
    let mut check = |sim: &Sim| {
        let b = books(sim);
        let share = b.total() / came_in(sim, start).max(1e-9);
        if share > worst {
            worst = share;
            at_worst = b;
        }
        assert!(
            share <= 1.0 + SLACK,
            "{what}: at {:.2} ms the sim holds {:.0} J, {share:.3} of the {:.0} J that came in ({b:.0?}, chemical {:.0?})",
            sim.time * 1e3,
            b.total(),
            came_in(sim, start),
            sim.ledger
        );
        let set_free = sim.ledger.chemical_j();
        assert!(
            set_free <= (1.0 + SLACK) * limits.fuel_j + 1.0,
            "{what}: at {:.2} ms {set_free:.0} J set free, from {:.0} J of fuel and filler",
            sim.time * 1e3,
            limits.fuel_j
        );
        if limits.heat_from_contact {
            let (held, made) = (heat_held(&b) - heat_held(start), sim.report.heat_j);
            assert!(
                held <= (1.0 + SLACK) * made + 1.0,
                "{what}: at {:.2} ms it holds {held:.0} J of heat, but contact made {made:.0} J",
                sim.time * 1e3
            );
        }
    };
    while sim.time < end {
        sim.step();
        // (Often while things happen fast, then every half millisecond.)
        if sim.time >= next {
            check(sim);
            next = sim.time + (sim.time * 0.05).clamp(2e-5, 5e-4);
        }
    }
    check(sim);
    (worst, at_worst, books(sim))
}

fn report(what: &str, sim: &Sim, start: &Books, (worst, at_worst, end): (f64, Books, Books)) {
    let came = came_in(sim, start);
    let held = heat_held(&end) - heat_held(start);
    println!(
        "{what}: holds {held:.0} J of heat; contact made {:.0} J, chemical {:.0?}",
        sim.report.heat_j, sim.ledger
    );
    println!(
        "{what}: in {:.0} J (shell {:.0}, chemical {:.0}, at start {:.0}); out at most {worst:.3} of it ({:.0?}); at the end {:.3} ({:.0?})",
        came,
        sim.report.ke_fired_j,
        sim.ledger.chemical_j(),
        start.total(),
        at_worst,
        end.total() / came.max(1e-9),
        end
    );
}

fn world(cell_mm: f32, plates: Vec<PlateSpec>, dummies: Vec<DummySpec>) -> Sim {
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates,
        dummies,
        tanks: Vec::new(),
    };
    Sim::new(&GameData::embedded(), SimParams::test_range(), &setup, 1)
}

fn block(material: &str, x: f64, thickness_mm: f64) -> PlateSpec {
    PlateSpec {
        material: material.into(),
        thickness_mm,
        height_mm: 240.0,
        angle_deg: 0.0,
        center: V2::new(x, 400.0),
    }
}

fn mat(sim: &Sim, id: &str) -> u8 {
    sim.data.material_id(id).unwrap()
}

/// Shells into plates: contact, ricochet, break-up and what flies on.
#[test]
fn a_shell_makes_no_energy() {
    let data = GameData::embedded();
    let shots = [
        ("ap", "rha", 80.0, 0.0),
        ("ap", "rha", 60.0, 60.0),
        ("ap", "rha", 150.0, 0.0),
        ("apcr", "rha", 60.0, 30.0),
        ("apcbc", "hhs", 50.0, 20.0),
        ("ap", "ceramic", 40.0, 0.0),
        ("apfsds_120", "rha", 300.0, 0.0),
    ];
    for cell in cells() {
        let res = Resolution { cell_mm: cell };
        for (shell, m, mm, deg) in shots {
            let v = data.shell(shell).unwrap().muzzle_velocity;
            let spec = ScenarioSpec::single_plate(res, m, mm, deg, shell, v);
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
            let start = books(&sim);
            sim.fire(&spec.fire_command());
            let what = format!("{cell} mm, {shell} into {mm} mm {m} at {deg} deg");
            let limits = Limits {
                fuel_j: 0.0,
                heat_from_contact: true,
            };
            let r = audit(&what, &mut sim, &start, 6e-3, limits);
            report(&what, &sim, &start, r);
        }
    }
}

/// A shaped charge: its jet and slug take their energy from the charge, and dig with it.
#[test]
fn a_heat_jet_makes_no_energy() {
    let data = GameData::embedded();
    for cell in cells() {
        let res = Resolution { cell_mm: cell };
        let v = data.shell("heat_105").unwrap().muzzle_velocity;
        let mut spec = ScenarioSpec::single_plate(res, "rha", 300.0, 0.0, "heat_105", v);
        spec.aim.x -= 550.0;
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
        let start = books(&sim);
        sim.fire(&spec.fire_command());
        // (The charge heats what it bursts, as in an APHE burst: heat is not only from contact.)
        let limits = Limits {
            fuel_j: fuel_j(&sim),
            heat_from_contact: false,
        };
        let what = format!("{cell} mm, heat_105 into 300 mm rha");
        let r = audit(&what, &mut sim, &start, 6e-3, limits);
        assert!(sim.ledger.blast_j > 0.0, "{what}: it did not go off");
        report(&what, &sim, &start, r);
    }
}

/// A squash head: its pad's shock and gas take their energy from the charge, and so does the scab.
#[test]
fn a_hesh_pad_makes_no_energy() {
    let data = GameData::embedded();
    for cell in cells() {
        let res = Resolution { cell_mm: cell };
        let v = data.shell("hesh_105").unwrap().muzzle_velocity;
        let spec = ScenarioSpec::single_plate(res, "rha", 120.0, 0.0, "hesh_105", v);
        let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
        let start = books(&sim);
        sim.fire(&spec.fire_command());
        // (The charge heats what it bursts on, as in an APHE burst: heat is not only from contact.)
        let limits = Limits {
            fuel_j: fuel_j(&sim),
            heat_from_contact: false,
        };
        let what = format!("{cell} mm, hesh_105 onto 120 mm rha");
        let r = audit(&what, &mut sim, &start, 6e-3, limits);
        assert!(sim.ledger.blast_j > 0.0, "{what}: it did not go off");
        report(&what, &sim, &start, r);
    }
}

/// A burning particle or loose piece is kept at its flame and paid for once, when it is lit: so
/// no flame may hold more heat than its fuel gives.
#[test]
fn every_flame_holds_less_than_its_fuel() {
    let data = GameData::embedded();
    for m in &data.materials {
        let Some(b) = &m.burns else { continue };
        let held = m.heat_capacity as f64 * (b.flame_k - AMBIENT_K) as f64;
        let fuel = b.energy_mj_kg as f64 * 1e6;
        println!(
            "{}: flame holds {:.2} MJ/kg of {:.2}",
            m.id,
            held / 1e6,
            fuel / 1e6
        );
        assert!(
            held < fuel,
            "{}: {held} J/kg at its flame, {fuel} J/kg in it",
            m.id
        );
    }
}

/// Fast fragments into a plate, with no shell.
#[test]
fn fragments_make_no_energy() {
    for cell in cells() {
        let mut sim = world(
            cell,
            vec![block("rha", 800.0, 30.0), block("mild_steel", 1000.0, 10.0)],
            Vec::new(),
        );
        let rha = mat(&sim, "rha");
        for n in 0..60 {
            let at = V2::new(500.0 + (n % 6) as f64 * 15.0, 300.0 + (n / 6) as f64 * 20.0);
            let v = V2::new(900.0 + 25.0 * n as f64, 40.0 * ((n % 5) as f64 - 2.0));
            sim.spawn_debris(
                at,
                v,
                0.004 + 0.001 * (n % 4) as f32,
                rha,
                500.0,
                DebrisKind::Spall,
            );
        }
        let start = books(&sim);
        let what = format!("{cell} mm, fragments");
        let limits = Limits {
            fuel_j: 0.0,
            heat_from_contact: true,
        };
        let r = audit(&what, &mut sim, &start, 3e-3, limits);
        report(&what, &sim, &start, r);
    }
}

/// A charge between a wall and loose pieces, particles and a dummy.
#[test]
fn a_blast_makes_no_energy() {
    for cell in cells() {
        for kg in [0.05, 0.5] {
            let plates = vec![
                block("rha", 1500.0, 30.0),
                block("mild_steel", 2300.0, 20.0),
            ];
            let dummy = DummySpec {
                role: "loader".into(),
                pose: "standing".into(),
                cut: Cut::SideOn,
                at: V2::new(2900.0, 20.0),
            };
            let mut sim = world(cell, plates, vec![dummy]);
            let at = V2::new(1900.0, 420.0);
            sim.add_block(at + V2::new(60.0, 60.0), 6, 4, "rha", V2::ZERO);
            sim.add_block(at + V2::new(-80.0, 150.0), 5, 5, "mild_steel", V2::ZERO);
            let rha = mat(&sim, "rha");
            for n in 0..200 {
                let p = at + V2::from_angle(n as f64 * 0.7) * (40.0 + 2.0 * n as f64);
                sim.spawn_debris(p, V2::ZERO, 0.002, rha, 293.0, DebrisKind::Spall);
            }
            let start = books(&sim);
            let fuel = fuel_j(&sim) + kg * 4.2e6;
            let explosive = mat(&sim, "explosive");
            sim.explode(at, kg, explosive, &[]);
            let what = format!("{cell} mm, {kg} kg charge");
            let limits = Limits {
                fuel_j: fuel,
                heat_from_contact: false,
            };
            let r = audit(&what, &mut sim, &start, 0.03, limits);
            assert!(sim.ledger.blast_j > 0.0, "{what}: nothing went off");
            report(&what, &sim, &start, r);
        }
    }
}

/// Fuel and propellant burning beside steel, until they are gone.
#[test]
fn a_fire_makes_no_energy() {
    for cell in cells() {
        for fuel in ["propellant", "fuel"] {
            let plates = vec![
                block(fuel, 800.0, 40.0),
                block("rha", 844.0, 48.0),
                block("rha", 758.0, 40.0),
            ];
            let mut sim = world(cell, plates, Vec::new());
            let start = books(&sim);
            let had = fuel_j(&sim);
            let limits = Limits {
                fuel_j: had,
                heat_from_contact: false,
            };
            let (i, j) = sim.grid.cell_at(785.0, 400.0).unwrap();
            sim.ignite(sim.grid.idx(i, j));
            let what = format!("{cell} mm, {fuel} fire");
            let seconds = if fuel == "fuel" { 6.0 } else { 1.0 };
            let r = audit(&what, &mut sim, &start, seconds, limits);
            assert!(!sim.on_fire(), "{what}: still burning");
            assert!(
                fuel_j(&sim) < 0.05 * had,
                "{what}: {:.0} of {had:.0} J left",
                fuel_j(&sim)
            );
            report(&what, &sim, &start, r);
        }
    }
}

/// A shell into the Panzer IV's ammunition: it cooks off, with the crew inside.
#[test]
fn a_cook_off_makes_no_energy() {
    let data = GameData::embedded();
    for cell in cells() {
        let section = &data.tank("hartmann").unwrap().front;
        let at = V2::new(3000.0, 8.0);
        let mut racks = section.modules.iter();
        let rack = racks.find(|m| m.kind == ModuleKind::AmmoRack).unwrap();
        let (lo, hi) = rack.shape.bbox();
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: Vec::new(),
            dummies: section.dummies(Facing::Front, at),
            tanks: vec![TankSpec {
                tank: "hartmann".into(),
                facing: Facing::Front,
                at,
                crew: Vec::new(),
            }],
        };
        let mut s = Session::new(&data, SimParams::test_range(), &setup, 3);
        let start = books(&s.sim);
        let limits = Limits {
            fuel_j: fuel_j(&s.sim),
            heat_from_contact: false,
        };
        let shot = DirectShot {
            // (Uncapped AP much faster than this shatters on the front plate at 2 mm.)
            velocity: 1000.0,
            direction_deg: 0.0,
            yaw_deg: 0.0,
            // Low through the nose under the gearbox, clear of the joint with the belly plate.
            aim: V2::new((lo.x + hi.x) * 0.5, lo.y + 100.0) + at,
        };
        let mut cmd = shot.fire_command("ap");
        cmd.pos_mm.x = 2500.0;
        s.fire(&cmd);
        let what = format!("{cell} mm, cook-off");
        let r = audit(&what, &mut s.sim, &start, 0.3, limits);
        assert!(s.sim.cooked_off(0), "{what}: it did not cook off");
        report(&what, &s.sim, &start, r);
    }
}

/// APHE bursting behind a plate, among the crew, and one stuck in a plate.
#[test]
fn an_aphe_burst_makes_no_energy() {
    let data = GameData::embedded();
    for cell in cells() {
        for (file, text) in [
            (
                "aphe_behind",
                include_str!("../examples/setups/aphe_behind.ron"),
            ),
            (
                "aphe_stuck",
                include_str!("../examples/setups/aphe_stuck.ron"),
            ),
        ] {
            let mut setup = SavedSetup::from_ron(text).unwrap();
            setup.range.resolution = Resolution { cell_mm: cell };
            let params = SimParams {
                window_w_mm: 2400.0,
                window_h_mm: 2000.0,
                ..Default::default()
            };
            let mut sim = setup.start(&data, params).unwrap();
            // (Fired already: the books at the start are those of the world without the shell.)
            let mut start = books(&sim);
            start.bodies = 0.0;
            let limits = Limits {
                fuel_j: fuel_j(&sim),
                heat_from_contact: false,
            };
            let what = format!("{cell} mm, {file}");
            let r = audit(&what, &mut sim, &start, 0.01, limits);
            assert!(sim.ledger.blast_j > 0.0, "{what}: it did not go off");
            report(&what, &sim, &start, r);
        }
    }
}

/// A round without a fuze in mid-air, struck by an AP shot: its filler goes off from the blow.
#[test]
fn a_struck_round_makes_no_energy() {
    let mut data = GameData::embedded();
    let mut dud = data.shell("aphe").unwrap().clone();
    dud.id = "aphe_dud".into();
    dud.fuze = None;
    data.shells.push(dud);
    for cell in cells() {
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        for (shell, x, speed) in [("aphe_dud", 2000.0, 1e-3), ("ap", 1500.0, 650.0)] {
            let cmd = overmatch_core::FireCommand {
                shell: shell.into(),
                pos_mm: V2::new(x, 1500.0),
                vel: V2::new(speed, 0.0),
                yaw_deg: 0.0,
            };
            assert!(sim.fire(&cmd));
        }
        // (The shot is counted as fired; the round it strikes barely moves.)
        let mut start = books(&sim);
        start.bodies = 0.0;
        let limits = Limits {
            fuel_j: fuel_j(&sim),
            heat_from_contact: false,
        };
        let what = format!("{cell} mm, a struck round");
        let r = audit(&what, &mut sim, &start, 0.01, limits);
        assert!(sim.ledger.blast_j > 0.0, "{what}: it did not go off");
        report(&what, &sim, &start, r);
    }
}

/// Charges in mid-air, with nothing anchored: one in a case heavier on one side, and a bare one
/// with loose pieces on one side of it; particles lie on the other side of both. Everything that flies off, with the gas
/// (`Ledger::gas_n_s`: no matter in the sim, but it carries what it does not give away), adds up
/// to no momentum.
#[test]
fn a_blast_in_empty_space_keeps_momentum() {
    for cell in cells() {
        for cased in [true, false] {
            let mut sim = world(cell, Vec::new(), Vec::new());
            let (explosive, steel) = (mat(&sim, "explosive"), mat(&sim, "rha"));
            let at = V2::new(2000.0, 1500.0);
            // (Close enough that the blast and the case's fragments crack them.)
            sim.add_block(at + V2::new(90.0, 20.0), 6, 4, "rha", V2::ZERO);
            sim.add_block(at + V2::new(60.0, -110.0), 3, 5, "mild_steel", V2::ZERO);
            sim.add_block(at + V2::new(150.0, 120.0), 2, 2, "rha", V2::ZERO);
            // (Above and to the left, clear of the pieces.)
            for n in 0..60 {
                let p = at + V2::from_angle(1.9 + 0.02 * n as f64) * (80.0 + 3.0 * n as f64);
                sim.spawn_debris(p, V2::ZERO, 0.003, steel, 293.0, DebrisKind::Spall);
            }
            let case: Vec<_> = (0..40)
                .filter(|_| cased)
                .map(|n| {
                    let a = n as f64 * std::f64::consts::TAU / 40.0;
                    overmatch_core::Casing {
                        at: at + V2::from_angle(a) * 35.0,
                        mat: steel,
                        // (The nose end, to the right, is thicker.)
                        kg: 0.03 + 0.04 * (1.0 + a.cos()),
                        vel: V2::ZERO,
                    }
                })
                .collect();
            sim.explode(at, 0.2, explosive, &case);
            let momentum = |sim: &Sim| {
                let d = sim.debris.iter().filter(|d| d.alive);
                let d = d.map(|d| V2::new(d.vx as f64, d.vy as f64) * d.mass as f64);
                let b = sim
                    .bodies
                    .iter()
                    .filter(|b| b.alive)
                    .map(|b| b.vel * b.mass);
                d.chain(b).fold(sim.ledger.gas_n_s, |s, p| s + p)
            };
            let mut trail = vec![(0.0, momentum(&sim))];
            // (Gravity pulls on it all the while: left out by looking at the sideways part too.)
            let end = sim.time + 2e-3;
            while sim.time < end {
                sim.step();
                if trail.len() < 40 && sim.steps.is_multiple_of(20) {
                    trail.push((sim.time * 1e3, momentum(&sim)));
                }
            }
            let cracked = sim
                .events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::ChunkFracture { .. }))
                .count();
            let worst = trail.iter().map(|(_, p)| p.len()).fold(0.0, f64::max);
            let (mut p, mut size) = (sim.ledger.gas_n_s, sim.ledger.gas_n_s.len());
            let mut things = 0.0;
            let mut add = |m: f64, v: V2| {
                p = p + v * m;
                size += m * v.len();
                things += m * v.len();
            };
            for d in sim.debris.iter().filter(|d| d.alive) {
                add(d.mass as f64, V2::new(d.vx as f64, d.vy as f64));
            }
            for b in sim.bodies.iter().filter(|b| b.alive) {
                add(b.mass, b.vel);
            }
            // (Gravity pulls on it all for the whole time.)
            let kg: f64 = sim
                .debris
                .iter()
                .filter(|d| d.alive)
                .map(|d| d.mass as f64)
                .sum::<f64>()
                + sim
                    .bodies
                    .iter()
                    .filter(|b| b.alive)
                    .map(|b| b.mass)
                    .sum::<f64>();
            let fell = V2::new(0.0, -9.81 * kg * 2e-3);
            let left = p - fell;
            let case = if cased { "in a case" } else { "bare" };
            println!(
                "{cell} mm, {case}: momentum {:.4} of {size:.1} N s moved (pieces and particles {things:.1}, gas {:.1}; worst on the way {worst:.3} N s; {cracked} cracks)",
                left.len() / size,
                sim.ledger.gas_n_s.len()
            );
            assert!(
                things > 0.0 && cracked > 0,
                "{cell} mm, cased {cased}: nothing moved or cracked"
            );
            assert!(
                worst <= 0.01 * size,
                "{cell} mm, cased {cased}: {worst} N s on the way"
            );
            assert!(
                left.len() <= 0.01 * size,
                "{cell} mm, {case}: {left:?} of {size:.1} N s"
            );
        }
    }
}
