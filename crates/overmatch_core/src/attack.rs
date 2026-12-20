//! Attacker mode: levels, the money for rounds, what wins and how many stars it is worth.
//!
//! A level is a tank, the side it shows, a distance and a budget. The player buys rounds, aims and
//! fires; what is broken stays broken. Everything that decides a level is here and works on the
//! sim as on a recording of it; the game only shows it.

use crate::cost::shell_price;
use crate::data::{GameData, GunDef, ShellDef};
use crate::dummy::CrewState;
use crate::geom::V2;
use crate::gun::Gun;
use crate::modules::{ModuleRules, TankState};
use crate::params::{Resolution, SimParams};
use crate::range::RangeSetup;
use crate::session::Session;
use crate::sim::{FireCommand, Sim, SimPhase};
use crate::tank::{Facing, ModuleKind, TankSpec};
use crate::terrain::Terrain;
use serde::{Deserialize, Serialize};

pub const EMBEDDED_LEVELS: &str = include_str!("../../../assets/data/levels.ron");

/// levels.ron
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Levels {
    pub rules: Rules,
    /// In the order they are offered.
    pub levels: Vec<Level>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    /// Share of its crew that has to be out for a tank to be (rounded up to whole people).
    pub crew_share: f64,
    /// Share of an ammo rack's cells that has to be gone in an ammo hunt.
    pub ammo_lost: f64,
    /// Money there is for each part of par, rounded up to a multiple of `budget_step`; but never
    /// less than the dearest shell for the level's gun and two of the cheapest.
    pub budget_per_par: f64,
    pub budget_step: u32,
    /// Shots with which a win earns the one-shot bonus star.
    pub best_shots: u32,
    /// A way to win only counts towards par if it wins in at least so many of the prediction's
    /// runs, with every one of its shots varied (`predict::solution_run`), so par never rests on
    /// a lucky shot.
    pub par_wins: u32,
    /// The seed of every level: the same shot does the same each time.
    pub seed: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Objective {
    /// Cook off the ammunition, or put half the crew out, or gun and engine both.
    Knockout,
    /// Cook off the ammunition, or destroy enough of a rack.
    AmmoHunt,
}

impl Objective {
    pub fn label(self) -> &'static str {
        match self {
            Objective::Knockout => "Knockout",
            Objective::AmmoHunt => "Ammo hunt",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Level {
    pub id: String,
    /// `TankDef::id`.
    pub tank: String,
    pub facing: Facing,
    pub range_m: f64,
    /// Where the gun is to begin with. The player may move it.
    pub gun_height_m: f64,
    /// The player's gun (`GunDef::id`, guns.ron): its rounds are what there is to buy. The levels
    /// come in the order of their guns, which unlock one after the other.
    pub gun: String,
    pub objective: Objective,
    /// Why it cannot be won yet. It is shown, but not played.
    #[serde(default)]
    pub closed: Option<String>,
    #[serde(default)]
    pub budget: u32,
    /// What the cheapest way to win that was found costs.
    #[serde(default)]
    pub par: u32,
    /// Why there may be a cheaper one.
    #[serde(default)]
    pub provisional: Option<String>,
    /// That way to win, at the default resolution.
    #[serde(default)]
    pub solution: Vec<Aimed>,
    /// Berms, rock and sandbags in front of the tank, in the tank's own drawing (mm).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub terrain: Vec<Terrain>,
    /// The scene behind it, by its id in backdrops.ron. Only drawn: the sim never sees it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backdrop: Option<String>,
    /// What earns its bonus star (a knockout with one shot, unless it says otherwise).
    #[serde(default, skip_serializing_if = "Bonus::is_default")]
    pub bonus: Bonus,
    /// In how many of the prediction's runs par's shots must win here, where the level asks for
    /// more than `Rules::par_wins` (a margin, so the next change to the sim cannot leave it
    /// unwinnable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub par_wins: Option<u32>,
}

/// What earns a level's bonus star, besides winning.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bonus {
    /// Win with `Rules::best_shots` shots (one).
    #[default]
    OneShot,
    /// Win firing nothing but this shell (its id).
    Only(String),
    /// Win and leave the gun working.
    GunIntact,
    /// Win without touching the ammunition: no rack hit, nothing cooked off.
    AmmoUntouched,
}

impl Bonus {
    pub fn is_default(&self) -> bool {
        *self == Bonus::OneShot
    }

    /// What it asks for, in a few words.
    pub fn label(&self, data: &GameData, rules: &Rules) -> String {
        match self {
            Bonus::OneShot if rules.best_shots == 1 => "Win with one shot".into(),
            Bonus::OneShot => format!("Win with {} shots", rules.best_shots),
            Bonus::Only(id) => {
                let name = data.shell(id).map_or(id.as_str(), |s| s.short.as_str());
                format!("Win with {name} only")
            }
            Bonus::GunIntact => "Win and leave the gun working".into(),
            Bonus::AmmoUntouched => "Win without touching the ammo".into(),
        }
    }

    /// Whether a win like this earns it.
    pub fn met(&self, attempt: &Attempt, progress: &Progress, rules: &Rules) -> bool {
        match self {
            Bonus::OneShot => attempt.shots.len() as u32 <= rules.best_shots,
            Bonus::Only(id) => attempt.shots.iter().all(|s| s == id),
            Bonus::GunIntact => !progress.gun_out,
            Bonus::AmmoUntouched => !progress.cook_off && progress.ammo_lost == 0.0,
        }
    }
}

/// The stars of a win: three, each earned on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stars {
    /// Spent no more than par.
    pub par: bool,
    /// With the prediction off from before the first shot to the end.
    pub no_prediction: bool,
    /// The level's bonus.
    pub bonus: bool,
}

impl Stars {
    pub fn count(self) -> u8 {
        self.par as u8 + self.no_prediction as u8 + self.bonus as u8
    }

    /// Those earned in either.
    pub fn or(self, o: Stars) -> Stars {
        Stars {
            par: self.par || o.par,
            no_prediction: self.no_prediction || o.no_prediction,
            bonus: self.bonus || o.bonus,
        }
    }
}

/// One shot of a level.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aimed {
    pub shell: String,
    /// In the tank's own drawing, mm.
    pub at: V2,
    pub gun_height_m: f64,
}

/// From the edge of the range where the shells come in to the tank, mm.
const CLEAR_MM: f64 = 600.0;

impl Levels {
    pub fn from_ron(text: &str, data: &GameData) -> Result<Self, String> {
        let l: Levels = ron::from_str(text).map_err(|e| format!("levels.ron: {e}"))?;
        for (n, v) in l.levels.iter().enumerate() {
            let wrong = |what: &str| Err(format!("levels.ron: {}: {what}", v.id));
            if data.tank(&v.tank).is_none() {
                return wrong("unknown tank");
            }
            let Some(gun) = data.guns.iter().position(|g| g.id == v.gun) else {
                return wrong("unknown gun");
            };
            let before = l.levels[..n]
                .iter()
                .filter_map(|o| data.guns.iter().position(|g| g.id == o.gun));
            if before.max().is_some_and(|b| b > gun) {
                return wrong("its gun comes before the gun of a level in front of it");
            }
            if l.levels[..n].iter().any(|o| o.id == v.id) {
                return wrong("there are two of it");
            }
            if v.closed.is_none() && (v.shells(data).is_empty() || v.budget < v.par) {
                return wrong("nobody can win it");
            }
            if v.solution.iter().any(|s| data.shell(&s.shell).is_none()) {
                return wrong("unknown shell");
            }
            // (A level may ask for a margin over the rule, never for less, nor for more runs than
            // there are.)
            if v.par_wins
                .is_some_and(|w| w < l.rules.par_wins || w > data.prediction.runs)
            {
                return wrong("par_wins must lie between the rule's and the number of runs");
            }
            if let Some(e) = v.terrain.iter().find_map(|t| t.validate(data).err()) {
                return wrong(&e);
            }
            // (Terrain in front pushes the tank back: it must still be on the range.)
            let section = data.tank(&v.tank).unwrap().section(v.facing);
            let (_, hi) = section.bounds().unwrap_or_default();
            let width = SimParams::test_range().window_w_mm as f64;
            if v.place(data).is_some_and(|at| at.x + hi.x > width) {
                return wrong("the tank does not fit on the range behind its terrain");
            }
        }
        Ok(l)
    }

    pub fn embedded(data: &GameData) -> Self {
        Self::from_ron(EMBEDDED_LEVELS, data).expect("embedded levels must parse")
    }

    /// How many of the campaign's guns (guns.ron, in order) the player has, given which levels
    /// they have won: the first from the start, and each next one once every level of the one
    /// before it is won. (Closed levels, which cannot be played yet, do not hold a gun back.)
    pub fn guns_open(&self, data: &GameData, won: impl Fn(&str) -> bool) -> usize {
        self.guns_open_from(data, won, 1)
    }

    /// The same, with at least `had` guns open already (those a save has had): each next one
    /// opens once every level of the one before it is won.
    pub fn guns_open_from(&self, data: &GameData, won: impl Fn(&str) -> bool, had: usize) -> usize {
        let mut open = had.max(1);
        while open < data.guns.len() {
            let gun = &data.guns[open - 1].id;
            let mut of = self
                .levels
                .iter()
                .filter(|l| l.gun == *gun && l.closed.is_none());
            if !of.all(|l| won(&l.id)) {
                break;
            }
            open += 1;
        }
        open.min(data.guns.len())
    }

    /// Whether level `n` can be played: it is not closed, and its gun is open.
    pub fn playable(&self, data: &GameData, n: usize, won: impl Fn(&str) -> bool) -> bool {
        self.playable_with(data, n, self.guns_open(data, won))
    }

    /// Whether level `n` can be played with this many of the campaign's guns open.
    pub fn playable_with(&self, data: &GameData, n: usize, guns_open: usize) -> bool {
        let Some(l) = self.levels.get(n) else {
            return false;
        };
        let gun = data.guns.iter().position(|g| g.id == l.gun);
        l.closed.is_none() && gun.is_some_and(|g| g < guns_open)
    }
}

impl Rules {
    /// What a level with this par gives to spend, if it gives no less than `floor`.
    pub fn budget(&self, par: u32, floor: u32) -> u32 {
        let step = self.budget_step.max(1);
        let up = |m: f64| ((m / step as f64).ceil() as u32) * step;
        up(par as f64 * self.budget_per_par).max(up(floor as f64))
    }

    /// The stars of a win: at or under par, without the prediction (`no_prediction`: it was off
    /// before the first shot and stayed off), and the level's bonus.
    pub fn stars(
        &self,
        level: &Level,
        attempt: &Attempt,
        progress: &Progress,
        no_prediction: bool,
    ) -> Stars {
        Stars {
            par: attempt.spent <= level.par,
            no_prediction,
            bonus: level.bonus.met(attempt, progress, self),
        }
    }
}

pub fn price(data: &GameData, shell: &ShellDef) -> u32 {
    shell_price(data, shell).max(1.0) as u32
}

impl Level {
    /// In how many of the prediction's runs par's shots must win.
    pub fn par_wins(&self, rules: &Rules) -> u32 {
        self.par_wins.unwrap_or(rules.par_wins)
    }

    /// The least it gives to spend: the dearest shell for its gun and two of the cheapest, so the
    /// shop always offers a choice.
    pub fn budget_floor(&self, data: &GameData) -> u32 {
        let shells = self.shells(data);
        let (Some(cheap), Some(dear)) = (shells.first(), shells.last()) else {
            return 0;
        };
        price(data, dear) + 2 * price(data, cheap)
    }

    /// How far its shots spread to either side of the aim (the radius), mm.
    pub fn spread_mm(&self, data: &GameData) -> f64 {
        crate::gun::spread_mm(data, self.range_m)
    }

    /// The player's gun.
    pub fn player_gun<'a>(&self, data: &'a GameData) -> Option<&'a GunDef> {
        data.gun(&self.gun)
    }

    /// The calibre of the player's gun, mm.
    pub fn caliber_mm(&self, data: &GameData) -> f64 {
        self.player_gun(data).map_or(0.0, |g| g.caliber_mm)
    }

    /// The shells for its gun, the cheapest first.
    pub fn shells<'a>(&self, data: &'a GameData) -> Vec<&'a ShellDef> {
        let rounds = self.player_gun(data).map_or(&[][..], |g| &g.rounds[..]);
        let mut all: Vec<&ShellDef> = rounds.iter().filter_map(|id| data.shell(id)).collect();
        // (A price builds the shell's cells: once each, not at every comparison. The same order, as
        // this sort is stable too.)
        all.sort_by_cached_key(|s| price(data, s));
        all
    }

    /// Where the tank stands: near the edge, for the shell's way to it is shown slowly. Terrain in
    /// front of it (a berm, by the tank's own frame) is kept as far from the edge.
    pub fn place(&self, data: &GameData) -> Option<V2> {
        let (lo, _) = data.tank(&self.tank)?.section(self.facing).bounds()?;
        let terrain = self.terrain.iter().filter_map(|t| t.bounds());
        let front = terrain.fold(lo.x, |x, (lo, _)| x.min(lo.x));
        Some(V2::new(CLEAR_MM - front, 0.0))
    }

    /// The range with the tank and its crew on it.
    pub fn setup(&self, data: &GameData, resolution: Resolution) -> Option<RangeSetup> {
        let at = self.place(data)?;
        let dummies = data
            .tank(&self.tank)?
            .section(self.facing)
            .dummies(self.facing, at);
        Some(RangeSetup {
            resolution,
            plates: Vec::new(),
            tanks: vec![TankSpec {
                tank: self.tank.clone(),
                facing: self.facing,
                at,
                crew: (0..dummies.len()).collect(),
            }],
            dummies,
            terrain: self.terrain.iter().map(|t| t.shifted(at)).collect(),
        })
    }

    /// The gun laid on a point of the tank's drawing.
    pub fn gun(&self, data: &GameData, shot: &Aimed) -> Option<Gun> {
        let at = shot.at + self.place(data)?;
        let mut gun = Gun {
            range_m: self.range_m,
            height_m: shot.gun_height_m,
            aim_mm: at.y,
            aim_x_mm: at.x,
            elevation_deg: 0.0,
        };
        gun.solve_aim(data.shell(&shot.shell)?);
        Some(gun)
    }

    /// The shot as it enters the range. None if it passes it by.
    pub fn fire_command(
        &self,
        data: &GameData,
        params: &SimParams,
        resolution: Resolution,
        shot: &Aimed,
    ) -> Option<FireCommand> {
        let gun = self.gun(data, shot)?;
        let (h, cell) = (params.window_h_mm as f64, resolution.cell_mm as f64);
        gun.fire_command(data.shell(&shot.shell)?, h, cell)
    }

    /// The level as it begins: the tank whole and everything at rest.
    pub fn start(&self, data: &GameData, resolution: Resolution, seed: u64) -> Option<Session> {
        let params = SimParams::test_range();
        let setup = self.setup(data, resolution)?;
        let mut s = Session::new(data, params, &setup, seed);
        s.sim.step();
        while s.sim.phase() != SimPhase::Idle && s.sim.time < SETTLE_S {
            s.sim.step();
        }
        Some(s)
    }
}

/// How far a tank is from being knocked out.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    pub cook_off: bool,
    /// Largest share of an ammo rack that is gone.
    pub ammo_lost: f64,
    pub crew: usize,
    pub crew_down: usize,
    pub crew_wounded: usize,
    /// How many have to be out.
    pub crew_needed: usize,
    pub gun_out: bool,
    pub engine_out: bool,
    /// How far along those two are, from 0 to 1.
    pub gun: f64,
    pub engine: f64,
}

impl Progress {
    pub fn new(
        rules: &Rules,
        modules: &ModuleRules,
        tank: &TankState,
        cook_off: bool,
        crew: impl Iterator<Item = CrewState>,
    ) -> Self {
        let mut p = Progress {
            cook_off,
            gun_out: tank.gun_disabled(),
            engine_out: tank.engine_disabled(),
            ..Default::default()
        };
        for state in crew {
            p.crew += 1;
            p.crew_down += (state == CrewState::Incapacitated) as usize;
            p.crew_wounded += (state == CrewState::Wounded) as usize;
        }
        p.crew_needed = (p.crew as f64 * rules.crew_share).ceil() as usize;
        let worst = |kinds: &[ModuleKind]| {
            let of = tank.modules.iter().filter(|m| kinds.contains(&m.kind));
            of.map(|m| m.lost).fold(0.0, f64::max)
        };
        // (How near a vital part is to going counts too: it stops the module on its own.)
        let near = |kinds: &[ModuleKind]| {
            let of = tank.modules.iter().filter(|m| kinds.contains(&m.kind));
            of.map(|m| m.vital_lost).fold(0.0, f64::max)
        };
        let share = |kinds: &[ModuleKind], out: bool| match out {
            true => 1.0,
            false => (worst(kinds) / modules.destroyed)
                .max(near(kinds) / modules.vital)
                .min(0.99),
        };
        p.ammo_lost = worst(&[ModuleKind::AmmoRack]);
        // A rack whose rounds are gone (a vital part) counts as lost enough.
        if tank.disabled(ModuleKind::AmmoRack) {
            p.ammo_lost = p.ammo_lost.max(rules.ammo_lost);
        }
        let guns = [ModuleKind::Breech, ModuleKind::TurretRing];
        p.gun = share(&guns, p.gun_out);
        p.engine = share(
            &[ModuleKind::Engine, ModuleKind::Transmission],
            p.engine_out,
        );
        p
    }

    /// Is half the crew out?
    pub fn crew_out(&self) -> bool {
        self.crew > 0 && self.crew_down >= self.crew_needed
    }

    pub fn knocked_out(&self) -> bool {
        self.cook_off || self.crew_out() || (self.gun_out && self.engine_out)
    }

    pub fn won(&self, objective: Objective, rules: &Rules) -> bool {
        match objective {
            Objective::Knockout => self.knocked_out(),
            Objective::AmmoHunt => self.cook_off || self.ammo_lost >= rules.ammo_lost,
        }
    }

    /// What it was won by: the first of these that holds.
    pub fn won_by(&self, objective: Objective, rules: &Rules) -> Option<Way> {
        let ways = self.ways(objective, rules).into_iter();
        let mut done = ways.filter(|w| w.1 >= 1.0).map(|w| w.0);
        done.next().filter(|_| self.won(objective, rules))
    }

    /// Each way to win and how far along it is, from 0 to 1.
    pub fn ways(&self, objective: Objective, rules: &Rules) -> Vec<(Way, f64)> {
        let ammo = match self.cook_off {
            true => 1.0,
            false => (self.ammo_lost / rules.ammo_lost).min(1.0),
        };
        match objective {
            // (A rack can lose a lot without burning. That alone does not knock a tank out.)
            Objective::Knockout => vec![
                (Way::CookOff, if self.cook_off { 1.0 } else { 0.0 }),
                (
                    Way::Crew,
                    (self.crew_down as f64 / self.crew_needed.max(1) as f64).min(1.0),
                ),
                (Way::GunAndEngine, 0.5 * (self.gun + self.engine)),
            ],
            Objective::AmmoHunt => vec![(Way::Ammo, ammo)],
        }
    }

    /// One number for how close this is to a win, for the search: the best of the ways, with
    /// something for rounds that are gone and people who are hurt.
    pub fn close(&self, objective: Objective, rules: &Rules) -> f64 {
        let ammo = 0.9 * (self.ammo_lost / rules.ammo_lost).min(1.0);
        let hurt = self.crew_down as f64 + 0.4 * self.crew_wounded as f64;
        let crew = hurt / self.crew_needed.max(1) as f64;
        match objective {
            _ if self.won(objective, rules) => 2.0,
            Objective::AmmoHunt => ammo,
            Objective::Knockout => ammo.max(crew).max(0.5 * (self.gun + self.engine)),
        }
    }
}

/// A way to win.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    CookOff,
    /// The ammunition, in an ammo hunt.
    Ammo,
    Crew,
    GunAndEngine,
}

impl Way {
    pub fn label(self) -> &'static str {
        match self {
            Way::CookOff => "Ammo cooked off",
            Way::Ammo => "Ammo destroyed",
            Way::Crew => "Crew down",
            Way::GunAndEngine => "Gun and engine",
        }
    }
}

impl Sim {
    /// How far tank `t` is from being knocked out.
    pub fn progress(&self, rules: &Rules, t: usize) -> Progress {
        let crew = self.tanks.get(t).map_or(&[][..], |t| &t.crew);
        let crew = crew.iter().filter_map(|&k| self.crew.dummies.get(k));
        Progress::new(
            rules,
            &self.data.modules,
            &self.tank_state(t),
            self.cooked_off(t),
            crew.map(|d| d.state),
        )
    }
}

/// What the player has bought and fired in one go at a level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Attempt {
    pub budget: u32,
    /// Paid for rounds, fired or not.
    pub spent: u32,
    /// Rounds left, by shell.
    rounds: Vec<(String, u32)>,
    /// What was fired, in order.
    pub shots: Vec<String>,
}

impl Attempt {
    pub fn new(level: &Level) -> Self {
        Attempt {
            budget: level.budget,
            ..Default::default()
        }
    }

    pub fn left(&self) -> u32 {
        self.budget - self.spent
    }

    /// Rounds of a shell not fired yet.
    pub fn rounds(&self, shell: &str) -> u32 {
        let mut all = self.rounds.iter();
        all.find(|r| r.0 == shell).map_or(0, |r| r.1)
    }

    pub fn rounds_in_all(&self) -> u32 {
        self.rounds.iter().map(|r| r.1).sum()
    }

    /// Buy one more round. False if the money does not reach.
    pub fn buy(&mut self, data: &GameData, shell: &ShellDef) -> bool {
        let cost = price(data, shell);
        if cost > self.left() {
            return false;
        }
        self.spent += cost;
        match self.rounds.iter_mut().find(|r| r.0 == shell.id) {
            Some(r) => r.1 += 1,
            None => self.rounds.push((shell.id.clone(), 1)),
        }
        true
    }

    /// Give back a round that has not been fired. False if there is none.
    pub fn give_back(&mut self, data: &GameData, shell: &ShellDef) -> bool {
        let mut all = self.rounds.iter_mut();
        let Some(r) = all.find(|r| r.0 == shell.id && r.1 > 0) else {
            return false;
        };
        r.1 -= 1;
        self.spent -= price(data, shell);
        true
    }

    /// Use up a round. False, and nothing may be fired, if there is none.
    pub fn fire(&mut self, shell: &str) -> bool {
        let mut all = self.rounds.iter_mut();
        let Some(r) = all.find(|r| r.0 == shell && r.1 > 0) else {
            return false;
        };
        r.1 -= 1;
        self.shots.push(shell.into());
        true
    }

    /// No rounds left, and no money for even the cheapest.
    pub fn out_of_rounds(&self, data: &GameData, level: &Level) -> bool {
        // (Asked every frame: the prices only once nothing is left.)
        self.rounds_in_all() == 0 && {
            let cheapest = level.shells(data).first().map(|s| price(data, s));
            cheapest.is_none_or(|c| c > self.left())
        }
    }
}

/// A shot is over when nothing has burnt or moved for this long, s.
const STILL_S: f64 = 0.5;
/// No shot is followed for longer than this, s of sim time: a level is not lost while anything
/// still burns or cooks off, up to here. What burns then no longer counts.
pub const MOST_S: f64 = 10.0;
/// A level begins once everything has come to rest, or after this long, s.
const SETTLE_S: f64 = 3.0;
/// How often to look whether it is won, s. (It counts every cell of every module.)
const LOOK_S: f64 = 1e-3;

/// Follows a shot until it has done all it does. The par search and the game go by this one rule, so
/// that none is called lost which the search knows to win in the end.
#[derive(Clone, Copy, Debug, Default)]
pub struct Watch {
    /// When something last moved or burnt, s after firing.
    busy_s: f64,
}

impl Watch {
    /// Is it over, `age_s` after firing? `busy`: something moves or burns. `at_rest`: not even heat
    /// flows any more. (Until then something hot can still light what it touches.)
    pub fn over(&mut self, age_s: f64, busy: bool, at_rest: bool) -> bool {
        if busy {
            self.busy_s = age_s;
        }
        at_rest || age_s >= MOST_S || age_s > self.busy_s + STILL_S
    }
}

/// Fire and run on until the tank is knocked out, or the shell has stopped and nothing has burnt or
/// moved for a while, or it has taken long enough.
pub fn shoot(s: &mut Session, cmd: &FireCommand, objective: Objective, rules: &Rules) -> Progress {
    s.fire(cmd);
    let sim = &mut s.sim;
    let (start, mut look, mut watch) = (sim.time, sim.time + LOOK_S, Watch::default());
    loop {
        sim.step();
        let busy = sim.report.outcome.is_none() || sim.on_fire() || sim.anything_moves();
        let over = watch.over(sim.time - start, busy, sim.phase() == SimPhase::Idle);
        if sim.time >= look || over {
            look = sim.time + LOOK_S;
            let p = sim.progress(rules, 0);
            if over || p.won(objective, rules) {
                return p;
            }
        }
    }
}
