//! What a spall liner does to the debris behind a plate, by angle and by material.
//! usage: liner_why [mm] [shots] [cell_mm]
use overmatch_core::spall::{Caught, Layer, catch, half_angle, series_shot};
use overmatch_core::{GameData, Resolution};

fn main() {
    let a: Vec<f64> = std::env::args()
        .skip(1)
        .map(|s| s.parse().unwrap())
        .collect();
    let get = |i: usize, d: f64| a.get(i).copied().unwrap_or(d);
    let (mm, shots, cell) = (get(0, 60.0), get(1, 24.0) as u64, get(2, 4.0) as f32);
    let data = GameData::embedded();
    let rha = data.material_id("rha").unwrap();
    let aps = data.material_id("ap_steel").unwrap();
    let liner = |t| Layer {
        material: "spall_liner",
        thickness_mm: t,
        gap_mm: 0.0,
    };
    println!("cell {cell}: grams per shot (mean m/s) by angle from the shot line");
    println!(
        "{:>10} {:>6} {:>6}  {:>12}{:>12}{:>12}{:>12}{:>12}",
        "behind", "of", "cone", "0-10", "10-20", "20-30", "30-50", "50+"
    );
    for (name, behind) in [
        ("bare", None),
        ("liner 20", Some(liner(20.0))),
        ("liner 40", Some(liner(40.0))),
    ] {
        let mut all: Vec<Caught> = Vec::new();
        for k in 0..shots {
            let (s, rear) = series_shot(&data, Resolution { cell_mm: cell }, "ap", mm, behind, k);
            all.extend(catch(&data, &s, rear).1);
        }
        for (of, keep) in [
            ("plate", Box::new(|m| m == rha) as Box<dyn Fn(u8) -> bool>),
            ("shell", Box::new(|m| m == aps)),
            ("liner", Box::new(|m| m != rha && m != aps)),
        ] {
            let part: Vec<Caught> = all.iter().copied().filter(|c| keep(c.mat)).collect();
            print!(
                "{name:>10} {of:>6} {:>6.1}  ",
                half_angle(&part, 0.9).unwrap_or(f64::NAN)
            );
            for (lo, hi) in [
                (0.0, 10.0),
                (10.0, 20.0),
                (20.0, 30.0),
                (30.0, 50.0),
                (50.0, 180.0),
            ] {
                let bin: Vec<_> = part
                    .iter()
                    .filter(|c| c.angle_deg >= lo && c.angle_deg < hi)
                    .collect();
                let kg: f64 = bin.iter().map(|c| c.mass_kg).sum();
                let mv: f64 = bin.iter().map(|c| c.mass_kg * c.speed).sum();
                let cell = format!(
                    "{:.0} ({:.0})",
                    kg * 1e3 / shots as f64,
                    if kg > 0.0 { mv / kg } else { 0.0 }
                );
                print!("{cell:>12}");
            }
            println!();
        }
    }
}
