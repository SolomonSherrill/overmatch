//! Where debris comes from and how fast it may be. Every test runs at every preset.

use overmatch_core::debris::DebrisKind;
use overmatch_core::events::EventKind;
use overmatch_core::geom::V2;
use overmatch_core::range::PlateSpec;
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};

/// Every preset (Standard alone in the quick tier).
fn presets() -> impl Iterator<Item = Resolution> {
    overmatch_core::testing::presets().into_iter()
}

/// Shell, plate material, thickness, angle.
const SHOTS: [(&str, &str, f64, f64); 12] = [
    ("ap", "rha", 20.0, 0.0),
    ("ap", "rha", 60.0, 0.0),
    ("ap", "rha", 80.0, 30.0),
    ("ap", "rha", 60.0, 60.0),
    ("ap", "rha", 150.0, 0.0),
    ("ap", "hhs", 40.0, 45.0),
    ("ap", "ceramic", 40.0, 0.0),
    ("ap", "mild_steel", 60.0, 20.0),
    ("ap", "cast_steel", 70.0, 10.0),
    ("apcr", "rha", 80.0, 0.0),
    ("apcr", "rha", 60.0, 50.0),
    ("apcr", "ceramic", 30.0, 30.0),
];

/// No particle carries more kinetic energy than the event that made it could supply, which
/// is its own mass moving as fast as the fastest thing that threw it (`source_speed`); the
/// guard that would slow such a particle down never has to act; no source is itself faster
/// than anything that moved before the step; and the energy of everything that moves never
/// exceeds what the shell brought.
#[test]
fn debris_carries_no_more_energy_than_its_event_supplies() {
    let data = GameData::embedded();
    for res in presets() {
        let (mut pieces, mut worst_share) = (0, 0.0f64);
        for (shell, mat, mm, deg) in SHOTS {
            let v = data.shell(shell).unwrap().muzzle_velocity;
            let mut spec = ScenarioSpec::single_plate(res, mat, mm, deg, shell, v);
            // A second plate behind: pieces hit things again.
            spec.setup.plates.push(PlateSpec {
                material: "rha".into(),
                thickness_mm: 15.0,
                height_mm: 600.0,
                angle_deg: 0.0,
                center: spec.aim + V2::new(350.0, 0.0),
            });
            let what = format!("{res:?} {shell} into {mm} mm {mat} at {deg} deg");
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
            sim.fire(&spec.fire_command());
            let mut seen = 0;
            while sim.time < 0.03 && sim.report.decided_at_s.is_none_or(|t| sim.time < t + 4e-3) {
                let live = |s: &Sim| {
                    let b = s.bodies.iter().filter(|b| b.alive).map(|b| b.top_speed());
                    let d = s
                        .debris
                        .iter()
                        .filter(|d| d.alive)
                        .map(|d| d.speed() as f64);
                    b.chain(d).fold(0.0, f64::max)
                };
                let fastest = live(&sim);
                sim.step();
                let mut new = 0;
                for d in sim.debris.iter().filter(|d| d.id > seen) {
                    new = new.max(d.id);
                    pieces += 1;
                    let m = d.mass as f64;
                    let ke = 0.5 * m * (d.speed() as f64).powi(2);
                    let supply = 0.5 * m * (d.source_speed as f64).powi(2);
                    assert!(
                        ke <= supply * 1.01 + 1e-3,
                        "{what}: {:?} of {m:.4} kg with {ke:.0} J, supplied {supply:.0} J",
                        d.kind
                    );
                    // A light piece knocked by a heavy one leaves up to 1.2x as fast, and can
                    // knock a lighter one in the same step. A long piece pushed off-centre
                    // turns its speed into spin, with its end up to twice as fast. Waves in
                    // the plate move material at up to about 150 m/s.
                    assert!(
                        d.source_speed as f64 <= 2.0 * fastest + 150.0,
                        "{what}: {:?} source {:.0} m/s (moves {:.0}, {:.4} kg, t {:.1} us, from {:.0},{:.0}), but nothing moved faster than {fastest:.0}",
                        d.kind,
                        d.source_speed,
                        d.speed(),
                        d.mass,
                        sim.time * 1e6,
                        d.ox,
                        d.oy
                    );
                }
                seen = seen.max(new);
                let debris_j: f64 = sim
                    .debris
                    .iter()
                    .filter(|d| d.alive)
                    .map(|d| 0.5 * d.mass as f64 * (d.speed() as f64).powi(2))
                    .sum();
                let share = (sim.kinetic_energy_j() + debris_j) / sim.report.ke_fired_j;
                worst_share = worst_share.max(share);
                assert!(
                    share <= 1.001,
                    "{what}: moving energy is {share:.3} of the shell's"
                );
            }
            let trips: Vec<_> = sim
                .events
                .iter()
                .filter(|e| matches!(e.kind, EventKind::DebrisGuard { .. }))
                .collect();
            assert!(trips.is_empty(), "{what}: guard tripped: {:?}", trips[0]);
        }
        println!(
            "{res:?}: {pieces} particles, moving energy at most {worst_share:.3} of the shell's"
        );
    }
}

/// Plate material pushed ahead of the nose comes free at the plate's rear face (within about a
/// calibre of it, not a shell length further on), outside every body, and flies on away from
/// the plate. (Over several shots: behind a single one there are few enough pieces for one to
/// decide it.)
#[test]
fn pushed_material_leaves_at_the_rear_face() {
    const SHOTS: u64 = 8;
    let data = GameData::embedded();
    for res in presets() {
        for (shell, mm, deg) in [("ap", 60.0, 0.0), ("ap", 40.0, 35.0), ("apcr", 60.0, 0.0)] {
            let v = data.shell(shell).unwrap().muzzle_velocity;
            let spec = ScenarioSpec::single_plate(res, "rha", mm, deg, shell, v);
            let plate = &spec.setup.plates[0];
            // Distance behind the rear face, and speed away from it.
            let away = -plate.front_normal();
            let behind = |p: V2| (p - plate.center).dot(away) - 0.5 * mm;
            let (mut kg, mut far, mut back) = (0.0, 0.0, 0.0);
            for seed in 1..=SHOTS {
                let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, seed);
                sim.fire(&spec.fire_command());
                let mut seen = 0;
                while sim.time < 0.02 && sim.report.decided_at_s.is_none_or(|t| sim.time < t + 1e-3)
                {
                    sim.step();
                    let mut new = seen;
                    for d in sim.debris.iter().filter(|d| d.id > seen) {
                        new = new.max(d.id);
                        let born = behind(V2::new(d.ox as f64, d.oy as f64));
                        if d.kind != DebrisKind::Spall || born < 0.0 {
                            continue;
                        }
                        let m = d.mass as f64;
                        kg += m;
                        far += if born > 80.0 { m } else { 0.0 };
                        let v = V2::new(d.vx as f64, d.vy as f64);
                        // (A piece left all but still at the lip of the hole is not flying.)
                        back += if v.dot(away) <= -10.0 { m } else { 0.0 };
                    }
                    seen = new;
                }
            }
            println!(
                "{res:?} {shell} {mm} mm {deg} deg: {kg:.2} kg behind the plate, {:.1}% born more than 80 mm out, {:.1}% flying back",
                far / kg * 100.0,
                back / kg * 100.0
            );
            assert!(
                kg > 0.1 * SHOTS as f64,
                "{res:?} {shell}: hardly any debris ({kg:.3} kg)"
            );
            assert!(
                far <= 0.05 * kg,
                "{res:?} {shell}: {far:.3} of {kg:.3} kg born far out"
            );
            assert!(
                back <= 0.05 * kg,
                "{res:?} {shell}: {back:.3} of {kg:.3} kg flies back"
            );
        }
    }
}

/// A chunk that creeps into a wall is stopped by it, not flung away.
#[test]
fn a_creeping_chunk_is_stopped_not_flung() {
    let data = GameData::embedded();
    for res in presets() {
        let spec = ScenarioSpec::single_plate(res, "rha", 40.0, 45.0, "ap", 760.0);
        for speed in [2.0, 5.0, 15.0, 60.0] {
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            let cell = res.cell_mm as f64;
            let at = spec.aim - V2::new(60.0, 0.0);
            sim.add_block(at, 2, 1, "rha", V2::new(speed, 0.0));
            let mut top = 0.0f64;
            while sim.time < 0.04 {
                sim.step();
                // Falling adds its own speed.
                let fall = 9.81 * sim.time;
                for b in sim.bodies.iter().filter(|b| b.alive) {
                    top = top.max(b.speed() - fall);
                }
                for d in sim.debris.iter().filter(|d| d.alive) {
                    top = top.max(d.speed() as f64 - fall);
                }
            }
            assert!(
                top <= 1.05 * speed + 0.5,
                "{cell} mm: a {speed} m/s chunk left at {top:.0} m/s"
            );
        }
    }
}
