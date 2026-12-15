//! Where the time goes in one impact, per display frame at 1x (8.3 us of impact time).
//! usage: profile [cell_mm...]   (default: every preset)
use overmatch_core::probe::{Part, Probe};
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};
use std::time::Instant;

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

/// Total and per-part time of one display frame.
type Frame = (f64, [f64; Part::ALL.len()]);

fn main() {
    let args: Vec<f32> = std::env::args()
        .skip(1)
        .map(|a| a.parse().unwrap())
        .collect();
    let cells = if args.is_empty() {
        Resolution::PRESETS.iter().map(|p| p.1).collect()
    } else {
        args
    };
    let data = GameData::embedded();
    const FRAME_S: f64 = 1e-3 / 120.0;
    print!(
        "{:8}{:>7}{:>7}{:>7}{:>7}",
        "cell", "frame", "p95", "max", "steps"
    );
    for p in Part::ALL {
        print!("{:>9}", format!("{p:?}"));
    }
    println!("   (ms per frame at 1x)");
    for cell in cells {
        // Best of five runs, to keep other programs out of the numbers.
        let mut best: Option<(f64, String)> = None;
        for _ in 0..5 {
            let res = Resolution { cell_mm: cell };
            let spec = ScenarioSpec::single_plate(res, "rha", 80.0, 30.0, "ap", 760.0);
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            sim.fire(&spec.fire_command());
            while sim.report.first_contact_s.is_none() {
                sim.step();
            }
            let (t0, n0) = (sim.time, sim.steps);
            let mut laps = Laps {
                last: Instant::now(),
                s: [0.0; Part::ALL.len()],
            };
            let mut frames = Vec::new();
            let mut per_frame = Vec::new();
            // From first contact to half a millisecond after the shell stops.
            while sim.report.decided_at_s.is_none_or(|t| sim.time < t + 5e-4) {
                let before = laps.s;
                let start = Instant::now();
                let end = sim.time + FRAME_S;
                while sim.time < end {
                    laps.last = Instant::now();
                    sim.step_probed(&mut laps);
                }
                let ms = start.elapsed().as_secs_f64() * 1e3;
                frames.push(ms);
                per_frame.push((ms, std::array::from_fn(|p| laps.s[p] - before[p])));
            }
            let n = (sim.time - t0) / FRAME_S;
            let mean = frames.iter().sum::<f64>() / n;
            frames.sort_by(f64::total_cmp);
            let mut line = format!(
                "{:5.0} mm{mean:7.2}{:7.2}{:7.2}{:7.0}",
                cell,
                frames[frames.len() * 95 / 100],
                frames[frames.len() - 1],
                (sim.steps - n0) as f64 / n
            );
            for p in Part::ALL {
                line += &format!("{:9.3}", laps.s[p as usize] * 1e3 / n);
            }
            // The same for the slowest tenth of the frames.
            per_frame.sort_by(|a: &Frame, b| b.0.total_cmp(&a.0));
            let slow = &per_frame[..per_frame.len().div_ceil(10)];
            let avg =
                |f: &dyn Fn(&Frame) -> f64| slow.iter().map(f).sum::<f64>() / slow.len() as f64;
            line += &format!("\n{:>8}{:7.2}{:21}", "slow 10%", avg(&|x| x.0), "");
            for p in Part::ALL {
                line += &format!("{:9.3}", avg(&|x| x.1[p as usize]) * 1e3);
            }
            if best.as_ref().is_none_or(|b| mean < b.0) {
                best = Some((mean, line));
            }
        }
        println!("{}", best.unwrap().1);
    }
}
