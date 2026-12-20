//! Finds par for the levels of attacker mode: the cheapest rounds that win, by trying them. Prints
//! the levels as they go into levels.ron, and what the search took.
//! usage: par [minutes per level] [tank[:front|:side][:ammo][:gun=<id>][:range=<m>]]...
//!
//! Range, gun, terrain, backdrop, bonus and par_wins come from the level of that tank and side in
//! levels.ron where there is one (the 76 mm M1 at 500 m otherwise); gun= (an id in guns.ron) and
//! range= change them.
//!
//! One shot first: aim points every 150 mm along the face (and the level's stored one-shot
//! solution, if it has one), then every 50 mm round the best ones,
//! for each shell, the cheapest first. Then, where that could be cheaper or nothing has won yet, a
//! second shot after the three best first ones, and a third after the three best pairs. Points are
//! judged by how near the tank is to being knocked out (`Progress::close`). A win only counts if
//! it also wins in at least `Rules::par_wins` of the prediction's runs with every one of its
//! shots varied as the prediction varies a shot (`predict::solution_run`), so par never rests on
//! a lucky shot, first or last. (Shots in levels land exactly where they are aimed: no
//! dispersion.) A tank that cannot be won from the front is tried from the side. (Built without the `native` feature, as by default,
//! each run takes one thread, and as many run side by side as the machine has cores, less three,
//! or as PAR_THREADS says.)

use overmatch_core::attack::{Aimed, Level, Levels, Objective, Progress, Rules, price, shoot};
use overmatch_core::predict::{Goal, solution_run};
use overmatch_core::session::Session;
use overmatch_core::tank::Facing;
use overmatch_core::{GameData, Resolution, SimParams, V2};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const COARSE_MM: f64 = 150.0;
const FINE_MM: f64 = 50.0;
/// First shots (and pairs) gone on from, and shots tried after each (all shells together).
const BEST: usize = 3;
const NEXT_POINTS: usize = 20;
/// Coarse points looked at more closely, for each shell.
const CLOSER: usize = 4;
const GUN_HEIGHT_M: f64 = 2.0;
const RANGE_M: f64 = 500.0;
const GUN: &str = "m1_76";

/// Shots tried one after the other, and what came of them.
#[derive(Clone)]
struct Tried {
    shots: Vec<Aimed>,
    progress: Progress,
    close: f64,
}

struct Search<'a> {
    data: &'a GameData,
    rules: &'a Rules,
    level: Level,
    base: Session,
    end: Instant,
    runs: usize,
    late: bool,
    threads: usize,
    /// Wins that were not sure enough, and the runs that showed it.
    unsure: usize,
    /// The level's stored one-shot solution, tried along with the first pass (it may lie between
    /// its points, found by a finer scan such as examples/sure.rs).
    stored: Option<Aimed>,
}

impl Search<'_> {
    /// Follow each world with a shot. Those that the time does not reach for are left out.
    fn try_all(&mut self, jobs: Vec<(&Session, Vec<Aimed>)>) -> Vec<Tried> {
        let (next, params) = (AtomicUsize::new(0), SimParams::test_range());
        let done: Mutex<Vec<(usize, Tried)>> = Mutex::new(Vec::new());
        let (level, data, rules, end) = (&self.level, self.data, self.rules, self.end);
        std::thread::scope(|scope| {
            for _ in 0..self.threads {
                scope.spawn(|| {
                    while let Some((from, shots)) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                        if Instant::now() > end {
                            break;
                        }
                        let n = jobs.iter().position(|j| std::ptr::eq(&j.1, shots)).unwrap();
                        let last = shots.last().unwrap();
                        let cmd = level.fire_command(data, &params, Resolution::DEFAULT, last);
                        let Some(cmd) = cmd else { continue };
                        let mut s = (*from).clone();
                        let progress = shoot(&mut s, &cmd, level.objective, rules);
                        let tried = Tried {
                            close: progress.close(level.objective, rules),
                            shots: shots.clone(),
                            progress,
                        };
                        done.lock().unwrap().push((n, tried));
                    }
                });
            }
        });
        let mut done = done.into_inner().unwrap();
        done.sort_by_key(|d| d.0);
        self.runs += done.len();
        self.late |= done.len() < jobs.len() && Instant::now() > self.end;
        done.into_iter().map(|d| d.1).collect()
    }

    fn cost(&self, shots: &[Aimed]) -> u32 {
        let one = |s: &Aimed| price(self.data, self.data.shell(&s.shell).unwrap());
        shots.iter().map(one).sum()
    }

    fn won(&self, t: &Tried) -> bool {
        t.progress.won(self.level.objective, self.rules)
    }

    /// Of the runs of the prediction, with every shot varied, how many these shots win, from the
    /// start of the level.
    fn sure(&mut self, shots: &[Aimed]) -> u32 {
        let (data, level) = (self.data, &self.level);
        let params = SimParams::test_range();
        let cmds: Option<Vec<_>> = shots
            .iter()
            .map(|a| level.fire_command(data, &params, Resolution::DEFAULT, a))
            .collect();
        let Some(cmds) = cmds else {
            return 0;
        };
        let goal = Goal {
            objective: level.objective,
            rules: self.rules.clone(),
        };
        let runs = data.prediction.runs;
        let (next, won) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let base = &self.base;
        std::thread::scope(|scope| {
            for _ in 0..self.threads.min(runs as usize) {
                scope.spawn(|| {
                    loop {
                        let n = next.fetch_add(1, Ordering::Relaxed) as u32;
                        if n >= runs {
                            break;
                        }
                        let win = solution_run(base, &cmds, &goal, self.rules.seed, n);
                        won.fetch_add(win as usize, Ordering::Relaxed);
                    }
                });
            }
        });
        self.runs += runs as usize;
        won.into_inner() as u32
    }

    /// The first of these (in their order) that wins, and wins surely enough.
    fn first_sure(&mut self, tried: &[Tried]) -> Option<Vec<Aimed>> {
        let won: Vec<&Tried> = tried.iter().filter(|t| self.won(t)).collect();
        for t in won {
            if Instant::now() > self.end {
                self.late = true;
                return None;
            }
            let wins = self.sure(&t.shots);
            if wins >= self.level.par_wins(&self.rules) {
                return Some(t.shots.clone());
            }
            self.unsure += 1;
        }
        None
    }

    /// The world after these shots.
    fn after(&self, shots: &[Aimed]) -> Session {
        let mut s = self.base.clone();
        for a in shots {
            let params = SimParams::test_range();
            let cmd = self
                .level
                .fire_command(self.data, &params, Resolution::DEFAULT, a);
            shoot(&mut s, &cmd.unwrap(), self.level.objective, self.rules);
        }
        s
    }

    /// A point on the face at this height: the first armor there is.
    fn point(&self, shell: &str, y: f64) -> Option<Aimed> {
        let section = self.data.tank(&self.level.tank)?.section(self.level.facing);
        let from = V2::new(section.bounds()?.0.x - 10.0, y);
        let solids = section.solids(self.data);
        let hits = solids
            .iter()
            .filter_map(|s| s.shape.ray_hit(from, V2::new(1.0, 0.0)));
        let d = hits.fold(f64::MAX, f64::min);
        (d < f64::MAX).then(|| Aimed {
            shell: shell.into(),
            at: V2::new((from.x + d).round(), y),
            gun_height_m: self.level.gun_height_m,
        })
    }

    fn heights(&self, step: f64) -> Vec<f64> {
        let tank = self.data.tank(&self.level.tank).unwrap();
        let (lo, hi) = tank.section(self.level.facing).bounds().unwrap();
        let first = (lo.y / step).ceil() as usize;
        (first..=(hi.y / step) as usize)
            .map(|n| n as f64 * step)
            .collect()
    }

    /// The cheapest way to win that can be found.
    fn run(&mut self) -> Option<Vec<Aimed>> {
        let shells: Vec<String> = self
            .level
            .shells(self.data)
            .iter()
            .map(|s| s.id.clone())
            .collect();
        let base = self.base.clone();
        let mut singles: Vec<Tried> = Vec::new();
        let mut best: Option<Vec<Aimed>> = None;
        for shell in &shells {
            let points = |s: &Self, ys: &[f64]| -> Vec<Vec<Aimed>> {
                ys.iter()
                    .filter_map(|&y| Some(vec![s.point(shell, y)?]))
                    .collect()
            };
            let mut coarse = points(self, &self.heights(COARSE_MM));
            coarse.extend(
                (self.stored.iter())
                    .filter(|a| &a.shell == shell)
                    .map(|a| vec![a.clone()]),
            );
            let mut tried = self.try_all(coarse.into_iter().map(|s| (&base, s)).collect());
            sort(&mut tried);
            if !tried.iter().any(|t| self.won(t)) {
                let mut near: Vec<f64> = Vec::new();
                for t in tried.iter().take(CLOSER) {
                    let y = t.shots[0].at.y;
                    for n in [-2.0, -1.0, 1.0, 2.0].map(|n| y + n * FINE_MM) {
                        if !near.contains(&n) {
                            near.push(n);
                        }
                    }
                }
                let fine = points(self, &near);
                tried.extend(self.try_all(fine.into_iter().map(|s| (&base, s)).collect()));
                sort(&mut tried);
            }
            best = self.first_sure(&tried);
            singles.extend(tried);
            if best.is_some() {
                break;
            }
        }
        sort(&mut singles);
        let mut from = singles;
        for _ in 0..2 {
            // (A pair is looked for after a single shot that wins too: it may be cheaper.)
            let cheapest = self.cost(
                &self
                    .point(&shells[0], from.first()?.shots[0].at.y)
                    .into_iter()
                    .collect::<Vec<_>>(),
            );
            // (The best of those that can still be gone on from for less than the best win.)
            let most = best.as_ref().map_or(u32::MAX, |b| self.cost(b));
            from.retain(|t| !self.won(t) && self.cost(&t.shots) + cheapest < most);
            from.truncate(BEST);
            let worlds: Vec<(Session, Tried)> = from
                .iter()
                .map(|t| (self.after(&t.shots), t.clone()))
                .collect();
            let all = self.heights(COARSE_MM);
            let every = all.len().div_ceil((NEXT_POINTS / shells.len()).max(1));
            let ys: Vec<f64> = all.into_iter().step_by(every).collect();
            let mut jobs: Vec<(&Session, Vec<Aimed>)> = Vec::new();
            for (world, t) in &worlds {
                for shell in &shells {
                    for p in ys.iter().filter_map(|&y| self.point(shell, y)) {
                        let mut shots = t.shots.clone();
                        shots.push(p);
                        jobs.push((world, shots));
                    }
                }
            }
            jobs.sort_by_key(|j| self.cost(&j.1));
            let mut tried = Vec::new();
            // (By price, so the first price that wins is the cheapest.)
            while !jobs.is_empty() {
                let price = self.cost(&jobs[0].1);
                let n = jobs.iter().take_while(|j| self.cost(&j.1) == price).count();
                if price >= most {
                    break;
                }
                let now: Vec<_> = jobs.drain(..n).collect();
                let mut got = self.try_all(now);
                sort(&mut got);
                if let Some(shots) = self.first_sure(&got) {
                    best = Some(shots);
                    break;
                }
                tried.extend(got);
            }
            if best.is_some() || self.late {
                break;
            }
            sort(&mut tried);
            from = tried;
        }
        if best.is_none()
            && let Some(t) = from.first()
        {
            eprintln!("  nearest: {:?}", t.progress);
        }
        best
    }
}

/// The nearest to a win first. (In a fixed order where they are the same.)
fn sort(v: &mut [Tried]) {
    v.sort_by(|a, b| b.close.total_cmp(&a.close));
}

fn main() {
    let data = GameData::embedded();
    let Levels { rules, levels } = Levels::embedded(&data);
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let minutes = args.first().and_then(|a| a.parse::<f64>().ok());
    if minutes.is_some() {
        args.remove(0);
    }
    let minutes = minutes.unwrap_or(15.0);
    // (PAR_THREADS sets how many, for a machine shared with other work.)
    let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
    let threads = std::env::var("PAR_THREADS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(cores.saturating_sub(3).max(1));
    if args.is_empty() {
        args = data.tanks.iter().map(|t| t.id.clone()).collect();
    }
    for s in &data.shells {
        eprintln!("{}: {} a round", s.short, price(&data, s));
    }
    for arg in &args {
        let parts: Vec<&str> = arg.split(':').collect();
        let Some(tank) = data.tank(parts[0]) else {
            eprintln!("{arg}: no such tank");
            continue;
        };
        let ammo = parts.contains(&"ammo");
        let set = |key: &str| {
            let v = parts
                .iter()
                .find_map(|p| p.strip_prefix(key)?.strip_prefix('='));
            v.map(|v| v.parse::<f64>().expect("a number"))
        };
        let sides = [("front", Facing::Front), ("side", Facing::Side)];
        let only = sides.iter().any(|s| parts.contains(&s.0));
        for (name, facing) in sides {
            if only && !parts.contains(&name) {
                continue;
            }
            let id = format!("{}_{name}", tank.id);
            let was = levels.iter().find(|l| l.id == id);
            let objective = match (ammo, was) {
                (true, _) => Objective::AmmoHunt,
                (false, Some(l)) => l.objective,
                _ => Objective::Knockout,
            };
            let mut level = Level {
                terrain: was.map_or(Vec::new(), |l| l.terrain.clone()),
                backdrop: was.and_then(|l| l.backdrop.clone()),
                bonus: was.map_or(Default::default(), |l| l.bonus.clone()),
                par_wins: was.and_then(|l| l.par_wins),
                id,
                tank: tank.id.clone(),
                facing,
                range_m: set("range").or(was.map(|l| l.range_m)).unwrap_or(RANGE_M),
                gun_height_m: was.map_or(GUN_HEIGHT_M, |l| l.gun_height_m),
                gun: (parts.iter())
                    .find_map(|p| p.strip_prefix("gun="))
                    .map(str::to_string)
                    .or(was.map(|l| l.gun.clone()))
                    .unwrap_or(GUN.into()),
                objective,
                closed: None,
                budget: 0,
                par: 0,
                provisional: None,
                solution: Vec::new(),
            };
            // (Fired from the muzzle of the player's tank that carries the level's gun.)
            if let Some(g) = data.gun(&level.gun) {
                level.gun_height_m = g.muzzle_height_m;
            }
            let start = Instant::now();
            let base = level.start(&data, Resolution::DEFAULT, rules.seed).unwrap();
            let mut search = Search {
                data: &data,
                rules: &rules,
                level,
                base,
                end: start + Duration::from_secs_f64(minutes * 60.0),
                runs: 0,
                late: false,
                threads,
                unsure: 0,
                stored: was
                    .filter(|l| l.solution.len() == 1)
                    .map(|l| l.solution[0].clone()),
            };
            let found = search.run();
            let took = start.elapsed().as_secs_f64() / 60.0;
            let (runs, late, unsure) = (search.runs, search.late, search.unsure);
            let Some(shots) = found else {
                let why = if late { " in the time there was" } else { "" };
                eprintln!(
                    "{} {name}: {runs} runs, {took:.1} min: no win{why}",
                    tank.name
                );
                continue;
            };
            let par = search.cost(&shots);
            // (Again from the start, as the test does it.)
            let mut s = search.base.clone();
            let mut p = Progress::default();
            for a in &shots {
                let params = SimParams::test_range();
                let cmd = search
                    .level
                    .fire_command(&data, &params, Resolution::DEFAULT, a);
                p = shoot(&mut s, &cmd.unwrap(), objective, &rules);
            }
            assert!(
                p.won(objective, &rules),
                "{}: it does not win again",
                tank.name
            );
            let sure = search.sure(&shots);
            let level = Level {
                budget: rules.budget(par, search.level.budget_floor(&data)),
                par,
                provisional: late
                    .then(|| format!("the search was cut off after {minutes} minutes")),
                solution: shots.clone(),
                ..search.level
            };
            eprintln!(
                "{} {name}: {runs} runs, {took:.1} min, par {par}{}, {} shots, wins {sure} of {} \
                 runs, {unsure} wins not sure enough, {p:?}",
                tank.name,
                if late { " (provisional)" } else { "" },
                shots.len(),
                data.prediction.runs,
            );
            println!("        {},", ron::to_string(&level).unwrap());
            break;
        }
    }
}
