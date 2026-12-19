//! How bodies come to rest.
//!
//! Small pieces settle into the grid as cells (`settle_body`). Shells, plugs and large
//! chunks never do: when they stop they sleep as rigid bodies, keep their rotated look
//! and their own heat (no exchange with the grid), and wake when something hits them or
//! when what they rest on is gone.

use crate::data::AIR;
use crate::geom::V2;
use crate::grid::AMBIENT_K;
use crate::shell::{Body, BodyKind};
use crate::sim::Sim;

/// Loose pieces with at least this slice area stay rigid bodies; smaller ones settle
/// into the grid. About a 14 mm square: 50 cells at 2 mm, 12 at 4 mm.
pub const LARGE_CHUNK_MM2: f64 = 200.0;

/// A body counts as still below this speed of its fastest point, m/s.
const STILL_M_S: f64 = 0.3;
/// How long it has to be still before it sleeps, s.
const STILL_S: f64 = 5e-3;
/// Below this speed it counts as still even in a step where nothing touched it: in free fall
/// gravity takes it past this within `STILL_S` (9.81 m/s² x 5 ms = 0.049 m/s, twice this and
/// more), so one that stays this slow for that long is held by something. (A piece leaning on a
/// dummy is eased out of it and drops back, touching only every other step.)
const HELD_M_S: f64 = 0.02;
/// ...and when it is balanced on a point (it would otherwise tip over), s.
const BALANCED_S: f64 = 0.5;
/// Loose pieces at least this big are lengths of a gun barrel (nothing else that size comes
/// loose whole): what touches one end of them does not hold up the other.
const LENGTH_MM2: f64 = 600.0;
/// ...unless it has been stuck there for so long, s.
pub(crate) const JAMMED_S: f64 = 0.05;

impl Body {
    /// Stays a rigid body for good (as opposed to small debris that settles).
    pub fn keeps_body(&self) -> bool {
        self.kind == BodyKind::Shell || self.plug || self.area_mm2() >= LARGE_CHUNK_MM2
    }

    pub(crate) fn is_length(&self) -> bool {
        self.kind == BodyKind::Chunk && !self.plug && self.area_mm2() >= LENGTH_MM2
    }
}

impl Sim {
    /// Put a body to sleep where it is.
    pub(crate) fn sleep_body(&mut self, si: usize) {
        let b = &mut self.bodies[si];
        b.asleep = true;
        b.vel = V2::ZERO;
        b.omega = 0.0;
        b.rest_time = 0.0;
        b.load_force = V2::ZERO;
        b.push = V2::ZERO;
    }

    pub(crate) fn wake_body(&mut self, si: usize) {
        let b = &mut self.bodies[si];
        if b.asleep {
            b.asleep = false;
            b.rest_time = 0.0;
            b.contact_time = 0.0;
            b.touch_time = 0.0;
        }
    }

    /// Decide whether body `si` has come to rest, and if so settle it or let it sleep.
    pub(crate) fn rest_body(&mut self, si: usize, dt: f64) {
        let b = &self.bodies[si];
        // A shot that is still being judged only stops by the contact rule (`step_body`)
        // or by coming to lie on the ground.
        let judged = !b.primary || self.report.outcome.is_some();
        let edge = b.speed() + b.omega.abs() * b.radius() * 1e-3;
        let in_plate = judged
            && b.in_contact
            && ((edge < 5.0 && b.contact_time > 2e-4) || (b.contact_time > 3e-3 && edge < 30.0));
        let still = edge < STILL_M_S && (b.touching || edge < HELD_M_S);
        let b = &mut self.bodies[si];
        b.rest_time = if still { b.rest_time + dt } else { 0.0 };
        let rest_time = b.rest_time;
        if b.asleep || in_plate || rest_time >= STILL_S {
            b.fresh_shape();
        }
        // (A contact only counts as over some way off, so the plate may be gone by now.)
        let in_plate = in_plate && !self.bodies[si].is_length() && self.touches_fixed(si);
        let lying = rest_time >= STILL_S
            && (rest_time >= BALANCED_S && !self.bodies[si].is_length() || self.is_stable(si))
            && self.is_held(si);
        if !(self.bodies[si].asleep || in_plate || lying) {
            return;
        }
        // Small pieces become cells, but only against something fixed: one lying on a
        // sleeping body must be able to move with it.
        // (One that burns is not put down: as cells it would start to burn all over again.)
        let burns = self.fire.burns(self.bodies[si].id);
        if !self.bodies[si].keeps_body() && !burns && self.touches_fixed(si) {
            self.settle_body(si);
        } else {
            self.sleep_body(si);
        }
    }

    /// Standing on the ground with its centre of mass over its footprint (or held by
    /// another body, which needs no such check, but for a length of barrel).
    fn is_stable(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        if b.is_length() {
            return self.is_carried(si);
        }
        let fr = b.frame();
        let top = self.cell_mm * 2.5;
        let (mut x0, mut x1) = (f64::MAX, f64::MIN);
        for &ci in &b.shape.rim {
            let p = fr.world(&b.cells[ci as usize]);
            if p.y < top {
                x0 = x0.min(p.x);
                x1 = x1.max(p.x);
            }
        }
        let half = 0.5 * self.cell_mm;
        x0 > x1 || (x0 - half <= fr.com.x && fr.com.x <= x1 + half)
    }

    /// Touching the ground or a solid grid cell (in or next to its outline cells).
    pub(crate) fn touches_fixed(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let fr = b.frame();
        let mut rim = b.shape.rim.iter();
        rim.any(|&ci| self.fixed_at(fr.world(&b.cells[ci as usize])))
    }

    /// The ground or a solid grid cell is at `p` or a cell away.
    fn fixed_at(&self, p: V2) -> bool {
        let cell = self.cell_mm;
        p.y < 2.0 * cell
            || [
                (0.0, 0.0),
                (cell, 0.0),
                (-cell, 0.0),
                (0.0, cell),
                (0.0, -cell),
            ]
            .iter()
            .any(|&(dx, dy)| {
                self.grid
                    .cell_at(p.x + dx, p.y + dy)
                    .is_some_and(|(i, j)| self.grid.mat[self.grid.idx(i, j)] != AIR)
            })
    }

    /// The places where something at rest touches body `si` (the ground, the grid, sleeping
    /// bodies) are on both sides of its centre of mass, or right under it.
    pub(crate) fn is_carried(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let (fr, r) = (b.frame(), b.radius());
        let sleepers: Vec<_> = (self.bodies.iter().enumerate())
            .filter(|(o, s)| *o != si && s.alive && !s.exited && s.asleep)
            .filter(|(_, s)| (s.com_world() - fr.com).len() < r + s.radius() + 2.0 * self.cell_mm)
            .map(|(_, s)| (s, s.frame()))
            .collect();
        let below = V2::new(0.0, -self.cell_mm);
        let (mut x0, mut x1) = (f64::MAX, f64::MIN);
        for &ci in &b.shape.rim {
            let p = fr.world(&b.cells[ci as usize]);
            let on = |(s, f): &(&Body, _)| s.covers(f, p) || s.covers(f, p + below);
            if self.fixed_at(p) || sleepers.iter().any(on) {
                x0 = x0.min(p.x);
                x1 = x1.max(p.x);
            }
        }
        let half = 0.5 * self.cell_mm;
        x0 - half <= fr.com.x && fr.com.x <= x1 + half
    }

    /// Do the outlines of two bodies touch (within a cell)?
    fn bodies_touch(&self, i: usize, j: usize) -> bool {
        let cell = self.cell_mm;
        let (a, b) = (&self.bodies[i], &self.bodies[j]);
        let r = a.radius() + b.radius() + 2.0 * cell;
        if (a.com_world() - b.com_world()).len2() > r * r {
            return false;
        }
        let (fa, fb) = (a.frame(), b.frame());
        a.shape.rim.iter().any(|&ci| {
            let p = fa.world(&a.cells[ci as usize]);
            [
                (0.0, 0.0),
                (cell, 0.0),
                (-cell, 0.0),
                (0.0, cell),
                (0.0, -cell),
            ]
            .iter()
            .any(|&(dx, dy)| b.covers(&fb, p + V2::new(dx, dy)))
        })
    }

    /// Something at rest holds body `si`: the ground, a grid cell, a dummy or a sleeping body. (Pieces
    /// that start to fall side by side touch each other and are slow for a while, too.)
    fn is_held(&self, si: usize) -> bool {
        self.touches_fixed(si)
            || self.touches_crew(si)
            || (0..self.bodies.len()).any(|o| {
                let b = &self.bodies[o];
                o != si && b.alive && !b.exited && b.asleep && self.bodies_touch(si, o)
            })
    }

    /// Wake sleeping bodies that nothing holds up any more: neither the ground nor a
    /// grid cell nor a dummy, directly or through other sleeping bodies.
    #[inline(never)]
    pub(crate) fn wake_unsupported(&mut self) {
        let mut loose: Vec<usize> = (0..self.bodies.len())
            .filter(|&si| {
                let b = &self.bodies[si];
                b.alive && !b.exited && b.asleep
            })
            .collect();
        if loose.is_empty() {
            return;
        }
        for &si in &loose {
            self.bodies[si].fresh_shape();
        }
        let mut held: Vec<usize> = Vec::new();
        loose.retain(|&si| {
            let carried = !self.bodies[si].is_length() || self.is_carried(si);
            let fixed = (self.touches_fixed(si) && carried) || self.touches_crew(si);
            if fixed {
                held.push(si);
            }
            !fixed
        });
        let mut next = 0;
        while next < held.len() && !loose.is_empty() {
            let h = held[next];
            next += 1;
            loose.retain(|&si| {
                let on = self.bodies_touch(si, h);
                if on {
                    held.push(si);
                }
                !on
            });
        }
        for si in loose {
            self.wake_body(si);
        }
    }

    /// Bodies lose their heat slowly to the air.
    pub(crate) fn cool_bodies(&mut self, dt: f64) {
        let f = (-dt / self.params.body_cool_time_s as f64).exp() as f32;
        for b in self.bodies.iter_mut().filter(|b| b.alive && b.hot) {
            let mut top = 0.0f32;
            for c in b.cells.iter_mut().filter(|c| c.alive) {
                c.temp = AMBIENT_K + (c.temp - AMBIENT_K) * f;
                top = top.max(c.temp);
            }
            b.hot = top > AMBIENT_K + 5.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::debris::DebrisKind;
    use crate::events::EventKind;
    use crate::geom::V2;
    use crate::params::{Resolution, SimParams};
    use crate::range::{PlateSpec, RangeSetup};
    use crate::sim::FireCommand;
    use crate::{BodyKind, GameData, Sim};

    /// The cell sizes (Standard alone in the quick tier).
    fn cells() -> Vec<f32> {
        crate::testing::cells()
    }

    fn plate(thick: f64, height: f64, center: V2) -> PlateSpec {
        PlateSpec {
            material: "rha".into(),
            thickness_mm: thick,
            height_mm: height,
            angle_deg: 0.0,
            center,
        }
    }

    fn world(cell: f32, plates: Vec<PlateSpec>) -> Sim {
        let setup = RangeSetup {
            terrain: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
            resolution: Resolution { cell_mm: cell },
            plates,
        };
        Sim::new(&GameData::embedded(), SimParams::default(), &setup, 3)
    }

    /// Cut plate `owner` loose as one chunk.
    fn cut(sim: &mut Sim, owner: u16, vel: V2) -> usize {
        let ks: Vec<usize> = sim
            .grid
            .solid_cells()
            .filter(|&k| sim.grid.owner[k] == owner)
            .collect();
        sim.cells_to_chunk(&ks, false, vel);
        sim.bodies.len() - 1
    }

    fn grid_kg(sim: &Sim) -> f64 {
        sim.grid.solid_cells().map(|k| sim.cell_kg(k)).sum()
    }

    fn run_until(sim: &mut Sim, max_s: f64, mut done: impl FnMut(&Sim) -> bool) -> bool {
        let end = sim.time + max_s;
        while sim.time < end {
            sim.step();
            if done(sim) {
                return true;
            }
        }
        false
    }

    /// A block lying asleep on the ground.
    fn sleeping_block(cell: f32) -> Sim {
        let mut sim = world(cell, vec![plate(48.0, 48.0, V2::new(800.0, 60.0))]);
        let si = cut(&mut sim, 1, V2::ZERO);
        sim.bodies[si].omega = 0.0;
        assert!(
            run_until(&mut sim, 2.0, |s| s.bodies[si].asleep),
            "{cell} mm: the block never came to rest"
        );
        sim
    }

    #[test]
    fn large_chunk_sleeps_as_a_body_and_keeps_its_mass() {
        for cell in cells() {
            let mut sim = world(cell, vec![plate(48.0, 48.0, V2::new(800.0, 90.0))]);
            let si = cut(&mut sim, 1, V2::new(1.0, 0.0));
            let (kg, grid) = (sim.bodies[si].mass, grid_kg(&sim));
            assert!(run_until(&mut sim, 2.0, |s| s.bodies[si].asleep));
            let b = &sim.bodies[si];
            assert!(b.alive && b.vel == V2::ZERO && b.omega == 0.0);
            assert_eq!(b.mass, kg, "{cell} mm: mass changed by falling asleep");
            assert_eq!(grid_kg(&sim), grid, "{cell} mm: it leaked into the grid");
            // ...and stays put while asleep.
            let at = (b.pos, b.angle);
            for _ in 0..200 {
                sim.step();
            }
            assert_eq!((sim.bodies[si].pos, sim.bodies[si].angle), at);
            sim.wake_body(si);
            assert!(run_until(&mut sim, 2.0, |s| s.bodies[si].asleep));
            assert_eq!(sim.bodies[si].mass, kg, "{cell} mm: mass changed by waking");
            assert_eq!(grid_kg(&sim), grid);
        }
    }

    #[test]
    fn small_chunk_settles_into_the_grid_with_its_mass() {
        for cell in cells() {
            // 128 mm^2, below the threshold.
            let mut sim = world(cell, vec![plate(16.0, 8.0, V2::new(800.0, 60.0))]);
            let kg = grid_kg(&sim);
            let si = cut(&mut sim, 1, V2::ZERO);
            assert!(!sim.bodies[si].keeps_body());
            assert!(run_until(&mut sim, 2.0, |s| !s.bodies[si].alive));
            let after = grid_kg(&sim);
            assert!(
                (after / kg - 1.0).abs() < 0.02,
                "{cell} mm: {kg:.4} kg settled as {after:.4} kg"
            );
        }
    }

    #[test]
    fn stopped_plug_stays_a_body_whatever_its_size() {
        for cell in cells() {
            let mut sim = world(cell, vec![plate(8.0, 16.0, V2::new(800.0, 60.0))]);
            let ks: Vec<usize> = sim.grid.solid_cells().collect();
            sim.cells_to_chunk(&ks, true, V2::new(2.0, 0.0));
            let si = sim.bodies.len() - 1;
            let cells = sim.bodies[si].alive_cells();
            assert!(sim.bodies[si].area_mm2() < super::LARGE_CHUNK_MM2);
            assert!(run_until(&mut sim, 2.0, |s| s.bodies[si].asleep));
            assert!(sim.bodies[si].alive, "{cell} mm: the plug settled");
            assert_eq!(sim.bodies[si].alive_cells(), cells);
            assert_eq!(sim.grid.solid_count(), 0);
        }
    }

    #[test]
    fn debris_wakes_and_moves_a_sleeping_chunk() {
        for cell in cells() {
            let mut sim = sleeping_block(cell);
            let steel = sim.data.material_id("rha").unwrap();
            let x0 = sim.bodies[0].com_world().x;
            let y = sim.bodies[0].com_world().y;
            let kg = sim.bodies[0].mass;
            // A crumb at walking pace does not disturb it.
            let left = V2::new(x0 - 80.0, y);
            sim.spawn_debris(
                left,
                V2::new(20.0, 0.0),
                2e-4,
                steel,
                300.0,
                DebrisKind::Spall,
            );
            run_until(&mut sim, 0.02, |s| {
                assert!(s.bodies[0].asleep, "{cell} mm: woken by a crumb");
                false
            });
            // A 12 g fragment at 100 m/s carries 1.2 N s.
            sim.spawn_debris(
                left,
                V2::new(100.0, 0.0),
                0.012,
                steel,
                300.0,
                DebrisKind::Spall,
            );
            assert!(
                run_until(&mut sim, 1e-3, |s| !s.bodies[0].asleep),
                "{cell} mm: not woken"
            );
            let v = sim.bodies[0].vel.x;
            assert!(
                v > 0.5 * 1.2 / kg && v < 1.5 * 1.2 / kg,
                "{cell} mm: {v:.1} m/s after the hit"
            );
            assert!(run_until(&mut sim, 5.0, |s| s.bodies[0].asleep));
            let moved = sim.bodies[0].com_world().x - x0;
            assert!(moved > 5.0, "{cell} mm: moved only {moved:.1} mm");
            assert_eq!(sim.bodies[0].mass, kg);
        }
    }

    #[test]
    fn gentle_body_contact_does_no_damage_and_stacks() {
        for cell in cells() {
            let mut sim = world(
                cell,
                vec![
                    plate(64.0, 48.0, V2::new(800.0, 60.0)),
                    plate(48.0, 48.0, V2::new(800.0, 160.0)),
                ],
            );
            let low = cut(&mut sim, 1, V2::ZERO);
            sim.bodies[low].omega = 0.0;
            assert!(run_until(&mut sim, 2.0, |s| s.bodies[low].asleep));
            let top = cut(&mut sim, 2, V2::new(0.0, -1.0));
            sim.bodies[top].omega = 0.0;
            let (n0, n1) = (sim.bodies[low].alive_cells(), sim.bodies[top].alive_cells());
            assert!(
                run_until(&mut sim, 2.0, |s| s.bodies[low].asleep
                    && s.bodies[top].asleep),
                "{cell} mm: never came to rest"
            );
            assert_eq!(sim.bodies[low].alive_cells(), n0);
            assert_eq!(sim.bodies[top].alive_cells(), n1);
            let gap = sim.bodies[top].com_world().y - sim.bodies[low].com_world().y;
            assert!(
                (gap - 48.0).abs() < 1.5 * cell as f64 + 1.0,
                "{cell} mm: centres {gap:.1} mm apart, 48 expected"
            );
        }
    }

    /// The second shot of a persistent range hits what the first left behind: it may not
    /// pass through a sleeping chunk, and the books still balance.
    #[test]
    fn shell_hits_a_sleeping_chunk_hard() {
        for cell in cells() {
            let mut sim = sleeping_block(cell);
            let fire = FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(500.0, sim.bodies[0].com_world().y + 24.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            };
            sim.fire(&fire);
            let cracked = |s: &Sim| {
                s.events
                    .iter()
                    .any(|e| matches!(e.kind, EventKind::ChunkFracture { .. }))
            };
            run_until(&mut sim, 2e-3, |s| {
                let lost = s.report.ke_fired_j - s.kinetic_energy_j();
                assert!(
                    s.report.heat_j - lost <= 0.01 * s.report.ke_fired_j,
                    "{cell} mm: energy from nowhere"
                );
                false
            });
            assert!(cracked(&sim), "{cell} mm: a 760 m/s hit should crack it");
            let shell = sim.bodies.iter().find(|b| b.primary).unwrap();
            assert!(
                shell.vel.x < 755.0,
                "{cell} mm: the shell went through it untouched ({:.0} m/s)",
                shell.vel.x
            );
        }
    }

    #[test]
    fn stopped_shell_stays_a_body_and_wakes_when_its_plate_goes() {
        for cell in cells() {
            let mut sim = world(cell, vec![plate(150.0, 500.0, V2::new(800.0, 450.0))]);
            sim.fire(&FireCommand {
                shell: "ap".into(),
                pos_mm: V2::new(400.0, 450.0),
                vel: V2::new(760.0, 0.0),
                yaw_deg: 0.0,
            });
            assert!(run_until(&mut sim, 5e-3, |s| s.bodies[0].asleep));
            let kg = sim.bodies[0].mass;
            run_until(&mut sim, 5e-3, |_| false);
            let b = &sim.bodies[0];
            assert!(b.alive && b.asleep && b.kind == BodyKind::Shell);
            assert_eq!(b.mass, kg);
            assert!(b.hot, "{cell} mm: it should still be hot");
            let hottest = |s: &Sim| {
                s.bodies[0]
                    .cells
                    .iter()
                    .filter(|c| c.alive)
                    .map(|c| c.temp)
                    .fold(0.0, f32::max)
            };
            let t0 = hottest(&sim);
            run_until(&mut sim, 0.4, |_| false);
            let t1 = hottest(&sim);
            assert!(
                t1 < t0 && t1 > 0.8 * t0,
                "{cell} mm: {t0:.0} K to {t1:.0} K"
            );
            // Take the plate away: it falls to the ground and sleeps there.
            sim.set_plate(0, None);
            assert!(
                run_until(&mut sim, 0.5, |s| !s.bodies[0].asleep),
                "{cell} mm: hanging in the air"
            );
            assert!(run_until(&mut sim, 5.0, |s| s.bodies[0].asleep));
            assert!(sim.bodies[0].com_world().y < 150.0);
        }
    }

    /// Fire `shell` at each height in turn, the next `wait_s` after the last got past the `thin`
    /// plate (at once: it is still on its way to the thick one) or stopped; what is left of each
    /// penetrator, kg.
    fn volley(cell: f32, shell: &str, thin: bool, heights: &[f64], wait_s: f64) -> Vec<f64> {
        let mut plates = vec![plate(300.0, 900.0, V2::new(1300.0, 450.0))];
        if thin {
            plates.push(plate(20.0, 900.0, V2::new(700.0, 450.0)));
        }
        let mut sim = world(cell, plates);
        let vel = V2::new(sim.data.shell(shell).unwrap().muzzle_velocity, 0.0);
        let mut ids = Vec::new();
        for &y in heights {
            sim.fire(&FireCommand {
                shell: shell.into(),
                pos_mm: V2::new(300.0, y),
                vel,
                yaw_deg: 0.0,
            });
            ids.push(sim.bodies.iter().find(|b| b.primary).unwrap().id);
            run_until(&mut sim, 5e-3, |s| {
                let b = s.bodies.iter().find(|b| b.primary).unwrap();
                b.asleep || (thin && b.com_world().x > 900.0)
            });
            run_until(&mut sim, wait_s, |_| false);
        }
        run_until(&mut sim, 0.05, |_| false);
        let left = |id: &u32| {
            let b = sim.bodies.iter().find(|b| b.id == *id && b.alive);
            b.map_or(0.0, |b| b.pen_mass)
        };
        ids.iter().map(left).collect()
    }

    /// A shell is as tough when others have been fired after it as it was on its own: in flight,
    /// running into the next plate, or lodged there.
    #[test]
    fn older_shells_do_not_crumble() {
        let heights = [450.0, 650.0, 250.0, 800.0];
        // (Whether the core of APCR breaks on a second plate hangs by a hair.)
        let cases = [
            ("ap", true, 0.0),
            ("ap", true, 0.02),
            ("ap", false, 0.02),
            ("apcr", false, 0.02),
        ];
        std::thread::scope(|threads| {
            for (cell, (shell, thin, wait_s)) in cells()
                .into_iter()
                .flat_map(|cell| cases.map(|case| (cell, case)))
            {
                threads.spawn(move || {
                    let all = volley(cell, shell, thin, &heights, wait_s);
                    for (y, kg) in heights.iter().zip(&all) {
                        let alone = volley(cell, shell, thin, &[*y], wait_s)[0];
                        let what =
                            format!("{shell}, {cell} mm, thin plate {thin}, {wait_s} s, at {y}");
                        assert!(alone > 0.0, "{what}");
                        assert!(*kg > 0.95 * alone, "{what}: {kg:.2} kg of {alone:.2} left");
                    }
                });
            }
        });
    }

    /// Struck by the next one, a lodged shell does break.
    #[test]
    fn a_lodged_shell_breaks_when_another_hits_it() {
        for cell in cells() {
            let alone = volley(cell, "ap", false, &[450.0], 0.02)[0];
            let hit = volley(cell, "ap", false, &[450.0, 450.0], 0.02)[0];
            assert!(
                hit < 0.9 * alone,
                "{cell} mm: {hit:.2} kg of {alone:.2} left"
            );
        }
    }

    /// A shell that meets nothing but one lodged in the plate has not missed, and is judged as
    /// soon as it has come off it.
    #[test]
    fn a_shell_that_hits_only_a_lodged_one_is_judged_at_once() {
        let mut only = 0;
        for cell in cells() {
            for (shell, y) in [
                ("ap", 450.0),
                ("ap", 470.0),
                ("apcr", 450.0),
                ("apcr", 480.0),
            ] {
                let mut sim = world(cell, vec![plate(220.0, 900.0, V2::new(1300.0, 450.0))]);
                for (shell, y) in [("ap", 450.0), (shell, y)] {
                    sim.fire(&FireCommand {
                        shell: shell.into(),
                        pos_mm: V2::new(300.0, y),
                        vel: V2::new(sim.data.shell(shell).unwrap().muzzle_velocity, 0.0),
                        yaw_deg: 0.0,
                    });
                    run_until(&mut sim, 0.03, |s| s.report.outcome.is_some());
                    if y == 450.0 && shell == "ap" {
                        run_until(&mut sim, 5e-3, |_| false);
                    }
                }
                let own = sim.bodies.iter().find(|b| b.primary).unwrap();
                let met = own.ever_contact;
                only += !met as u32;
                let (r, what) = (&sim.report, format!("{shell} at {y}, {cell} mm"));
                let took = r.decided_at_s.unwrap() - r.first_contact_s.expect(&what);
                println!(
                    "{what}: {:?} {:.0} us after it hit, at {:.0} m/s, armor met {met}",
                    r.outcome,
                    took * 1e6,
                    own.speed()
                );
                assert_ne!(r.outcome, Some(crate::Outcome::Miss), "{what}");
                // (One that went on into the plate is judged like any other.)
                assert!(met || took < 5e-3, "{what}: {took}");
            }
        }
        assert!(only > 0, "every shell got past the lodged one to the plate");
    }

    #[test]
    fn heavy_debris_settles_over_several_cells_with_its_mass() {
        for cell in cells() {
            let mut sim = world(cell, vec![plate(40.0, 200.0, V2::new(800.0, 100.0))]);
            let steel = sim.data.material_id("rha").unwrap();
            let before = grid_kg(&sim);
            let at = V2::new(780.0 - 0.5 * cell as f64, 120.0);
            sim.spawn_debris(at, V2::new(1.0, 0.0), 0.03, steel, 300.0, DebrisKind::Spall);
            run_until(&mut sim, 5e-3, |_| false);
            let left: f64 = sim
                .debris
                .iter()
                .filter(|d| d.alive)
                .map(|d| d.mass as f64)
                .sum();
            let got = grid_kg(&sim) - before + left;
            assert!(
                (got / 0.03 - 1.0).abs() < 0.02,
                "{cell} mm: 30 g became {:.1} g",
                got * 1e3
            );
            assert!(left < 0.01, "{cell} mm: it did not settle");
        }
    }
}
