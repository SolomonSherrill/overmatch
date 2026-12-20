//! The way through the game: the main menu, the levels of attacker mode and the test range, what is
//! bought and fired in the level that is being played, and the stars earned so far. What wins and
//! what it is worth is decided by the core (`overmatch_core::attack`).

use crate::autorun::AutoRun;
use crate::player::Player;
use crate::reel::{self, Clip, MOMENTS, Moment, Reel};
use crate::state::*;
use crate::storage::Store;
use crate::ui::Popup;
use crate::ui::act::Act;
use bevy::prelude::*;
use overmatch_core::attack::{Aimed, Attempt, Level, Levels, Progress, Stars, Watch, price};
use overmatch_core::gun;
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
    /// How many of the three are earned (in this and every earlier win).
    pub stars: u8,
    /// Which: earned in different wins, they add up.
    #[serde(default)]
    pub earned: Stars,
    /// The cell size each was earned at (par, no prediction, bonus), where it is not the
    /// default: stars still count at other sizes, tagged with theirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<[Option<f32>; 3]>,
    /// Cell size it was done at.
    pub cell_mm: f32,
    pub spent: u32,
    pub shots: u32,
}

/// The cell size each star of `b` and `new` together was earned at, where not the default: a
/// star earned at the default size anywhere counts as earned there.
fn merge_tags(b: &Best, new: &Best) -> Option<[Option<f32>; 3]> {
    let flags = |s: Stars| [s.par, s.no_prediction, s.bonus];
    let (old, now) = (flags(b.earned), flags(new.earned));
    let was = b.tags.unwrap_or([None; 3]);
    let default = Resolution::DEFAULT.cell_mm;
    let tag = |k: usize| match (old[k], now[k]) {
        (true, true) if was[k].is_none() || new.cell_mm == default => None,
        (true, _) => was[k],
        (false, true) => (new.cell_mm != default).then_some(new.cell_mm),
        (false, false) => None,
    };
    let tags = [tag(0), tag(1), tag(2)];
    tags.iter().any(Option::is_some).then_some(tags)
}

/// How a level went.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ending {
    pub won: bool,
    pub stars: Stars,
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
    won: Option<(Stars, f64)>,
    /// It is lost: how long the pause after that has gone on, s.
    lost: Option<f64>,
    /// Seconds until the tank is looked at again.
    look_s: f64,
    /// Whether the last shot is over.
    watch: Watch,
    /// The prediction was off for the first shot and has stayed off since: the no-prediction
    /// star is still in play.
    pub blind: bool,
    /// How many guns were open when it began (a win that opens another shows it).
    pub guns_before: usize,
    /// Where each round fired was aimed, in the tank's own drawing (for the reel).
    pub aims: Vec<Aimed>,
}

impl Play {
    fn new(level: usize, attempt: Attempt) -> Self {
        Play {
            guns_before: 0,
            aims: Vec::new(),
            level,
            attempt,
            progress: Progress::default(),
            ending: None,
            won: None,
            lost: None,
            look_s: 0.0,
            watch: Watch::default(),
            blind: false,
        }
    }

    /// Whether the no-prediction star can still be earned, with the prediction off (`hardcore`)
    /// or on now. (Before the first shot it can be turned off and on at will.)
    pub fn star_in_play(&self, hardcore: bool) -> bool {
        hardcore && (self.attempt.shots.is_empty() || self.blind)
    }

    /// Not won yet: a cook-off while a loss waits to be told still wins.
    fn open(&self) -> bool {
        self.won.is_none() && self.ending.is_none()
    }

    /// Turning the prediction on now loses the star: ask first.
    pub fn asks_first(&self) -> bool {
        !self.attempt.shots.is_empty() && self.blind && self.open()
    }

    /// A round is fired, with the prediction off (`hardcore`) or on. False, and nothing may be,
    /// if there is none.
    pub fn fire(&mut self, shell: &str, hardcore: bool) -> bool {
        self.watch = Watch::default();
        if self.attempt.shots.is_empty() {
            self.blind = hardcore;
        }
        self.blind &= hardcore;
        self.attempt.fire(shell)
    }

    /// Nothing more is bought or fired.
    pub fn decided(&self) -> bool {
        self.won.is_some() || self.lost.is_some() || self.ending.is_some()
    }
}

/// Once the deciding moment has been shown and the dust has settled (every piece at rest or out
/// of the slice, nothing burning, or `MOST_S` of sim time after the shot), the end screen comes
/// this much later, s on screen. Placeholder.
const PAUSE_S: f64 = 1.0;
/// How often the state of the tank is looked at, s.
const LOOK_S: f64 = 0.1;
/// Between two shots at the tank behind the main menu, s.
const SHOW_S: f64 = 9.0;

/// Names the progress is kept under.
const STARS: &str = "stars";
const LAST: &str = "last-level";
/// The guns the player has had open, by id (kept since the screened KV-1 joined the 75 mm's
/// levels, Dec 19): a gun once open stays open whatever the campaign's order becomes.
const GUNS: &str = "guns";

/// The KV-1 level: the plain KV-1 with the 76 mm until Dec 19, now the screened KV-1, the 75 mm's
/// last level (Solomon, decision 15). What was won on the plain KV-1 does not count for it
/// (decision 27); the guns it opened stay open (decision 26).
const KV1_BEFORE: &str = "kv1_front";
const KV1_NOW: &str = "kv1e_front";
/// Set once a save has been cleared of the plain KV-1's results that the builds of Dec 19-20 kept
/// under the screened KV-1's id.
const KV1_CLEARED: &str = "kv1e-cleared";

#[derive(Resource)]
pub struct Attacker {
    pub levels: Levels,
    pub screen: Screen,
    /// The level picked in the list.
    pub chosen: usize,
    pub play: Option<Play>,
    pub best: Vec<Best>,
    /// The guns that have been open, by id (`GUNS`).
    pub guns: Vec<String>,
    /// The level played last, by its id.
    pub last: Option<String>,
    store: Store,
    /// The test range, while something else is on screen.
    away: Option<Box<(Range, Player)>>,
    /// Seconds until the next shot behind the main menu, where there is no reel.
    show_s: f64,
    /// The highlight reel behind the main menu, and the player's own moments in it.
    pub reel: Reel,
    pub moments: Vec<Moment>,
    /// The player's cell size, kept while the reel plays at Standard behind the menus.
    pub cells: Resolution,
}

impl Default for Attacker {
    fn default() -> Self {
        Attacker {
            levels: Levels::embedded(&GameData::embedded()),
            screen: Screen::Range,
            chosen: 0,
            play: None,
            best: Vec::new(),
            guns: Vec::new(),
            last: None,
            store: Store::default(),
            away: None,
            show_s: 0.0,
            reel: Reel::default(),
            moments: Vec::new(),
            cells: Resolution::default(),
        }
    }
}

impl Attacker {
    /// Read the player's progress from `store` and keep it there.
    pub fn keep_in(&mut self, store: Store, data: &GameData) -> Result<(), String> {
        let read = store.load_list(STARS).map(|best| self.best = best);
        // (Kept before the stars were earned each on its own: 2 was par, 3 par and one shot.)
        for b in &mut self.best {
            if b.earned == Stars::default() && b.stars > 0 {
                b.earned.par = b.stars >= 2;
                b.earned.bonus = b.stars >= 3;
                b.stars = b.earned.count();
            }
        }
        self.last = store.load(LAST).ok().flatten();
        // (The KV-1 level became the screened KV-1, a different tank, gun and range: the old level's
        // best result and its stars do not carry over, and the KV-1E shows as unbeaten (Solomon,
        // decision 27). The guns it opened stay open, below.)
        // The builds of Dec 19-20 moved a won plain KV-1 to the screened KV-1's id and saved it:
        // once (`KV1_CLEARED`, so that later price changes cannot touch a real win), a result kept
        // under that id whose spending the screened KV-1's level cannot make (not a sum of its
        // rounds' prices within its budget) is that moved one, and goes too.
        let cleared = matches!(store.load(KV1_CLEARED), Ok(Some(_)));
        let moved =
            |b: &Best| !cleared && b.level == KV1_NOW && !self.could_spend(data, KV1_NOW, b.spent);
        let dropped = self.best.iter().any(|b| b.level == KV1_BEFORE || moved(b));
        let keep: Vec<bool> = self
            .best
            .iter()
            .map(|b| b.level != KV1_BEFORE && !moved(b))
            .collect();
        let mut keep = keep.into_iter();
        self.best.retain(|_| keep.next().unwrap_or(true));
        if self.last.as_deref() == Some(KV1_BEFORE) {
            self.last = Some(KV1_NOW.into());
        }
        // (From before the guns were kept: open them as the order of that time did, when the
        // 75 mm's levels were the Panzer IV and the T-34 alone and the plain KV-1 was the 76 mm's.
        // Unreadable, they are kept from now on: nothing more is opened for it.)
        let guns = match store.load(GUNS) {
            Ok(None) => None,
            Ok(Some(text)) => Some(ron::from_str::<Vec<String>>(&text).unwrap_or_default()),
            Err(_) => Some(Vec::new()),
        };
        let before = guns.is_none();
        self.guns = guns.unwrap_or_else(|| {
            let then = self
                .levels
                .guns_open(data, |id| id == KV1_NOW || self.won(id));
            data.guns[..then].iter().map(|g| g.id.clone()).collect()
        });
        // (Moments that cannot be read are only missing from the reel.)
        self.moments = store.load_list(MOMENTS).unwrap_or_default();
        let last = |l: &Level| Some(&l.id) == self.last.as_ref();
        self.chosen = self.levels.levels.iter().position(last).unwrap_or(0);
        self.store = store;
        if dropped && let Err(e) = self.store.save_list(STARS, &self.best) {
            warn!("stars: {e}");
        }
        // (Not written while the stars cannot be read: they may come back.)
        if read.is_ok() {
            if !cleared && let Err(e) = self.store.save(KV1_CLEARED, "true") {
                warn!("stars: {e}");
            }
            if before && let Err(e) = self.store.save_list(GUNS, &self.guns) {
                warn!("guns: {e}");
            }
            self.keep_guns(data);
        }
        read
    }

    /// Whether `spent` is what a win of the level `id` can cost: a sum of the prices of its gun's
    /// rounds, within its budget. (Nothing spent counts too.)
    fn could_spend(&self, data: &GameData, id: &str, spent: u32) -> bool {
        let Some(level) = self.levels.levels.iter().find(|l| l.id == id) else {
            return true;
        };
        let prices: Vec<usize> = level
            .shells(data)
            .iter()
            .map(|s| price(data, s) as usize)
            .collect();
        let top = level.budget as usize;
        if spent as usize > top {
            return false;
        }
        let mut can = vec![false; top + 1];
        can[0] = true;
        for n in 1..=top {
            can[n] = prices.iter().any(|&p| p > 0 && p <= n && can[n - p]);
        }
        can[spent as usize]
    }

    /// Keep the guns open now with those open before.
    fn keep_guns(&mut self, data: &GameData) {
        let open = self.guns_open(data);
        let ids: Vec<String> = data.guns[..open].iter().map(|g| g.id.clone()).collect();
        if ids != self.guns {
            self.guns = ids;
            if let Err(e) = self.store.save_list(GUNS, &self.guns) {
                warn!("guns: {e}");
            }
        }
    }

    pub fn in_menus(&self) -> bool {
        matches!(self.screen, Screen::Home | Screen::Levels)
    }

    /// The level that is being played.
    pub fn level(&self) -> Option<(&Play, &Level)> {
        let play = self.play.as_ref()?;
        Some((play, self.levels.levels.get(play.level)?))
    }

    /// The prediction was turned on: once a shot is fired, the no-prediction star is gone for
    /// this attempt.
    pub fn saw_the_prediction(&mut self) {
        if let Some(play) = &mut self.play
            && !play.attempt.shots.is_empty()
            && play.open()
        {
            play.blind = false;
        }
    }

    /// How far shots spread to either side of the aim (radius), mm: in the test range when
    /// `dispersion` (the setting) is on. None for no spread, and never in a level (Solomon: shots
    /// land exactly where they are aimed there; choosing the spot is the skill).
    pub fn spread_mm(&self, range: &Range, dispersion: bool) -> Option<f64> {
        match self.level() {
            Some(_) => None,
            None => dispersion.then(|| gun::spread_mm(&range.data, range.gun.range_m)),
        }
    }

    /// Where the next shot goes, mm across its path from the aim: the same for the same shot of
    /// the test range every time.
    pub fn next_aside(&self, range: &Range, dispersion: bool) -> f64 {
        match self.spread_mm(range, dispersion) {
            Some(r) => gun::shot_spread(range.seed, range.shots as u32, r),
            None => 0.0,
        }
    }

    pub fn best_of(&self, level: &Level) -> Option<&Best> {
        self.best.iter().find(|b| b.level == level.id)
    }

    /// Has the level with this id been won?
    pub fn won(&self, id: &str) -> bool {
        self.best.iter().any(|b| b.level == id)
    }

    /// How many of the campaign's guns are open (each once every level of the one before it is
    /// won).
    pub fn guns_open(&self, data: &GameData) -> usize {
        let had = (self.guns.iter())
            .filter_map(|id| data.guns.iter().position(|g| g.id == *id))
            .map(|g| g + 1)
            .max()
            .unwrap_or(0);
        let now = self.levels.guns_open_from(data, |id| self.won(id), had);
        now.min(data.guns.len())
    }

    /// Every level counted as won, in memory only (never saved): for the frame benchmark and
    /// tests, which play levels whose guns a fresh save has not opened yet.
    pub fn open_all(&mut self) {
        for l in &self.levels.levels {
            if !self.best.iter().any(|b| b.level == l.id) {
                self.best.push(Best {
                    level: l.id.clone(),
                    stars: 0,
                    earned: Default::default(),
                    tags: None,
                    cell_mm: 4.0,
                    spent: 0,
                    shots: 0,
                });
            }
        }
    }

    /// May level `n` be played yet?
    pub fn playable(&self, data: &GameData, n: usize) -> bool {
        self.levels.playable_with(data, n, self.guns_open(data))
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
    pub fn next_level(&self, data: &GameData) -> Option<usize> {
        let from = self.play.as_ref()?.level + 1;
        (from..self.levels.levels.len()).find(|&n| self.playable(data, n))
    }

    /// May the player do this where they are now?
    pub fn allows(&self, act: &Act) -> bool {
        use Act as A;
        let shop = matches!(act, A::Buy(_) | A::Sell(_) | A::Retry);
        let anywhere = matches!(
            act,
            A::Go(_)
                | A::PickLevel(_)
                | A::Road(_)
                | A::NextClip
                | A::Play(_)
                | A::Close
                | A::Open(Popup::Settings)
                | A::Resolution(_)
                | A::Pixels
                | A::Palette(_)
                | A::Flag(_)
                | A::PredictionOn
                | A::Page(_)
                | A::Set(_)
                | A::ResetPage
                | A::Gore(_)
                | A::Quit
        );
        let watching = matches!(
            act,
            A::Open(Popup::Menu | Popup::Help)
                | A::Ask(_)
                | A::Zoom(_)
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
            A::Open(Popup::Shells) | A::Shell(_) | A::NextShell(_) | A::Aim(_) | A::Fire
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
        // (From the menus, the player's own cell size: the reel's is always Standard.)
        let resolution = match self.in_menus() {
            true => self.cells,
            false => range.setup.resolution,
        };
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
                self.cells = range.setup.resolution;
                self.show_clip(range, player, false);
            }
            Screen::Home | Screen::Levels => {}
        }
        self.screen = to;
    }

    /// Begin a level: the tank whole and nothing bought.
    pub fn begin(&mut self, n: usize, range: &mut Range, player: &mut Player) {
        // (Each level with its own gun, which opens once the guns before it are done with.)
        if !self.playable(&range.data, n) {
            return;
        }
        let level = &self.levels.levels[n];
        // (From the menus, at the player's own cell size, not the reel's.)
        let cells = match self.in_menus() {
            true => self.cells,
            false => range.setup.resolution,
        };
        let new = range_of(level, &self.levels, range, cells);
        let guns_before = self.guns_open(&range.data);
        self.play = Some(Play {
            guns_before,
            ..Play::new(n, Attempt::new(level))
        });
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

    /// Put the reel's clip behind the menus (the next one, if `next`); where there is no clip, a
    /// level's tank that gets hit now and then.
    fn show_clip(&mut self, range: &mut Range, player: &mut Player, next: bool) {
        self.reel.gather(&self.levels, &range.data, &self.moments);
        let clip = match next || self.reel.clip().is_none() {
            true => self.reel.next().cloned(),
            false => self.reel.clip().cloned(),
        };
        let new = clip.and_then(|c| self.clip_range(&c, range));
        let new = new.unwrap_or_else(|| {
            self.show_s = 1.5;
            self.behind_the_menu(range)
        });
        self.put(new, range, player);
    }

    /// The range a clip of the reel plays in: its level's tank, at Standard, the gun laid on its
    /// aim.
    fn clip_range(&self, c: &Clip, now: &Range) -> Option<Range> {
        let level = self.levels.levels.iter().find(|l| l.id == c.level)?;
        let mut r = range_of(level, &self.levels, now, Resolution::DEFAULT);
        let data = &now.data;
        r.shell_idx = data.shells.iter().position(|s| s.id == c.shot.shell)?;
        r.gun = level.gun(data, &c.shot)?;
        r.persist_damage = false;
        Some(r)
    }

    /// Skip to the next clip of the reel.
    pub fn next_clip(&mut self, range: &mut Range, player: &mut Player) {
        if self.screen == Screen::Home {
            self.show_clip(range, player, true);
        }
    }

    /// What is to be seen behind the menus: a tank that gets hit now and then.
    fn behind_the_menu(&self, now: &Range) -> Range {
        let all = &self.levels.levels;
        let shown = self.last_level().and_then(|n| all.get(n));
        let hit = |l: &&Level| !l.solution.is_empty();
        match shown.filter(hit).or(all.iter().find(hit)) {
            Some(l) => {
                // (At its middle: how to win it is for the player to find out.)
                let mut r = range_of(l, &self.levels, now, now.setup.resolution);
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
    /// A win: its stars add to those earned before, and it is kept if it is the cheapest yet.
    fn remember(&mut self, new: Best) -> Result<(), String> {
        let cheaper = |a: &Best, b: &Best| (a.spent, a.shots) < (b.spent, b.shots);
        match self.best.iter_mut().find(|b| b.level == new.level) {
            Some(b) => {
                let earned = b.earned.or(new.earned);
                let tags = merge_tags(b, &new);
                if earned == b.earned && tags == b.tags && !cheaper(&new, b) {
                    return Ok(());
                }
                if cheaper(&new, b) {
                    *b = new;
                }
                (b.earned, b.stars, b.tags) = (earned, earned.count(), tags);
            }
            None => {
                let tags = merge_tags(
                    &Best {
                        earned: Stars::default(),
                        ..new.clone()
                    },
                    &new,
                );
                self.best.push(Best { tags, ..new })
            }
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
        let (mut lo, mut hi) = (v2(spec.at + lo) - spare, v2(spec.at + hi) + spare);
        // (A berm in front of it is in the picture too: a shot can meet it.)
        for (a, b) in range.setup.terrain.iter().filter_map(|t| t.bounds()) {
            (lo, hi) = (lo.min(v2(a) - spare), hi.max(v2(b) + spare));
        }
        let free = match self.screen {
            Screen::Level => crate::ui::free_in_level(window),
            _ => Rect::new(window.x * 0.36, 0.0, window.x, window.y),
        };
        Some((lo, hi, free))
    }
}

/// The range as a level has it. The gun is laid on the middle of the tank, unless a shot is given.
fn range_of(level: &Level, all: &Levels, now: &Range, resolution: Resolution) -> Range {
    let data = &now.data;
    let mut r = Range::new(data.clone());
    r.stock_tanks = now.stock_tanks;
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
    if let Err(e) = attacker.keep_in(Store::of_player(), &range.data) {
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
        if a.reel.clip().is_some() {
            let settled = player.ready() && player.dust_settled();
            let (fire, over) = a.reel.step(dt, settled);
            if fire {
                let _ = range.fire(&mut player, 0.0);
            }
            if over {
                a.show_clip(&mut range, &mut player, true);
            }
            return;
        }
        a.show_s -= dt;
        if a.show_s <= 0.0 && !range.setup.tanks.is_empty() {
            a.show_s = SHOW_S;
            let _ = range.fire(&mut player, 0.0);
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
        let burning = player.scene.burning;
        // (The pause runs once the dust has settled on screen: nothing moves or burns.)
        let still = player.dust_settled();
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
            let stars = rules.stars(level, &play.attempt, &play.progress, play.blind);
            (play.won, play.lost) = (Some((stars, 0.0)), None);
            let best = Best {
                level: level.id.clone(),
                stars: stars.count(),
                earned: stars,
                tags: None,
                cell_mm: range.setup.resolution.cell_mm,
                spent: play.attempt.spent,
                shots: fired,
            };
            let at = range.setup.resolution;
            let moment = reel::moment(&level.id, &play.aims, fired, at, play.progress.cook_off);
            if let Some(m) = moment
                && reel::keep(&mut self.moments, m)
                && let Err(e) = self.store.save_list(MOMENTS, &self.moments)
            {
                warn!("moments: {e}");
            }
            let kept = self.remember(best);
            self.keep_guns(&range.data);
            return kept.map(|()| false);
        }
        // Lost: nothing left to fire or to buy, and the last shot has done what it does.
        if play.lost.is_some() {
            if due {
                play.ending = Some(Ending {
                    won: false,
                    stars: Stars::default(),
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
    use crate::ui::act::{Ctx, Dim, Flag, Setting};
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

    /// `watch`, telling how much had been shown when the dust settled on screen (for good) and when
    /// the level ended.
    fn watch_timed(w: &mut World, most_s: f64) -> (Option<f64>, Option<f64>) {
        w.run_system_once(
            move |mut a: ResMut<Attacker>, range: Res<Range>, mut p: ResMut<Player>| {
                let (mut shown, mut settled) = (0.0, None);
                let dt = 0.1;
                while shown < most_s && a.play.as_ref().is_some_and(|p| p.ending.is_none()) {
                    let wait = p.computing() && p.ahead_s() < dt;
                    let dt = if wait { 0.0 } else { dt };
                    p.advance(Tick {
                        dt,
                        speed: 1.0,
                        step: false,
                    });
                    a.judge(dt, &range, &p).unwrap();
                    shown += dt;
                    // (From the last time it became settled: before the shot shows, there is
                    // no shot to wait for.)
                    if !p.dust_settled() {
                        settled = None;
                    } else if settled.is_none() {
                        settled = Some(shown);
                    }
                }
                let ended = a.play.as_ref().is_some_and(|p| p.ending.is_some());
                (settled, ended.then_some(shown))
            },
        )
        .unwrap()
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
        // (The prediction was on: the star for it is not earned.)
        assert!(end.stars.par && !end.stars.no_prediction);
        assert_eq!(end.stars.bonus, solution.len() == 1);
        let a = w.resource::<Attacker>();
        let best = a.best_of(&a.levels.levels[n]).unwrap();
        assert_eq!((best.earned, best.cell_mm), (end.stars, 4.0));
        assert_eq!(best.stars, end.stars.count());
        assert_eq!(a.stars().0, end.stars.count() as u32);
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
            assert!(end.is_none_or(|e| !e.won && e.stars == Stars::default()));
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
        w.resource_mut::<Attacker>().play.as_mut().unwrap().won = Some((Stars::default(), PAUSE_S));
        // (Once the dust of the shot has settled on screen.)
        for _ in 0..60_000 {
            w.run_system_once(|mut p: ResMut<Player>| {
                p.advance(Tick {
                    dt: 0.1,
                    speed: 1.0,
                    step: false,
                })
            })
            .unwrap();
            w.resource_mut::<Time>()
                .advance_by(std::time::Duration::from_millis(100));
            w.run_system_once(tick).unwrap();
            if play(&w).ending.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(play(&w).ending.is_some_and(|e| e.won));
        assert!(!w.resource::<crate::ui::UiState>().hidden);
    }

    /// The end screen waits until the dust has settled on screen (every piece at rest or out of
    /// the slice, nothing burning, or the cap of sim time), then for the pause.
    #[test]
    fn the_end_waits_until_the_dust_has_settled() {
        use overmatch_core::attack::MOST_S;
        use overmatch_core::recording::Motion;
        let mut w = world_for_tests();
        w.resource_mut::<Range>().setup.resolution = Resolution::DEFAULT;
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        let solution = w.resource::<Attacker>().levels.levels[n].solution.clone();
        for shot in &solution {
            act(&mut w, Act::Buy(shot.shell.clone()));
        }
        let mut timed = (None, None);
        for shot in &solution {
            let mut range = w.resource_mut::<Range>();
            let data = range.data.clone();
            range.shell_idx = data.shells.iter().position(|s| s.id == shot.shell).unwrap();
            let gun = w.resource::<Attacker>().levels.levels[n].gun(&data, shot);
            w.resource_mut::<Range>().gun = gun.unwrap();
            act(&mut w, Act::Fire);
            timed = watch_timed(&mut w, 120.0);
        }
        assert!(play(&w).ending.is_some_and(|e| e.won));
        // (The pause is shown time after the dust has settled. The recording may end right there,
        // once nothing is left but heat that cannot light anything.)
        let (settled, ended) = (timed.0.unwrap(), timed.1.unwrap());
        assert!(ended >= settled + PAUSE_S - 0.11, "{settled} {ended}");
        let p = w.resource::<Player>();
        let t = p.take.as_ref().unwrap();
        let dust = t.dust_s().expect("the dust has settled");
        assert!(p.live >= dust, "{} {dust}", p.live);
        // From there on nothing moves or burns (unless past the cap); just before, something did.
        let t0 = t.rec.frames[0].time;
        let still = |f: &overmatch_core::recording::Frame| {
            !f.burning() && matches!(f.motion, Motion::Cooling | Motion::Idle)
        };
        let after = t.rec.frames.iter().filter(|f| f.screen_s >= dust);
        assert!(after.clone().count() > 0);
        for f in after {
            assert!(
                f.time - t0 >= MOST_S || still(f),
                "{:?} at {}",
                f.motion,
                f.time
            );
        }
        let before = t.rec.frames.iter().rev().find(|f| f.screen_s < dust);
        assert!(before.is_some_and(|f| !still(f)));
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
        // Other cells: the level begins again, with what was bought (a round of the level's gun).
        let shell = {
            let gun = &w.resource::<Attacker>().levels.levels[n].gun;
            let data = &w.resource::<Range>().data;
            data.guns.iter().find(|g| &g.id == gun).unwrap().rounds[0].clone()
        };
        act(&mut w, Act::Buy(shell.clone()));
        let i = Resolution::PRESETS.iter().position(|p| p.1 == 4.0).unwrap();
        act(&mut w, Act::Resolution(i));
        assert_eq!(play(&w).attempt.rounds(&shell), 1);
        assert_eq!(w.resource::<Range>().setup.tanks.len(), 1);
        act(&mut w, Act::Go(Screen::Range));
        let range = w.resource::<Range>();
        assert_eq!(range.setup.resolution.cell_mm, 4.0);
        assert_eq!(range.setup.plates, before.plates);
        assert!(w.resource::<Attacker>().play.is_none());
    }

    /// Stars earned in one run are there in the next. Each is earned on its own, so those of
    /// different wins add up; the cheapest win is the one kept to show.
    #[cfg(feature = "native")]
    #[test]
    fn stars_are_there_in_the_next_run() {
        let dir = std::env::temp_dir().join(format!("overmatch-stars-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let data = GameData::embedded();
        let mut a = Attacker::default();
        assert_eq!(a.keep_in(Store::in_folder(&dir), &data), Ok(()));
        // (The first level that can be played: closed ones earn no stars.)
        let open = a.levels.levels.iter().find(|l| l.closed.is_none());
        let id = open.expect("an open level").id.clone();
        let s = |par, no_prediction, bonus| Stars {
            par,
            no_prediction,
            bonus,
        };
        let best = |earned: Stars, spent, cell_mm| Best {
            level: id.clone(),
            stars: earned.count(),
            earned,
            tags: None,
            cell_mm,
            spent,
            shots: 1,
        };
        let tagged = |b: Best, tags| Best {
            tags: Some(tags),
            ..b
        };
        for (new, kept) in [
            (
                best(s(true, false, false), 400, 4.0),
                best(s(true, false, false), 400, 4.0),
            ),
            // (Cheaper, and another star: both.)
            (
                best(s(false, true, false), 300, 4.0),
                best(s(true, true, false), 300, 4.0),
            ),
            // (Nothing new, and dearer: nothing changes.)
            (
                best(s(false, false, false), 350, 2.0),
                best(s(true, true, false), 300, 4.0),
            ),
            // (Another star, from a dearer win at other cells: the cheaper one is still shown,
            // and the star says where it was earned. From when there were 8 mm cells, such
            // stars stay, and keep saying so.)
            (
                best(s(false, false, true), 350, 8.0),
                tagged(best(s(true, true, true), 300, 4.0), [None, None, Some(8.0)]),
            ),
            // (Earned again at the default size: no longer tagged.)
            (
                best(s(false, false, true), 900, 4.0),
                best(s(true, true, true), 300, 4.0),
            ),
            // (At 2 mm, where it is earned already: nothing changes.)
            (
                best(s(true, false, false), 900, 2.0),
                best(s(true, true, true), 300, 4.0),
            ),
        ] {
            a.remember(new).unwrap();
            let mut next = Attacker::default();
            assert_eq!(next.keep_in(Store::in_folder(&dir), &data), Ok(()));
            assert_eq!(next.best, [kept]);
            assert_eq!(next.stars().0, next.best[0].stars as u32);
        }
        // Kept before the stars were earned each on its own: 3 was par and one shot.
        let old = Best {
            stars: 3,
            ..best(Stars::default(), 300, 4.0)
        };
        Store::in_folder(&dir).save_list(STARS, &[old]).unwrap();
        let mut next = Attacker::default();
        assert_eq!(next.keep_in(Store::in_folder(&dir), &data), Ok(()));
        assert_eq!(next.best, [best(s(true, false, true), 300, 4.0)]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A save from before the screened KV-1 joined the 75 mm's levels (Dec 19) keeps every gun
    /// and level it had: with the Panzer IV and the T-34 won the 76 mm stays open. A won plain KV-1
    /// does not carry over: its result and stars are gone and the KV-1E shows as unbeaten, while
    /// the guns stay open (decisions 26 and 27). A save made since opens the 76 mm only after the
    /// screened KV-1.
    #[cfg(feature = "native")]
    #[test]
    fn an_old_save_keeps_its_guns_not_its_kv1() {
        let data = GameData::embedded();
        let gun = |id: &str| data.guns.iter().position(|g| g.id == id).unwrap();
        let won = |id: &str| Best {
            level: id.into(),
            stars: 1,
            earned: Stars {
                par: true,
                ..Default::default()
            },
            tags: None,
            cell_mm: 4.0,
            spent: 300,
            shots: 1,
        };
        let dir = |n: u32| {
            let pid = std::process::id();
            let dir = std::env::temp_dir().join(format!("overmatch-guns-{pid}-{n}"));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        };
        let reload = |dir: &std::path::Path| {
            let mut a = Attacker::default();
            assert_eq!(a.keep_in(Store::in_folder(dir), &data), Ok(()));
            a
        };
        let both = [won("ft_front"), won("hartmann_front"), won("zorin_front")];
        // (Only these, the 37 mm's and the 75 mm's: the 76 mm was open then.)
        let only = dir(0);
        Store::in_folder(&only).save_list(STARS, &both).unwrap();
        for _ in 0..2 {
            let a = reload(&only);
            assert_eq!(a.guns_open(&data), gun("m1_76") + 1);
            assert!(!a.won(KV1_NOW));
            let sherman = a.levels.levels.iter().position(|l| l.id == "sherman_front");
            assert!(a.playable(&data, sherman.unwrap()));
        }
        // (And the plain KV-1 too: its result and stars are reset, the guns stay.)
        let kv1 = dir(1);
        let store = Store::in_folder(&kv1);
        store
            .save_list(STARS, &[&both[..], &[won(KV1_BEFORE)]].concat())
            .unwrap();
        store.save(LAST, KV1_BEFORE).unwrap();
        for _ in 0..2 {
            let a = reload(&kv1);
            assert!(!a.won(KV1_NOW) && !a.won(KV1_BEFORE));
            assert!(a.best.iter().all(|b| b.level != KV1_BEFORE));
            assert_eq!(a.best.len(), both.len());
            assert_eq!(a.last.as_deref(), Some(KV1_NOW));
            assert!(a.best_of(&a.levels.levels[a.chosen]).is_none());
            assert!(a.guns_open(&data) > gun("m1_76"));
        }
        // (Kept the 76 mm, then won its levels, the Sherman, the Tiger and the Panther: the 90 mm
        // opens without going back for the screened KV-1, whether they were won before the
        // change or after it.)
        let m1 = ["sherman_front", "tiger_front", "panther_side"].map(won);
        let mut a = reload(&only);
        a.best.extend(m1.clone());
        assert!(a.guns_open(&data) > gun("m3_90"));
        let no_kv1 = dir(3);
        Store::in_folder(&no_kv1)
            .save_list(STARS, &[&both[..], &m1[..]].concat())
            .unwrap();
        assert!(reload(&no_kv1).guns_open(&data) > gun("m3_90"));
        // (Loaded by the builds of Dec 19-20, which kept a won plain KV-1 as the screened KV-1's,
        // spent with the 76 mm's prices: that goes, once, and the guns stay. A real win of the
        // screened KV-1, spent on its 75 mm rounds, stays, and so does anything once cleared.)
        let at = |id: &str, spent| Best { spent, ..won(id) };
        let ap_75 = price(&data, data.shell("ap_75").unwrap());
        let moved = dir(4);
        let store = Store::in_folder(&moved);
        store
            .save_list(STARS, &[&both[..], &[at(KV1_NOW, 1055)]].concat())
            .unwrap();
        store.save_list(GUNS, &["m6_37", "m3_75", "m1_76"]).unwrap();
        for _ in 0..2 {
            let a = reload(&moved);
            assert!(!a.won(KV1_NOW));
            assert_eq!(a.best.len(), both.len());
            assert!(a.guns_open(&data) > gun("m1_76"));
        }
        let real = dir(5);
        let store = Store::in_folder(&real);
        store
            .save_list(STARS, &[&both[..], &[at(KV1_NOW, 2 * ap_75)]].concat())
            .unwrap();
        assert!(reload(&real).won(KV1_NOW));
        let store = Store::in_folder(&moved);
        store
            .save_list(STARS, &[&both[..], &[at(KV1_NOW, 1055)]].concat())
            .unwrap();
        assert!(reload(&moved).won(KV1_NOW));
        // (Made since: the guns it has are kept with it.)
        let since = dir(2);
        let store = Store::in_folder(&since);
        store.save_list(STARS, &both).unwrap();
        store.save_list(GUNS, &["m6_37", "m3_75"]).unwrap();
        assert_eq!(reload(&since).guns_open(&data), gun("m3_75") + 1);
        for d in [only, kv1, since, no_kv1, moved, real] {
            std::fs::remove_dir_all(d).unwrap();
        }
    }

    /// The no-prediction star: in play only if the prediction is off at the first shot and stays
    /// off; turning it on mid-level asks first, and then loses it for the attempt.
    #[test]
    fn the_no_prediction_star_asks_before_it_is_lost() {
        let mut w = world_for_tests();
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        w.resource_mut::<Settings>().hardcore = false;
        // Before the first shot it can be turned off and on freely.
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, true)));
        assert!(w.resource::<Settings>().hardcore);
        assert!(play(&w).star_in_play(true));
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, false)));
        assert!(!w.resource::<Settings>().hardcore);
        assert_eq!(w.resource::<crate::ui::UiState>().popup, None);
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, true)));
        // Fired with it off: in play.
        w.resource_mut::<Attacker>()
            .play
            .as_mut()
            .unwrap()
            .attempt
            .budget = 10_000;
        act(&mut w, Act::Buy("ap".into()));
        act(&mut w, Act::Buy("ap".into()));
        act(&mut w, Act::Fire);
        assert_eq!(play(&w).attempt.shots.len(), 1);
        assert!(play(&w).blind && play(&w).star_in_play(true));
        // Turning it on asks; keeping it off changes nothing.
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, false)));
        let popup = |w: &World| w.resource::<crate::ui::UiState>().popup;
        assert_eq!(popup(&w), Some(Popup::Prediction));
        assert!(w.resource::<Settings>().hardcore);
        act(&mut w, Act::Close);
        assert!(w.resource::<Settings>().hardcore && play(&w).blind);
        assert_eq!(popup(&w), None);
        // Asked from the settings: back to them.
        act(&mut w, Act::Open(Popup::Settings));
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, false)));
        assert_eq!(popup(&w), Some(Popup::Prediction));
        act(&mut w, Act::Close);
        assert_eq!(popup(&w), Some(Popup::Settings));
        act(&mut w, Act::Close);
        // Turning it on after all loses it, and turning it off again does not bring it back.
        act(&mut w, Act::Flag(Flag::Hardcore));
        act(&mut w, Act::PredictionOn);
        assert!(!w.resource::<Settings>().hardcore && !play(&w).blind);
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, true)));
        assert_eq!(popup(&w), None);
        assert!(!play(&w).star_in_play(true));
        // Fired with it on: not in play from the start.
        act(&mut w, Act::Retry);
        w.resource_mut::<Settings>().hardcore = false;
        watch(&mut w, 2.0);
        w.resource_mut::<Attacker>()
            .play
            .as_mut()
            .unwrap()
            .attempt
            .budget = 10_000;
        act(&mut w, Act::Buy("ap".into()));
        act(&mut w, Act::Fire);
        assert!(!play(&w).blind);
        act(&mut w, Act::Set(Setting::Flag(Flag::Hardcore, true)));
        assert!(!play(&w).star_in_play(true));
    }

    /// In a level every shot lands exactly where it is aimed, whatever the setting; in the test
    /// range shots spread by choice (off by default), the same for the same shot every time, and
    /// the aim ring and the prediction use the same spread.
    #[test]
    fn shots_are_exact_in_a_level_and_spread_in_the_range_by_choice() {
        let mut w = world_for_tests();
        let range_spread = |w: &World| {
            let (a, r, s) = (
                w.resource::<Attacker>(),
                w.resource::<Range>(),
                w.resource::<Settings>(),
            );
            (a.spread_mm(r, s.dispersion), a.next_aside(r, s.dispersion))
        };
        // The test range: off by default.
        assert_eq!(range_spread(&w), (None, 0.0));
        w.resource_mut::<Settings>().dispersion = true;
        let (spread, aside) = range_spread(&w);
        let r = spread.unwrap();
        assert!(r > 0.0 && aside.abs() <= r, "{r} {aside}");
        assert_eq!(range_spread(&w).1, aside, "the same every time");
        w.resource_mut::<Range>().gun.range_m *= 2.0;
        assert!(
            (range_spread(&w).0.unwrap() - 2.0 * r).abs() < 1e-9,
            "grows with range"
        );
        // A level: exact, whatever the setting.
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        assert_eq!(range_spread(&w), (None, 0.0));
        w.resource_mut::<Settings>().dispersion = false;
        assert_eq!(range_spread(&w), (None, 0.0));
    }

    /// A shot in a level is what is recorded, exactly as it was aimed, so a replay from seed and
    /// inputs re-runs the same shot.
    #[test]
    fn a_shot_in_a_level_goes_exactly_where_it_is_aimed() {
        let mut w = world_for_tests();
        w.resource_mut::<Settings>().dispersion = true;
        let n = first_open(&w);
        act(&mut w, Act::Play(n));
        watch(&mut w, 2.0);
        w.resource_mut::<Attacker>()
            .play
            .as_mut()
            .unwrap()
            .attempt
            .budget = 10_000;
        act(&mut w, Act::Buy("ap".into()));
        let aimed = w.resource::<Range>().shot().unwrap();
        act(&mut w, Act::Fire);
        let mut fired = None;
        for _ in 0..200 {
            watch(&mut w, 0.05);
            fired = w
                .resource::<Player>()
                .shown()
                .and_then(|t| t.fired().cloned());
            if fired.is_some() {
                break;
            }
        }
        let fired = fired.expect("a shot");
        assert_eq!(fired.pos_mm, aimed.pos_mm);
        assert_eq!(fired.vel, aimed.vel);
    }
}
