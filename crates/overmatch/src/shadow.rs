//! A second copy of the world that stays at the moment on screen.
//!
//! The run the display plays from is far ahead of it. Whatever is done to the world (firing again,
//! an edit) is done to it as it is on screen, and bringing it back there means running it again
//! from its start, which takes seconds after a hit on a tank. So a copy is kept there: it steps
//! along with the display, on a thread of its own where there are any.
//!
//! It takes the same steps from the same start as the run, so it is the same world, bit for bit;
//! how far it has got only decides how long an input has to wait.

use overmatch_core::Session;
use std::collections::VecDeque;
use std::sync::Arc;

/// Steps it takes at a time (well under a millisecond, mostly): whoever needs it waits no longer.
const SLICE: usize = 4;

/// Steps between two copies of the run, at least (they cost the run about half a millisecond each),
/// and how many to have at a time.
const COPIES: (u64, usize) = (512, 1);
/// The same while the run is hardly ahead of the display: they are all the copy goes by then.
const COPIES_CLOSE: (u64, usize) = (128, 8);

#[derive(Default)]
pub struct Shadow {
    run: u64,
    /// The world at the start of the run.
    base: Option<Arc<Session>>,
    session: Option<Box<Session>>,
    /// The run itself as it was a while ahead: when the display gets there, so does the copy.
    ahead: VecDeque<Box<Session>>,
    /// The step at which the last such copy was made.
    copied: u64,
}

impl Shadow {
    /// A new run has started.
    pub fn follow(&mut self, run: u64, base: &Arc<Session>) {
        *self = Shadow {
            run,
            base: Some(base.clone()),
            copied: base.sim.steps,
            ..Default::default()
        };
    }

    /// It could do with a copy of the run as it is now, at step `now`. `close`: the run is
    /// hardly ahead of the display.
    pub fn wants(&self, run: u64, now: u64, close: bool) -> bool {
        let (every, most) = if close { COPIES_CLOSE } else { COPIES };
        self.run == run && self.ahead.len() < most && now >= self.copied + every
    }

    pub fn offer(&mut self, now: &Session) {
        self.copied = now.sim.steps;
        self.ahead.push_back(Box::new(now.clone()));
    }

    /// Go on toward step `to` of run `run`. False once it is there. While the run is hardly
    /// ahead of the display (`close`), the run needs the machine more than this does: then it takes no steps of its
    /// own, only what copies of the run it gets.
    pub fn work(&mut self, run: u64, to: u64, close: bool) -> bool {
        let Some(base) = self.base.as_ref().filter(|_| self.run == run) else {
            return false;
        };
        while let Some(a) = self.ahead.pop_front_if(|a| a.sim.steps <= to) {
            self.session = Some(a);
        }
        if close {
            return false;
        }
        let start = base.sim.steps;
        if self.session.is_none() && start < to {
            self.session = Some(Box::new((**base).clone()));
        }
        let Some(s) = &mut self.session else {
            return false;
        };
        for _ in 0..SLICE {
            if s.sim.steps >= to {
                return false;
            }
            s.sim.step();
        }
        s.sim.steps < to
    }

    /// The step it has got to.
    #[cfg(test)]
    pub fn step(&self) -> Option<u64> {
        let s = self.session.as_deref().or(self.base.as_deref());
        s.map(|s| s.sim.steps)
    }

    /// Hand over the copy of the world that began as `base`, unless it is past `step`. (There is
    /// nothing more to follow then: the run it went along with is over.)
    pub fn give(&mut self, base: &Arc<Session>, step: u64) -> Option<Box<Session>> {
        self.base.as_ref().filter(|b| Arc::ptr_eq(b, base))?;
        let given = self.session.take_if(|s| s.sim.steps <= step)?;
        self.base = None;
        self.ahead.clear();
        Some(given)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::{GameData, SavedSetup, SimParams};

    /// Stepping along, skipping ahead and starting over all come to the same world.
    #[test]
    fn it_is_the_same_world_at_every_step() {
        let text = include_str!("../../overmatch_core/examples/setups/medium.ron");
        let mut setup = SavedSetup::from_ron(text).unwrap();
        setup.range.resolution.cell_mm = 4.0;
        let data = GameData::embedded();
        let base = Arc::new(setup.session(&data, SimParams::test_range()).unwrap());
        let mut run = (*base).clone();
        let mut shadow = Shadow::default();
        shadow.follow(7, &base);
        assert!(shadow.give(&base, 100).is_none());
        let mut skipped = 0;
        for to in (40..1200).step_by(40) {
            let to = base.sim.steps + to;
            while run.sim.steps < to {
                run.sim.step();
            }
            while shadow.work(7, to, false) {}
            assert!(!shadow.work(8, to + 10, false), "that is another run");
            assert!(shadow.give(&base, to - 1).is_none(), "it has passed that");
            let s = shadow.give(&base, to).unwrap();
            assert_eq!(s.sim.steps, to);
            assert_eq!(s.sim.state_hash(), run.sim.state_hash(), "step {to}");
            shadow.base = Some(base.clone());
            if to.is_multiple_of(80) {
                continue; // (It starts over.)
            }
            shadow.session = Some(s);
            // Now and then it gets a copy of the run from further on.
            let mut ahead = run.clone();
            for _ in 0..100 {
                ahead.sim.step();
            }
            if shadow.wants(7, ahead.sim.steps, false) {
                skipped += 1;
                shadow.offer(&ahead);
            }
        }
        assert!(skipped > 1);
    }
}
