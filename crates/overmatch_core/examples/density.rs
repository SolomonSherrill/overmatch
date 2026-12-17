//! Checks the out-of-slice correction (`Debris::leave_dist`) for the crew: how many fragments hit
//! a dummy 0.5, 1 and 2 m behind a plate, per square metre of it, and how many would in 3D.
//!
//! The fragments of a series of shots are caught as in `spall`. Then each is thrown again, from
//! where the shell comes out, at a dummy standing in the line of fire with nothing else there.
//! In 3D the same fragments have the same angles from the shot line but leave evenly all round
//! it, so the share of each that meets the dummy follows from its shape alone.
//! `density [shell] [plate mm] [shots]`.

use overmatch_core::debris::DebrisKind;
use overmatch_core::spall::{WITNESS_MM, series_shot};
use overmatch_core::{DummySpec, GameData, RangeSetup, Resolution, Sim, SimParams, V2};
use std::collections::BTreeSet;
use std::f64::consts::TAU;

/// Height of the shot line above the dummy's feet: its chest.
const LINE: f64 = 1250.0;
const EXIT: V2 = V2::new(100.0, LINE);

struct Fragment {
    /// From the shot line, rad.
    angle: f64,
    speed: f64,
    mass: f64,
}

fn fragments(data: &GameData, res: Resolution, shell: &str, mm: f64, shots: u64) -> Vec<Fragment> {
    let mut out = Vec::new();
    for k in 0..shots {
        let (spec, rear) = series_shot(data, res, shell, mm, None, k);
        let mut sim = Sim::new(data, SimParams::default(), &spec.setup, spec.seed);
        sim.fire(&spec.fire_command());
        let exit = V2::new(rear, spec.aim.y);
        let mut seen = BTreeSet::new();
        while sim.report.decided_at_s.is_none_or(|t| sim.time < t + 4e-3) {
            sim.step();
            for d in sim.debris.iter().filter(|d| d.alive) {
                let r = V2::new(d.x as f64, d.y as f64) - exit;
                let (speed, mass) = (d.speed() as f64, d.mass as f64);
                // (What has less than 5 J hurts nobody.)
                if r.x > 0.0
                    && r.len() >= WITNESS_MM
                    && seen.insert(d.id)
                    && 0.5 * mass * speed * speed > 5.0
                {
                    let angle = r.angle();
                    out.push(Fragment { angle, speed, mass });
                }
            }
        }
    }
    out
}

fn range(data: &GameData, dist: f64, seed: u64) -> Sim {
    let setup = RangeSetup {
        resolution: Resolution { cell_mm: 8.0 },
        plates: Vec::new(),
        dummies: vec![DummySpec {
            role: "none".into(),
            pose: "standing".into(),
            cut: Default::default(),
            at: V2::new(EXIT.x + dist, 0.0),
        }],
        tanks: Vec::new(),
    };
    let params = SimParams {
        window_w_mm: 3000.0,
        window_h_mm: 2400.0,
        ..SimParams::default()
    };
    Sim::new(data, params, &setup, seed)
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let shell = args.first().map_or("ap", |s| s);
    let mm: f64 = args.get(1).map_or(60.0, |s| s.parse().unwrap());
    let shots: u64 = args.get(2).map_or(24, |s| s.parse().unwrap());
    let data = GameData::embedded();
    println!("{shell}, {mm} mm RHA, {shots} shots; fragment hits per m2 of dummy and shot");
    for (_, cell_mm) in Resolution::PRESETS {
        let all = fragments(&data, Resolution { cell_mm }, shell, mm, shots);
        println!(
            "{cell_mm} mm cells: {:.0} fragments a shot",
            all.len() as f64 / shots as f64
        );
        for dist in [500.0, 1000.0, 2000.0] {
            let sim = range(&data, dist, 1);
            let who = &sim.crew.dummies[0].spec;
            // Its area as the gun sees it.
            let step = 10.0;
            let (mut area, mut y) = (0.0, 5.0);
            while y < 2000.0 {
                let mut z = -495.0;
                while z < 500.0 {
                    let seen = data.crew.on_the_line(who, V2::new(-1e9, y), 0.0, z / 1e9);
                    area += seen as u8 as f64 * step * step * 1e-6;
                    z += step;
                }
                y += step;
            }
            let mut solid = 0.0;
            for f in &all {
                const TURNS: usize = 90;
                let t = f.angle.tan().abs();
                let at = |n: usize| (n as f64 + 0.5) / TURNS as f64 * TAU;
                let hit = |n: &usize| {
                    let (s, c) = at(*n).sin_cos();
                    data.crew.on_the_line(who, EXIT, t * c, t * s)
                };
                solid += (0..TURNS).filter(hit).count() as f64 / TURNS as f64;
            }
            // A few at a time, each time at a new dummy.
            let (mut hits, mut tries) = (0, 0);
            for rep in 0..4 {
                for (n, few) in all.chunks(8).enumerate() {
                    let mut sim = range(&data, dist, 1000 * rep + n as u64);
                    let rha = data.material_id("rha").unwrap();
                    for f in few {
                        let v = V2::from_angle(f.angle) * f.speed;
                        sim.spawn_debris(EXIT, v, f.mass as f32, rha, 300.0, DebrisKind::Spall);
                    }
                    while sim.time < 0.03 && sim.debris.iter().any(|d| d.alive && !d.resting) {
                        sim.step();
                    }
                    hits += sim.report.crew.iter().map(|r| r.hits).sum::<u32>();
                }
                tries += 1;
            }
            let each = 1.0 / (shots as f64 * area);
            let (slice, solid) = (hits as f64 / tries as f64 * each, solid * each);
            println!(
                "  {:3.1} m: {slice:6.2} in the sim, {solid:6.2} in 3D, ratio {:.2} (dummy {area:.2} m2)",
                dist * 1e-3,
                slice / solid
            );
        }
    }
}
