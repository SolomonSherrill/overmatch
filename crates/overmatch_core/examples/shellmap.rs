//! Shell cell map mid-penetration: shellmap <shell> <plate mm> <angle> <cell> <us after contact>
use overmatch_core::scenario::ScenarioSpec;
use overmatch_core::{GameData, Resolution, Sim, SimParams};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let t: f64 = a[1].parse().unwrap();
    let ang: f64 = a[2].parse().unwrap();
    let cell: f32 = a[3].parse().unwrap();
    let after: f64 = a[4].parse::<f64>().unwrap() * 1e-6;
    let data = GameData::embedded();
    let spec =
        ScenarioSpec::single_plate(Resolution { cell_mm: cell }, "rha", t, ang, &a[0], 760.0);
    let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let print = |sim: &Sim, label: &str| {
        let b = sim.bodies.iter().find(|b| b.primary).unwrap();
        let (a0, a1) = (
            b.cells.iter().map(|c| c.ka).min().unwrap(),
            b.cells.iter().map(|c| c.ka).max().unwrap(),
        );
        let (b0, b1) = (
            b.cells.iter().map(|c| c.kb).min().unwrap(),
            b.cells.iter().map(|c| c.kb).max().unwrap(),
        );
        let mut grid = vec![vec![' '; (a1 - a0 + 1) as usize]; (b1 - b0 + 1) as usize];
        let (mut dead, mut dmg, mut alive) = (0, 0, 0);
        let mut dmg_where = Vec::new();
        for c in &b.cells {
            let ch = if !c.alive {
                dead += 1;
                '.'
            } else if c.integ < 0.999 {
                dmg += 1;
                dmg_where.push((c.ka, c.kb, c.integ));
                if c.integ < 0.5 { '+' } else { '=' }
            } else {
                alive += 1;
                if c.penetrator { '#' } else { 'o' }
            };
            grid[(c.kb - b0) as usize][(c.ka - a0) as usize] = ch;
        }
        // spacing check
        let mut sp: Vec<f64> = Vec::new();
        for c in b.cells.iter().take(400) {
            if let Some(n) = b.cells.iter().find(|n| n.kb == c.kb && n.ka == c.ka + 1) {
                sp.push(n.a - c.a);
            }
            if let Some(n) = b.cells.iter().find(|n| n.ka == c.ka && n.kb == c.kb + 1) {
                sp.push(n.b - c.b);
            }
        }
        let (smin, smax) = sp
            .iter()
            .fold((f64::MAX, f64::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
        println!(
            "== {label}: t={:.1}us alive={alive} damaged={dmg} dead={dead} lattice spacing {smin:.3}..{smax:.3} mm (cell {cell}) angle={:.2}deg (nose at right)",
            sim.time * 1e6,
            b.angle.to_degrees()
        );
        for row in grid.iter().rev() {
            println!("   {}", row.iter().collect::<String>());
        }
        if !dmg_where.is_empty() {
            println!(
                "   damaged (ka,kb,integ): {:?}",
                &dmg_where[..dmg_where.len().min(30)]
            );
        }
    };
    let mut t_contact = None;
    print(&sim, "at fire");
    for _ in 0..3_000_000 {
        sim.step();
        if t_contact.is_none() {
            t_contact = sim.report.first_contact_s;
        }
        if let Some(tc) = t_contact
            && sim.time - tc >= after
        {
            break;
        }
    }
    print(&sim, "mid-penetration");
}
