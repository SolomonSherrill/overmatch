//! Where the time goes in an impact, per display frame at 1x (8.3 us of impact time).
//! usage: profile [SETUP.ron | cell_mm]...
//! Without files it runs the benchmark suite in examples/setups. Cell sizes replace the
//! resolution stored in the setups.
use overmatch_core::probe::{Part, Probe};
use overmatch_core::{GameData, Resolution, SavedSetup, SimParams};
use std::time::Instant;

/// The benchmark suite. Keep these files as they are, so timings stay comparable.
const SUITE: [(&str, &str); 23] = [
    ("medium.ron", include_str!("setups/medium.ron")),
    ("thick.ron", include_str!("setups/thick.ron")),
    ("thick_apcr.ron", include_str!("setups/thick_apcr.ron")),
    ("steep.ron", include_str!("setups/steep.ron")),
    ("steep_thin.ron", include_str!("setups/steep_thin.ron")),
    ("ceramic.ron", include_str!("setups/ceramic.ron")),
    ("spaced.ron", include_str!("setups/spaced.ron")),
    ("crew.ron", include_str!("setups/crew.ron")),
    ("mule_front.ron", include_str!("setups/mule_front.ron")),
    ("mule_side.ron", include_str!("setups/mule_side.ron")),
    ("mule_turret.ron", include_str!("setups/mule_turret.ron")),
    (
        "hartmann_front.ron",
        include_str!("setups/hartmann_front.ron"),
    ),
    (
        "hartmann_side.ron",
        include_str!("setups/hartmann_side.ron"),
    ),
    (
        "hartmann_turret.ron",
        include_str!("setups/hartmann_turret.ron"),
    ),
    ("zorin_front.ron", include_str!("setups/zorin_front.ron")),
    ("zorin_side.ron", include_str!("setups/zorin_side.ron")),
    ("zorin_turret.ron", include_str!("setups/zorin_turret.ron")),
    ("kupol_front.ron", include_str!("setups/kupol_front.ron")),
    ("kupol_side.ron", include_str!("setups/kupol_side.ron")),
    ("kupol_turret.ron", include_str!("setups/kupol_turret.ron")),
    ("warden_front.ron", include_str!("setups/warden_front.ron")),
    ("warden_side.ron", include_str!("setups/warden_side.ron")),
    (
        "warden_turret.ron",
        include_str!("setups/warden_turret.ron"),
    ),
];

const FRAME_S: f64 = 1e-3 / 120.0;
/// Runs per setup; the fastest counts, to keep other programs out of the numbers. (Tanks run for
/// much longer, so they need fewer.)
const RUNS: usize = 5;
const TANK_RUNS: usize = 2;

struct Laps {
    last: Instant,
    s: [f64; Part::ALL.len()],
}

impl Probe for Laps {
    fn lap(&mut self, part: Part) {
        let now = Instant::now();
        self.s[part as usize] += (now - self.last).as_secs_f64();
        self.last = now;
    }
}

/// Total and per-part time of one display frame, ms.
type Frame = (f64, [f64; Part::ALL.len()]);

/// Mean frame time (ms) and the printed lines of one run.
fn run(data: &GameData, setup: &SavedSetup) -> Result<(f64, String), String> {
    let params = match setup.range.dummies.is_empty() {
        true => SimParams::default(),
        false => SimParams::test_range(),
    };
    let mut sim = setup.start(data, params)?;
    while sim.report.first_contact_s.is_none() {
        if sim.report.outcome.is_some() {
            return Err("the shot hits nothing".into());
        }
        sim.step();
    }
    let (t0, n0) = (sim.time, sim.steps);
    let mut laps = Laps {
        last: Instant::now(),
        s: [0.0; Part::ALL.len()],
    };
    let mut frames: Vec<Frame> = Vec::new();
    // From first contact to half a millisecond after the outcome is decided.
    while sim.report.decided_at_s.is_none_or(|t| sim.time < t + 5e-4) {
        let before = laps.s;
        let start = Instant::now();
        let end = sim.time + FRAME_S;
        while sim.time < end {
            laps.last = Instant::now();
            sim.step_probed(&mut laps);
        }
        let ms = start.elapsed().as_secs_f64() * 1e3;
        let parts = std::array::from_fn(|p| (laps.s[p] - before[p]) * 1e3);
        frames.push((ms, parts));
    }
    // (The last frame can overrun: count display frames by sim time.)
    let n = (sim.time - t0) / FRAME_S;
    let mean = frames.iter().map(|f| f.0).sum::<f64>() / n;
    frames.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut line = format!(
        "{:5.0} mm{mean:7.2}{:7.2}{:7.2}{:7.0}",
        sim.cell_mm,
        frames[frames.len() * 5 / 100].0,
        frames[0].0,
        (sim.steps - n0) as f64 / n
    );
    for p in Part::ALL {
        line += &format!("{:9.3}", laps.s[p as usize] * 1e3 / n);
    }
    let outcome = sim.report.outcome.map_or("undecided", |o| o.label());
    line += &format!(
        "   {outcome}, {n:.0} frames, state {:016x}",
        sim.state_hash()
    );
    // The same for the slowest tenth of the frames.
    let slow = &frames[..frames.len().div_ceil(10)];
    let avg = |f: &dyn Fn(&Frame) -> f64| slow.iter().map(f).sum::<f64>() / slow.len() as f64;
    line += &format!("\n{:>8}{:7.2}{:21}", "slow 10%", avg(&|x| x.0), "");
    for p in Part::ALL {
        line += &format!("{:9.3}", avg(&|x| x.1[p as usize]));
    }
    Ok((mean, line))
}

fn main() {
    let (mut cells, mut setups) = (Vec::new(), Vec::new());
    for a in std::env::args().skip(1) {
        match a.parse::<f32>() {
            Ok(c) => cells.push(c),
            Err(_) => {
                let text = std::fs::read_to_string(&a).unwrap_or_else(|e| panic!("{a}: {e}"));
                setups.push((a, text));
            }
        }
    }
    if setups.is_empty() {
        setups = SUITE.map(|(f, t)| (f.into(), t.into())).into();
    }
    let data = GameData::embedded();
    print!(
        "{:8}{:>7}{:>7}{:>7}{:>7}",
        "cell", "frame", "p95", "max", "steps"
    );
    for p in Part::ALL {
        print!("{:>9}", format!("{p:?}"));
    }
    println!("   (ms per frame at 1x)");
    for (file, text) in setups {
        let mut setup = SavedSetup::from_ron(&text).unwrap_or_else(|e| panic!("{file}: {e}"));
        println!("{file}: {}", setup.name);
        let own = [setup.range.resolution.cell_mm];
        for &cell in if cells.is_empty() { &own[..] } else { &cells } {
            setup.range.resolution = Resolution { cell_mm: cell };
            let runs = match setup.range.tanks.is_empty() {
                true => RUNS,
                false => TANK_RUNS,
            };
            let best = (0..runs)
                .map(|_| run(&data, &setup).unwrap_or_else(|e| panic!("{file}: {e}")))
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap();
            println!("{}", best.1);
        }
    }
}
