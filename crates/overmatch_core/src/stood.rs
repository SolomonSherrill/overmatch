//! What stands on the range, as shapes: what was there before anything happened to it, for telling
//! which cells are gone. Part of a recording, so it always belongs to the picture it is shown with.

use crate::data::AIR;
use crate::geom::{Shape, V2};
use crate::grid::CHUNK;
use crate::hash::Fnv;
use crate::modules::ModuleState;
use crate::sim::Sim;
use crate::tank::{ModuleKind, shifted};
use std::fmt::Write;

/// A cell counts as filled if the shape covers this far from its middle, in cells: those that an
/// edge only just takes in may have been left empty.
const INSIDE: f64 = 0.3;

/// Plates and tanks as they were put there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stood {
    /// In the order they went in, with the box round each; false for holes.
    shapes: Vec<(Shape, (V2, V2), bool)>,
    /// Of each tank: the parts of its modules, which module of the section, and whether it is the
    /// barrel of that.
    modules: Vec<Vec<(Shape, usize, bool)>>,
    /// Which shapes reach into each chunk, and a hash of those.
    chunks: Vec<(Vec<u16>, u64)>,
    chunks_w: usize,
    /// Of the grid, in cells.
    size: (usize, usize),
    cell_mm: f64,
}

impl Stood {
    pub fn of(sim: &Sim) -> Self {
        let g = &sim.grid;
        let mut out = Stood {
            chunks: vec![Default::default(); g.chunks_w * g.chunks_h],
            chunks_w: g.chunks_w,
            size: (g.w, g.h),
            cell_mm: g.cell_mm as f64,
            ..Stood::default()
        };
        let boxed = |s: Shape, solid: bool| {
            let around = s.bbox();
            (s, around, solid)
        };
        let plates = sim.plates.iter().map(|p| boxed(p.shape(), true));
        out.shapes.extend(plates);
        for spec in &sim.tanks {
            let section = sim.data.tank(&spec.tank).map(|t| t.section(spec.facing));
            let solids = section.map_or(Vec::new(), |s| s.solids(&sim.data));
            // (Not ammo racks: rounds lie in them with room between, so a rack's shape does not
            // say which cells were filled.)
            let rack = |s: &&crate::tank::Solid| match s.from {
                crate::tank::Origin::Module(i) => section
                    .and_then(|x| x.modules.get(i))
                    .is_some_and(|m| m.kind == ModuleKind::AmmoRack),
                crate::tank::Origin::Armor(_) => false,
            };
            let solids = solids.iter().filter(|s| !rack(s));
            (out.shapes)
                .extend(solids.map(|s| boxed(shifted(&s.shape, spec.at), s.material != AIR)));
            let mut parts = Vec::new();
            for (i, m) in section.iter().flat_map(|s| s.modules.iter().enumerate()) {
                // (The first is the module's own, the others are the walls of its barrel.)
                for (n, shape) in m.shapes().iter().enumerate() {
                    parts.push((shifted(shape, spec.at), i, n > 0));
                }
            }
            out.modules.push(parts);
        }
        let chunk_mm = CHUNK as f64 * out.cell_mm;
        for (n, (shape, (lo, hi), solid)) in out.shapes.iter().enumerate() {
            let mut hash = Fnv::default();
            // (Writing to it cannot fail.)
            let _ = write!(hash, "{shape:?} {solid}");
            let hash = hash.finish();
            let span = |a: f64, b: f64, most: usize| {
                let first = (a / chunk_mm).floor().max(0.0) as usize;
                first..(((b / chunk_mm).floor() + 1.0).max(0.0) as usize).min(most)
            };
            for cy in span(lo.y, hi.y, g.chunks_h) {
                for cx in span(lo.x, hi.x, g.chunks_w) {
                    let (near, all) = &mut out.chunks[cy * g.chunks_w + cx];
                    near.push(n as u16);
                    *all = all.rotate_left(5) ^ hash;
                }
            }
        }
        out
    }

    /// Nothing ever stood anywhere in this chunk.
    pub fn is_empty(&self, chunk: usize) -> bool {
        self.chunks.get(chunk).is_none_or(|c| c.0.is_empty())
    }

    /// Changes when what stood in this chunk does.
    pub fn version(&self, chunk: usize) -> u64 {
        self.chunks.get(chunk).map_or(0, |c| c.1)
    }

    /// Was there anything in cell (i, j)?
    pub fn held(&self, i: usize, j: usize) -> bool {
        let near = self.chunks.get(j / CHUNK * self.chunks_w + i / CHUNK);
        // (The grid is never filled up to its edge.)
        let inner = i > 0 && j > 0 && i + 1 < self.size.0 && j + 1 < self.size.1;
        let Some((near, _)) = near.filter(|n| inner && !n.0.is_empty()) else {
            return false;
        };
        let solid = |(x, y): (f64, f64)| {
            let at = V2::new(i as f64 + 0.5 + x, j as f64 + 0.5 + y) * self.cell_mm;
            let mut last = near.iter().rev().map(|&n| &self.shapes[n as usize]);
            let within =
                |(lo, hi): &(V2, V2)| at.x >= lo.x && at.x <= hi.x && at.y >= lo.y && at.y <= hi.y;
            let last = last.find(|s| within(&s.1) && s.0.contains(at));
            last.is_some_and(|s| s.2)
        };
        let d = INSIDE;
        let corners = [(-d, -d), (d, -d), (d, d), (-d, d)];
        solid((0.0, 0.0)) && corners.into_iter().all(solid)
    }

    pub fn tanks(&self) -> usize {
        self.modules.len()
    }

    /// The shapes of a module of tank `t`.
    pub fn module(&self, t: usize, m: &ModuleState) -> impl Iterator<Item = &Shape> {
        let (index, barrel) = (m.index, m.kind == ModuleKind::Barrel);
        let all = self.modules.get(t).into_iter().flatten();
        all.filter(move |p| p.1 == index && p.2 == barrel)
            .map(|p| &p.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::range::RangeSetup;
    use crate::scenario::{ScenarioSpec, finish};
    use crate::tank::{Facing, TankSpec};
    use crate::{GameData, Resolution, SimParams};

    /// Cells that something stood in and that are air now.
    fn gone(sim: &Sim) -> Vec<V2> {
        let (g, stood) = (&sim.grid, Stood::of(sim));
        let cells = (0..g.h).flat_map(|j| (0..g.w).map(move |i| (i, j)));
        let gone = cells.filter(|&(i, j)| g.mat[g.idx(i, j)] == AIR && stood.held(i, j));
        gone.map(|(i, j)| g.center_of(g.idx(i, j))).collect()
    }

    /// Nothing is gone from tanks that have not been shot at.
    #[test]
    fn whole_tanks_miss_nothing() {
        let data = GameData::embedded();
        for cell_mm in [2.0, 4.0] {
            for tank in &data.tanks {
                for facing in [Facing::Front, Facing::Side] {
                    let (lo, _) = tank.section(facing).bounds().unwrap();
                    let setup = RangeSetup {
                        terrain: Vec::new(),
                        resolution: Resolution { cell_mm },
                        plates: Vec::new(),
                        dummies: Vec::new(),
                        tanks: vec![TankSpec {
                            tank: tank.id.clone(),
                            facing,
                            at: V2::new(400.0 - lo.x, 0.0),
                            crew: Vec::new(),
                        }],
                    };
                    let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
                    let n = gone(&sim).len();
                    assert_eq!(n, 0, "{} {facing:?} at {cell_mm} mm", tank.id);
                }
            }
        }
    }

    /// Nor from a plate that reaches into the floor.
    #[test]
    fn a_plate_on_the_floor_misses_nothing() {
        let data = GameData::embedded();
        for cell_mm in [2.0, 4.0] {
            let res = Resolution { cell_mm };
            let mut spec = ScenarioSpec::single_plate(res, "rha", 80.0, 0.0, "ap", 800.0);
            let plate = &mut spec.setup.plates[0];
            (plate.height_mm, plate.center.y) = (600.0, 200.0);
            let sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            assert!(gone(&sim).is_empty(), "{cell_mm} mm");
        }
    }

    /// The hole a shell leaves is gone, as wide as the shell or wider, and only where the plate was.
    #[test]
    fn a_hole_is_gone() {
        let data = GameData::embedded();
        for cell_mm in [2.0, 4.0] {
            let res = Resolution { cell_mm };
            let spec = ScenarioSpec::single_plate(res, "rha", 40.0, 0.0, "ap", 800.0);
            let mut sim = Sim::new(&data, SimParams::default(), &spec.setup, 1);
            assert!(gone(&sim).is_empty());
            sim.fire(&spec.fire_command());
            finish(&mut sim, 2e-3);
            let all = gone(&sim);
            let mm2 = all.len() as f64 * (cell_mm * cell_mm) as f64;
            assert!(mm2 > 0.6 * 40.0 * 76.2, "{mm2} mm2 at {cell_mm} mm");
            let plate = spec.setup.plates[0].shape();
            assert!(all.iter().all(|&p| plate.contains(p)));
        }
    }
}
