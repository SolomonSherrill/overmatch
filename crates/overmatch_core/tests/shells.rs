//! Shells beyond plain AP and APCR: head-on calibration and what each is there for. Every test runs
//! at every resolution preset, like those in physics.rs.

use overmatch_core::calibration::{ballistic_limit, empirical_mm};
use overmatch_core::range::LENGTH_MM;
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{
    CrewState, Cut, DummySpec, EventKind, FireCommand, GameData, Gun, Resolution, ShotReport, Sim,
    SimParams, V2,
};

/// Standard.
fn presets() -> Vec<Resolution> {
    overmatch_core::testing::presets()
}

/// 0 degree limit at 75% and 100% of the muzzle velocity, against the empirical formula for that
/// kind of shell, at every preset.
fn calibrated(shells: &[&str], tolerance: f64) {
    let data = GameData::embedded();
    let params = SimParams::default();
    let mut off = Vec::new();
    for res in overmatch_core::testing::cross_check() {
        for &shell in shells {
            for f in [0.75, 1.0] {
                let v = f * data.shell(shell).expect("shell").muzzle_velocity;
                let formula = empirical_mm(&data, shell, v);
                let (lo, hi) = (0.5 * formula, 1.6 * formula);
                let mm = ballistic_limit(&data, &params, res, shell, v, lo, hi, 7);
                let err = mm / formula - 1.0;
                let cell = res.cell_mm;
                let line = format!(
                    "{shell} at {v:.0} m/s, {cell} mm cells: {mm:.1} mm, formula {formula:.1} ({:+.1}%)",
                    100.0 * err
                );
                println!("{line}");
                if err.abs() > tolerance {
                    off.push(line);
                }
            }
        }
    }
    assert!(off.is_empty(), "off by more than {tolerance}: {off:#?}");
}

const SHOTS: u64 = 12;

/// Shots at a plate that differ a little in yaw and aim.
fn series(
    data: &GameData,
    res: Resolution,
    shell: &str,
    (mat, mm): (&str, f64),
    v: f64,
) -> Vec<ShotReport> {
    let one = |k: u64| {
        let mut spec = ScenarioSpec::single_plate(res, mat, mm, 0.0, shell, v);
        spec.setup.plates[0].height_mm = LENGTH_MM.1;
        (spec.seed, spec.yaw_deg) = (1 + k, (k as f64 + 0.5) / SHOTS as f64 - 0.5);
        spec.aim.y += 8.0 * ((k * 5 % SHOTS) as f64 / SHOTS as f64 - 0.5);
        run_with(data, &SimParams::default(), &spec).0
    };
    // (Each shot a sim of its own, side by side.)
    overmatch_core::testing::par_map((0..SHOTS).collect(), one)
}

/// How many of them broke their nose (or worse).
fn broken(runs: &[ShotReport]) -> usize {
    let lost = |r: &&ShotReport| r.penetrator_mass_frac < 0.85;
    runs.iter().filter(lost).count()
}

/// Capped shot of which nothing was published (the others are held to their figures in
/// references.rs): De Marre's estimate, with its constant fitted to the firing trials of the M79.
#[test]
fn capped_shot_matches_demarre_head_on() {
    calibrated(&["apc"], 0.15);
}

/// The cap keeps the nose of the shot from breaking, on a hard face and on thick RHA hit fast: in every
/// case more often than not having one, and by far over all of them. (Not on a hard face of 100 mm at
/// 950 m/s: that breaks every nose of AP and APC, and at 4 mm cells of APCBC.)
#[test]
fn a_cap_saves_the_nose() {
    const CAPPED: [&str; 2] = ["apc", "apcbc"];
    let data = GameData::embedded();
    for res in presets() {
        let mut all = [0; 1 + CAPPED.len()];
        for (mat, mm, v) in [
            ("face_hardened", 80.0, 760.0),
            ("face_hardened", 80.0, 950.0),
            ("face_hardened", 100.0, 760.0),
            ("rha", 100.0, 950.0),
        ] {
            let of = |s: &str| broken(&series(&data, res, s, (mat, mm), v));
            let bare = of("ap");
            println!("{res:?}: {mm} mm of {mat} at {v} m/s broke {bare} noses of AP");
            all[0] += bare;
            for (n, shell) in CAPPED.into_iter().enumerate() {
                let capped = of(shell);
                println!("{res:?}: {mm} mm of {mat} at {v} m/s broke {capped} of {shell}");
                assert!(capped < bare, "{res:?}: {shell} {capped}, AP {bare}");
                all[1 + n] += capped;
            }
        }
        assert!(all[1..].iter().all(|n| 2 * n < all[0]), "{res:?}: {all:?}");
    }
}

/// Speed at which a shell fired by the standard gun arrives, m/s.
fn arrives(data: &GameData, shell: &str, range_m: f64) -> f64 {
    let shell = data.shell(shell).expect("shell");
    let mut gun = Gun {
        range_m,
        height_m: 2.0,
        aim_mm: 2000.0,
        aim_x_mm: 0.0,
        elevation_deg: 0.0,
    };
    gun.solve_aim(shell);
    gun.flight(shell).velocity.len()
}

/// The ballistic cap makes the blunt capped shot slippery again.
#[test]
fn a_ballistic_cap_keeps_the_speed_up() {
    let data = GameData::embedded();
    let [ap, apc, apcbc] = ["ap", "apc", "apcbc"].map(|s| {
        let v = arrives(&data, s, 1500.0);
        (v, v / data.shell(s).expect("shell").muzzle_velocity)
    });
    println!("left of the speed at 1500 m: AP {ap:.2?}, APC {apc:.2?}, APCBC {apcbc:.2?}");
    assert!(apcbc.0 > 1.05 * apc.0 && apcbc.1 > 1.05 * apc.1);
    assert!(ap.1 > apc.1, "a blunt cap costs speed");
}

/// A shot through a plate with four people behind it, and what it did to them: how many are out of
/// action, and how much of them is destroyed, mm^2.
fn crew_behind(data: &GameData, res: Resolution, shell: &str, mm: f64, up: f64) -> (usize, f64) {
    let v = data.shell(shell).expect("shell").muzzle_velocity;
    let mut spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, shell, v);
    let plate = &mut spec.setup.plates[0];
    (plate.center, plate.height_mm) = (V2::new(500.0, 1000.0), 2000.0);
    for (x, pose) in [
        (1000.0, "standing"),
        (1400.0, "seated"),
        (1800.0, "standing"),
        (2200.0, "seated"),
    ] {
        spec.setup.dummies.push(DummySpec {
            role: "none".into(),
            pose: pose.into(),
            cut: Cut::SideOn,
            at: V2::new(x, 0.0),
        });
    }
    (spec.aim, spec.settle_s) = (V2::new(500.0, up), 4e-3);
    let params = SimParams {
        window_w_mm: 3000.0,
        window_h_mm: 2100.0,
        ..SimParams::default()
    };
    let (_, sim) = run_with(data, &params, &spec);
    assert_eq!(went_off(&sim), (shell == "aphe") as usize);
    let d = &sim.crew.dummies;
    let down = d.iter().filter(|d| d.state == CrewState::Incapacitated);
    let lost = d.iter().flat_map(|d| &d.parts).map(|p| p.lost.all).sum();
    (down.count(), lost)
}

fn went_off(sim: &Sim) -> usize {
    let bang = |e: &&overmatch_core::SimEvent| matches!(e.kind, EventKind::Explosion { .. });
    sim.events.iter().filter(bang).count()
}

/// What APHE is for: it is as good as AP up to the inside of the armor, and far worse in there.
#[test]
fn aphe_hurts_the_crew_more_than_ap() {
    let data = GameData::embedded();
    for res in presets() {
        let all = |shell: &str| {
            let shots = [700.0, 1200.0, 1900.0].map(|up| crew_behind(&data, res, shell, 40.0, up));
            let sum = shots.iter().fold((0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
            println!("{res:?}: {shell} {shots:.0?}");
            sum
        };
        let (ap, aphe) = (all("ap"), all("aphe"));
        assert!(
            aphe.0 >= ap.0 && aphe.1 > 2.0 * ap.1,
            "{res:?}: AP {ap:?}, APHE {aphe:?}"
        );
    }
}

/// The delay decides where it goes off: behind a plate that it gets through, in one that it does not.
#[test]
fn the_fuze_waits() {
    let data = GameData::embedded();
    let delay = data
        .shell("aphe")
        .expect("shell")
        .fuze
        .expect("fuze")
        .delay_ms;
    for res in presets() {
        for (mm, through) in [(40.0, true), (160.0, false)] {
            let mut spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, "aphe", 760.0);
            spec.settle_s = 2e-3;
            let (r, sim) = run_with(&data, &SimParams::default(), &spec);
            let bang =
                |e: &&overmatch_core::SimEvent| matches!(e.kind, EventKind::Explosion { .. });
            let bang = sim.events.iter().find(bang).expect("it goes off");
            let late = 1e3 * (bang.time - r.first_contact_s.expect("contact"));
            let behind = bang.pos.x - (spec.setup.plates[0].center.x + 0.5 * mm);
            println!(
                "{res:?}: {mm} mm, {:?}: after {late:.2} ms, {behind:.0} mm behind",
                r.outcome
            );
            assert!((late - delay).abs() < 0.1, "{late} ms");
            assert_eq!(behind > 0.0, through, "{behind} mm behind {mm} mm");
        }
    }
}

/// Whatever it touches first sets the fuze running: with no plate in the way, someone or the ground.
#[test]
fn the_fuze_feels_people_and_the_ground() {
    let data = GameData::embedded();
    for res in presets() {
        for someone in [true, false] {
            let mut spec = ScenarioSpec::single_plate(res, "rha", 40.0, 0.0, "aphe", 760.0);
            spec.setup.plates.clear();
            if someone {
                spec.setup.dummies.push(DummySpec {
                    role: "none".into(),
                    pose: "standing".into(),
                    cut: Cut::SideOn,
                    at: V2::new(1200.0, 0.0),
                });
            }
            let params = SimParams {
                window_w_mm: 4000.0,
                window_h_mm: 2100.0,
                ..SimParams::default()
            };
            let mut sim = Sim::new(&data, params, &spec.setup, 1);
            sim.fire(&FireCommand {
                shell: "aphe".into(),
                pos_mm: V2::new(600.0, if someone { 1300.0 } else { 500.0 }),
                vel: V2::new(700.0, if someone { 0.0 } else { -300.0 }),
                yaw_deg: if someone { 0.0 } else { -23.2 },
            });
            // (It has touched something once anything but the air slows it down.)
            let speed = sim.bodies[0].vel.len();
            let mut met = None;
            while went_off(&sim) == 0 && sim.time < 6e-3 {
                sim.step();
                if sim.bodies[0].vel.len() < speed - 1.0 {
                    met.get_or_insert(sim.time);
                }
            }
            let late = 1e3 * (sim.time - met.expect("it meets something"));
            println!("{res:?}, someone there {someone}: {late:.2} ms after");
            assert_eq!(went_off(&sim), 1, "{res:?}, someone there: {someone}");
            let delay = data.shell("aphe").unwrap().fuze.unwrap().delay_ms;
            assert!((late - delay).abs() < 0.1, "{res:?}, {someone}: {late} ms");
        }
    }
}

/// Going off gives out no more than the charge had, and pushes nothing along as a whole: what flies
/// forward and what flies back make up for each other, whether the shell is in flight or stuck.
#[test]
fn a_burst_gives_out_no_more_than_the_charge() {
    let data = GameData::embedded();
    for res in presets() {
        for mm in [10.0, 40.0, 160.0] {
            let spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, "aphe", 760.0);
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
            sim.fire(&spec.fire_command());
            let motion = |sim: &Sim| {
                let (mut j, mut ns) = (sim.kinetic_energy_j(), V2::ZERO);
                for b in sim.bodies.iter().filter(|b| b.alive) {
                    ns = ns + b.vel * b.mass;
                }
                for d in sim.debris.iter().filter(|d| d.alive) {
                    j += 0.5 * (d.mass * d.speed() * d.speed()) as f64;
                    ns = ns + V2::new(d.vx as f64, d.vy as f64) * d.mass as f64;
                }
                (j, ns)
            };
            let mut before = motion(&sim);
            while went_off(&sim) == 0 {
                before = motion(&sim);
                sim.step();
            }
            let after = motion(&sim);
            let charge = sim.events.iter().find_map(|e| match e.kind {
                EventKind::Explosion { energy_j, .. } => Some(energy_j),
                _ => None,
            });
            let charge = charge.expect("it went off");
            let (gain, pushed) = (after.0 - before.0, (after.1 - before.1).len());
            println!(
                "{res:?}, {mm} mm: charge {:.0} kJ, {:.0} kJ of motion, {:.0} -> {:.0} N s",
                1e-3 * charge,
                1e-3 * gain,
                before.1.len(),
                after.1.len()
            );
            assert!(gain > 0.2 * charge && gain < charge, "{gain} J of {charge}");
            // (Of close to 5000. What is there of it is what the gas pushes on in the same step.)
            assert!(pushed < 30.0, "{pushed} N s from nowhere");
        }
    }
}

/// A thin heavy rod hardly slows down on its way; the light body of APCR does.
#[test]
fn long_rods_beat_apcr_by_more_the_further_away() {
    let data = GameData::embedded();
    let params = SimParams::default();
    for res in presets() {
        let through = |(shell, range_m): (&str, f64)| {
            let v = arrives(&data, shell, range_m);
            let formula = empirical_mm(&data, shell, v);
            let (lo, hi) = (0.4 * formula, 1.8 * formula);
            ballistic_limit(&data, &params, res, shell, v, lo, hi, 7)
        };
        // (All six limits side by side.)
        let shells = ["apcr", "apfsds_120", "apfsds_125"];
        let cases = shells
            .iter()
            .flat_map(|&s| [(s, 500.0), (s, 2000.0)])
            .collect();
        let mm = overmatch_core::testing::par_map(cases, through);
        let at = |n: usize| [mm[2 * n], mm[2 * n + 1]];
        let apcr = at(0);
        for (n, rod) in ["apfsds_120", "apfsds_125"].into_iter().enumerate() {
            let far = at(1 + n);
            println!("{res:?}: at 500 and 2000 m {rod} {far:.0?} mm, APCR {apcr:.0?} mm");
            assert!(
                far[1] - apcr[1] > far[0] - apcr[0],
                "{res:?}: {far:?}, {apcr:?}"
            );
            assert!(
                far[1] / apcr[1] > far[0] / apcr[0],
                "{res:?}: {far:?}, {apcr:?}"
            );
        }
    }
}

/// How deep a rod gets into a block too thick for it, with its axis this far off the way it flies:
/// the most of two slightly different shots, mm.
fn rod_depth(data: &GameData, res: Resolution, yaw_deg: f64) -> f64 {
    let mm = 700.0;
    let mut depths = Vec::new();
    for k in 0..2u64 {
        let mut spec = ScenarioSpec::single_plate(res, "rha", mm, 0.0, "apfsds_120", 1650.0);
        spec.setup.plates[0].center.x += 0.5 * (mm - 400.0);
        let front = spec.setup.plates[0].center.x - 0.5 * mm;
        spec.seed = 1 + k;
        spec.yaw_deg = yaw_deg + 0.2 * k as f64;
        let mut sim = Sim::new(data, SimParams::default(), &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let id = sim.bodies.iter().find(|b| b.primary).expect("fired").id;
        let mut deepest = 0.0f64;
        while sim.time < 2e-3 {
            sim.step();
            let Some(b) = sim.bodies.iter().find(|b| b.id == id && b.alive) else {
                break;
            };
            if b.vel.len() < 50.0 || b.mass < 0.08 {
                break;
            }
            deepest = deepest.max(b.nose_world().x - front);
        }
        depths.push(deepest);
    }
    depths.iter().sum::<f64>() / depths.len() as f64
}

/// A long rod that comes in yawed digs a wider, shallower hole: a few degrees cost it much of its
/// depth.
#[test]
fn yaw_costs_a_long_rod_depth() {
    let data = GameData::embedded();
    for res in presets() {
        let straight = rod_depth(&data, res, 0.0);
        let yawed = rod_depth(&data, res, 5.0);
        println!("{res:?}: {straight:.0} mm straight, {yawed:.0} mm at 5 degrees of yaw");
        assert!(
            yawed < 0.9 * straight,
            "{res:?}: {straight} mm, {yawed} mm yawed"
        );
    }
}

/// Every round is drawn the right way round, as the cells come out at every preset: the nose
/// (towards +a) narrower than the base, caps and windshields ahead of the penetrator's middle, a
/// shaped charge's cone with its apex back towards the charge and its mouth to the front, and a
/// tracer's cavity in the base.
#[test]
fn every_round_points_the_right_way() {
    use overmatch_core::Resolution;
    use overmatch_core::shell::build_cells;
    let data = GameData::embedded();
    // (Any filler that goes off: a liner lies against the charge whatever it is.)
    let charge = |m| data.mat(m).detonates.is_some();
    for (_, cell) in Resolution::PRESETS {
        let cell = cell as f64;
        for def in &data.shells {
            let at = format!("{} at {cell} mm", def.id);
            let cells = build_cells(def, &data, cell);
            let (ka0, ka1) = (
                cells.iter().map(|c| c.ka).min().unwrap(),
                cells.iter().map(|c| c.ka).max().unwrap(),
            );
            let wide = |ka: i32| {
                let col = cells.iter().filter(|c| c.ka == ka);
                col.map(|c| c.b.abs() + 0.5 * cell).fold(0.0, f64::max)
            };
            assert!(
                wide(ka1) < wide(ka0),
                "{at}: its nose is wider than its base"
            );
            let pen: Vec<_> = cells.iter().filter(|c| c.penetrator).collect();
            let middle = pen.iter().map(|c| c.a).sum::<f64>() / pen.len() as f64;
            for e in def.legend.iter().filter(|e| e.cap || e.ballistic_cap) {
                let m = data.material_id(&e.material).unwrap();
                let caps = cells.iter().filter(|c| c.mat == m && !c.penetrator);
                assert!(caps.clone().count() > 0, "{at}: no cells of its cap");
                assert!(
                    caps.clone().all(|c| c.a > middle),
                    "{at}: a cap behind the middle"
                );
            }
            // A liner: metal that makes a jet, lying against the charge.
            let touches = |c: &&overmatch_core::shell::ShellCell| {
                cells
                    .iter()
                    .any(|f| charge(f.mat) && (f.ka - c.ka).abs() <= 1 && (f.kb - c.kb).abs() <= 1)
            };
            let jets = |c: &&overmatch_core::shell::ShellCell| data.mat(c.mat).jet.is_some();
            let liner: Vec<_> = cells.iter().filter(jets).filter(touches).collect();
            if liner.len() > 3 {
                let r_max = liner.iter().map(|c| c.b.abs()).fold(0.0, f64::max);
                let mean_a = |inner: bool| {
                    let near = liner.iter().filter(|c| (c.b.abs() < 0.3 * r_max) == inner);
                    let (s, n) = near.fold((0.0, 0), |(s, n), c| (s + c.a, n + 1));
                    s / n.max(1) as f64
                };
                println!(
                    "{at}: cone of {} cells, apex {:.0} mm, rim {:.0} mm from the base",
                    liner.len(),
                    mean_a(true),
                    mean_a(false)
                );
                assert!(
                    mean_a(true) < mean_a(false),
                    "{at}: its cone points forward (apex {:.0} mm, rim {:.0} mm)",
                    mean_a(true),
                    mean_a(false)
                );
            }
            if def.profile.as_ref().is_some_and(|p| p.tracer.is_some()) {
                let base_on_axis = cells.iter().any(|c| c.ka == ka0 && c.b.abs() < 0.5 * cell);
                assert!(!base_on_axis, "{at}: no tracer cavity in its base");
            }
        }
    }
}
