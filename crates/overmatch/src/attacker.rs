//! The way through the game: the main menu, the levels of attacker mode and the test range, what is
//! bought and fired in the level that is being played, and the stars earned so far. What wins and
//! what it is worth is decided by the core (`overmatch_core::attack`).

use crate::autorun::AutoRun;
use crate::player::Player;
use crate::state::*;
use crate::storage::Store;
use crate::ui::Popup;
use crate::ui::act::Act;
use bevy::prelude::*;
use overmatch_core::attack::{Aimed, Attempt, Level, Levels, MOST_S, Progress, Watch};
use overmatch_core::recording::Motion;
use overmatch_core::{GameData, RangeSetup, Resolution};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// The main menu.
    Home,
    /// The choice of levels.
    Levels,
    /// A level that is being played.
    Level,
    /// The test range (and the editor).
    Range,
}

/// The best the player has done in a level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Best {
    /// `Level::id`.
    pub level: String,
    pub stars: u8,
    /// Cell size it was done at.
    pub cell_mm: f32,
    pub spent: u32,
    pub shots: u32,
}

/// Whether the pause before the end screen may run: not while anything burns, unless the shot is
/// past the cap (what burns then no longer holds the end back). It starts over after each fire.
fn pausing(burning: bool, age_s: f64) -> bool {
    !burning || age_s >= MOST_S
}

/// How a level went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ending {
    pub won: bool,
    pub stars: u8,
}

/// A level that is being played.
pub struct Play {
    /// Its number in the list.
    pub level: usize,
    pub attempt: Attempt,
    /// How far the tank on screen is from being knocked out.
    pub progress: Progress,
    /// Once it is over.
    pub ending: Option<Ending>,
    /// It is won: the stars for it, and how long the pause after that has gone on, s.
    won: Option<(u8, f64)>,
    /// It is lost: how long the pause after that has gone on, s.
    lost: Option<f64>,
    /// Seconds until the tank is looked at again.
    look_s: f64,
    /// Whether the last shot is over.
    watch: Watch,
}

impl Play {
    fn new(level: usize, attempt: Attempt) -> Self {
        Play {
            level,
            attempt,
            progress: Progress::default(),
            ending: None,
            won: None,
            lost: None,
            look_s: 0.0,
            watch: Watch::default(),
        }
    }

    /// A round is fired. False, and nothing may be, if there is none.
    pub fn fire(&mut self, shell: &str) -> bool {
        self.watch = Watch::default();
        self.attempt.fire(shell)
    }

    /// Nothing more is bought or fired.
    pub fn decided(&self) -> bool {
        self.won.is_some() || self.lost.is_some() || self.ending.is_some()
    }
}

/// Once the deciding moment has been shown and nothing burns any more, the end screen comes this
/// much later, s on screen (at whatever speed it is shown). Placeholder.
const PAUSE_S: f64 = 1.0;
/// How often the state of the tank is looked at, s.
const LOOK_S: f64 = 0.1;
/// Between two shots at the tank behind the main menu, s.
const SHOW_S: f64 = 9.0;

/// Names the progress is kept under.
const STARS: &str = "stars";
const LAST: &str = "last-level";

#[derive(Resource)]
pub struct Attacker {
    pub levels: Levels,
    pub screen: Screen,
    /// The level picked in the list.
    pub chosen: usize,
    pub play: Option<Play>,
    pub best: Vec<Best>,
    /// The level played last, by its id.
    pub last: Option<String>,
    store: Store,
    /// The test range, while something else is on screen.
    away: Option<Box<(Range, Player)>>,
    /// Seconds until the next shot behind the main menu.
    show_s: f64,
}

impl Default for Attacker {
    fn default() -> Self {
        Attacker {
            levels: Levels::embedded(&GameData::embedded()),
            screen: Screen::Range,
            chosen: 0,
            play: None,
            best: Vec::new(),
            last: None,
            store: Store::default(),
            away: None,
            show_s: 0.0,
        }
    }
}

impl Attacker {
    /// Read the player's progress from `store` and keep it there.
    pub fn keep_in(&mut self, store: Store) -> Result<(), String> {
        let read = store.load_list(STARS).map(|best| self.best = best);
        self.last = store.load(LAST).ok().flatten();
        let last = |l: &Level| Some(&l.id) == self.last.as_ref();
        self.chosen = self.levels.levels.iter().position(last).unwrap_or(0);
        self.store = store;
        read
    }

    pub fn in_menus(&self) -> bool {
        matches!(self.screen, Screen::Home | Screen::Levels)
    }

    /// The level that is being played.
    pub fn level(&self) -> Option<(&Play, &Level)> {
        let play = self.play.as_ref()?;
        Some((play, self.levels.levels.get(play.level)?))
    }

    pub fn best_of(&self, level: &Level) -> Option<&Best> {
        self.best.iter().find(|b| b.level == level.id)
    }

    /// Stars earned, and how many there are to earn.
    pub fn stars(&self) -> (u32, u32) {
        let open = self.levels.levels.iter().filter(|l| l.closed.is_none());
        let each = open.map(|l| self.best_of(l).map_or(0, |b| b.stars as u32));
        each.fold((0, 0), |(n, all), s| (n + s, all + 3))
    }

    /// The level to go on with from the main menu.
    pub fn last_level(&self) -> Option<usize> {
        let last = self.last.as_ref()?;
        let mut all = self.levels.levels.iter();
        all.position(|l| l.id == *last && l.closed.is_none())
    }

    /// The next level that can be played.
    pub fn next_level(&self) -> Option<usize> {
        let from = self.play.as_ref()?.level + 1;
        let all = self.levels.levels.iter().enumerate();
        let mut open = all.skip(from).filter(|l| l.1.closed.is_none());
        open.next().map(|l| l.0)
    }

    /// May the player do this where they are now?
    pub fn allows(&self, act: &Act) -> bool {
        use Act as A;
        let shop = matches!(act, A::Buy(_) | A::Sell(_) | A::Retry);
        let anywhere = matches!(
            act,
            A::Go(_)
                | A::PickLevel(_)
                | A::Play(_)
                | A::Close
                | A::Open(Popup::Settings)
                | A::Resolution(_)
                | A::Pixels
                | A::Palette(_)
                | A::Flag(_)
                | A::Gore(_)
                | A::Quit
        );
        let watching = matches!(
            act,
            A::Open(Popup::Menu | Popup::Help)
                | A::View(_)
                | A::Pause
                | A::Step
                | A::Speed(_)
                | A::Replay
                | A::Timeline
                | A::Scrub(_)
                | A::StopReplay
                | A::Home
                | A::HideUi
        );
        let firing = matches!(
            act,
            A::Open(Popup::Shells)
                | A::Shell(_)
                | A::NextShell(_)
                | A::Height(_)
                | A::Aim(_)
                | A::Fire
        );
        match self.screen {
            Screen::Range => !shop,
            Screen::Home | Screen::Levels => anywhere,
            Screen::Level if self.play.as_ref().is_some_and(Play::decided) => {
                anywhere || watching || *act == A::Retry
            }
            // (The tank is as it is, and so is the distance.)
            Screen::Level => anywhere || watching || firing || shop,
        }
    }

    /// Put another world on screen. The test range is kept for later.
    fn put(&mut self, new: Range, range: &mut Range, player: &mut Player) {
        let screen = Player::new(&new.data);
        let old = std::mem::replace(range, new);
        let old = (old, std::mem::replace(player, screen));
        self.away.get_or_insert_with(|| Box::new(old));
        range.rebuild(player);
    }

    /// The test range as it was, but for the cell size, which is the same everywhere.
    fn put_back(&mut self, range: &mut Range, player: &mut Player) {
        let Some(away) = self.away.take() else {
            return;
        };
        let resolution = range.setup.resolution;
        (*range, *player) = *away;
        if range.setup.resolution != resolution {
            range.setup.resolution = resolution;
            range.rebuild(player);
            range.solve_aim();
        }
    }

    /// Go to a screen. (A level is begun with `begin`.)
    pub fn go(&mut self, to: Screen, range: &mut Range, player: &mut Player) {
        self.play = None;
        match to {
            Screen::Level => return,
            Screen::Range => self.put_back(range, player),
            Screen::Home | Screen::Levels if !self.in_menus() => {
                let new = self.behind_the_menu(range);
                self.put(new, range, player);
                self.show_s = 1.5;
            }
            Screen::Home | Screen::Levels => {}
        }
        self.screen = to;
    }

    /// Begin a level: the tank whole and nothing bought.
    pub fn begin(&mut self, n: usize, range: &mut Range, player: &mut Player) {
        let Some(level) = self.levels.levels.get(n).filter(|l| l.closed.is_none()) else {
            return;
        };
        let new = range_of(level, &self.levels, range);
        self.play = Some(Play::new(n, Attempt::new(level)));
        self.last = Some(level.id.clone());
        if let Err(e) = self.store.save(LAST, &level.id) {
            warn!("the last level: {e}");
        }
        self.chosen = n;
        self.put(new, range, player);
        self.screen = Screen::Level;
    }

    /// The same level from the start. What was bought is kept if nothing has been fired.
    pub fn again(&mut self, range: &mut Range, player: &mut Player) {
        let Some(play) = &self.play else { return };
        let (n, attempt) = (play.level, play.attempt.clone());
        let (shell, gun) = (range.shell_idx, range.gun.clone());
        self.begin(n, range, player);
        (range.shell_idx, range.gun) = (shell, gun);
        range.solve_aim();
        if attempt.shots.is_empty()
            && let Some(p) = &mut self.play
        {
            p.attempt = attempt;
        }
    }

    /// The same level from the start, with nothing bought.
    pub fn retry(&mut self, range: &mut Range, player: &mut Player) {
        if let Some(p) = &mut self.play {
            // (So there is nothing to keep.)
            p.attempt.shots.push(String::new());
        }
        self.again(range, player);
    }

    /// What is to be seen behind the menus: a tank that gets hit now and then.
    fn behind_the_menu(&self, now: &Range) -> Range {
        let all = &self.levels.levels;
        let shown = self.last_level().and_then(|n| all.get(n));
        let hit = |l: &&Level| !l.solution.is_empty();
        match shown.filter(hit).or(all.iter().find(hit)) {
            Some(l) => {
                // (At its middle: how to win it is for the player to find out.)
                let mut r = range_of(l, &self.levels, now);
                r.persist_damage = false;
                r
            }
            None => {
                let mut r = Range::new(now.data.clone());
                r.stock_tanks = now.stock_tanks;
                r.setup.resolution = now.setup.resolution;
                r
            }
        }
    }

    /// A win is remembered if it is better than what there was.
    fn remember(&mut self, new: Best) -> Result<(), String> {
        let rank = |b: &Best| (b.stars, std::cmp::Reverse((b.spent, b.shots)));
        match self.best.iter_mut().find(|b| b.level == new.level) {
            Some(b) if rank(&new) > rank(b) => *b = new,
            Some(_) => return Ok(()),
            None => self.best.push(new),
        }
        self.store.save_list(STARS, &self.best)
    }

    /// New levels from the file.
    pub fn set_levels(&mut self, levels: Levels) {
        self.chosen = self.chosen.min(levels.levels.len().saturating_sub(1));
        self.levels = levels;
    }

    /// What the camera shows by itself where it is not up to the range: a box in mm, and where in
    /// the window (logical pixels) that goes.
    pub fn framing(&self, range: &Range, window: Vec2) -> Option<(Vec2, Vec2, Rect)> {
        if self.screen == Screen::Range {
            return None;
        }
        let spec = range.setup.tanks.first()?;
        let (lo, hi) = range.section(0)?.bounds()?;
        let spare = Vec2::splat(150.0);
        let (lo, hi) = (v2(spec.at + lo) - spare, v2(spec.at + hi) + spare);
        let free = match self.screen {
            Screen::Level => crate::ui::free_in_level(window),
            _ => Rect::new(window.x * 0.36, 0.0, window.x, window.y),
        };
        Some((lo, hi, free))
    }
}

/// The range as a level has it. The gun is laid on the middle of the tank, unless a shot is given.
fn range_of(level: &Level, all: &Levels, now: &Range) -> Range {
    let data = &now.data;
    let mut r = Range::new(data.clone());
    r.stock_tanks = now.stock_tanks;
    let resolution = now.setup.resolution;
    r.setup = level.setup(data, resolution).unwrap_or(RangeSetup {
        terrain: Vec::new(),
        resolution,
        plates: Vec::new(),
        dummies: Vec::new(),
        tanks: Vec::new(),
    });
    let middle = || {
        let bounds = data.tank(&level.tank)?.section(level.facing).bounds();
        let (lo, hi) = bounds?;
        Some(Aimed {
            shell: level.shells(data).first()?.id.clone(),
            at: (lo + hi) * 0.5,
            gun_height_m: level.gun_height_m,
        })
    };
    if let Some(shot) = middle() {
        let shell = data.shells.iter().position(|s| s.id == shot.shell);
        r.shell_idx = shell.unwrap_or(0);
        if let Some(gun) = level.gun(data, &shot) {
            r.gun = gun;
        }
    }
    r.seed = all.rules.seed;
    r.selected = None;
    r.persist_damage = true;
    r
}

/// The game begins in the main menu. (But not when it is being measured.)
pub fn start(
    auto: Option<Res<AutoRun>>,
    mut attacker: ResMut<Attacker>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut feel: ResMut<Feel>,
) {
    if auto.is_some() {
        return;
    }
    if let Err(e) = attacker.keep_in(Store::of_player()) {
        warn!("progress: {e}");
        feel.say(format!("cannot read your progress: {e}"));
    }
    attacker.go(Screen::Home, &mut range, &mut player);
}

/// Look whether the level is won or lost; and fire at the tank behind the main menu.
pub fn tick(
    time: Res<Time>,
    mut attacker: ResMut<Attacker>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut feel: ResMut<Feel>,
    mut ui: ResMut<crate::ui::UiState>,
) {
    let dt = time.delta_secs_f64();
    let a = &mut *attacker;
    if a.screen == Screen::Home {
        a.show_s -= dt;
        if a.show_s <= 0.0 && !range.setup.tanks.is_empty() {
            a.show_s = SHOW_S;
            let _ = range.fire(&mut player);
        }
        return;
    }
    match a.judge(dt, &range, &player) {
        // (Told even if the panels are hidden.)
        Ok(true) => (ui.popup, ui.hidden) = (None, false),
        Ok(false) => {}
        Err(e) => feel.say(format!("your stars are only kept until you quit: {e}")),
    }
}

impl Attacker {
    /// Go by what is on screen, `dt` seconds later. True when the level has just ended.
    pub fn judge(&mut self, dt: f64, range: &Range, player: &Player) -> Result<bool, String> {
        let Some(play) = &mut self.play else {
            return Ok(false);
        };
        // (A replay shows what has been.)
        if play.ending.is_some() || player.replay.is_some() || !player.ready() {
            return Ok(false);
        }
        let slow = player.frame().is_some_and(|f| f.slow);
        let age = player.shot_age_s().unwrap_or(0.0);
        let (burning, still) = (player.scene.burning, pausing(player.scene.burning, age));
        let wait = |for_s: f64| match () {
            _ if !still => 0.0,
            _ if slow => for_s,
            _ => for_s + dt,
        };
        if let Some((stars, for_s)) = &mut play.won {
            *for_s = wait(*for_s);
            if *for_s >= PAUSE_S {
                play.ending = Some(Ending {
                    won: true,
                    stars: *stars,
                });
            }
        }
        if let Some(for_s) = &mut play.lost {
            *for_s = wait(*for_s);
        }
        let due = play.lost.is_some_and(|s| s >= PAUSE_S);
        play.look_s -= dt;
        if play.look_s > 0.0 && play.ending.is_none() && !due {
            return Ok(false);
        }
        play.look_s = LOOK_S;
        let (level, rules) = (&self.levels.levels[play.level], &self.levels.rules);
        let (modules, scene) = (&range.data.modules, &player.scene);
        play.progress = scene.progress(modules, rules, 0);
        if play.ending.is_some() {
            return Ok(true);
        }
        if play.won.is_some() {
            return Ok(false);
        }
        let fired = play.attempt.shots.len() as u32;
        // (Also while a loss waits to be told: a cook-off in the pause still wins.)
        if fired > 0 && play.progress.won(level.objective, rules) {
            let stars = rules.stars(level, play.attempt.spent, fired);
            (play.won, play.lost) = (Some((stars, 0.0)), None);
            let best = Best {
                level: level.id.clone(),
                stars,
                cell_mm: range.setup.resolution.cell_mm,
                spent: play.attempt.spent,
                shots: fired,
            };
            return self.remember(best).map(|()| false);
        }
        // Lost: nothing left to fire or to buy, and the last shot has done what it does.
        if play.lost.is_some() {
            if due {
                play.ending = Some(Ending {
                    won: false,
                    stars: 0,
                });
            }
            return Ok(due);
        }
        let quiet = matches!(scene.motion, Some(Motion::Idle | Motion::Cooling));
        let at_rest = scene.motion == Some(Motion::Idle);
        let over = play.watch.over(age, !quiet || burning, at_rest);
        if fired > 0 && !slow && over && play.attempt.out_of_rounds(&range.data, level) {
            play.lost = Some(0.0);
        }
        Ok(false)
    }
}

/// "4 mm", for what was done at that cell size.
pub fn cell_label(cell_mm: f32) -> String {
    let name = Resolution::PRESETS.iter().find(|p| p.1 == cell_mm);
    name.map_or(format!("{cell_mm} mm"), |p| {
        format!("{cell_mm} mm ({})", p.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Tick;
    use crate::ui::act::{Ctx, Dim};
    use crate::ui::world_for_tests;
    use bevy::ecs::system::RunSystemOnce;
    use overmatch_core::attack::price;

    fn act(w: &mut World, act: Act) {
        w.run_system_once(move |mut ctx: Ctx| ctx.run(act.clone()))
            .unwrap();
    }

    fn play(w: &World) -> &Play {
        w.resource::<Attacker>().play.as_ref().unwrap()
    }

    /// Let the display go on, as fast as the sim allows, until the level is over or so many
    /// seconds have been shown.
    fn watch(w: &mut World, most_s: f64) {
        w.run_system_once(
            move |mut a: ResMut<Attacker>, range: Res<Range>, mut p: ResMut<Player>| {
                let mut shown = 0.0;
                let dt = 0.1;
                while shown < most_s && a.play.as_ref().is_some_and(|p| p.ending.is_none()) {
                    // (Not ahead of the sim: that would not count as shown.)
                    let wait = p.computing() && p.ahead_s() < dt;
                    let dt = if wait { 0.0 } else { dt };
                    p.advance(Tick {
                        dt,
                        speed: 1.0,
                        step: false,
                    });
                    a.judge(dt, &range, &p).unwrap();
                    shown += dt;
                }
            },
        )
        .unwrap();
    }

    fn first_open(w: &World) -> usize {
        let all = &w.resource::<Attacker>().levels.levels;
        all.iter().position(|l| l.closed.is_none()).unwrap()
    }

    /// From the list of levels to three stars, with the shots the par search found.
    #[test]
    fn a_level_is_won_by_what_its_solution_says() {
        let mut w = world_for_tests();
        w.resource_mut::<Range>().setup.resolution = Resolution::DEFAULT;
        act(&mut w, Act::Go(Screen::Levels));
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        assert_eq!(w.resource::<Attacker>().screen, Screen::Level);
        watch(&mut w, 2.0);
        // Nothing can be fired that was not bought.
        act(&mut w, Act::Fire);
        assert_eq!(
            (play(&w).attempt.shots.len(), play(&w).attempt.spent),
            (0, 0)
        );
        assert_eq!(w.resource::<Range>().shots, 0);
        assert_eq!(
            w.resource::<crate::ui::UiState>().popup,
            Some(Popup::Shells)
        );

        let solution = w.resource::<Attacker>().levels.levels[n].solution.clone();
        for shot in &solution {
            act(&mut w, Act::Buy(shot.shell.clone()));
        }
        for shot in &solution {
            let mut range = w.resource_mut::<Range>();
            let data = range.data.clone();
            range.shell_idx = data.shells.iter().position(|s| s.id == shot.shell).unwrap();
            let gun = w.resource::<Attacker>().levels.levels[n].gun(&data, shot);
            w.resource_mut::<Range>().gun = gun.unwrap();
            act(&mut w, Act::Fire);
            assert!(play(&w).ending.is_none());
            // (As if the loss had been called early: a win on screen still wins.)
            w.resource_mut::<Attacker>().play.as_mut().unwrap().lost = Some(0.0);
            watch(&mut w, 120.0);
        }
        let end = play(&w).ending.expect("it is over");
        assert!(end.won, "{:?}", play(&w).progress);
        assert_eq!(end.stars == 3, solution.len() == 1);
        let a = w.resource::<Attacker>();
        let best = a.best_of(&a.levels.levels[n]).unwrap();
        assert_eq!((best.stars, best.cell_mm), (end.stars, 4.0));
        assert_eq!(a.stars().0, end.stars as u32);
        // It is over: no more shots. And again from the start.
        let shots = play(&w).attempt.shots.len();
        act(&mut w, Act::Buy("ap".into()));
        act(&mut w, Act::Fire);
        assert_eq!(play(&w).attempt.shots.len(), shots);
        act(&mut w, Act::Retry);
        assert_eq!((play(&w).attempt.spent, play(&w).ending), (0, None));
        assert!(play(&w).attempt.shots.is_empty());
    }

    /// With the money gone and a shot that did nothing, the level is lost; with money left it is
    /// not.
    #[test]
    fn a_level_is_lost_when_nothing_more_can_be_fired() {
        let mut w = world_for_tests();
        act(&mut w, Act::Go(Screen::Home));
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        let range = w.resource::<Range>();
        let cost = price(&range.data, range.data.shell("ap").unwrap());
        let mut a = w.resource_mut::<Attacker>();
        a.play.as_mut().unwrap().attempt.budget = 2 * cost;
        for over in [false, true] {
            act(&mut w, Act::Buy("ap".into()));
            // (Well over the tank.)
            let range = &mut *w.resource_mut::<Range>();
            range.gun.aim_mm = range.section(0).unwrap().bounds().unwrap().1.y + 600.0;
            range.solve_aim();
            act(&mut w, Act::Fire);
            watch(&mut w, 60.0);
            let end = play(&w).ending;
            assert_eq!(end.is_some(), over);
            assert!(end.is_none_or(|e| !e.won && e.stars == 0));
        }
        assert!(w.resource::<Attacker>().best.is_empty());
    }

    /// Fired the last of one kind: the next kind is loaded. And the end is told even with the
    /// panels hidden.
    #[test]
    fn what_is_left_is_loaded_and_the_end_is_shown() {
        let mut w = world_for_tests();
        w.init_resource::<Time>();
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        let mut a = w.resource_mut::<Attacker>();
        a.play.as_mut().unwrap().attempt.budget = 10_000;
        for shell in ["ap", "apcr"] {
            act(&mut w, Act::Buy(shell.into()));
        }
        assert_eq!(w.resource::<Range>().shell().id, "ap");
        act(&mut w, Act::Fire);
        assert_eq!(play(&w).attempt.shots, ["ap"]);
        assert_eq!(w.resource::<Range>().shell().id, "apcr");
        // The same when the last one is given back.
        act(&mut w, Act::Buy("ap".into()));
        act(&mut w, Act::Sell("apcr".into()));
        assert_eq!(w.resource::<Range>().shell().id, "ap");
        act(&mut w, Act::Sell("ap".into()));
        assert_eq!(play(&w).attempt.rounds_in_all(), 0);
        // With nothing to fire the shop opens, also with the panels hidden.
        act(&mut w, Act::HideUi);
        act(&mut w, Act::Fire);
        let ui = w.resource::<crate::ui::UiState>();
        assert_eq!((ui.popup, ui.hidden), (Some(Popup::Shells), false));

        act(&mut w, Act::HideUi);
        assert!(w.resource::<crate::ui::UiState>().hidden);
        w.resource_mut::<Attacker>().play.as_mut().unwrap().won = Some((1, PAUSE_S));
        for _ in 0..5_000 {
            w.run_system_once(|mut p: ResMut<Player>| {
                p.advance(Tick {
                    dt: 0.1,
                    speed: 1.0,
                    step: false,
                })
            })
            .unwrap();
            w.run_system_once(tick).unwrap();
            if play(&w).ending.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(play(&w).ending.is_some_and(|e| e.won));
        assert!(!w.resource::<crate::ui::UiState>().hidden);
    }

    /// Won or lost, the end screen waits while anything burns, then for a short pause.
    #[test]
    fn the_end_waits_for_the_fire_and_a_pause() {
        let mut w = world_for_tests();
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        for won in [true, false] {
            let mut a = w.resource_mut::<Attacker>();
            let p = a.play.as_mut().unwrap();
            p.ending = None;
            (p.won, p.lost) = if won {
                (Some((2, 0.0)), None)
            } else {
                (None, Some(0.0))
            };
            let mut judge = |burning: bool, dt: f64| {
                w.run_system_once(
                    move |mut a: ResMut<Attacker>, range: Res<Range>, mut p: ResMut<Player>| {
                        p.scene.burning = burning;
                        a.judge(dt, &range, &p).unwrap()
                    },
                )
                .unwrap()
            };
            // Burning for a minute on screen: no end yet.
            for _ in 0..600 {
                assert!(!judge(true, 0.1), "won {won}: told while it burns");
            }
            // A fire that flares up again in the pause starts it over.
            for _ in 0..12 {
                assert!(!judge(false, 0.05));
            }
            assert!(!judge(true, 0.05));
            // Then the pause, and then the end.
            let mut shown = 0.0;
            while !judge(false, 0.05) {
                shown += 0.05;
                assert!(shown < 2.0 * PAUSE_S, "won {won}: never told");
            }
            assert!(shown >= PAUSE_S - 0.051, "won {won}: told after {shown} s");
            let end = play(&w).ending.unwrap();
            assert_eq!((end.won, end.stars), (won, if won { 2 } else { 0 }));
        }
        // What still burns once the shot is past the cap no longer holds it back.
        assert!(!pausing(true, MOST_S - 0.1));
        assert!(pausing(true, MOST_S) && pausing(false, 0.0));
    }

    #[test]
    fn a_level_is_not_for_editing() {
        let mut w = world_for_tests();
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        let before = w.resource::<Range>().setup.clone();
        let far = w.resource::<Range>().gun.range_m;
        w.resource_mut::<Range>().selected = Some(Pick::Tank(0));
        for a in [
            Act::Delete,
            Act::Duplicate,
            Act::Repair,
            Act::RepairAll,
            Act::Change(Dim::Thickness, 5.0),
            Act::NewPlate(Vec2::new(3000.0, 500.0)),
            Act::LoadSetup(0),
            Act::Persist,
            Act::Range(-200.0),
            Act::Editor(true),
        ] {
            act(&mut w, a);
        }
        let range = w.resource::<Range>();
        assert_eq!((&range.setup, range.gun.range_m), (&before, far));
        assert!(range.persist_damage);
        assert!(!w.resource::<crate::editor::Editor>().is_open());
        // The gun's height is free, and so is the aim.
        let high = range.gun.height_m;
        act(&mut w, Act::Height(0.1));
        assert!(w.resource::<Range>().gun.height_m > high);
    }

    /// Each level is won by its stored solution under the game's own rule of when a level is over.
    #[test]
    fn every_solution_wins_in_the_game() {
        let mut w = world_for_tests();
        w.resource_mut::<Range>().setup.resolution = Resolution::DEFAULT;
        act(&mut w, Act::Go(Screen::Levels));
        let all = w.resource::<Attacker>().levels.levels.clone();
        for (n, l) in all.iter().enumerate().filter(|l| l.1.closed.is_none()) {
            act(&mut w, Act::Play(n));
            watch(&mut w, 2.0);
            for shot in &l.solution {
                act(&mut w, Act::Buy(shot.shell.clone()));
            }
            for shot in &l.solution {
                let mut range = w.resource_mut::<Range>();
                let data = range.data.clone();
                range.shell_idx = data.shells.iter().position(|s| s.id == shot.shell).unwrap();
                range.gun = l.gun(&data, shot).unwrap();
                act(&mut w, Act::Fire);
                watch(&mut w, 300.0);
            }
            let play = play(&w);
            assert!(
                play.ending.is_some_and(|e| e.won),
                "{}: {:?}",
                l.id,
                play.progress
            );
        }
    }

    /// The menu leads out of the armor editor too.
    #[test]
    fn the_menu_leads_out_of_the_editor() {
        let mut w = world_for_tests();
        act(&mut w, Act::Editor(true));
        act(&mut w, Act::Go(Screen::Home));
        assert!(!w.resource::<crate::editor::Editor>().is_open());
        assert_eq!(w.resource::<Attacker>().screen, Screen::Home);
    }

    /// A level that cannot be won yet does not begin.
    #[test]
    fn closed_levels_stay_closed() {
        let mut w = world_for_tests();
        act(&mut w, Act::Go(Screen::Levels));
        let all = w.resource::<Attacker>().levels.levels.clone();
        for (n, l) in all.iter().enumerate().filter(|l| l.1.closed.is_some()) {
            act(&mut w, Act::Play(n));
            assert_eq!(w.resource::<Attacker>().screen, Screen::Levels, "{}", l.id);
        }
    }

    /// The test range is as it was when the player comes back to it, but for the cell size.
    #[test]
    fn the_test_range_waits() {
        let mut w = world_for_tests();
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        act(&mut w, Act::Change(Dim::Thickness, 35.0));
        let before = w.resource::<Range>().setup.clone();
        let n = first_open(&w);
        for a in [
            Act::Go(Screen::Home),
            Act::Go(Screen::Levels),
            Act::Play(n),
            Act::Go(Screen::Levels),
            Act::Play(n),
        ] {
            act(&mut w, a);
            assert_ne!(w.resource::<Range>().setup, before);
        }
        // Other cells: the level begins again, with what was bought.
        act(&mut w, Act::Buy("ap".into()));
        let i = Resolution::PRESETS.iter().position(|p| p.1 == 4.0).unwrap();
        act(&mut w, Act::Resolution(i));
        assert_eq!(play(&w).attempt.rounds("ap"), 1);
        assert_eq!(w.resource::<Range>().setup.tanks.len(), 1);
        act(&mut w, Act::Go(Screen::Range));
        let range = w.resource::<Range>();
        assert_eq!(range.setup.resolution.cell_mm, 4.0);
        assert_eq!(range.setup.plates, before.plates);
        assert!(w.resource::<Attacker>().play.is_none());
    }

    /// Stars earned in one run are there in the next; only a better result replaces one.
    #[cfg(feature = "native")]
    #[test]
    fn stars_are_there_in_the_next_run() {
        let dir = std::env::temp_dir().join(format!("overmatch-stars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut a = Attacker::default();
        assert_eq!(a.keep_in(Store::in_folder(&dir)), Ok(()));
        let id = a.levels.levels[0].id.clone();
        let best = |stars, spent, cell_mm| Best {
            level: id.clone(),
            stars,
            cell_mm,
            spent,
            shots: 1,
        };
        for (new, kept) in [
            (best(2, 400, 4.0), best(2, 400, 4.0)),
            (best(1, 300, 4.0), best(2, 400, 4.0)),
            (best(2, 350, 2.0), best(2, 350, 2.0)),
            // (From when there were 8 mm cells: such stars stay, and keep saying so.)
            (best(3, 350, 8.0), best(3, 350, 8.0)),
        ] {
            a.remember(new).unwrap();
            let mut next = Attacker::default();
            assert_eq!(next.keep_in(Store::in_folder(&dir)), Ok(()));
            assert_eq!(next.best, [kept]);
            assert_eq!(next.stars().0, next.best[0].stars as u32);
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
