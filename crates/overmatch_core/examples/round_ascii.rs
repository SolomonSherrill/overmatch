//! A shell's layout as it is drawn into cells: usage: round_ascii <shell> [cell mm]
use overmatch_core::GameData;
use overmatch_core::shell::build_cells;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let def = data.shell(&a[0]).expect("shell");
    let cell: f64 = a.get(1).map_or(4.0, |s| s.parse().unwrap());
    let cells = build_cells(def, &data, cell);
    let (mut a0, mut a1, mut b0, mut b1) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
    for c in &cells {
        a0 = a0.min(c.a);
        a1 = a1.max(c.a);
        b0 = b0.min(c.b);
        b1 = b1.max(c.b);
    }
    let cols = ((a1 - a0) / cell).round() as usize + 1;
    let rows = ((b1 - b0) / cell).round() as usize + 1;
    let mut pic = vec![vec!['.'; cols]; rows];
    for c in &cells {
        let i = ((c.a - a0) / cell).round() as usize;
        let j = ((b1 - c.b) / cell).round() as usize;
        let m = &data.mat(c.mat).id;
        pic[j][i] = m.chars().next().unwrap().to_ascii_uppercase();
    }
    let kg: f64 = cells.iter().map(|c| c.mass).sum();
    println!("{} cells, {kg:.2} kg", cells.len());
    let mut by: std::collections::BTreeMap<String, (f64, bool)> = Default::default();
    for c in &cells {
        let e = by.entry(data.mat(c.mat).id.clone()).or_default();
        e.0 += c.mass;
        e.1 |= c.penetrator;
    }
    println!("{by:?}");
    for r in pic {
        println!("{}", r.into_iter().collect::<String>());
    }
}
