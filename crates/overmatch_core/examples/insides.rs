//! What is inside a tank's modules, cell by cell, at 4 mm: each module's cells by material, and
//! for each ammo rack the rounds laid in it and the propellant in the slice (kg).
//! usage: insides <tank> [front|side] [map]   (map: the section as letters, one per 2 cells)

use overmatch_core::GameData;
use overmatch_core::params::SLICE_MM;
use overmatch_core::tank::{Facing, ModuleKind, Origin};
use std::collections::BTreeMap;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let def = data.tank(&args[0]).expect("no such tank");
    let facing = match args.get(1).map(String::as_str) {
        Some("side") => Facing::Side,
        _ => Facing::Front,
    };
    let s = def.section(facing);
    let mm = 4.0f32;
    let (g, _) = s.on_grid(&data, mm, def.calibre()).unwrap();
    let solids = s.solids(&data);
    let cell_m3 = (mm as f64 * 1e-3).powi(2) * SLICE_MM * 1e-3;
    let mut prop_total = 0.0;
    for (n, sol) in solids.iter().enumerate() {
        let Origin::Module(m) = sol.from else {
            continue;
        };
        if sol.material == overmatch_core::data::AIR {
            continue;
        }
        let module = &s.modules[m];
        let own = n as u16 + 1;
        let mut by: BTreeMap<String, (usize, f64)> = BTreeMap::new();
        let cells = g.idx(g.w - 1, g.h - 1) + 1;
        let mut powder = vec![false; cells];
        for k in (0..g.h)
            .flat_map(|j| (0..g.w).map(move |i| (i, j)))
            .map(|(i, j)| g.idx(i, j))
        {
            if g.owner[k] != own || g.mat[k] == overmatch_core::data::AIR {
                continue;
            }
            let mat = data.mat(g.mat[k]);
            let e = by.entry(mat.id.clone()).or_default();
            e.0 += 1;
            e.1 += mat.density as f64 * g.cover[k] as f64 * cell_m3;
            powder[k] = mat.id == "propellant";
        }
        // Rounds: pieces of powder that touch side by side.
        let mut seen = vec![false; cells];
        let mut rounds = 0;
        for (i0, j0) in (0..g.h).flat_map(|j| (0..g.w).map(move |i| (i, j))) {
            let k = g.idx(i0, j0);
            if !powder[k] || seen[k] {
                continue;
            }
            rounds += 1;
            let mut stack = vec![(i0, j0)];
            seen[k] = true;
            while let Some((i, j)) = stack.pop() {
                for (di, dj) in [(1i64, 0i64), (-1, 0), (0, 1), (0, -1)] {
                    let (a, b) = (i as i64 + di, j as i64 + dj);
                    if a < 0 || b < 0 || a >= g.w as i64 || b >= g.h as i64 {
                        continue;
                    }
                    let r = g.idx(a as usize, b as usize);
                    if powder[r] && !seen[r] {
                        seen[r] = true;
                        stack.push((a as usize, b as usize));
                    }
                }
            }
        }
        let list: Vec<String> = by
            .iter()
            .map(|(k, (c, kg))| format!("{k} {c} ({kg:.2} kg)"))
            .collect();
        let extra = if module.kind == ModuleKind::AmmoRack {
            let kg = by.get("propellant").map_or(0.0, |e| e.1);
            prop_total += kg;
            format!(" | {rounds} rounds, {kg:.2} kg propellant in the slice")
        } else {
            String::new()
        };
        println!("{} {m}: {}{extra}", module.name(), list.join(", "));
    }
    println!("propellant in racks: {prop_total:.2} kg");
    if args.get(2).map(String::as_str) == Some("map") {
        let letter = |k: usize| -> char {
            let id = &data.mat(g.mat[k]).id;
            match id.as_str() {
                "air" => ' ',
                "propellant" => 'p',
                "brass" => 'o',
                "explosive" => 'x',
                "water" => '~',
                "petrol" | "fuel" => 'f',
                "hydraulic_oil" => 'h',
                "engine_metal" => 'E',
                "aluminium" => 'a',
                "mild_steel" => '+',
                "glass" => 'g',
                "lead_acid" => 'b',
                "copper" => 'c',
                "rubber" => 'r',
                _ => '#',
            }
        };
        for j in (0..g.h).rev().step_by(2) {
            let row: String = (0..g.w).step_by(2).map(|i| letter(g.idx(i, j))).collect();
            println!("{}", row.trim_end());
        }
    }
}
