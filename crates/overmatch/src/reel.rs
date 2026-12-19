//! The highlight reel behind the main menu (Solomon; canvas boards HomeReelBoard and HomeReel in
//! the Overmatch UI draft): the stored showcase shots (assets/data/showcase.ron) and the
//! player's own best moments, replayed live by the sim at Standard, each cut around its hit (a
//! beat before, the hit as the playback rule slows it, a moment after), 6 to 10 s, in a shuffled
//! order. Visual only: it never touches saves or the levels' sims, and the player's own cell
//! size is kept aside for when they leave the menus (`Attacker::cells`).

use overmatch_core::attack::{Aimed, Levels};
use overmatch_core::{Resolution, showcase};
use serde::{Deserialize, Serialize};

/// Name the player's moments are kept under, and how many are kept (the oldest go first).
pub const MOMENTS: &str = "moments";
pub const MOMENTS_KEPT: usize = 30;
/// A clip: the beat before its shot, the least and the most it lasts, and how long it stays on
/// once everything is still, s.
pub const BEAT_S: f64 = 1.0;
pub const MIN_S: f64 = 6.0;
pub const MAX_S: f64 = 10.0;
pub const AFTER_S: f64 = 1.5;

/// A moment of the player's own, kept for the reel: a level won with one round.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub level: String,
    pub shot: Aimed,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    /// Knocked out with one round.
    OneRound,
    /// The ammunition cooked off, from one round.
    CookOff,
}

/// A clip of the reel.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub caption: String,
    /// One of the player's own moments ("From your games").
    pub yours: bool,
    pub level: String,
    pub shot: Aimed,
}

#[derive(Default, Debug)]
pub struct Reel {
    clips: Vec<Clip>,
    order: Vec<usize>,
    at: usize,
    /// How long the clip on screen has run, whether its shot is fired, and how long all has been
    /// still since, s.
    pub t: f64,
    pub fired: bool,
    pub still_s: f64,
    /// Turns of the shuffle so far.
    spin: u64,
}

fn caption(m: &Moment, levels: &Levels, data: &overmatch_core::GameData) -> String {
    let tank = levels.levels.iter().find(|l| l.id == m.level);
    let tank = tank
        .and_then(|l| data.tank(&l.tank))
        .map_or("a tank", |t| t.name.as_str());
    let shell = data.shell(&m.shot.shell).map_or("", |s| s.short.as_str());
    match m.kind {
        Kind::OneRound => format!("{shell}: {tank} knocked out with one round"),
        Kind::CookOff => format!("{shell}: {tank} cooks off"),
    }
}

impl Reel {
    /// All there is to show: the showcase, and the player's moments.
    pub fn gather(&mut self, levels: &Levels, data: &overmatch_core::GameData, moments: &[Moment]) {
        let stock = showcase::embedded().into_iter().map(|c| Clip {
            caption: c.caption,
            yours: false,
            level: c.level,
            shot: c.shot,
        });
        let yours = moments.iter().map(|m| Clip {
            caption: caption(m, levels, data),
            yours: true,
            level: m.level.clone(),
            shot: m.shot.clone(),
        });
        let known = |c: &Clip| levels.levels.iter().any(|l| l.id == c.level);
        let clips: Vec<Clip> = stock.chain(yours).filter(known).collect();
        if clips != self.clips {
            self.clips = clips;
            self.order.clear();
        }
    }

    /// The clip on screen.
    pub fn clip(&self) -> Option<&Clip> {
        self.clips.get(*self.order.get(self.at)?)
    }

    /// On to the next clip (a new shuffle once all have been shown): it starts from its beat.
    pub fn next(&mut self) -> Option<&Clip> {
        (self.t, self.fired, self.still_s) = (0.0, false, 0.0);
        self.at += 1;
        if self.at >= self.order.len() {
            let last = self.order.get(self.at.wrapping_sub(1)).copied();
            self.shuffle();
            // (Never the same clip twice in a row.)
            if self.order.len() > 1 && self.order.first().copied() == last {
                self.order.swap(0, 1);
            }
            self.at = 0;
        }
        self.clip()
    }

    fn shuffle(&mut self) {
        self.spin += 1;
        let mut x = 0x9E37_79B9_7F4A_7C15u64 ^ self.spin.wrapping_mul(0xBF58_476D_1CE4_E5B9);
        let mut draw = |n: usize| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            (x % n as u64) as usize
        };
        self.order = (0..self.clips.len()).collect();
        for i in (1..self.order.len()).rev() {
            self.order.swap(i, draw(i + 1));
        }
    }

    /// The clip runs `dt` seconds on: whether to fire its shot now, and whether it is over.
    pub fn step(&mut self, dt: f64, settled: bool) -> (bool, bool) {
        self.t += dt;
        let fire = !self.fired && self.t >= BEAT_S;
        self.fired |= fire;
        self.still_s = if self.fired && settled && !fire {
            self.still_s + dt
        } else {
            0.0
        };
        let over = self.t >= MAX_S || self.t >= MIN_S && self.still_s >= AFTER_S;
        (fire, over)
    }
}

/// The moment a win leaves for the reel: only a win with one round (Solomon), at Standard (the
/// reel's size). `aims` are the shots fired, in order.
pub fn moment(
    level: &str,
    aims: &[Aimed],
    fired: u32,
    at: Resolution,
    cook_off: bool,
) -> Option<Moment> {
    let one = fired == 1 && aims.len() == 1 && at == Resolution::DEFAULT;
    aims.first().filter(|_| one).map(|shot| Moment {
        level: level.into(),
        shot: shot.clone(),
        kind: match cook_off {
            true => Kind::CookOff,
            false => Kind::OneRound,
        },
    })
}

/// Keep a moment (the same one once), dropping the oldest past `MOMENTS_KEPT`.
pub fn keep(moments: &mut Vec<Moment>, new: Moment) -> bool {
    if moments.contains(&new) {
        return false;
    }
    moments.push(new);
    if moments.len() > MOMENTS_KEPT {
        let extra = moments.len() - MOMENTS_KEPT;
        moments.drain(..extra);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::GameData;
    use overmatch_core::V2;

    fn moment(n: usize) -> Moment {
        Moment {
            level: "tiger_front".into(),
            shot: Aimed {
                shell: "ap".into(),
                at: V2::new(n as f64, 0.0),
                gun_height_m: 2.0,
            },
            kind: Kind::OneRound,
        }
    }

    /// Every clip comes round once a shuffle, never the same twice in a row, and the player's
    /// moments join, captioned as theirs.
    #[test]
    fn the_reel_shows_every_clip_in_turn() {
        let data = GameData::embedded();
        let levels = Levels::embedded(&data);
        let mut reel = Reel::default();
        reel.gather(&levels, &data, &[moment(1)]);
        let n = reel.clips.len();
        assert!(n >= 2, "the showcase has clips");
        assert!(reel.clips.iter().any(|c| c.yours));
        let mut last = None;
        for _ in 0..3 {
            let mut seen = Vec::new();
            for _ in 0..n {
                let c = reel.next().unwrap().clone();
                assert_ne!(Some(&c), last.as_ref());
                seen.push(c.clone());
                last = Some(c);
            }
            for c in &reel.clips {
                assert_eq!(seen.iter().filter(|s| *s == c).count(), 1);
            }
        }
    }

    /// A clip fires after its beat and ends between its least and most length.
    #[test]
    fn a_clip_is_cut_round_its_hit() {
        let mut reel = Reel::default();
        let mut fired_at = None;
        let mut t = 0.0;
        loop {
            t += 0.1;
            let (fire, over) = reel.step(0.1, t > 3.0);
            if fire {
                fired_at = Some(t);
            }
            if over {
                break;
            }
        }
        assert!((fired_at.unwrap() - BEAT_S).abs() < 0.11);
        assert!((MIN_S..=MAX_S + 0.11).contains(&t), "{t}");
    }

    /// A few dozen moments are kept, the oldest dropped, each once.
    /// Only a win with one round, at Standard, joins the reel.
    #[test]
    fn only_one_round_wins_join_the_reel() {
        let shot = moment(0).shot;
        let two = [shot.clone(), shot.clone()];
        let fine = Resolution {
            cell_mm: Resolution::PRESETS[0].1,
        };
        assert_ne!(fine, Resolution::DEFAULT);
        let one = super::moment("tiger_front", &two[..1], 1, Resolution::DEFAULT, false);
        assert_eq!(one.map(|m| m.kind), Some(Kind::OneRound));
        let cooked = super::moment("tiger_front", &two[..1], 1, Resolution::DEFAULT, true);
        assert_eq!(cooked.map(|m| m.kind), Some(Kind::CookOff));
        assert!(super::moment("tiger_front", &two, 2, Resolution::DEFAULT, true).is_none());
        assert!(super::moment("tiger_front", &two[..1], 1, fine, false).is_none());
    }

    #[test]
    fn moments_are_kept_up_to_a_few_dozen() {
        let mut all = Vec::new();
        for n in 0..40 {
            assert!(keep(&mut all, moment(n)));
        }
        assert!(!keep(&mut all, moment(39)));
        assert_eq!(all.len(), MOMENTS_KEPT);
        assert_eq!(all[0], moment(40 - MOMENTS_KEPT));
    }
}
