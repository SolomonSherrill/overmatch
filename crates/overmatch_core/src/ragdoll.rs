//! Moves limp dummies: rigid parts on hinges, on rapier2d.
//!
//! Only dummies that have gone limp are in here; one that still holds its pose is plain data.
//! The world is stepped at a fixed rate of its own (`STEP_S`), in metres. The plates are solid
//! as drawn in the setup: a limp dummy leans on a holed plate as if it were whole.

use crate::crew::{BodyPart, CrewDef, PARTS, Place};
use crate::geom::{Shape, V2};
use rapier2d::prelude::*;

/// Time of one step, s.
pub const STEP_S: f64 = 1e-3;

/// Friction of cloth on steel, and how quickly limbs stop swinging, 1/s.
const FRICTION: f32 = 0.7;
const SWING_DAMPING: f32 = 2.0;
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
    parts: [RigidBodyHandle; PARTS],
    /// The hinge each part hangs from.
    hinges: [Option<ImpulseJointHandle>; PARTS],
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
    plates: Vec<ColliderHandle>,
    /// By dummy; none while it holds its pose.
    dolls: Vec<Option<Doll>>,
}

/// What the state hash sees of it: how every part moves and what its hinges carry.
impl std::fmt::Debug for Ragdolls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (k, doll) in self.dolls.iter().enumerate() {
            let Some(doll) = doll else { continue };
            for (i, &h) in doll.parts.iter().enumerate() {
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

impl Default for Ragdolls {
    fn default() -> Self {
        let mut colliders = ColliderSet::new();
        // The ground.
        let ground = ColliderBuilder::cuboid(100.0, 1.0).translation(Vector::new(0.0, -1.0));
        colliders.insert(
            ground
                .friction(FRICTION)
                .collision_groups(groups(WORLD, WORLD)),
        );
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
}

impl Ragdolls {
    /// Make the plates solid (in place of those before).
    pub fn set_plates(&mut self, shapes: &[Shape]) {
        for h in self.plates.drain(..) {
            self.colliders
                .remove(h, &mut self.islands, &mut self.bodies, &mut self.soft, true);
        }
        for s in shapes {
            let points: Vec<Vector> = s.outline().into_iter().map(metres).collect();
            // (Test-range plates are convex. Cast turrets will have to be cut into convex
            // pieces here.)
            if let Some(c) = ColliderBuilder::convex_hull(&points) {
                let c = c.friction(FRICTION).collision_groups(groups(WORLD, WORLD));
                self.plates.push(self.colliders.insert(c));
            }
        }
    }

    /// Is dummy `k` limp?
    pub fn has(&self, k: usize) -> bool {
        self.dolls.get(k).is_some_and(|d| d.is_some())
    }

    /// Let dummy `k` go, from where its parts are. Parts that are not `attached` have no hinge.
    pub fn add(
        &mut self,
        k: usize,
        def: &CrewDef,
        places: &[Place; PARTS],
        attached: &[bool; PARTS],
    ) {
        self.remove(k);
        if self.dolls.len() <= k {
            self.dolls.resize(k + 1, None);
        }
        // A body does not collide with itself: left and right limbs and the torso lie beside
        // each other, out of the picture.
        let own = Group::from_bits_truncate(1 << (1 + k % 31));
        let parts: [RigidBodyHandle; PARTS] = std::array::from_fn(|i| {
            let d = def.part(BodyPart::ALL[i]);
            let body = RigidBodyBuilder::dynamic()
                .translation(metres(places[i].pos))
                .rotation(places[i].angle as f32)
                .angular_damping(SWING_DAMPING)
                .can_sleep(false)
                .build();
            let h = self.bodies.insert(body);
            let bulk = |r: &crate::crew::Rod| {
                let (a, b) = r.ends();
                let wide = r.2 + r.3;
                wide * ((b - a).len() + 0.5 * wide)
            };
            let all: f64 = d.shape.iter().map(bulk).sum();
            for rod in &d.shape {
                let (a, b) = rod.ends();
                let r = (0.5e-3 * (rod.2 + rod.3)) as f32;
                let c = ColliderBuilder::capsule_from_endpoints(metres(a), metres(b), r)
                    .mass((d.mass_kg * bulk(rod) / all) as f32)
                    .friction(FRICTION)
                    .collision_groups(groups(own, own));
                self.colliders.insert_with_parent(c, h, &mut self.bodies);
            }
            h
        });
        let hinges = std::array::from_fn(|i| {
            let on = def.parent(i).filter(|_| attached[i])?;
            let j = def.part(BodyPart::ALL[i]).joint.as_ref()?;
            let limits = [j.min_deg, j.max_deg].map(|d| d.to_radians() as f32);
            let hinge = RevoluteJointBuilder::new()
                .local_anchor1(metres(V2::new(j.at.0, j.at.1)))
                .local_anchor2(Vector::ZERO)
                .limits(limits)
                .contacts_enabled(false)
                .build();
            Some(self.hinges.insert(parts[on], parts[i], hinge, true))
        });
        self.dolls[k] = Some(Doll { parts, hinges });
    }

    /// Take dummy `k` out (it keeps its number).
    pub fn remove(&mut self, k: usize) {
        let Some(doll) = self.dolls.get_mut(k).and_then(|d| d.take()) else {
            return;
        };
        for h in doll.parts {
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
            && let Some(b) = self.bodies.get_mut(doll.parts[i])
        {
            let j = Vector::new(impulse.x as f32, impulse.y as f32);
            b.apply_impulse_at_point(j, metres(at), true);
        }
    }

    /// Stop a dummy dead.
    pub fn halt(&mut self, k: usize) {
        if let Some(Some(doll)) = self.dolls.get(k) {
            for &h in &doll.parts {
                if let Some(b) = self.bodies.get_mut(h) {
                    b.set_linvel(Vector::ZERO, true);
                    b.set_angvel(0.0, true);
                }
            }
        }
    }

    pub fn motion(&self, k: usize, i: usize) -> Option<Motion> {
        let doll = self.dolls.get(k)?.as_ref()?;
        let b = self.bodies.get(doll.parts[i])?;
        Some(Motion {
            place: Place {
                pos: v2(b.translation()) * 1e3,
                angle: b.rotation().angle() as f64,
            },
            vel: v2(b.velocity_at_point(b.translation())),
            spin: b.angvel() as f64,
        })
    }

    /// Advance by `STEP_S`.
    pub fn step(&mut self) {
        // (The pipeline itself is only working space.)
        PhysicsPipeline::new().step(
            Vector::new(0.0, -9.81),
            &self.settings,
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
