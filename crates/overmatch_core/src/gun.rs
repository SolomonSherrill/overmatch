//! The test range's gun: a tank at some distance firing at the window.

use crate::data::{GameData, ShellDef};
use crate::flight::{FlightResult, fly, solve_elevation};
use crate::geom::V2;
use crate::hash::Fnv;
use crate::rng::SimRng;
use crate::sim::FireCommand;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gun {
    pub range_m: f64,
    pub height_m: f64,
    /// Where the shot is aimed: the height (mm) at which it crosses x = aim_x_mm.
    /// `solve_aim` turns this into an elevation; only the elevation decides the shot.
    pub aim_mm: f64,
    pub aim_x_mm: f64,
    pub elevation_deg: f64,
}

impl Gun {
    pub fn flight(&self, shell: &ShellDef) -> FlightResult {
        fly(
            self.range_m,
            self.height_m,
            self.elevation_deg,
            shell.muzzle_velocity,
            shell.mass_kg,
            shell.caliber_mm,
            shell.drag_cd,
        )
    }

    /// The points the shell passes from the muzzle to the window, m from the gun's foot (see
    /// `flight::fly_path`): for drawing the shot.
    pub fn path(&self, shell: &ShellDef) -> Vec<V2> {
        crate::flight::fly_path(
            self.range_m,
            self.height_m,
            self.elevation_deg,
            shell.muzzle_velocity,
            shell.mass_kg,
            shell.caliber_mm,
            shell.drag_cd,
        )
    }

    /// Entry point (window left edge, mm) and velocity of the shell; None if it passes
    /// above or below the window.
    pub fn entry(&self, shell: &ShellDef, window_h_mm: f64) -> Option<(V2, V2)> {
        let f = self.flight(shell);
        let h = f.height_m * 1000.0;
        if f.grounded || h < 0.0 || h > window_h_mm {
            return None;
        }
        Some((V2::new(0.0, h), f.velocity))
    }

    /// Choose the elevation that makes the trajectory pass through (aim_x, aim_mm).
    pub fn solve_aim(&mut self, shell: &ShellDef) {
        let mut target = self.aim_mm;
        for _ in 0..3 {
            self.elevation_deg = solve_elevation(
                self.range_m,
                self.height_m,
                target * 1e-3,
                shell.muzzle_velocity,
                shell.mass_kg,
                shell.caliber_mm,
                shell.drag_cd,
            );
            let f = self.flight(shell);
            let slope = f.velocity.y / f.velocity.x.max(1.0);
            let at_aim = f.height_m * 1000.0 + slope * self.aim_x_mm;
            target += self.aim_mm - at_aim;
        }
    }

    /// The shot as it enters the window; None if it misses the window.
    pub fn fire_command(
        &self,
        shell: &ShellDef,
        window_h_mm: f64,
        cell_mm: f64,
    ) -> Option<FireCommand> {
        let (entry, vel) = self.entry(shell, window_h_mm)?;
        let dir = vel * (1.0 / vel.len());
        Some(FireCommand {
            shell: shell.id.clone(),
            pos_mm: entry + dir * (shell.length_mm * 0.5 + 2.0 * cell_mm),
            vel,
            yaw_deg: 0.0,
        })
    }
}

/// How far a gun's shots spread to either side of the aim at `range_m` (the radius), mm:
/// prediction.ron's `dispersion_mrad`, an angle, at that distance.
pub fn spread_mm(data: &GameData, range_m: f64) -> f64 {
    data.prediction.dispersion_mrad * range_m
}

/// To which side of the aim, and how far, one shot goes: within `radius` either way, more often
/// near the middle (the sum of two even draws), mm.
pub fn spread_draw(rng: &mut SimRng, radius: f64) -> f64 {
    (rng.f64() + rng.f64() - 1.0) * radius
}

/// The same for shot `n` fired with `seed`: the same every time.
pub fn shot_spread(seed: u64, n: u32, radius: f64) -> f64 {
    let mut h = Fnv::default();
    h.u64(seed);
    h.u64(0x5370_7265_6164); // (Apart from the prediction's runs of the same seed.)
    h.u64(n as u64);
    spread_draw(&mut SimRng::new(h.finish()), radius)
}

/// The shot moved `aside` mm across its path: where it goes with dispersion.
pub fn dispersed(cmd: &FireCommand, aside: f64) -> FireCommand {
    FireCommand {
        pos_mm: cmd.pos_mm + cmd.vel.norm().perp() * aside,
        ..cmd.clone()
    }
}
