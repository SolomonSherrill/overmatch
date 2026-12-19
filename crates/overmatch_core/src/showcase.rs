//! The home screen's highlight reel (Solomon): stored shots at the levels' tanks (level, shell and
//! aim; the seed is the levels' own), replayed live by the sim at Standard behind the menu. Each
//! says what it is there to show, and `tests/showcase.rs` checks that it still does, so a change
//! in the physics that spoils a clip fails a test instead of showing nothing. Visual only: the reel
//! never touches saves or the levels' sims.

use crate::attack::{Aimed, Level, Levels, Progress, shoot};
use crate::outcome::Outcome;
use crate::{GameData, Resolution, SimParams};
use serde::Deserialize;

pub const EMBEDDED: &str = include_str!("../../../assets/data/showcase.ron");

/// What a clip is there to show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Shows {
    /// The shell goes through.
    Penetration,
    /// It glances off.
    Ricochet,
    /// It is stopped in the armor.
    Stopped,
    /// The ammunition cooks off.
    CookOff,
    /// The plate is not pierced, yet what comes off its inside face (a HESH scab) puts crew down.
    Scab,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Clip {
    pub id: String,
    /// Its caption on the home screen.
    pub caption: String,
    /// A level of levels.ron: its tank, side, range and terrain.
    pub level: String,
    /// The shell, and where it is aimed in the tank's own drawing, mm.
    pub shot: Aimed,
    pub shows: Shows,
}

/// What a clip did when it was run.
#[derive(Clone, Debug)]
pub struct Seen {
    pub outcome: Option<Outcome>,
    pub progress: Progress,
}

impl Seen {
    pub fn shows(&self, what: Shows) -> bool {
        match what {
            Shows::Penetration => self.outcome == Some(Outcome::Penetrated),
            Shows::Ricochet => self.outcome == Some(Outcome::Ricochet),
            Shows::Stopped => self.outcome == Some(Outcome::Stopped),
            Shows::CookOff => self.progress.cook_off,
            Shows::Scab => self.outcome != Some(Outcome::Penetrated) && self.progress.crew_down > 0,
        }
    }
}

pub fn embedded() -> Vec<Clip> {
    ron::from_str(EMBEDDED).expect("assets/data/showcase.ron")
}

impl Clip {
    pub fn level<'a>(&self, levels: &'a Levels) -> Option<&'a Level> {
        levels.levels.iter().find(|l| l.id == self.level)
    }

    /// Run it headless, as the reel does: at Standard, with the levels' seed, until all is still.
    pub fn run(&self, data: &GameData, levels: &Levels) -> Option<Seen> {
        run_shot(data, levels, self.level(levels)?, &self.shot)
    }
}

/// One shot at a level's tank, whole, at Standard: what came of it.
pub fn run_shot(data: &GameData, levels: &Levels, level: &Level, shot: &Aimed) -> Option<Seen> {
    let res = Resolution::DEFAULT;
    let mut s = level.start(data, res, levels.rules.seed)?;
    let cmd = level.fire_command(data, &SimParams::test_range(), res, shot)?;
    let progress = shoot(&mut s, &cmd, level.objective, &levels.rules);
    Some(Seen {
        outcome: s.sim.report.outcome,
        progress,
    })
}
