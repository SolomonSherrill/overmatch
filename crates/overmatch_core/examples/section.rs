//! A tank's cross-section as text, with its crew, to check a layout without the game.
//! cargo run -p overmatch_core --example section -- zorin front [mm per letter]
//!
//! Letters: # armor, a turret's @, a mantlet's M; E engine, T transmission, B breech, = barrel, R turret ring,
//! A ammo, F fuel, S driveshaft, W radiator, Q radio, V batteries, O sight, G generator, H traverse;
//! crew by the first letter of their role, small.

use overmatch_core::tank::{Group, ModuleKind, Origin, Section};
use overmatch_core::{Facing, GameData, V2};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let data = GameData::embedded();
    let facing = match args.get(1).map(String::as_str) {
        Some("side") => Facing::Side,
        _ => Facing::Front,
    };
    let mm: f64 = args.get(2).map_or(50.0, |a| a.parse().expect("mm"));
    let tank = data.tank(&args[0]).expect("no such tank");
    let s = tank.section(facing);
    let (solids, dummies) = (s.solids(&data), s.dummies(facing, V2::ZERO));
    let barrels = Section::first_barrel(&solids);
    let (lo, hi) = s.bounds().unwrap();
    println!(
        "{} {facing:?}: x {:.0}..{:.0}, y {:.0}..{:.0}",
        tank.name, lo.x, hi.x, lo.y, hi.y
    );
    // (Characters are about twice as high as wide.)
    let mut y = hi.y + mm;
    while y > 0.0 {
        let mut line = String::new();
        let mut x = lo.x;
        while x < hi.x + mm {
            let within = |f: &dyn Fn(V2) -> bool| {
                (0..4).any(|i| {
                    (0..8).any(|j| f(V2::new(x + i as f64 * mm / 4.0, y - j as f64 * mm / 4.0)))
                })
            };
            let solid = (0..solids.len()).rev().find(|&n| {
                within(&|p| solids[n].shape.contains(p))
                    && solids[n].material != overmatch_core::AIR
            });
            let who = dummies.iter().find(|d| {
                let places = data.crew.posture(d);
                within(&|p| data.crew.body(d).part_at(&places, p).is_some())
            });
            let solid = solid.map(|n| match solids[n].from {
                Origin::Armor(i) => match s.armor[i].group {
                    Group::Hull => '#',
                    Group::Turret => '@',
                    Group::Mantlet => 'M',
                },
                Origin::Module(_) if n >= barrels => '=',
                Origin::Module(i) => match s.modules[i].kind {
                    ModuleKind::Engine => 'E',
                    ModuleKind::Transmission => 'T',
                    ModuleKind::Breech | ModuleKind::Barrel => 'B',
                    ModuleKind::TurretRing => 'R',
                    ModuleKind::AmmoRack => 'A',
                    ModuleKind::FuelTank => 'F',
                    ModuleKind::Track => 'k',
                    ModuleKind::RoadWheel => 'o',
                    ModuleKind::Suspension => 's',
                    ModuleKind::Driveshaft => 'S',
                    ModuleKind::Radiator => 'W',
                    ModuleKind::Radio => 'Q',
                    ModuleKind::Battery => 'V',
                    ModuleKind::Sight => 'O',
                    ModuleKind::Generator => 'G',
                    ModuleKind::Traverse => 'H',
                },
            });
            let who = who.and_then(|d| d.role.chars().next());
            line.push(match (solid, who) {
                (Some(_), Some(_)) => '*',
                (Some(c), None) | (None, Some(c)) => c,
                _ => ' ',
            });
            x += mm;
        }
        println!("{:5.0} {}", y, line.trim_end());
        y -= 2.0 * mm;
    }
}
