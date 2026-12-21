//! Print the cells of a level's tank as letters, one per 20 mm, over a window in the tank's own
//! coordinates. usage: wmap [level] x0 x1 y0 y1 (Debugging aid.)
use overmatch_core::attack::Levels;
use overmatch_core::{GameData, Resolution, Sim, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let levels = Levels::embedded(&data).levels;
    let l = levels.iter().find(|l| l.id == a[0]).unwrap();
    let n = |i: usize| a[i].parse::<f64>().unwrap();
    let (x0, x1, y0, y1) = (n(1), n(2), n(3), n(4));
    let setup = l.setup(&data, Resolution::DEFAULT).unwrap();
    let at = setup.tanks[0].at;
    let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
    let t = data.tank(&l.tank).unwrap();
    let s = t.section(l.facing);
    for d in s.dummies(l.facing, overmatch_core::V2::ZERO) {
        let places = data.crew.posture(&d);
        let (lo, hi) = data.crew.bounds(&d, &places);
        println!(
            "{} from {:.0},{:.0} to {:.0},{:.0}",
            d.role, lo.x, lo.y, hi.x, hi.y
        );
    }
    let mut legend = std::collections::BTreeMap::new();
    let mut y = y1;
    while y >= y0 {
        let mut row = format!("{y:5.0} ");
        let mut x = x0;
        while x <= x1 {
            let c = sim
                .grid
                .cell_at(x + at.x, y + at.y)
                .map(|(i, j)| sim.grid.idx(i, j));
            let ch = match c {
                Some(k) if sim.grid.solid(k) => {
                    let m = sim.grid.mat[k] as usize;
                    let ch = char::from_digit(m as u32 % 36, 36).unwrap();
                    legend.insert(m, ch);
                    ch
                }
                _ => '.',
            };
            row.push(ch);
            x += 20.0;
        }
        println!("{row}");
        y -= 20.0;
    }
    for m in legend.keys() {
        let near: Vec<_> = (m.saturating_sub(1)..=m + 1)
            .filter_map(|i| data.materials.get(i).map(|d| format!("{i}={}", d.id)))
            .collect();
        println!("{m}: {}", near.join(" "));
    }
}
