//! What a squash head does to plates: usage: scab [shell] [m/s]
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{EventKind, GameData, Resolution, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = a.first().map_or("hesh_105", |s| s.as_str());
    let data = GameData::embedded();
    let v = a
        .get(1)
        .map_or(data.shell(shell).unwrap().muzzle_velocity, |s| {
            s.parse().unwrap()
        });
    for cell_mm in [4.0, 2.0] {
        for mm in [40.0, 60.0, 80.0, 100.0, 120.0, 160.0] {
            let mut spec =
                ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, shell, v);
            spec.settle_s = 1.5e-3;
            let (r, sim) = run_with(&data, &SimParams::default(), &spec);
            let c = spec.setup.plates[0].center;
            let g = &sim.grid;
            // How deep the hole is from either face, along the aim line.
            let solid = |x: f64| {
                g.cell_at(x, c.y)
                    .is_some_and(|(i, j)| g.mat[g.idx(i, j)] != 0)
            };
            let n = (mm / cell_mm as f64) as usize;
            let at = |k: usize| c.x - 0.5 * mm + (k as f64 + 0.5) * cell_mm as f64;
            let front = (0..n).take_while(|&k| !solid(at(k))).count() as f64 * cell_mm as f64;
            let rear = (0..n).rev().take_while(|&k| !solid(at(k))).count() as f64 * cell_mm as f64;
            let behind = sim
                .debris
                .iter()
                .filter(|d| d.alive && (d.x as f64) > c.x + 0.5 * mm);
            let (kg, fast) = behind.fold((0.0, 0.0f32), |(m, v), d| (m + d.mass, v.max(d.speed())));
            let loose = sim
                .bodies
                .iter()
                .filter(|b| b.alive && !b.primary && b.com_world().x > c.x + 0.5 * mm);
            let (bodies, bkg) = loose.fold((0, 0.0), |(n, m), b| (n + 1, m + b.mass));
            let bang: Vec<f64> = sim
                .events
                .iter()
                .filter_map(|e| match e.kind {
                    EventKind::Explosion { kg, .. } => Some(kg),
                    _ => None,
                })
                .collect();
            println!(
                "{cell_mm} mm cells, {mm:3} mm: {:?} front {front:3} rear {rear:3}  behind {kg:.2} kg to {fast:.0} m/s, {bodies} bodies {bkg:.2} kg; {} charges {:.2} kg",
                r.outcome,
                bang.len(),
                bang.iter().sum::<f64>()
            );
        }
    }
}
