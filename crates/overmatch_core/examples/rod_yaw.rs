//! Long rods with a little yaw into a thick plate at both sizes: what yaw does to them.
//! usage: rod_yaw [mm]
use overmatch_core::scenario::{ScenarioSpec, run_with};
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let mm: f64 = std::env::args()
        .nth(1)
        .map_or(450.0, |s| s.parse().unwrap());
    let data = GameData::embedded();
    let params = SimParams::default();
    for shell in ["apfsds_120", "apfsds_125"] {
        let v = data.shell(shell).unwrap().muzzle_velocity;
        for cell in [4.0f32, 2.0] {
            let mut line = format!("{shell} {cell} mm:");
            for yaw in [-0.5, -0.25, 0.0, 0.25, 0.5] {
                let mut spec = ScenarioSpec::single_plate(
                    Resolution { cell_mm: cell },
                    "rha",
                    mm,
                    0.0,
                    shell,
                    v,
                );
                spec.yaw_deg = yaw;
                let (r, _) = run_with(&data, &params, &spec);
                let o = format!("{:?}", r.outcome.unwrap());
                line += &format!(
                    " [{yaw}: {} {:.0} {:.2}]",
                    &o[..4],
                    r.residual_velocity,
                    r.penetrator_mass_frac
                );
            }
            println!("{line}");
        }
    }
}
