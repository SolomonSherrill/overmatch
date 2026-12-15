//! Debris particles: broken plate cells, shell fragments and crater ejecta.

use crate::data::MatId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DebrisKind {
    /// Spall or broken cells from a plate.
    Spall,
    /// Material splashing back out of the crater.
    Ejecta,
    /// Pieces of the shell.
    ShellFragment,
}

#[derive(Clone, Debug)]
pub struct Debris {
    /// Unique per shot (spawn order).
    pub id: u32,
    /// Position, mm.
    pub x: f32,
    pub y: f32,
    /// Velocity, m/s.
    pub vx: f32,
    pub vy: f32,
    /// 3D mass, kg.
    pub mass: f32,
    pub mat: MatId,
    pub temp: f32,
    pub kind: DebrisKind,
    pub alive: bool,
    /// Came to rest (still drawn, no longer moves).
    pub resting: bool,
    /// Distance from spawn at which it leaves the 2D slice, mm.
    pub leave_dist: f32,
    pub ox: f32,
    pub oy: f32,
    /// Left the slice (3D spread): drawn fading out; still collides with cells, but
    /// will not hit anything outside the plates (crew) and never settles.
    pub out_of_slice: bool,
    /// 1 = fully visible.
    pub fade: f32,
    pub age: f32,
}

impl Debris {
    pub fn speed(&self) -> f32 {
        (self.vx * self.vx + self.vy * self.vy).sqrt()
    }
}
