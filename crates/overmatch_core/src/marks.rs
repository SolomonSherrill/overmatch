//! What the fired shell has turned into: the shell, its pieces, its own charge's blast and jet,
//! what those throw or knock loose (spall, plugs, a scab), and the pieces of those. Playback stays
//! slow while any of it still flies (see `recording`), so the whole story of a shot is seen
//! slowly whatever kind of shell it is.
//!
//! Marks are handed on by a context: while the sim works on something marked (a body's contact,
//! a particle's flight, a marked charge going off, the stress waves a marked hit started, islands
//! cut loose by those), whatever it makes is marked too. A rack cooking off is no part of the
//! shot: its blasts and fire hand on no mark.
//!
//! Only playback reads them: they change nothing in the sim, so they are not part of its state
//! hash (bookkeeping for the renderer).

use std::collections::BTreeSet;

#[derive(Clone, Debug, Default)]
pub struct Marks {
    /// Bodies, by id.
    pub(crate) bodies: BTreeSet<u32>,
    /// Particles, by id. (Ids start again with each shot, as do the marks.)
    pub(crate) debris: BTreeSet<u32>,
    /// What is being worked on now is marked.
    pub(crate) on: bool,
    /// The stress waves running now were started by something marked.
    pub(crate) waves: bool,
    /// Cells taken away since islands were last cut loose include some that something marked took.
    pub(crate) islands: bool,
}

impl Marks {
    /// A new shot: nothing of the earlier ones counts any more.
    pub(crate) fn new_shot(&mut self, shell: u32) {
        *self = Marks::default();
        self.bodies.insert(shell);
    }

    pub fn body(&self, id: u32) -> bool {
        self.bodies.contains(&id)
    }

    pub fn particle(&self, id: u32) -> bool {
        self.debris.contains(&id)
    }

    /// Work on something that is marked (or not) begins: the context it had before, to hand back
    /// to `end`.
    pub(crate) fn begin(&mut self, marked: bool) -> bool {
        std::mem::replace(&mut self.on, marked)
    }

    /// The work is done; `took`: it took cells away.
    pub(crate) fn end(&mut self, before: bool, took: bool) {
        self.islands |= self.on && took;
        self.on = before;
    }

    /// The same, going straight on to the next thing, marked or not.
    pub(crate) fn switch(&mut self, marked: bool, took: bool) {
        self.end(marked, took);
    }
}
