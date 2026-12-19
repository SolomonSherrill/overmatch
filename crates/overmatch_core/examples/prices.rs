//! Print formula-derived prices for every material and shell.
//! cargo run -p overmatch_core --example prices
use overmatch_core::GameData;
use overmatch_core::cost::{material_price_per_kg, plate_price, shell_price};

fn main() {
    let data = GameData::embedded();
    println!("material        per kg   1 m x 10 mm plate");
    for m in &data.materials {
        // 1000 mm long x 10 mm thick cross-section.
        println!(
            "{:14} {:7.2} {:8.0}",
            m.id,
            material_price_per_kg(m),
            plate_price(m, 1000.0 * 10.0)
        );
    }
    println!("shell       price  core kg");
    for s in &data.shells {
        let core = overmatch_core::calibration::core_kg(&data, &s.id);
        println!("{:10} {:6.0} {core:7.2}", s.id, shell_price(&data, s));
    }
    println!("\nratings (0-5; bar segments in brackets)");
    let show = |short: &str, r: [overmatch_core::ratings::Rating; 4], text: &str| {
        let r = r.map(|(n, v)| format!("{n} {v:.1} [{}]", overmatch_core::ratings::segments(v)));
        println!("{short:6} {}  {text}", r.join("  "));
    };
    for m in &data.materials {
        show(
            &m.short,
            overmatch_core::ratings::material(m),
            &m.description,
        );
    }
    for s in &data.shells {
        show(
            &s.short,
            overmatch_core::ratings::shell(&data, s),
            &s.description,
        );
    }
}
