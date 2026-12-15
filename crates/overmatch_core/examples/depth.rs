//! Depth of penetration into a thick RHA block vs velocity: depth <shell> <cell> <v0> <v1> <step>
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let shell = &a[0];
    let cell: f32 = a[1].parse().unwrap();
    let (v0, v1, st): (f64, f64, f64) = (
        a[2].parse().unwrap(),
        a[3].parse().unwrap(),
        a[4].parse().unwrap(),
    );
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).unwrap())
        .unwrap_or_default();
    let mut v = v0;
    while v <= v1 + 1e-9 {
        let spec =
            ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", 300.0, 0.0, shell, v);
        let face = spec.setup.plates[0].center.x - 150.0;
        let (r, sim) = run_with(&data, &params, &spec);
        let s = sim.bodies.iter().find(|b| b.primary).unwrap();
        println!(
            "v={v:5.0} depth={:6.1} {:?} pen_frac={:.2} cells={}",
            s.nose_world().x - face,
            r.outcome,
            r.penetrator_mass_frac,
            s.alive_cells()
        );
        v += st;
    }
}
