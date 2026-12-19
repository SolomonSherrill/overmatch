//! Measures what every shell gets through head-on at its muzzle velocity, at Standard (see
//! overmatch_core::penetration), and prints assets/data/penetration.ron.
//! usage: penetration [shell id]...   (only those, starting from the De Marre or rod estimate)

use overmatch_core::GameData;
use overmatch_core::calibration::empirical_mm;
use overmatch_core::penetration::{Measured, measure};
use std::sync::Mutex;

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let shells: Vec<_> = (data.shells.iter())
        .filter(|s| only.is_empty() || only.contains(&s.id))
        .map(|s| (s.id.clone(), empirical_mm(&data, &s.id, s.muzzle_velocity)))
        .collect();
    let out = Mutex::new(Vec::new());
    let next = std::sync::atomic::AtomicUsize::new(0);
    let threads =
        std::thread::available_parallelism().map_or(2, |n| n.get().saturating_sub(3).max(1));
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some((id, guess)) = shells.get(k) else {
                        break;
                    };
                    let Some(mm) = measure(&data, id, *guess) else {
                        eprintln!("{id}: scabs, never pierces");
                        continue;
                    };
                    eprintln!("{id}: {mm:.0} mm (estimate {guess:.0})");
                    out.lock().unwrap().push((
                        k,
                        Measured {
                            shell: id.clone(),
                            mm: mm.round(),
                        },
                    ));
                }
            });
        }
    });
    let mut all = out.into_inner().unwrap();
    all.sort_by_key(|m| m.0);
    println!(
        "// What each shell gets through head-on at its muzzle velocity, mm of RHA, as the sim measures"
    );
    println!(
        "// it at Standard (made by: cargo run --profile play -p overmatch_core --example penetration)."
    );
    println!(
        "// Shown on the gun-unlock screen; tests/references.rs checks the sim still gives them. A"
    );
    println!(
        "// shaped charge's figure is how deep its jet digs into a thick block; a squash head has none."
    );
    println!("[");
    for (_, m) in all {
        println!("    (shell: {:?}, mm: {:.0}),", m.shell, m.mm);
    }
    println!("]");
}
