//! Thickest RHA a shell goes through at an angle, at each cell size.
//! usage: angled [shell] [shots] [deg]...
use overmatch_core::calibration::{LimitSweep, angled_limit};
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().cloned().unwrap_or("apcr".into());
    let shots: u64 = a.get(1).map_or(5, |s| s.parse().unwrap());
    let mut angles: Vec<f64> = a.iter().skip(2).map(|s| s.parse().unwrap()).collect();
    if angles.is_empty() {
        angles = vec![0.0, 30.0, 45.0, 60.0];
    }
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    for deg in angles {
        let sweep = LimitSweep::for_angle(deg, shots);
        print!("{shell} {deg:3.0} deg:");
        let lims: Vec<_> = std::thread::scope(|s| {
            let hs: Vec<_> = Resolution::PRESETS
                .iter()
                .map(|&(_, cell_mm)| {
                    let (data, params, shell, sweep) = (&data, &params, &shell, &sweep);
                    s.spawn(move || {
                        angled_limit(data, params, Resolution { cell_mm }, shell, deg, sweep)
                    })
                })
                .collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        for (l, (_, c)) in lims.iter().zip(Resolution::PRESETS) {
            print!("   {c:.0} mm {:5.1}", l.mm);
        }
        println!();
        for (l, (_, c)) in lims.iter().zip(Resolution::PRESETS) {
            let s: Vec<String> = l
                .through
                .iter()
                .map(|(t, n)| format!("{t:.0}:{n}"))
                .collect();
            println!("      {c:.0} mm: {}", s.join(" "));
        }
    }
}
