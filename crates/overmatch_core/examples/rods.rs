//! The long rods head-on from 100 m to 4000 m: the 50% limit at each size, the empirical estimate
//! and the published band where there is one.
//! usage: rods [cell mm]...
use overmatch_core::calibration::{ballistic_limit, empirical_mm};
use overmatch_core::references::{embedded, published_band, speed_at};
use overmatch_core::{GameData, Resolution, SimParams};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

const RANGES: [f64; 6] = [100.0, 500.0, 1000.0, 2000.0, 3000.0, 4000.0];

fn main() {
    let data = GameData::embedded();
    let refs = embedded();
    let params = SimParams::default();
    let cells: Vec<f32> = std::env::args()
        .skip(1)
        .map(|c| c.parse().unwrap())
        .collect();
    let cells = if cells.is_empty() {
        vec![4.0, 2.0]
    } else {
        cells
    };
    let mut jobs = Vec::new();
    for shell in ["apfsds_120", "apfsds_125"] {
        for &cell in &cells {
            for r in RANGES {
                jobs.push((shell, cell, r));
            }
        }
    }
    let (next, done) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    std::thread::scope(|s| {
        for _ in 0..3 {
            s.spawn(|| {
                while let Some(&(shell, cell, r)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let v = speed_at(&data, shell, r);
                    let guess = empirical_mm(&data, shell, v);
                    let res = Resolution { cell_mm: cell };
                    let mm =
                        ballistic_limit(&data, &params, res, shell, v, 0.3 * guess, 2.4 * guess, 8);
                    done.lock().unwrap().push((shell, cell, r, v, mm, guess));
                }
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by(|a, b| (a.0, a.1.to_bits(), a.2 as u32).cmp(&(b.0, b.1.to_bits(), b.2 as u32)));
    println!("shell | cell mm | range m | v m/s | limit mm | estimate mm | published band");
    for (shell, cell, r, v, mm, guess) in done {
        let band = published_band(&data, &refs, shell, r)
            .map_or("-".to_string(), |(lo, hi)| format!("{lo:.0}-{hi:.0}"));
        println!("{shell} | {cell} | {r:.0} | {v:.0} | {mm:.0} | {guess:.0} | {band}");
    }
}
