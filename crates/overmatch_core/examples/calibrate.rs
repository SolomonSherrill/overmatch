//! Prints sim ballistic limits against De Marre for each shell, velocity and resolution.
use overmatch_core::calibration::*;
use overmatch_core::{GameData, Resolution, SimParams};

fn main() {
    let data = GameData::embedded();
    let params: SimParams = std::env::var("OM_PARAMS")
        .map(|s| ron::from_str(&s).expect("OM_PARAMS"))
        .unwrap_or_default();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cells: Vec<f32> = if args.is_empty() {
        vec![2.0, 4.0]
    } else {
        args.iter().map(|a| a.parse().unwrap()).collect()
    };
    let shells: Vec<String> = std::env::var("OM_SHELLS")
        .map(|s| s.split(',').map(String::from).collect())
        .unwrap_or(vec!["ap".into(), "apcr".into()]);
    for shell in shells.iter().map(|s| s.as_str()) {
        let (d, m) = penetrator_of(&data, shell);
        // (The formula meant for it: De Marre, or Lanz and Odermatt for long rods.)
        let mv = data.shell(shell).unwrap().muzzle_velocity;
        for f in [0.75, 1.0] {
            let v = mv * f;
            let reference = empirical_mm(&data, shell, v);
            let mut line =
                format!("{shell:5} v={v:5.0} formula={reference:6.1}mm (d={d:.1} m={m:.2})");
            for &c in &cells {
                let lim = ballistic_limit(
                    &data,
                    &params,
                    Resolution { cell_mm: c },
                    shell,
                    v,
                    reference * 0.3,
                    reference * 2.0,
                    8,
                );
                line += &format!(
                    "  {c}mm: {lim:6.1} ({:+.0}%)",
                    (lim / reference - 1.0) * 100.0
                );
            }
            println!("{line}");
        }
    }
}
