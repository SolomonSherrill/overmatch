//! Measuring the spall cone: the debris thrown out behind a plate.
//!
//! As with witness plates around a target, every particle is caught where it first gets
//! `WITNESS_MM` away from the exit point (where the shot line leaves the armor). Its angle
//! is the one between the shot line and the straight line from the exit point to it. The
//! cone's half-angle is the angle that contains 90% of the caught mass.
//!
//! Only what has got past the last plate counts: debris that a liner stops and that flies off
//! sideways through the gap in front of it is no danger to anyone behind it.
//!
//! Shots must be fired along +x at upright plates. Particles that left the slice count
//! too: leaving depends on the distance flown, not on the angle. Shells and chunks are
//! bodies, not debris, and are not counted.

use crate::data::{GameData, MatId};
use crate::geom::V2;
use crate::outcome::Outcome;
use crate::params::{Resolution, SimParams};
use crate::range::PlateSpec;
use crate::rng::SimRng;
use crate::scenario::ScenarioSpec;
use crate::sim::Sim;
use std::collections::BTreeSet;

/// Distance at which debris is caught, mm. More than a shell length, so the whole shell is
/// through; less than the 450 mm from the shot line to the edge of the window, so every
/// angle is seen.
pub const WITNESS_MM: f64 = 400.0;
/// Debris is collected for this long after the outcome, s: all that is faster than about
/// 100 m/s.
const COLLECT_S: f64 = 4e-3;

/// One particle caught behind the armor.
#[derive(Clone, Copy, Debug)]
pub struct Caught {
    pub angle_deg: f64,
    pub mass_kg: f64,
    /// m/s.
    pub speed: f64,
    pub mat: MatId,
    /// Where it became a particle, mm behind the armor's rear face.
    pub born_mm: f64,
}

/// A layer behind the armor plate.
#[derive(Clone, Copy, Debug)]
pub struct Layer {
    pub material: &'static str,
    pub thickness_mm: f64,
    /// Air between the armor and the layer, mm.
    pub gap_mm: f64,
}

/// Shot number `k` of a series at `mm` of RHA (at 0 degrees, at muzzle velocity), with
/// `behind` behind it, and the x of the armor's rear face. Shots of a series differ by up
/// to half a degree of yaw and 4 mm of aim; shot `k` varies the same way in every series.
pub fn series_shot(
    data: &GameData,
    res: Resolution,
    shell: &str,
    mm: f64,
    behind: Option<Layer>,
    k: u64,
) -> (ScenarioSpec, f64) {
    let v = data.shell(shell).expect("shell").muzzle_velocity;
    let mut s = ScenarioSpec::single_plate(res, "rha", mm, 0.0, shell, v);
    let rear = s.aim.x + 0.5 * mm;
    if let Some(l) = behind {
        s.setup.plates.push(PlateSpec {
            material: l.material.into(),
            thickness_mm: l.thickness_mm,
            height_mm: 600.0,
            angle_deg: 0.0,
            center: V2::new(rear + l.gap_mm + 0.5 * l.thickness_mm, s.aim.y),
        });
    }
    let mut rng = SimRng::new(1000 + k);
    s.seed = 1 + k;
    s.yaw_deg = rng.f64() - 0.5;
    s.aim.y += 8.0 * rng.f64() - 4.0;
    (s, rear)
}

/// Fire `spec` and catch the debris that comes out behind `rear_x_mm`, the armor's rear
/// face.
pub fn catch(
    data: &GameData,
    spec: &ScenarioSpec,
    rear_x_mm: f64,
) -> (Option<Outcome>, Vec<Caught>) {
    let mut sim = Sim::new(data, SimParams::default(), &spec.setup, spec.seed);
    sim.fire(&spec.fire_command());
    let exit = V2::new(rear_x_mm, spec.aim.y);
    let rear = |p: &PlateSpec| p.center.x + 0.5 * p.thickness_mm;
    let last = spec.setup.plates.iter().map(rear).fold(rear_x_mm, f64::max);
    let mut seen = BTreeSet::new();
    let mut caught = Vec::new();
    while sim
        .report
        .decided_at_s
        .is_none_or(|t| sim.time < t + COLLECT_S)
    {
        sim.step();
        for d in sim.debris.iter().filter(|d| d.alive) {
            let r = V2::new(d.x as f64, d.y as f64) - exit;
            if d.x as f64 > last && r.len() >= WITNESS_MM && seen.insert(d.id) {
                caught.push(Caught {
                    angle_deg: r.angle().abs().to_degrees(),
                    mass_kg: d.mass as f64,
                    speed: d.speed() as f64,
                    mat: d.mat,
                    born_mm: d.ox as f64 - rear_x_mm,
                });
            }
        }
    }
    (sim.report.outcome, caught)
}

/// Half-angle (degrees) that contains `share` of the debris mass. None if nothing was
/// caught.
pub fn half_angle(caught: &[Caught], share: f64) -> Option<f64> {
    let mut v = caught.to_vec();
    v.sort_by(|a, b| a.angle_deg.total_cmp(&b.angle_deg));
    let total: f64 = v.iter().map(|c| c.mass_kg).sum();
    let mut sum = 0.0;
    for c in v {
        sum += c.mass_kg;
        if sum >= share * total {
            return Some(c.angle_deg);
        }
    }
    None
}
