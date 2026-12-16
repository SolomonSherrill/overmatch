//! Thickness gone through at an angle, at each cell size: limits [shell] [deg]...
use overmatch_core::calibration::{LimitSweep, angled_limit};
use overmatch_core::{GameData, Resolution, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let params = SimParams::default();
    for d in &a[1..] {
        let deg: f64 = d.parse().unwrap();
        let sweep = LimitSweep::for_angle(deg, 6);
        let mm: Vec<f64> = std::thread::scope(|s| {
            let h: Vec<_> = [2.0f32, 4.0, 8.0]
                .into_iter()
                .map(|cell_mm| {
                    let (data, params, sweep, sh) = (&data, &params, &sweep, &a[0]);
                    s.spawn(move || {
                        angled_limit(data, params, Resolution { cell_mm }, sh, deg, sweep).mm
                    })
                })
                .collect();
            h.into_iter().map(|h| h.join().unwrap()).collect()
        });
        let mean = mm.iter().sum::<f64>() / 3.0;
        println!(
            "{} {deg}: {mm:.1?} mean {mean:.1} spread {:.0}%",
            a[0],
            mm.iter()
                .map(|x| (x / mean - 1.0).abs())
                .fold(0.0, f64::max)
                * 100.0
        );
    }
}
