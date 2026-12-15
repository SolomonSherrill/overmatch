//! Outcome vs thickness: sweep <shell> <v> <cell> <t0> <t1> <step>
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = &a[0];
    let v: f64 = a[1].parse().unwrap();
    let cell: f32 = a[2].parse().unwrap();
    let (t0, t1, st): (f64, f64, f64) = (
        a[3].parse().unwrap(),
        a[4].parse().unwrap(),
        a[5].parse().unwrap(),
    );
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let mut t = t0;
    while t <= t1 + 1e-9 {
        let spec =
            ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", t, 0.0, shell, v);
        let (r, sim) = run_with(&data, &params, &spec);
        let s = sim.bodies.iter().find(|b| b.primary).unwrap();
        println!(
            "{t:6.1} {:?} resid={:.0} pen_frac={:.2} path={:.0} decided={:?}us interactions={:?} shell_v=({:.0},{:.0}) com=({:.0},{:.0})",
            r.outcome,
            r.residual_velocity,
            r.penetrator_mass_frac,
            r.path_mm,
            r.decided_at_s.map(|x| (x * 1e6) as i64),
            r.interactions.iter().map(|i| i.kind).collect::<Vec<_>>(),
            s.vel.x,
            s.vel.y,
            s.com_world().x,
            s.com_world().y
        );
        t += st;
    }
}
