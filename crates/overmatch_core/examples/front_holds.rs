//! Fire rounds at a level's tank as the level fires them, every 80 mm from belly to roof and at the
//! edges given, and print what got through. usage: front_holds [level] [shell,...] [seeds]
//! (HEIGHTS=y,y,... to fire only there; CELL=2 for Fine; HITS=1 prints what reached the crew;
//! EVENTS=1 the first 8 ms of each shot's events.)
use overmatch_core::attack::{Aimed, Levels};
use overmatch_core::testing::par_map;
use overmatch_core::{GameData, Resolution, Sim, SimParams, V2};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let level_id = a.first().map_or("warden_front", |s| s.as_str());
    let data = GameData::embedded();
    let shells: Vec<String> = a
        .get(1)
        .map_or(data.shells.iter().map(|s| s.id.clone()).collect(), |s| {
            s.split(',').map(String::from).collect()
        });
    let seeds: u64 = a.get(2).map_or(1, |s| s.parse().unwrap());
    let cell_mm: f32 = std::env::var("CELL").map_or(4.0, |s| s.parse().unwrap());
    let res = Resolution { cell_mm };
    let levels = Levels::embedded(&data).levels;
    let level = levels.iter().find(|l| l.id == level_id).expect("level");
    let tank = data.tank(&level.tank).unwrap();
    let front = tank.front.bounds().unwrap().0.x;
    let heights: Vec<f64> = std::env::var("HEIGHTS").map_or(
        (0..27)
            .map(|n| 440.0 + n as f64 * 80.0)
            .chain([
                700.0, 850.0, 1150.0, 1300.0, 1440.0, 1560.0, 1580.0, 1750.0, 1950.0, 2150.0,
                2280.0, 2400.0,
            ])
            .collect(),
        |s| s.split(',').map(|x| x.parse().unwrap()).collect(),
    );
    for shell in &shells {
        let shots: Vec<(f64, u64)> = heights
            .iter()
            .flat_map(|&y| (1..=seeds).map(move |s| (y, s)))
            .collect();
        let out = par_map(shots, |(y, seed)| {
            let params = SimParams::test_range();
            let aimed = Aimed {
                shell: shell.clone(),
                at: V2::new(front, y),
                gun_height_m: level.gun_height_m,
            };
            let Some(cmd) = level.fire_command(&data, &params, res, &aimed) else {
                return (y, seed, "never arrives".to_string(), 0.0, false);
            };
            let setup = level.setup(&data, res).unwrap();
            let mut sim = Sim::new(&data, params, &setup, seed);
            sim.fire(&cmd);
            overmatch_core::scenario::finish(&mut sim, 3e-3);
            if std::env::var("EVENTS").is_ok() {
                for e in sim.events.iter().filter(|e| e.time < 8e-3) {
                    let k = format!("{:?}", e.kind);
                    let k = k.split([' ', '{', '(']).next().unwrap_or("");
                    if !matches!(k, "CrewHit" | "Spall" | "Fragment") {
                        println!(
                            "  {y}/{seed} {:.0} us {k} at {:.0},{:.0}",
                            e.time * 1e6,
                            e.pos.x,
                            e.pos.y
                        );
                    }
                }
            }
            if std::env::var("HITS").is_ok() {
                for e in &sim.events {
                    if let overmatch_core::events::EventKind::CrewHit {
                        dummy,
                        part,
                        speed,
                        energy_j,
                        dir,
                    } = &e.kind
                    {
                        println!(
                            "  {y}/{seed} {:.0} us at {:.0},{:.0}: dummy {dummy} {part:?} {speed:.0} m/s {energy_j:.0} J dir {:.2},{:.2}",
                            e.time * 1e6,
                            e.pos.x,
                            e.pos.y,
                            dir.x,
                            dir.y
                        );
                    }
                }
            }
            let outcome = sim
                .report
                .outcome
                .map_or("-".to_string(), |o| o.label().to_string());
            let hit: f64 = sim.report.crew.iter().map(|c| c.energy_j).sum();
            let hurt = sim
                .crew
                .dummies
                .iter()
                .any(|d| d.state != overmatch_core::CrewState::Fine);
            (y, seed, outcome, hit, hurt)
        });
        let bad: Vec<String> = out
            .iter()
            .filter(|o| o.2 == "penetrated" || o.3 > 0.0 || o.4)
            .map(|o| {
                format!(
                    "{:.0}/{} {} crew {:.0} J{}",
                    o.0,
                    o.1,
                    o.2,
                    o.3,
                    if o.4 { " hurt" } else { "" }
                )
            })
            .collect();
        println!(
            "{shell}: {} of {} shots get in{}{}",
            bad.len(),
            out.len(),
            if bad.is_empty() { "" } else { ": " },
            bad.join(", ")
        );
    }
}
