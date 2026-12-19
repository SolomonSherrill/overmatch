//! What would come of firing now, worked out while nothing else needs the machine: on threads of
//! its own on native builds, in slices between frames otherwise. The answer depends on the
//! question alone, never on timing; only how much of it is known already does.

use crate::attacker::{Attacker, Play};
use crate::editor::Editor;
use crate::player::Player;
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::predict::{Attempt, Fate, Goal};
use overmatch_core::recording::Motion;
use overmatch_core::{FireCommand, GameData, Odds, RangeSetup, Session, Sim, SimParams};
use std::sync::Arc;

/// How long the question has to stay the same before work on it begins, s.
const DEBOUNCE_S: f64 = 0.15;
/// Runs it takes before there is something to show.
pub const ENOUGH: u32 = 4;
/// Answers kept.
const KEPT: usize = 64;
/// Time per frame without threads, s.
const BUDGET_S: f64 = 2e-3;
/// With less than this recorded ahead of the display the shot under way gets the machine, s.
const CLOSE_S: f64 = 0.3;
/// Steps per slice of work.
const SLICE: usize = if cfg!(feature = "native") { 8 } else { 1 };

/// The world the shot would be fired at.
#[derive(Clone)]
enum World {
    /// An untouched range: what a shot starts with if damage does not stay.
    Fresh {
        data: Arc<GameData>,
        params: Box<SimParams>,
        setup: Box<RangeSetup>,
        seed: u64,
    },
    /// What is left of it.
    Left(Arc<Session>),
}

impl PartialEq for World {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (
                World::Fresh {
                    data,
                    params,
                    setup,
                    seed,
                },
                World::Fresh {
                    data: d,
                    params: p,
                    setup: s,
                    seed: n,
                },
            ) => Arc::ptr_eq(data, d) && params == p && setup == s && seed == n,
            (World::Left(a), World::Left(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct Ask {
    world: World,
    shot: FireCommand,
    goal: Option<Goal>,
    /// How far shots spread across the path (radius), mm, if they do.
    spread: Option<f64>,
    seed: u64,
    runs: u32,
}

/// All that an answer depends on.
#[derive(Clone, PartialEq)]
struct Key {
    /// Hash of the full state; the data and the resolution are part of that.
    world: u64,
    shot: FireCommand,
    goal: Option<Goal>,
    spread: Option<f64>,
    cell_mm: f32,
    seed: u64,
    runs: u32,
}

/// The last answers, the latest used at the end.
#[derive(Default)]
struct Known(Vec<(Key, Odds)>);

impl Known {
    fn get(&mut self, key: &Key) -> Option<Odds> {
        let i = self.0.iter().position(|k| k.0 == *key)?;
        let found = self.0.remove(i);
        let odds = found.1;
        self.0.push(found);
        Some(odds)
    }

    fn put(&mut self, key: Key, odds: Odds) {
        if self.get(&key).is_none() {
            if self.0.len() == KEPT {
                self.0.remove(0);
            }
            self.0.push((key, odds));
        }
    }
}

/// A world that is ready to be shot at, and its hash.
struct Ready {
    from: World,
    sim: Arc<Sim>,
    hash: u64,
}

/// What is asked, what is known of it, and who is to do what next.
#[derive(Default)]
struct Desk {
    /// Number of the current question. What comes in for any other is thrown away.
    id: u64,
    ask: Option<Ask>,
    ready: Option<Ready>,
    /// Someone is getting the world ready.
    preparing: bool,
    /// The next run to begin.
    next: u32,
    odds: Odds,
    known: Known,
    /// Large things to be freed, by whoever comes for work.
    junk: Vec<(Option<Ask>, Option<Ready>)>,
}

/// A piece of work, for question `id`.
struct Work {
    id: u64,
    what: What,
}

enum What {
    Prepare(World, Option<Arc<Sim>>),
    Run {
        world: Arc<Sim>,
        shot: FireCommand,
        goal: Option<Goal>,
        spread: Option<f64>,
        seed: u64,
        n: u32,
        attempt: Option<Box<Attempt>>,
    },
}

enum Made {
    Ready(Ready),
    Fate(Fate),
}

impl Work {
    /// Do a slice of it.
    fn go_on(&mut self) -> Option<Made> {
        match &mut self.what {
            What::Prepare(from, Some(sim)) => Some(Made::Ready(Ready {
                from: from.clone(),
                hash: sim.state_hash(),
                sim: sim.clone(),
            })),
            What::Prepare(from, built) => {
                let sim = match from {
                    World::Fresh {
                        data,
                        params,
                        setup,
                        seed,
                    } => Sim::new(data, (**params).clone(), setup, *seed),
                    World::Left(s) => s.sim.clone(),
                };
                *built = Some(Arc::new(sim));
                None
            }
            What::Run {
                world,
                shot,
                goal,
                spread,
                seed,
                n,
                attempt,
            } => {
                let Some(a) = attempt else {
                    let new = Attempt::spread(world, shot, *seed, *n, *spread);
                    let new = new.going_for(goal.clone());
                    *attempt = Some(Box::new(new));
                    return None;
                };
                a.advance(SLICE).map(Made::Fate)
            }
        }
    }
}

impl Desk {
    /// Ask something else (or nothing). Work on what was asked before is dropped.
    fn ask(&mut self, ask: Option<Ask>) {
        if self.ask == ask {
            return;
        }
        self.id += 1;
        self.next = 0;
        self.odds = Odds::default();
        self.preparing = false;
        let old = std::mem::replace(&mut self.ask, ask);
        let stays = match (&self.ask, &self.ready) {
            (Some(a), Some(r)) => a.world == r.from,
            // (The next question may be about the same world.)
            (None, _) => true,
            _ => false,
        };
        let ready = if stays { None } else { self.ready.take() };
        self.junk.push((old, ready));
        self.look_up();
    }

    fn key(&self) -> Option<Key> {
        let (a, r) = (self.ask.as_ref()?, self.ready.as_ref()?);
        (a.world == r.from).then(|| Key {
            world: r.hash,
            shot: a.shot.clone(),
            goal: a.goal.clone(),
            spread: a.spread,
            cell_mm: r.sim.resolution.cell_mm,
            seed: a.seed,
            runs: a.runs,
        })
    }

    fn look_up(&mut self) {
        if let Some(key) = self.key()
            && let Some(odds) = self.known.get(&key)
        {
            self.odds = odds;
            self.next = key.runs;
        }
    }

    fn take(&mut self) -> Option<Work> {
        let ask = self.ask.as_ref()?;
        let id = self.id;
        let Some(ready) = self.ready.as_ref().filter(|r| r.from == ask.world) else {
            let begin = !std::mem::replace(&mut self.preparing, true);
            return begin.then(|| Work {
                id,
                what: What::Prepare(ask.world.clone(), None),
            });
        };
        (self.next < ask.runs).then(|| {
            self.next += 1;
            Work {
                id,
                what: What::Run {
                    world: ready.sim.clone(),
                    shot: ask.shot.clone(),
                    goal: ask.goal.clone(),
                    spread: ask.spread,
                    seed: ask.seed,
                    n: self.next - 1,
                    attempt: None,
                },
            }
        })
    }

    fn put(&mut self, id: u64, made: Made) {
        if id != self.id {
            if let Made::Ready(r) = made {
                self.junk.push((None, Some(r)));
            }
            return;
        }
        match made {
            Made::Ready(r) => {
                let old = self.ready.replace(r);
                self.junk.push((None, old));
                self.preparing = false;
                self.look_up();
            }
            Made::Fate(f) => {
                self.odds.add(f);
                if self.done()
                    && let Some(key) = self.key()
                {
                    self.known.put(key, self.odds);
                }
            }
        }
    }

    fn done(&self) -> bool {
        self.ask
            .as_ref()
            .is_some_and(|a| self.odds.runs() == a.runs)
    }
}

#[cfg(feature = "native")]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::*};
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    #[derive(Default)]
    struct Shared {
        desk: Mutex<Desk>,
        /// There may be something to do.
        bell: Condvar,
        /// The question the desk is on, to look at without waiting.
        id: AtomicU64,
        paused: AtomicBool,
        gone: AtomicBool,
    }

    pub struct Predictor(Arc<Shared>);

    impl Default for Predictor {
        fn default() -> Self {
            let shared = Arc::new(Shared::default());
            let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
            // (The others are for the display, the shot under way and its helpers.)
            for n in 0..cores.saturating_sub(3).max(1) {
                let shared = shared.clone();
                let thread = std::thread::Builder::new().name(format!("prediction {n}"));
                // (Without any there is no prediction, but the game goes on.)
                let _ = thread.spawn(move || work(&shared));
            }
            Predictor(shared)
        }
    }

    impl Drop for Predictor {
        fn drop(&mut self) {
            self.0.gone.store(true, Relaxed);
            self.0.bell.notify_all();
        }
    }

    fn work(s: &Shared) {
        overmatch_core::share::alone();
        background();
        while !s.gone.load(Relaxed) {
            let mut desk = s.desk.lock().unwrap();
            let junk = std::mem::take(&mut desk.junk);
            let found = desk.take();
            if junk.is_empty() && found.is_none() {
                // (Now and then it looks whether it is still needed.)
                drop(s.bell.wait_timeout(desk, Duration::from_secs(1)));
                continue;
            }
            drop(desk);
            drop(junk);
            let Some(mut w) = found else { continue };
            let made = loop {
                if s.id.load(Relaxed) != w.id || s.gone.load(Relaxed) {
                    break None;
                }
                if s.paused.load(Relaxed) {
                    std::thread::sleep(Duration::from_millis(4));
                    continue;
                }
                if let Some(made) = w.go_on() {
                    break Some(made);
                }
            };
            if let Some(made) = made {
                s.desk.lock().unwrap().put(w.id, made);
                s.bell.notify_all();
            }
        }
    }

    /// The prediction's threads give way to the display and the shot under way: on macOS they keep
    /// the default class (so they still get the fast cores) at a lower priority within it than the
    /// render thread and the sim. (The "utility" class sent them to the slow cores: frames as
    /// smooth, the prediction half again as slow.) What they work out does not depend on when they
    /// get to run.
    fn background() {
        #[cfg(target_os = "macos")]
        // SAFETY: sets this thread's own priority class; no pointers are involved.
        unsafe {
            libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_DEFAULT, -15);
        }
    }

    impl Predictor {
        pub fn ask(&mut self, ask: Option<Ask>) {
            let mut desk = self.0.desk.lock().unwrap();
            desk.ask(ask);
            self.0.id.store(desk.id, Relaxed);
            self.0.bell.notify_all();
        }

        pub fn pause(&mut self, paused: bool) {
            self.0.paused.store(paused, Relaxed);
        }

        /// What is known so far, and whether that is all.
        pub fn look(&mut self) -> (Odds, bool) {
            let desk = self.0.desk.lock().unwrap();
            (desk.odds, desk.done())
        }

        pub fn pump(&mut self, _budget_s: f64) {}
    }
}

#[cfg(not(feature = "native"))]
mod imp {
    use super::*;
    use bevy::platform::time::Instant;

    #[derive(Default)]
    pub struct Predictor {
        desk: Desk,
        work: Option<Work>,
        paused: bool,
    }

    impl Predictor {
        pub fn ask(&mut self, ask: Option<Ask>) {
            self.desk.ask(ask);
            self.work = None;
        }

        pub fn pause(&mut self, paused: bool) {
            self.paused = paused;
        }

        /// What is known so far, and whether that is all.
        pub fn look(&mut self) -> (Odds, bool) {
            (self.desk.odds, self.desk.done())
        }

        /// Work for about `budget_s`. (Setting the world up, hashing it and copying it for a run
        /// cannot be split: each takes as long as it takes, for a tank longer than the budget.)
        pub fn pump(&mut self, budget_s: f64) {
            let start = Instant::now();
            self.desk.junk.clear();
            while !self.paused && start.elapsed().as_secs_f64() < budget_s {
                if self.work.is_none() {
                    self.work = self.desk.take();
                }
                let Some(w) = &mut self.work else { return };
                if let Some(made) = w.go_on() {
                    self.desk.put(w.id, made);
                    self.work = None;
                }
            }
        }
    }
}

pub use imp::Predictor;

/// The prediction on screen.
#[derive(Resource, Default)]
pub struct Prediction {
    predictor: Predictor,
    /// What firing now would do, and for how long it has been that, s.
    wanted: Option<Ask>,
    since: f64,
    asked: bool,
    /// There is a shot to predict.
    pub possible: bool,
    pub odds: Odds,
    pub done: bool,
}

impl Prediction {
    /// The odds in a line of text, as far as there are any.
    pub fn line(&self) -> Option<String> {
        let o = self.odds;
        let say = |(n, what): (u32, &str)| {
            let percent = 100.0 * o.share(n);
            (n > 0).then(|| format!("{what} {percent:.0}%"))
        };
        let parts = [
            (o.penetrated, "penetrates"),
            (o.ricochet, "ricochets"),
            (o.stopped, "stopped"),
        ];
        let enough = self.done || o.runs() >= ENOUGH;
        let parts: Vec<_> = parts.into_iter().filter_map(say).collect();
        (enough && !parts.is_empty()).then(|| parts.join(", "))
    }

    /// Move on by one frame of `dt` seconds, in which firing would do `wanted`.
    fn advance(&mut self, dt: f64, wanted: Option<Ask>, pause: bool) {
        if self.wanted != wanted {
            self.wanted = wanted;
            self.since = 0.0;
            self.asked = false;
            self.predictor.ask(None);
        }
        self.since += dt;
        if !self.asked && self.since >= DEBOUNCE_S {
            self.asked = true;
            self.predictor.ask(self.wanted.clone());
        }
        self.predictor.pause(pause);
        self.predictor.pump(BUDGET_S);
        (self.odds, self.done) = self.predictor.look();
    }
}

/// A shot plays (from firing until all it set moving has come to rest on screen: the shot under
/// way gets the cores), or something is still being worked out and either an impact is on
/// screen or the display is about to catch up with it. (What is recorded needs no more than to
/// be drawn.)
fn needs_the_machine(player: &Player) -> bool {
    let hit = || player.frame().is_some_and(|f| f.motion == Motion::Impact);
    player.playing_shot() || player.computing() && (hit() || player.ahead_s() < CLOSE_S)
}

/// What firing now would do. None if what it would be fired at is not settled yet.
fn question(
    range: &Range,
    player: &Player,
    shot: FireCommand,
    goal: Option<Goal>,
    spread: Option<f64>,
) -> Option<Ask> {
    let world = if range.persist_damage {
        World::Left(player.at_rest()?)
    } else {
        World::Fresh {
            data: player.data(),
            params: Box::new(range.params.clone()),
            setup: Box::new(range.setup.clone()),
            seed: range.seed,
        }
    };
    Some(Ask {
        world,
        shot,
        goal,
        spread,
        seed: range.seed,
        runs: range.data.prediction.runs,
    })
}

pub fn tick(
    time: Res<Time>,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    editor: Res<Editor>,
    attacker: Res<Attacker>,
    mut prediction: ResMut<Prediction>,
) {
    let level = attacker.level();
    let off = settings.hardcore
        || editor.is_open()
        || attacker.in_menus()
        || level.is_some_and(|(play, _): (&Play, _)| play.decided());
    let shot = if off { None } else { range.shot() };
    prediction.possible = shot.is_some();
    let goal = level.map(|(_, l)| Goal {
        objective: l.objective,
        rules: attacker.levels.rules.clone(),
    });
    let spread = attacker.spread_mm(&range, settings.dispersion);
    let wanted = shot.and_then(|s| question(&range, &player, s, goal, spread));
    prediction.advance(time.delta_secs_f64(), wanted, needs_the_machine(&player));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Tick;
    use overmatch_core::{Outcome, Resolution};

    const DT: f64 = 1.0 / 120.0;

    fn ended(outcome: Outcome) -> Made {
        Made::Fate(Fate {
            outcome,
            won: false,
        })
    }

    struct Game {
        range: Range,
        player: Player,
        prediction: Prediction,
    }

    impl Game {
        fn new() -> Self {
            let mut range = Range::new(GameData::embedded());
            range.setup.resolution = Resolution { cell_mm: 4.0 };
            range.persist_damage = true;
            let mut player = Player::new(&range.data);
            range.rebuild(&mut player);
            Game {
                range,
                player,
                prediction: Prediction::default(),
            }
        }

        fn frame(&mut self, ask: bool) {
            self.player.advance(Tick {
                dt: DT,
                speed: 1.0,
                step: false,
            });
            let shot = self.range.shot().filter(|_| ask);
            let wanted = shot.and_then(|s| question(&self.range, &self.player, s, None, None));
            self.prediction.advance(DT, wanted, false);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }

        /// Wait for the end of the run: what is fired then is fired at the same moment each time.
        fn finish(&mut self, ask: bool) {
            self.until(ask, |g| g.player.at_rest().is_some());
            self.player.live = f64::MAX;
            self.frame(ask);
        }

        /// Wait until something is so.
        fn until(&mut self, ask: bool, what: impl Fn(&Game) -> bool) {
            for _ in 0..60_000 {
                if what(self) {
                    return;
                }
                self.frame(ask);
            }
            panic!("it never came to that");
        }
    }

    /// From firing until the shot has come to rest on screen, the prediction waits.
    #[test]
    fn the_prediction_waits_while_a_shot_plays() {
        let mut g = Game::new();
        g.finish(false);
        assert!(!needs_the_machine(&g.player));
        g.range.fire(&mut g.player, 0.0).unwrap();
        assert!(needs_the_machine(&g.player));
        g.until(false, |g| {
            g.player.computing() && g.player.frame().is_some()
        });
        assert!(needs_the_machine(&g.player));
        g.finish(false);
        assert!(!needs_the_machine(&g.player));
    }

    /// Two shots, one at what the other left, with and without predictions before each.
    #[test]
    fn predictions_do_not_touch_the_world() {
        let play = |ask: bool| {
            let mut g = Game::new();
            for _ in 0..2 {
                g.finish(ask);
                if ask {
                    g.until(ask, |g| g.prediction.done);
                    let runs = g.range.data.prediction.runs;
                    assert_eq!(g.prediction.odds.runs(), runs);
                }
                g.range.fire(&mut g.player, 0.0).unwrap();
            }
            g.finish(ask);
            g.player.at_rest().unwrap().sim.state_hash()
        };
        assert_eq!(play(true), play(false));
    }

    /// Something else is asked while the answer is still being worked out: nothing of the old
    /// one is left in the new one. Going back to it takes no work.
    #[test]
    fn another_setup_starts_anew() {
        let mut g = Game::new();
        g.range.persist_damage = false;
        g.until(true, |g| g.prediction.odds.runs() >= 1);
        g.range.setup.plates[0].thickness_mm = 10.0;
        g.range.setup.plates[0].angle_deg = 0.0;
        g.frame(true);
        assert_eq!(g.prediction.odds, Odds::default());
        g.until(true, |g| g.prediction.done);
        let thin = g.prediction.odds;
        assert_eq!(thin.penetrated, thin.runs(), "{thin:?}");
        let setup = g.range.setup.clone();
        g.range.setup.plates[0].thickness_mm = 400.0;
        g.frame(true);
        g.until(true, |g| g.prediction.done);
        assert_eq!(g.prediction.odds.penetrated, 0);
        g.range.setup = setup;
        g.frame(true);
        assert!(!g.prediction.done);
        g.until(true, |g| g.prediction.odds.runs() > 0);
        assert!(g.prediction.done && g.prediction.odds == thin);
    }

    /// Hardcore and the editor put an end to it, and there is nothing to show.
    #[test]
    fn hardcore_asks_nothing() {
        use bevy::ecs::system::RunSystemOnce;
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<Prediction>();
        w.init_resource::<Attacker>();
        let run = |w: &mut bevy::ecs::world::World,
                   hardcore: bool,
                   what: &dyn Fn(&Prediction) -> bool| {
            w.resource_mut::<Settings>().hardcore = hardcore;
            for _ in 0..20_000 {
                let dt = std::time::Duration::from_millis(8);
                w.resource_mut::<Time>().advance_by(dt);
                w.resource_mut::<Player>().advance(Tick {
                    dt: DT,
                    speed: 1.0,
                    step: false,
                });
                w.run_system_once(tick).unwrap();
                if what(w.resource::<Prediction>()) {
                    return;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            panic!("it never came to that");
        };
        run(&mut w, false, &|p| p.done && p.line().is_some());
        run(&mut w, true, &|p| p.odds == Odds::default());
        let p = w.resource::<Prediction>();
        assert!(p.wanted.is_none() && !p.possible && p.line().is_none());
    }

    /// What a desk says about a question does not depend on the order the runs end in, and what
    /// was asked before does not count.
    #[test]
    fn late_answers_to_old_questions_are_dropped() {
        let g = Game::new();
        let ask = |range: &Range| Ask {
            world: World::Fresh {
                data: g.player.data(),
                params: Box::new(range.params.clone()),
                setup: Box::new(range.setup.clone()),
                seed: 1,
            },
            shot: range.shot().unwrap(),
            goal: None,
            spread: None,
            seed: 1,
            runs: 2,
        };
        let mut desk = Desk::default();
        desk.ask(Some(ask(&g.range)));
        let old = desk.take().unwrap();
        assert!(desk.take().is_none(), "one prepares, the others wait");
        let mut other = ask(&g.range);
        other.shot.yaw_deg = 1.0;
        desk.ask(Some(other));
        desk.put(old.id, ended(Outcome::Penetrated));
        assert_eq!(desk.odds, Odds::default());
        let mut work = desk.take().unwrap();
        assert!(work.go_on().is_none());
        let ready = work.go_on().unwrap();
        desk.put(work.id, ready);
        let (a, b) = (desk.take().unwrap(), desk.take().unwrap());
        assert!(desk.take().is_none());
        desk.put(b.id, ended(Outcome::Ricochet));
        assert!(!desk.done());
        desk.put(a.id, ended(Outcome::Stopped));
        assert!(desk.done() && desk.known.0.len() == 1);
    }

    #[test]
    fn only_the_latest_answers_are_kept() {
        let mut known = Known::default();
        let shot = Range::new(GameData::embedded()).shot().unwrap();
        let key = |n: u64| Key {
            world: n,
            shot: shot.clone(),
            goal: None,
            spread: None,
            cell_mm: 4.0,
            seed: 1,
            runs: 16,
        };
        for n in 0..KEPT as u64 {
            known.put(key(n), Odds::default());
        }
        assert!(known.get(&key(0)).is_some());
        known.put(key(1000), Odds::default());
        assert!(known.get(&key(1)).is_none());
        assert!(known.get(&key(0)).is_some() && known.0.len() == KEPT);
    }
}
