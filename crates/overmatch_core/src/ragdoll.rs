//! Moves limp dummies: rigid parts on hinges, on rapier2d.
//!
//! Only dummies that have gone limp are in here; one that still holds its pose is plain data.
//! The world is stepped at a fixed rate of its own (`STEP_S`), in metres. A plate is solid where
//! its cells still are, so a limb can hang through a hole. (Loose rubble on the floor does not
//! carry a dummy.) The floor and the side edges of the range are walls.

use crate::crew::{BodyDef, PARTS, Place};
use crate::data::AIR;
use crate::geom::V2;
use crate::grid::{CHUNK, Grid};
use rapier2d::prelude::*;

/// Time of one step, s.
pub const STEP_S: f64 = 1e-3;

/// Friction of cloth on steel, and how quickly limbs stop swinging, 1/s.
const FRICTION: f32 = 0.7;
const SWING_DAMPING: f32 = 2.0;
/// How far anything may move in one step of the solver, m: about the thickness of an arm.
const FARTHEST_M: f32 = 0.025;
/// ...unless it would take more steps than this (which is at 800 m/s).
const MOST_STEPS: f32 = 32.0;
/// Overlapping things are pushed apart no faster than this, m/s.
const EASE_M_S: f32 = 1.0;

/// How a part moves: its frame's place, and that point's velocity, m/s, and spin, rad/s.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Motion {
    pub place: Place,
    pub vel: V2,
    pub spin: f64,
}

impl Motion {
    pub fn after(&self, s: f64) -> Place {
        Place {
            pos: self.place.pos + self.vel * (s * 1e3),
            angle: self.place.angle + self.spin * s,
        }
    }
}

#[derive(Clone)]
struct Doll {
    /// (None for those that its body does not have.)
    parts: [Option<RigidBodyHandle>; PARTS],
    /// The hinge each part hangs from.
    hinges: [Option<ImpulseJointHandle>; PARTS],
}

/// The plates in one chunk of the grid.
#[derive(Clone, Default)]
struct Block {
    /// The chunk's version this was made from.
    version: Option<u32>,
    /// Its solid cells in boxes: first and last cell across and up, in the chunk.
    boxes: Vec<[u8; 4]>,
    collider: Option<ColliderHandle>,
}

/// The solid cells of chunk `c`, in as few boxes as rows of equal runs make. A cell at an edge
/// is solid if half of it is, or if it is the fullest one there (a thin plate has no full cells).
fn boxes(g: &Grid, c: usize) -> Vec<[u8; 4]> {
    if g.mat.is_blank(g.tile(c)) {
        return Vec::new();
    }
    let (x0, y0) = (c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
    let plate = |k: usize| g.mat[k] != AIR && g.owner[k] != 0;
    let solid = |i: usize, j: usize| {
        let k = g.idx(i, j);
        let fuller = |on: bool, n: usize| on && plate(n) && g.cover[n] > g.cover[k];
        plate(k)
            && (g.cover[k] >= 0.5
                || !(fuller(i > 0, k.wrapping_sub(1))
                    || fuller(i + 1 < g.w, k + 1)
                    || fuller(j > 0, k.wrapping_sub(g.stride()))
                    || fuller(j + 1 < g.h, k + g.stride())))
    };
    let (nx, ny) = (CHUNK.min(g.w - x0), CHUNK.min(g.h - y0));
    let (mut done, mut open): (Vec<[u8; 4]>, Vec<[u8; 4]>) = (Vec::new(), Vec::new());
    for y in 0..ny {
        let mut runs: Vec<[u8; 4]> = Vec::new();
        for x in 0..nx {
            if !solid(x0 + x, y0 + y) {
                continue;
            }
            match runs.last_mut() {
                Some(r) if r[1] as usize + 1 == x => r[1] = x as u8,
                _ => runs.push([x as u8, x as u8, y as u8, y as u8]),
            }
        }
        // A run right above an equal one makes it higher.
        for r in &mut runs {
            if let Some(q) = open.iter().position(|o| o[..2] == r[..2]) {
                r[2] = open.swap_remove(q)[2];
            }
        }
        done.append(&mut open);
        open = runs;
    }
    done.append(&mut open);
    done
}

#[derive(Clone)]
pub struct Ragdolls {
    settings: IntegrationParameters,
    islands: IslandManager,
    broad: BroadPhaseBvh,
    narrow: NarrowPhase,
    bodies: RigidBodySet,
    colliders: ColliderSet,
    hinges: ImpulseJointSet,
    multibodies: MultibodyJointSet,
    soft: SoftBodySet,
    ccd: CCDSolver,
    /// By chunk of the grid.
    plates: Vec<Block>,
    /// By dummy; none while it holds its pose.
    dolls: Vec<Option<Doll>>,
}

/// What the state hash sees of it: how every part moves and what its hinges carry.
impl std::fmt::Debug for Ragdolls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (k, doll) in self.dolls.iter().enumerate() {
            let Some(doll) = doll else { continue };
            for (i, h) in doll.parts.iter().enumerate() {
                let Some(h) = *h else { continue };
                let b = &self.bodies[h];
                let load = doll.hinges[i].and_then(|h| self.hinges.get(h));
                write!(
                    f,
                    "{k}.{i}: {:?} {:?} {:?} {:?} {:?};",
                    b.translation(),
                    b.rotation(),
                    b.linvel(),
                    b.angvel(),
                    load.map(|j| j.impulses)
                )?;
            }
        }
        Ok(())
    }
}

fn metres(p: V2) -> Vector {
    Vector::new((p.x * 1e-3) as f32, (p.y * 1e-3) as f32)
}

fn v2(v: Vector) -> V2 {
    V2::new(v.x as f64, v.y as f64)
}

const WORLD: Group = Group::GROUP_1;

fn groups(own: Group, not: Group) -> InteractionGroups {
    InteractionGroups::new(own, Group::ALL & !not, InteractionTestMode::And)
}

impl Ragdolls {
    /// The range is `width_mm` wide.
    pub fn new(width_mm: f64) -> Self {
        let mut colliders = ColliderSet::new();
        // The ground, and the edges of the range to both sides (as high as it takes).
        for (at, inward) in [
            (V2::ZERO, V2::new(0.0, 1.0)),
            (V2::ZERO, V2::new(1.0, 0.0)),
            (V2::new(width_mm, 0.0), V2::new(-1.0, 0.0)),
        ] {
            let n = Vector::new(inward.x as f32, inward.y as f32);
            let wall = ColliderBuilder::new(SharedShape::halfspace(n)).translation(metres(at));
            colliders.insert(
                wall.friction(FRICTION)
                    .collision_groups(groups(WORLD, WORLD)),
            );
        }
        Ragdolls {
            settings: IntegrationParameters {
                dt: STEP_S as f32,
                normalized_max_corrective_velocity: EASE_M_S,
                ..Default::default()
            },
            islands: IslandManager::new(),
            broad: BroadPhaseBvh::new(),
            narrow: NarrowPhase::new(),
            bodies: RigidBodySet::new(),
            colliders,
            hinges: ImpulseJointSet::new(),
            multibodies: MultibodyJointSet::new(),
            soft: SoftBodySet::new(),
            ccd: CCDSolver::new(),
            plates: Vec::new(),
            dolls: Vec::new(),
        }
    }

    /// Is anything in here that could meet a plate?
    pub fn any(&self) -> bool {
        self.dolls.iter().any(|d| d.is_some())
    }

    /// Make the plates solid where the grid has them now. Returns the corners of every chunk
    /// where that changed something, mm.
    pub fn fit_plates(&mut self, g: &Grid) -> Vec<(V2, V2)> {
        self.plates
            .resize_with(g.chunk_version.len(), Default::default);
        let cell = g.cell_mm as f64;
        let mut changed = Vec::new();
        for (c, block) in self.plates.iter_mut().enumerate() {
            if block.version == Some(g.chunk_version[c]) {
                continue;
            }
            block.version = Some(g.chunk_version[c]);
            // (Most changes are heat or wear, which leave a cell as solid as it was.)
            let new = boxes(g, c);
            if new == block.boxes {
                continue;
            }
            let at = |x: usize, y: usize| {
                let (x0, y0) = (c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
                V2::new((x0 + x) as f64, (y0 + y) as f64) * cell
            };
            if let Some(h) = block.collider.take() {
                self.colliders
                    .remove(h, &mut self.islands, &mut self.bodies, &mut self.soft, true);
            }
            let parts: Vec<_> = new
                .iter()
                .map(|b| {
                    let b = b.map(|v| v as usize);
                    let (lo, hi) = (at(b[0], b[2]), at(b[1] + 1, b[3] + 1));
                    let half = metres((hi - lo) * 0.5);
                    let mid = Pose::from_translation(metres((lo + hi) * 0.5));
                    (mid, SharedShape::cuboid(half.x, half.y))
                })
                .collect();
            if !parts.is_empty() {
                let c = ColliderBuilder::compound(parts)
                    .friction(FRICTION)
                    .collision_groups(groups(WORLD, WORLD));
                block.collider = Some(self.colliders.insert(c));
            }
            block.boxes = new;
            changed.push((at(0, 0), at(CHUNK, CHUNK)));
        }
        changed
    }

    /// Is dummy `k` limp?
    pub fn has(&self, k: usize) -> bool {
        self.dolls.get(k).is_some_and(|d| d.is_some())
    }

    /// Let dummy `k` go, from where its parts are. Parts that are not `attached` have no hinge.
    pub fn add(
        &mut self,
        k: usize,
        body: &BodyDef,
        places: &[Place; PARTS],
        attached: &[bool; PARTS],
        kg: &[f64; PARTS],
    ) {
        // (What was falling already falls on.)
        let speeds: [_; PARTS] = std::array::from_fn(|i| {
            let doll = self.dolls.get(k)?.as_ref()?;
            let b = self.bodies.get(doll.parts[i]?)?;
            Some((b.linvel(), b.angvel()))
        });
        self.remove(k);
        if self.dolls.len() <= k {
            self.dolls.resize(k + 1, None);
        }
        // A body does not collide with itself: its limbs hang beside it, out of the picture.
        let own = Group::from_bits_truncate(1 << (1 + k % 31));
        let parts: [Option<RigidBodyHandle>; PARTS] = std::array::from_fn(|i| {
            let d = body.part(i)?;
            let body = RigidBodyBuilder::dynamic()
                .translation(metres(places[i].pos))
                .rotation(places[i].angle as f32)
                .angular_damping(SWING_DAMPING)
                .can_sleep(false);
            let body = match speeds[i] {
                Some((v, w)) => body.linvel(v).angvel(w),
                None => body,
            };
            let h = self.bodies.insert(body.build());
            let bulk = |r: &crate::crew::Rod| {
                let (a, b) = r.ends();
                let wide = r.2 + r.3;
                wide * ((b - a).len() + 0.5 * wide)
            };
            let all: f64 = d.rods.iter().map(bulk).sum();
            for rod in &d.rods {
                let (a, b) = rod.ends();
                let r = (0.5e-3 * (rod.2 + rod.3)) as f32;
                let c = ColliderBuilder::capsule_from_endpoints(metres(a), metres(b), r)
                    .mass((kg[i] * bulk(rod) / all) as f32)
                    .friction(FRICTION)
                    .collision_groups(groups(own, own));
                self.colliders.insert_with_parent(c, h, &mut self.bodies);
            }
            Some(h)
        });
        let hinges = std::array::from_fn(|i| {
            let on = body.parent(i).filter(|_| attached[i])?;
            let d = body.part(i)?;
            let j = d.joint.as_ref()?;
            let limits = [j.min_deg, j.max_deg].map(|d| d.to_radians() as f32);
            let hinge = RevoluteJointBuilder::new()
                .local_anchor1(metres(d.hinge))
                .local_anchor2(Vector::ZERO)
                .limits(limits)
                .contacts_enabled(false)
                .build();
            Some(self.hinges.insert(parts[on]?, parts[i]?, hinge, true))
        });
        self.dolls[k] = Some(Doll { parts, hinges });
    }

    /// Take dummy `k` out (it keeps its number).
    pub fn remove(&mut self, k: usize) {
        let Some(doll) = self.dolls.get_mut(k).and_then(|d| d.take()) else {
            return;
        };
        for h in doll.parts.into_iter().flatten() {
            self.bodies.remove(
                h,
                &mut self.islands,
                &mut self.colliders,
                &mut self.hinges,
                &mut self.multibodies,
                &mut self.soft,
                true,
            );
        }
    }

    /// Take dummy `k` out, and number the later ones down.
    pub fn delete(&mut self, k: usize) {
        self.remove(k);
        if k < self.dolls.len() {
            self.dolls.remove(k);
        }
    }

    /// Part `i` of dummy `k` stays where it is, whatever pulls at it.
    pub fn hold(&mut self, k: usize, i: usize) {
        if let Some(Some(doll)) = self.dolls.get(k)
            && let Some(b) = doll.parts[i].and_then(|h| self.bodies.get_mut(h))
        {
            b.set_body_type(RigidBodyType::Fixed, true);
        }
    }

    /// Part `i` of dummy `k` comes off.
    pub fn sever(&mut self, k: usize, i: usize) {
        if let Some(Some(doll)) = self.dolls.get_mut(k)
            && let Some(h) = doll.hinges[i].take()
        {
            self.hinges.remove(h, true);
        }
    }

    /// Push a part with `impulse` (N s) at `at` (mm).
    pub fn push(&mut self, k: usize, i: usize, at: V2, impulse: V2) {
        if let Some(Some(doll)) = self.dolls.get(k)
            && let Some(b) = doll.parts[i].and_then(|h| self.bodies.get_mut(h))
        {
            let j = Vector::new(impulse.x as f32, impulse.y as f32);
            b.apply_impulse_at_point(j, metres(at), true);
        }
    }

    /// Stop a dummy dead.
    pub fn halt(&mut self, k: usize) {
        (0..PARTS).for_each(|i| self.stop(k, i));
    }

    /// Stop part `i` of dummy `k`.
    pub fn stop(&mut self, k: usize, i: usize) {
        if let Some(Some(doll)) = self.dolls.get(k)
            && let Some(b) = doll.parts[i].and_then(|h| self.bodies.get_mut(h))
        {
            b.set_linvel(Vector::ZERO, true);
            b.set_angvel(0.0, true);
        }
    }

    pub fn motion(&self, k: usize, i: usize) -> Option<Motion> {
        let doll = self.dolls.get(k)?.as_ref()?;
        let b = self.bodies.get(doll.parts[i]?)?;
        Some(Motion {
            place: Place {
                pos: v2(b.translation()) * 1e3,
                angle: b.rotation().angle() as f64,
            },
            vel: v2(b.velocity_at_point(b.translation())),
            spin: b.angvel() as f64,
        })
    }

    /// Advance by `STEP_S`: in several steps while a limb is thrown so fast that it would get deep
    /// into a wall in one.
    pub fn step(&mut self) {
        let dolls = self.dolls.iter().flatten().flat_map(|d| d.parts);
        let parts = dolls.flatten().filter_map(|h| self.bodies.get(h));
        let top = parts.map(|b| b.linvel().length()).fold(0.0, f32::max);
        let steps = (top * STEP_S as f32 / FARTHEST_M)
            .ceil()
            .clamp(1.0, MOST_STEPS);
        let settings = IntegrationParameters {
            dt: STEP_S as f32 / steps,
            ..self.settings
        };
        for _ in 0..steps as usize {
            // (The pipeline itself is only working space.)
            PhysicsPipeline::new().step(
                Vector::new(0.0, -9.81),
                &settings,
                &mut self.islands,
                &mut self.broad,
                &mut self.narrow,
                &mut self.bodies,
                &mut self.colliders,
                &mut self.hinges,
                &mut self.multibodies,
                &mut self.soft,
                &mut self.ccd,
                &(),
                &(),
            );
        }
    }
}
