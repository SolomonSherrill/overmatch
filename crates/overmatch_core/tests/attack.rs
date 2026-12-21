//! Attacker mode: what wins a level, what it costs, and that every level can be won.

use overmatch_core::attack::{
    Aimed, Attempt, Level, Levels, MOST_S, Objective, Progress, Rules, Watch, Way, price, shoot,
};
use overmatch_core::modules::{ModuleRules, ModuleState, TankState};
use overmatch_core::predict::{Goal, predict, predict_win};
use overmatch_core::recording::{Batch, Recorder, Recording, Scene};
use overmatch_core::tank::{Facing, ModuleKind};
use overmatch_core::terrain::Terrain;
use overmatch_core::{CrewState, GameData, Resolution, SimParams, V2};

fn rules() -> Rules {
    Levels::embedded(&GameData::embedded()).rules
}

/// A tank that has lost these shares of its modules.
fn tank(modules: &ModuleRules, lost: &[(ModuleKind, f64)]) -> TankState {
    let one = |(index, &(kind, lost)): (usize, &(ModuleKind, f64))| ModuleState {
        kind,
        index,
        lost,
        condition: modules.condition(lost),
        vital: false,
        vital_lost: 0.0,
    };
    TankState {
        modules: lost.iter().enumerate().map(one).collect(),
        barrel_cut: false,
        vitals: Vec::new(),
    }
}

/// A crew of so many, some of them out and some only wounded.
fn crew(n: usize, down: usize, wounded: usize) -> impl Iterator<Item = CrewState> {
    (0..n).map(move |k| match k {
        k if k < down => CrewState::Incapacitated,
        k if k < down + wounded => CrewState::Wounded,
        _ => CrewState::Fine,
    })
}

fn progress(lost: &[(ModuleKind, f64)], cook_off: bool, down: (usize, usize, usize)) -> Progress {
    let data = GameData::embedded();
    let state = tank(&data.modules, lost);
    let people = crew(down.0, down.1, down.2);
    Progress::new(&rules(), &data.modules, &state, cook_off, people)
}

/// A level to try things with, whatever there is in levels.ron.
fn level(budget: u32, par: u32) -> Level {
    Level {
        backdrop: None,
        terrain: Vec::new(),
        id: "test".into(),
        tank: "ft".into(),
        facing: Facing::Front,
        range_m: 500.0,
        gun_height_m: 2.0,
        gun: "m1_76".into(),
        objective: Objective::Knockout,
        closed: None,
        budget,
        par,
        provisional: None,
        solution: Vec::new(),
        bonus: Default::default(),
        par_wins: None,
    }
}

#[test]
fn an_ammo_cook_off_alone_is_a_knockout() {
    use ModuleKind::*;
    let p = progress(&[(AmmoRack, 0.01)], true, (5, 0, 0));
    assert!(p.won(Objective::Knockout, &rules()));
    let how = p.won_by(Objective::Knockout, &rules());
    assert_eq!(how, Some(Way::CookOff));
    // Rounds that are only shot to pieces do not knock a tank out.
    let p = progress(&[(AmmoRack, 0.9)], false, (5, 0, 0));
    assert!(!p.won(Objective::Knockout, &rules()));
}

#[test]
fn half_the_crew_down_alone_is_a_knockout() {
    for (n, needed) in [(2, 1), (3, 2), (4, 2), (5, 3)] {
        let p = progress(&[], false, (n, needed, 0));
        assert!(p.won(Objective::Knockout, &rules()), "{needed} of {n}");
        let how = p.won_by(Objective::Knockout, &rules());
        assert_eq!(how, Some(Way::Crew));
    }
}

#[test]
fn two_of_five_crew_down_is_no_knockout() {
    let p = progress(&[], false, (5, 2, 3));
    assert_eq!((p.crew_down, p.crew_wounded, p.crew_needed), (2, 3, 3));
    assert!(!p.won(Objective::Knockout, &rules()));
    assert_eq!(p.won_by(Objective::Knockout, &rules()), None);
}

#[test]
fn gun_and_engine_out_is_a_knockout_and_one_of_them_is_not() {
    use ModuleKind::*;
    for (lost, wins) in [
        (vec![(Breech, 0.6), (Engine, 0.6)], true),
        (vec![(TurretRing, 0.6), (Transmission, 0.6)], true),
        (vec![(Breech, 0.6), (Engine, 0.4)], false),
        (vec![(Breech, 0.6), (TurretRing, 0.9)], false),
        (vec![(Transmission, 0.6), (Engine, 0.9)], false),
    ] {
        let p = progress(&lost, false, (5, 0, 0));
        assert_eq!(p.won(Objective::Knockout, &rules()), wins, "{lost:?}");
        let how = p.won_by(Objective::Knockout, &rules());
        assert_eq!(how, wins.then_some(Way::GunAndEngine));
    }
}

#[test]
fn an_ammo_hunt_takes_a_cook_off_or_a_quarter_of_a_rack() {
    use ModuleKind::*;
    let hunt = |lost, fire| {
        let p = progress(&[(AmmoRack, 0.0), (AmmoRack, lost)], fire, (4, 4, 0));
        p.won(Objective::AmmoHunt, &rules())
    };
    assert!(hunt(0.25, false) && hunt(0.0, true));
    assert!(!hunt(0.24, false));
}

/// Three stars, each earned on its own: par, no prediction, and the level's bonus (one shot,
/// unless the level names another).
#[test]
fn the_three_stars_are_earned_each_on_its_own() {
    use overmatch_core::attack::{Bonus, Stars};
    let (r, l) = (rules(), level(600, 400));
    let tried = |spent: u32, shots: &[&str]| {
        let mut a = Attempt::new(&l);
        a.spent = spent;
        a.shots = shots.iter().map(|s| s.to_string()).collect();
        a
    };
    let won = Progress::default();
    let stars = |l: &Level, spent, shots: &[&str], np, p: &Progress| {
        r.stars(l, &tried(spent, shots), p, np)
    };
    let s = |par, no_prediction, bonus| Stars {
        par,
        no_prediction,
        bonus,
    };
    assert_eq!(stars(&l, 401, &["ap"], false, &won), s(false, false, true));
    assert_eq!(
        stars(&l, 400, &["ap", "ap"], false, &won),
        s(true, false, false)
    );
    assert_eq!(
        stars(&l, 600, &["ap", "ap"], true, &won),
        s(false, true, false)
    );
    assert_eq!(stars(&l, 400, &["ap"], true, &won).count(), 3);
    // Other bonuses, from the level's data.
    let only = Level {
        bonus: Bonus::Only("ap".into()),
        ..l.clone()
    };
    assert!(stars(&only, 600, &["ap", "ap"], false, &won).bonus);
    assert!(!stars(&only, 600, &["ap", "apcr"], false, &won).bonus);
    let gun = Level {
        bonus: Bonus::GunIntact,
        ..l.clone()
    };
    let gun_out = Progress {
        gun_out: true,
        ..won
    };
    assert!(stars(&gun, 600, &["ap"], false, &won).bonus);
    assert!(!stars(&gun, 600, &["ap"], false, &gun_out).bonus);
    let ammo = Level {
        bonus: Bonus::AmmoUntouched,
        ..l.clone()
    };
    let hit = Progress {
        ammo_lost: 0.1,
        ..won
    };
    assert!(stars(&ammo, 600, &["ap"], false, &won).bonus);
    assert!(!stars(&ammo, 600, &["ap"], false, &hit).bonus);
    // Earned over several wins, they add up.
    let both = s(true, false, false).or(s(false, true, false));
    assert_eq!(both, s(true, true, false));
}

/// The budget is half as much again as par, but never less than the dearest shell for the gun
/// and two of the cheapest.
#[test]
fn the_budget_leaves_a_choice() {
    let data = GameData::embedded();
    let r = rules();
    let l = level(0, 0);
    let shells = l.shells(&data);
    let (cheap, dear) = (
        price(&data, shells[0]),
        price(&data, shells[shells.len() - 1]),
    );
    assert!(dear > cheap, "{cheap} {dear}");
    let floor = l.budget_floor(&data);
    assert_eq!(floor, dear + 2 * cheap);
    // (Rounded up to the step.)
    assert_eq!(r.budget(cheap, floor) % r.budget_step, 0);
    assert!(r.budget(cheap, floor) >= floor);
    assert_eq!(r.budget(4 * dear, floor), r.budget(4 * dear, 0));
    assert!(r.budget(4 * dear, floor) >= 6 * dear);
}

#[test]
fn only_rounds_that_were_bought_can_be_fired() {
    let data = GameData::embedded();
    let (ap, apcr) = (data.shell("ap").unwrap(), data.shell("apcr").unwrap());
    let mut a = Attempt::new(&level(2 * price(&data, ap), 1));
    assert!(!a.fire("ap"));
    assert!(a.buy(&data, ap));
    assert!(!a.fire("apcr"));
    assert!(a.fire("ap") && !a.fire("ap"));
    assert_eq!(a.shots, ["ap"]);
    // More can be bought at any time, as far as the money goes.
    assert!(a.buy(&data, ap));
    assert!(!a.buy(&data, ap) && !a.buy(&data, apcr));
    assert_eq!((a.rounds("ap"), a.left()), (1, 0));
    // What has not been fired can be given back.
    assert!(a.give_back(&data, ap) && !a.give_back(&data, ap));
    assert_eq!((a.rounds("ap"), a.left()), (0, price(&data, ap)));
}

#[test]
fn a_level_is_lost_only_without_rounds_and_without_money_for_one() {
    let data = GameData::embedded();
    let l = level(1500, 400);
    let cheapest = l.shells(&data)[0];
    let cost = price(&data, cheapest);
    assert!(l.shells(&data).iter().all(|s| price(&data, s) >= cost));
    let mut a = Attempt::new(&level(2 * cost - 1, 1));
    assert!(!a.out_of_rounds(&data, &l), "there is money left");
    a.buy(&data, cheapest);
    assert!(!a.out_of_rounds(&data, &l), "there is a round left");
    a.fire(&cheapest.id);
    assert!(a.out_of_rounds(&data, &l));
    a.budget += 1;
    assert!(!a.out_of_rounds(&data, &l), "one more can be bought");
}

#[test]
fn every_level_has_the_budget_its_par_gives() {
    let data = GameData::embedded();
    let Levels { rules, levels } = Levels::embedded(&data);
    // (Both objectives are there; a level can be closed while its gun has no rounds yet.)
    let of = |o: Objective| levels.iter().filter(|l| l.objective == o).count();
    assert!(of(Objective::Knockout) > 0 && of(Objective::AmmoHunt) > 0);
    assert!(levels.iter().any(|l| l.closed.is_none()));
    for l in &levels {
        if l.closed.is_some() {
            continue;
        }
        assert!(l.budget >= l.par, "{}", l.id);
        let budget = rules.budget(l.par, l.budget_floor(&data));
        assert_eq!(l.budget, budget, "{}", l.id);
        let cost = l.solution.iter().map(|a| data.shell(&a.shell).unwrap());
        let cost: u32 = cost.map(|s| price(&data, s)).sum();
        assert_eq!(l.par, cost, "{}: par is what the solution costs", l.id);
    }
}

/// Play a level's stored solution as the player would: buy, then fire.
#[test]
fn every_stored_solution_wins() {
    let data = GameData::embedded();
    let params = SimParams::test_range();
    let Levels { rules, levels } = Levels::embedded(&data);
    // (All of them, then what failed: a change to tanks or physics can break several.)
    let mut lost = Vec::new();
    for l in levels.iter().filter(|l| l.closed.is_none()) {
        let mut a = Attempt::new(l);
        for shot in &l.solution {
            assert!(a.buy(&data, data.shell(&shot.shell).unwrap()), "{}", l.id);
        }
        let mut s = l.start(&data, Resolution::DEFAULT, rules.seed).unwrap();
        let mut p = Progress::default();
        for shot in &l.solution {
            assert!(a.fire(&shot.shell));
            let cmd = l.fire_command(&data, &params, Resolution::DEFAULT, shot);
            p = shoot(&mut s, &cmd.unwrap(), l.objective, &rules);
        }
        if !p.won(l.objective, &rules) {
            lost.push(format!("{}: {p:?}", l.id));
            continue;
        }
        assert!(a.spent <= l.par);
        let stars = rules.stars(l, &a, &p, false);
        assert!(stars.par, "{}", l.id);
        if l.bonus.is_default() {
            assert_eq!(stars.bonus, l.solution.len() == 1, "{}", l.id);
        }
    }
    assert!(
        lost.is_empty(),
        "solutions that no longer win:\n{}",
        lost.join("\n")
    );
}

/// A berm in front of a tank lies between it and the edge where the shells come in, as far from
/// the edge as a tank without one: the tank moves back to make room. Levels without terrain stand
/// where they did.
#[test]
fn a_berm_lies_in_front_of_its_tank() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data).levels;
    let bermed: Vec<&Level> = levels.iter().filter(|l| !l.terrain.is_empty()).collect();
    assert!(!bermed.is_empty());
    for l in bermed {
        let bare = Level {
            terrain: Vec::new(),
            ..l.clone()
        };
        let (at, bare_at) = (l.place(&data).unwrap(), bare.place(&data).unwrap());
        let section = data.tank(&l.tank).unwrap().section(l.facing);
        let tank = section.bounds().unwrap();
        let setup = l.setup(&data, Resolution::DEFAULT).unwrap();
        let (lo, hi) = setup.terrain[0].bounds().unwrap();
        // (As far from the edge as the bare tank's front.)
        assert!((lo.x - (bare_at.x + tank.0.x)).abs() < 1e-9, "{}", l.id);
        // (In front of the armor: a long gun may reach out over it.)
        let armor = section.armor.iter().map(|p| p.outline.shape().bbox().0.x);
        let nose = armor.fold(f64::MAX, f64::min);
        assert!(hi.x < at.x + nose, "{}: the berm is not in front", l.id);
        assert!(at.x > bare_at.x, "{}", l.id);
    }
    // A berm that would push its tank off the range is refused.
    let mut too_long = Levels::embedded(&data);
    let mut bermed = too_long.levels.iter_mut().filter(|l| !l.terrain.is_empty());
    let l = bermed.next().unwrap();
    l.terrain = vec![Terrain::berm("soil", -9000.0, -300.0, 900.0, 2000.0)];
    let text = ron::to_string(&too_long).unwrap();
    let refused = Levels::from_ron(&text, &data).unwrap_err();
    assert!(refused.contains("does not fit"), "{refused}");
}

/// The Warden A1's level asks for a margin (Solomon, decision 24): its par shot wins in at least 12
/// of the prediction's 16 runs, not the bare 8 of every other level, so the next change to the sim
/// cannot quietly leave it unwinnable. (That it does is `every_stored_solution_is_sure_enough`.)
#[test]
fn the_warden_par_shot_wins_with_a_margin() {
    let data = GameData::embedded();
    let Levels { rules, levels } = Levels::embedded(&data);
    let l = levels.iter().find(|l| l.tank == "warden").unwrap();
    assert!(l.closed.is_none() && !l.solution.is_empty());
    assert_eq!(data.prediction.runs, 16);
    assert!(l.par_wins(&rules) >= 12, "{}", l.par_wins(&rules));
    for other in levels.iter().filter(|o| o.tank != "warden") {
        assert_eq!(other.par_wins(&rules), rules.par_wins, "{}", other.id);
    }
}

/// The Warden's front has a place where a long rod wins surely, and it is wide: aimed anywhere in a
/// band 150 mm tall low on the turret front, the level's par round wins in at least `par_wins` (12)
/// of the prediction's runs, so that a later physics change cannot close the level (the note after
/// decision 30; a band of 50 mm was all there was).
#[test]
fn the_warden_rod_zone_is_wide() {
    use overmatch_core::predict::solution_run;
    let data = GameData::embedded();
    let params = SimParams::test_range();
    let Levels { rules, levels } = Levels::embedded(&data);
    let l = levels.iter().find(|l| l.tank == "warden").unwrap();
    let par = &l.solution[0];
    let goal = Goal {
        objective: l.objective,
        rules: rules.clone(),
    };
    let runs = data.prediction.runs;
    let heights: Vec<f64> = (0..7).map(|n| 1625.0 + 25.0 * n as f64).collect();
    let jobs: Vec<(f64, u32)> = (heights.iter())
        .flat_map(|&y| (0..runs).map(move |n| (y, n)))
        .collect();
    let wins = overmatch_core::testing::par_map(jobs, |(y, n)| {
        let s = l.start(&data, Resolution::DEFAULT, rules.seed).unwrap();
        let shot = Aimed {
            at: V2::new(par.at.x, y),
            ..par.clone()
        };
        let cmd = l.fire_command(&data, &params, Resolution::DEFAULT, &shot);
        (y, solution_run(&s, &[cmd.unwrap()], &goal, rules.seed, n))
    });
    let mut short = Vec::new();
    for y in heights {
        let won = wins.iter().filter(|w| w.0 == y && w.1).count() as u32;
        println!("{} at {y} mm: wins {won} of {runs}", par.shell);
        if won < l.par_wins(&rules) {
            short.push(format!("{y} mm: {won} of {runs}"));
        }
    }
    assert!(
        short.is_empty(),
        "the rod zone has narrowed:\n{}",
        short.join("\n")
    );
}

/// Par only rests on shots that win in at least `par_wins` of the prediction's runs, spread as
/// the level's shots spread (more where a level asks for more): every shot of every stored solution
/// does.
#[test]
fn every_stored_solution_is_sure_enough() {
    use overmatch_core::predict::solution_run;
    let data = GameData::embedded();
    let params = SimParams::test_range();
    let Levels { rules, levels } = Levels::embedded(&data);
    let goal = |l: &Level| Goal {
        objective: l.objective,
        rules: rules.clone(),
    };
    let runs = data.prediction.runs;
    // (Every shot of a solution is varied, not only the last. The levels and runs side by side.)
    let open: Vec<&Level> = levels.iter().filter(|l| l.closed.is_none()).collect();
    let jobs: Vec<(&Level, u32)> = open
        .iter()
        .flat_map(|&l| (0..runs).map(move |n| (l, n)))
        .collect();
    let wins = overmatch_core::testing::par_map(jobs, |(l, n)| {
        let s = l.start(&data, Resolution::DEFAULT, rules.seed).unwrap();
        let cmds: Vec<_> = l
            .solution
            .iter()
            .map(|shot| {
                l.fire_command(&data, &params, Resolution::DEFAULT, shot)
                    .unwrap()
            })
            .collect();
        (
            l.id.clone(),
            solution_run(&s, &cmds, &goal(l), rules.seed, n),
        )
    });
    let mut unsure = Vec::new();
    for l in open {
        let won = wins.iter().filter(|w| w.0 == l.id && w.1).count() as u32;
        println!("{}: wins {won} of {runs}", l.id);
        if won < l.par_wins(&rules) {
            unsure.push(format!("{}: {won} of {runs}", l.id));
        }
    }
    assert!(unsure.is_empty(), "not sure enough:\n{}", unsure.join("\n"));
}

/// Two shots at a tank, the second while its damage is there still: the log of it gives the same
/// world again, and what the recording tells about the objective is what the sim says.
#[test]
fn an_attempt_replays_the_same() {
    let data = GameData::embedded();
    let (params, res) = (SimParams::test_range(), Resolution { cell_mm: 4.0 });
    let l = level(2000, 400);
    let mut s = l.start(&data, res, rules().seed).unwrap();
    let mut rec = Recording::new(&s.sim);
    let mut recorder = Recorder::new(&s.sim, 0);
    for y in [1500.0, 900.0] {
        let shot = Aimed {
            shell: "ap".into(),
            at: V2::new(1000.0, y),
            gun_height_m: 2.0,
        };
        let cmd = l.fire_command(&data, &params, res, &shot).unwrap();
        s.fire(&cmd);
        for _ in 0..4000 {
            s.sim.step();
            let mut b = Batch::default();
            recorder.observe(&s.sim, &mut b);
            rec.extend(b);
        }
    }
    let again = {
        let mut r = s.log.rerun(&data, s.sim.steps);
        while !r.advance(1000) {}
        r.sim
    };
    assert_eq!(again.state_hash(), s.sim.state_hash());
    let mut b = Batch::default();
    recorder.finish(&s.sim, &mut b);
    rec.extend(b);
    let mut scene = Scene::default();
    scene.switch(&rec);
    scene.show(&rec, rec.frames.len() - 1, 0.0);
    let shown = scene.progress(&data.modules, &rules(), 0);
    assert_eq!(shown, s.sim.progress(&rules(), 0));
    assert_eq!(again.progress(&rules(), 0), shown);
    assert!(shown.crew > 0);
}

/// The odds of a win come from the same runs as the others, and are the same each time.
#[test]
fn the_odds_of_a_win_are_predicted() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    // (One that a single shot wins, at once.)
    let mut all = levels.levels.iter();
    let level = all.find(|l| l.solution.len() == 1).expect("such a level");
    let aimed = &level.solution[0];
    let s = level
        .start(&data, Resolution::DEFAULT, levels.rules.seed)
        .expect("a range");
    let params = SimParams::test_range();
    let shot = |aimed: &Aimed| {
        level
            .fire_command(&data, &params, Resolution::DEFAULT, aimed)
            .expect("a shot")
    };
    let goal = Goal {
        objective: level.objective,
        rules: levels.rules.clone(),
    };
    let odds = |aimed: &Aimed| predict_win(&s.sim, &shot(aimed), Some(&goal), 1, 4);
    let good = odds(aimed);
    assert!(good.won >= 1 && good.runs() == 4, "{good:?}");
    assert_eq!(odds(aimed), good);
    // Nobody is hit by a shot over the top of it.
    let over = Aimed {
        at: aimed.at + V2::new(0.0, 3000.0),
        ..aimed.clone()
    };
    assert_eq!(odds(&over).won, 0);
    // Without anything to win nothing is won.
    assert_eq!(predict(&s.sim, &shot(aimed), 1, 4).won, 0);
}

/// A shot is not over while anything burns or moves, up to about ten seconds; then it is, burning
/// or not.
#[test]
fn a_shot_is_followed_while_it_burns() {
    let mut w = Watch::default();
    let mut age = 0.0;
    while age < MOST_S - 0.05 {
        assert!(!w.over(age, true, false), "over at {age} s while it burns");
        age += 0.1;
    }
    assert!((9.5..=10.5).contains(&MOST_S));
    assert!(w.over(MOST_S, true, false));
    // Once nothing burns or moves, a moment later.
    let mut w = Watch::default();
    assert!(!w.over(2.0, true, false));
    assert!(!w.over(2.2, false, false));
    assert!(w.over(2.6, false, false));
}

/// A run of the prediction that leaves a fire goes on while it burns, up to `burning_s` after the
/// outcome (so a fire that reaches the rounds then counts), and no longer.
#[test]
fn a_prediction_follows_a_fire() {
    use overmatch_core::predict::Attempt as Run;
    use overmatch_core::tank::TankSpec;
    let mut data = GameData::embedded();
    let rules = rules();
    // Straight down into the Panzer IV's fuel tank from under its engine deck. (A round with a
    // burster: since the plate resists a nose as a cavity opens in it, no solid round does enough
    // work there to set the fuel alight by its heat alone.)
    let shot = overmatch_core::FireCommand {
        shell: "aphe".into(),
        pos_mm: V2::new(2500.0 + 3200.0, 1500.0),
        vel: V2::new(0.0, -600.0),
        yaw_deg: 0.0,
    };
    let goal = Goal {
        objective: Objective::Knockout,
        rules: rules.clone(),
    };
    let mut ends = Vec::new();
    for burning_s in [0.0, data.prediction.burning_s] {
        data.prediction.burning_s = burning_s;
        let setup = overmatch_core::RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm: 4.0 },
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: vec![TankSpec {
                tank: "hartmann".into(),
                facing: Facing::Front,
                at: V2::new(2500.0, 0.0),
                crew: Vec::new(),
            }],
        };
        let world = overmatch_core::Sim::new(&data, SimParams::test_range(), &setup, 1);
        let mut run = Run::new(&world, &shot, 1, 0).going_for(Some(goal.clone()));
        let fate = loop {
            if let Some(f) = run.advance(1024) {
                break f;
            }
        };
        assert!(!fate.won && run.burning(), "{fate:?}");
        ends.push(run.time());
    }
    let (short, long) = (ends[0], ends[1]);
    let window = GameData::embedded().prediction.burning_s;
    assert!(short < 0.05, "without the window it stops at {short} s");
    assert!(
        long >= window && long < window + 0.01,
        "followed until {long} s"
    );
}

/// Shots land within the gun's spread, which grows with range: to either side, more often near
/// the middle, across the path, and the same for the same shot every time.
#[test]
fn shots_spread_more_the_further_away() {
    use overmatch_core::gun::{dispersed, shot_spread};
    let data = GameData::embedded();
    let near = level(0, 0);
    let far = Level {
        range_m: 3.0 * near.range_m,
        ..level(0, 0)
    };
    let (r, r3) = (near.spread_mm(&data), far.spread_mm(&data));
    assert!(r > 0.0 && (r3 - 3.0 * r).abs() < 1e-9, "{r} {r3}");
    let draws: Vec<f64> = (0..400).map(|n| shot_spread(1, n, r)).collect();
    assert!(draws.iter().all(|d| d.abs() <= r));
    assert_eq!(shot_spread(1, 7, r), shot_spread(1, 7, r));
    assert_ne!(shot_spread(1, 7, r), shot_spread(2, 7, r));
    let inner = draws.iter().filter(|d| d.abs() < 0.5 * r).count();
    assert!(inner > 260, "{inner} of 400 in the middle half");
    assert!(draws.iter().any(|d| *d > 0.5 * r) && draws.iter().any(|d| *d < -0.5 * r));
    let cmd = overmatch_core::FireCommand {
        shell: "ap".into(),
        pos_mm: V2::new(0.0, 1000.0),
        vel: V2::new(700.0, -10.0),
        yaw_deg: 0.0,
    };
    let moved = dispersed(&cmd, 100.0).pos_mm - cmd.pos_mm;
    assert!((moved.len() - 100.0).abs() < 1e-9);
    assert!(moved.dot(cmd.vel).abs() < 1e-6);
}

/// Every round a gun lists is a shell there is, made for that gun; every level is fought with one
/// of the guns, in the order they unlock; and each gun's rounds are what its levels' shops sell.
#[test]
fn every_gun_fires_rounds_that_exist() {
    let data = GameData::embedded();
    let Levels { levels, .. } = Levels::embedded(&data);
    assert!(!data.guns.is_empty());
    for g in &data.guns {
        for id in &g.rounds {
            let s = data
                .shell(id)
                .unwrap_or_else(|| panic!("{}: no round {id}", g.id));
            let bore = s.gun_mm.unwrap_or(s.caliber_mm);
            assert!((bore - g.caliber_mm).abs() < 0.05, "{}: {id}", g.id);
        }
    }
    let mut last = 0;
    for l in &levels {
        let n = data.guns.iter().position(|g| g.id == l.gun).expect("a gun");
        assert!(n >= last, "{}: out of the guns' order", l.id);
        last = n;
        let mut sold: Vec<&str> = l.shells(&data).iter().map(|s| s.id.as_str()).collect();
        let mut rounds: Vec<&str> = data.guns[n].rounds.iter().map(|r| r.as_str()).collect();
        sold.sort();
        rounds.sort();
        assert_eq!(sold, rounds, "{}", l.id);
        assert!(
            l.closed.is_some() || !sold.is_empty(),
            "{}: nothing to buy",
            l.id
        );
    }
    // (The lineup Solomon approved; the screened KV-1 is the 75 mm's last level, decision 15.)
    let ids: Vec<&str> = data.guns.iter().map(|g| g.id.as_str()).collect();
    assert_eq!(
        ids,
        ["m6_37", "m3_75", "m1_76", "m3_90", "m68_105", "m256_120"]
    );
    let at = |id: &str| levels.iter().position(|l| l.id == id).unwrap();
    assert!(at("hartmann_front") < at("zorin_front"));
    assert!(at("zorin_front") < at("kv1e_front"));
    assert!(at("kv1e_front") < at("sherman_front"));
    let gun = |id: &str| &levels[at(id)].gun;
    assert_eq!(gun("kv1e_front"), "m3_75");
    let m1: Vec<&str> = (levels.iter())
        .filter(|l| l.gun == "m1_76")
        .map(|l| l.id.as_str())
        .collect();
    assert_eq!(m1, ["sherman_front", "tiger_front", "panther_side"]);
}

/// The first gun is there from the start; each next one once every level of the gun before it is
/// won (closed levels do not count), and only levels of an open gun can be played.
#[test]
fn guns_unlock_in_order_as_their_levels_are_won() {
    let data = GameData::embedded();
    let levels = Levels::embedded(&data);
    // (Guns whose levels are all closed hold nothing back: with nothing won, the guns up to the
    // first with a level that can be played are open.)
    let has_open = |g: &str| {
        levels
            .levels
            .iter()
            .any(|l| l.gun == g && l.closed.is_none())
    };
    let first = data.guns.iter().position(|g| has_open(&g.id)).unwrap();
    assert_eq!(levels.guns_open(&data, |_| false), first + 1);
    assert_eq!(levels.guns_open(&data, |_| true), data.guns.len());
    // Win the levels one after the other: a gun opens exactly when its predecessor's last open
    // level is won.
    let mut won: Vec<String> = Vec::new();
    for (n, l) in levels.levels.iter().enumerate() {
        let open = levels.guns_open(&data, |id| won.iter().any(|w| w == id));
        let gun = data.guns.iter().position(|g| g.id == l.gun).unwrap();
        assert!(
            gun < open,
            "{}: its gun is not open after the levels before it",
            l.id
        );
        let playable = levels.playable(&data, n, |id| won.iter().any(|w| w == id));
        assert_eq!(playable, l.closed.is_none(), "{}", l.id);
        won.push(l.id.clone());
    }
    // Nothing won: only the levels of that first gun with open levels can be played.
    for (n, l) in levels.levels.iter().enumerate() {
        let gun = data.guns.iter().position(|g| g.id == l.gun).unwrap();
        let playable = levels.playable(&data, n, |_| false);
        assert_eq!(playable, l.closed.is_none() && gun <= first, "{}", l.id);
    }
}

/// Every level fires from the muzzle of the player's tank that carries its gun, and so does every
/// shot of its solution (Solomon, Dec 19).
#[test]
fn every_level_fires_from_its_tanks_muzzle() {
    let data = GameData::embedded();
    for l in Levels::embedded(&data).levels {
        let gun = data.gun(&l.gun).unwrap();
        assert_eq!(l.gun_height_m, gun.muzzle_height_m, "{}", l.id);
        for s in &l.solution {
            assert_eq!(s.gun_height_m, gun.muzzle_height_m, "{}", l.id);
        }
    }
    for g in &data.guns {
        assert!((1.5..2.6).contains(&g.muzzle_height_m), "{}", g.id);
        assert_eq!(data.muzzle_height_m(g.caliber_mm), g.muzzle_height_m);
    }
}
