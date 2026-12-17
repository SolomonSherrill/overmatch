//! Our shells against published figures of real rounds (assets/data/references.ron), as bands at
//! the default resolution. Each figure is met by our shell at the speed it has left at that range.
//! cargo run --release -p overmatch_core --example references [shell]...
use overmatch_core::references::{Band, Figure, Reference, embedded, our_band, speed_at};
use overmatch_core::{GameData, Resolution, SimParams};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Off by more than this share, the comparison is flagged.
const FLAG: f64 = 0.25;
/// Rounds are compared if mass and muzzle velocity differ by less than this share.
const ALIKE: f64 = 0.1;

struct Row<'a> {
    shell: String,
    armor: &'static str,
    range_m: Option<f64>,
    v: f64,
    deg: f64,
    published: Vec<(&'a Reference, &'a Figure)>,
}

fn main() {
    let only: Vec<String> = std::env::args().skip(1).collect();
    let (data, all) = (GameData::embedded(), embedded());
    let mut rows: Vec<Row> = Vec::new();
    for r in &all {
        let wanted = |s: &&String| only.is_empty() || only.contains(s);
        for shell in r.stands_for.iter().filter(wanted) {
            let Some(s) = data.shell(shell) else {
                continue;
            };
            // (A round from a much stronger gun, or a much heavier one, says nothing about ours.)
            let near =
                |ours: f64, real: Option<f64>| real.is_none_or(|r| (r / ours - 1.0).abs() < ALIKE);
            let unknown = r.projectile_kg.is_none() && r.muzzle_velocity.is_none();
            if unknown
                || !near(s.mass_kg, r.projectile_kg)
                || !near(s.muzzle_velocity, r.muzzle_velocity)
            {
                let why = if unknown {
                    "nothing known of"
                } else {
                    "too unlike"
                };
                println!(
                    "{shell}: not compared, {why} {} ({})",
                    r.round, r.source.title
                );
                continue;
            }
            for f in &r.figures {
                let v = match (f.striking_velocity, f.range_m) {
                    (Some(v), _) => Some(v),
                    (None, Some(m)) => Some(speed_at(&data, shell, m)),
                    (None, None) => None,
                };
                let (Some(v), Some(deg)) = (v, f.from_normal_deg()) else {
                    println!(
                        "{shell}: not compared, no angle or range: {} mm, {}",
                        f.mm, r.round
                    );
                    continue;
                };
                let armor = if f.face_hardened {
                    "face_hardened"
                } else {
                    "rha"
                };
                // (500 yards and 500 m are near enough.)
                let same = |w: &&mut Row| {
                    let near = match (w.range_m, f.range_m) {
                        (Some(a), Some(b)) => (a - b).abs() <= 0.1 * a.max(b),
                        (None, None) => (w.v - v).abs() < 1.0,
                        _ => false,
                    };
                    w.shell == *shell && w.armor == armor && near && (w.deg - deg).abs() < 0.5
                };
                let one = (r, f);
                match rows.iter_mut().find(same) {
                    Some(w) => w.published.push(one),
                    None => rows.push(Row {
                        shell: shell.clone(),
                        armor,
                        range_m: f.range_m,
                        v,
                        deg,
                        published: vec![one],
                    }),
                }
            }
        }
    }
    rows.sort_by(|a, b| {
        (a.shell.cmp(&b.shell))
            .then(b.armor.cmp(a.armor))
            .then(a.deg.total_cmp(&b.deg))
            .then(b.v.total_cmp(&a.v))
    });
    let next = AtomicUsize::new(0);
    let params = SimParams::default();
    let work = || {
        let mut mine = Vec::new();
        while let Some((n, w)) = {
            let n = next.fetch_add(1, Ordering::Relaxed);
            rows.get(n).map(|w| (n, w))
        } {
            let mean =
                w.published.iter().map(|p| p.1.plate_mm()).sum::<f64>() / w.published.len() as f64;
            let step = (mean / 25.0).max(2.0);
            let (what, shot) = ((&*w.shell, w.armor), (w.v, w.deg, step));
            mine.push((n, our_band(&data, &params, Resolution::DEFAULT, what, shot)));
        }
        mine
    };
    let mut ours: Vec<(usize, Band)> = std::thread::scope(|s| {
        let all: Vec<_> = (0..3).map(|_| s.spawn(work)).collect();
        all.into_iter().flat_map(|t| t.join().unwrap()).collect()
    });
    ours.sort_by_key(|o| o.0);
    println!(
        "shell  plate          range angle    speed   ours mm   published mm (off): criterion"
    );
    for (n, b) in ours {
        let w = &rows[n];
        println!(
            "{:6} {:13} {:>6} {:3.0}\u{b0} {:5.0} m/s  {:3.0}-{:3.0}",
            w.shell,
            w.armor,
            w.range_m.map_or("-".into(), |m| format!("{m:.0} m")),
            w.deg,
            w.v,
            b.all,
            b.any,
        );
        for (r, f) in &w.published {
            let off = b.middle / f.plate_mm() - 1.0;
            let flag = if off.abs() > FLAG { "FLAG" } else { "    " };
            let speed = r.muzzle_velocity.map_or("?".into(), |v| format!("{v:.0}"));
            println!(
                "        {:4.0} ({:+3.0}%) {flag} {} at {speed} m/s: {}",
                f.plate_mm(),
                off * 100.0,
                r.round,
                f.criterion
            );
        }
    }
}
