//! The stress wave of a squash head in a plate: usage: scab_wave [mm] [cell mm]
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{EventKind, GameData, Resolution, Sim, SimParams};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mm: f64 = a.first().map_or(60.0, |s| s.parse().unwrap());
    let cell_mm: f32 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let v = data.shell("hesh_105").unwrap().muzzle_velocity;
    let spec = ScenarioSpec::single_plate(Resolution { cell_mm }, "rha", mm, 0.0, "hesh_105", v);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let c = spec.setup.plates[0].center;
    let g0 = &sim.grid;
    let n0 = (0..g0.h * g0.stride()).filter(|&k| g0.mat[k] != 0).count();
    let mut bang = None;
    let mut last = 0.0;
    while sim.time < 2e-3 {
        sim.step();
        if bang.is_none()
            && sim
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::Explosion { .. }))
        {
            bang = Some(sim.time);
        }
        let Some(t0) = bang else { continue };
        if sim.time - last < 2e-6 && sim.time - t0 > 1e-6 {
            continue;
        }
        last = sim.time;
        let g = &sim.grid;
        let (mut maxp, mut minp, mut rear_min) = (0.0f32, 0.0f32, 0.0f32);
        let mut hurt = 0;
        let mut low = f32::MAX;
        let mut half_gone = 0;
        for k in 0..g.h * g.stride() {
            if g.mat[k] == 0 {
                continue;
            }
            let p = g.center_of(k);
            if (p.y - c.y).abs() > 150.0 {
                continue;
            }
            maxp = maxp.max(g.p[k]);
            minp = minp.min(g.p[k]);
            if p.x > c.x + 0.5 * mm - 2.0 * cell_mm as f64 {
                rear_min = rear_min.min(g.p[k]);
            }
            if g.integ[k] < 0.99 && p.x > c.x {
                hurt += 1;
                low = low.min(g.integ[k]);
                if g.integ[k] < 0.5 {
                    half_gone += 1;
                }
            }
        }
        let n = (0..g.h * g.stride()).filter(|&k| g.mat[k] != 0).count();
        println!(
            "{:6.1} us: p max {maxp:7.0} min {minp:7.0} rear min {rear_min:7.0} MPa, rear-half cells hurt {hurt} (least {low:.2}, {half_gone} under half), cells lost {}",
            (sim.time - t0) * 1e6,
            n0 as i64 - n as i64
        );
        if sim.time - t0 > 80e-6 {
            break;
        }
    }
}
