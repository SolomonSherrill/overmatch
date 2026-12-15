//! Profiling hook. The sim never reads a clock; a caller that wants to know where the
//! time goes passes a `Probe` to `Sim::step_probed`, which is told after each part of
//! the step that it is done. `Sim::step` uses the empty probe, which compiles away.

/// Parts of a simulation step, for profiling.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// Choosing the step size (free flight distance, body gaps).
    ChooseDt,
    /// Shell and chunk contact with the grid, erosion, rigid-body motion.
    Contact,
    /// Plate yielding and flowing around the nose, shear plugs.
    Crater,
    /// Contact between bodies, ground, rest, settling, fracture of chunks.
    Bodies,
    Stress,
    Debris,
    Heat,
    /// Cutting loose islands out of the grid.
    Islands,
    /// Outcome bookkeeping.
    Outcome,
}

impl Part {
    pub const ALL: [Part; 9] = [
        Part::ChooseDt,
        Part::Contact,
        Part::Crater,
        Part::Bodies,
        Part::Stress,
        Part::Debris,
        Part::Heat,
        Part::Islands,
        Part::Outcome,
    ];
}

pub trait Probe {
    /// The work since the previous call belonged to `part`.
    fn lap(&mut self, part: Part);
}

/// Measures nothing.
pub struct NoProbe;

impl Probe for NoProbe {
    #[inline(always)]
    fn lap(&mut self, _part: Part) {}
}
