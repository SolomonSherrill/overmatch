//! Moves limp dummies: rigid pieces on hinges, on rapier2d.
//!
//! Every piece is as solid as its cells, whatever it meets: plates, other pieces of the same body
//! or of another one, and shells and chunks that lie about or fall on it (those move by the sim's
//! own rules; here they are walls that move). One that still holds its pose is fixed.
//! The world is stepped at a fixed rate of its own (`STEP_S`), in metres. A plate is solid where
//! its cells still are, so a limb can hang through a hole. The floor and the side edges of the
//! range are walls.

use crate::crew::Place;
use crate::data::AIR;
use crate::geom::V2;
use crate::grid::{CHUNK, Grid};
use rapier2d::prelude::*;
use std::collections::BTreeMap;

/// Time of one step, s.
pub const STEP_S: f64 = 1e-3;

/// Friction of cloth on steel, and how quickly limbs stop swinging, 1/s.
const FRICTION: f32 = 0.7;
const SWING_DAMPING: f32 = 2.0;
/// What shells and chunks are in here, what they meet, and what plates and the ground are.
const THINGS: Group = Group::GROUP_2;
const LIMBS: Group = Group::GROUP_1;
const WALLS: Group = Group::GROUP_3;
/// No piece turns faster than this at its ends, m/s: more than that (some 1 MPa) tears flesh.
const TEAR_M_S: f32 = 30.0;
/// How far anything may move in one step of the solver, m, unless it would take more steps than
/// that (which is at 500 m/s).
const FARTHEST_M: f32 = 0.05;
const MOST_STEPS: f32 = 12.0;
/// Room left between two things, m, and how far ahead they see each other coming.
const SKIN_M: f32 = 0.0005;
const AHEAD_M: f32 = 0.005;
/// How quickly contacts act, 1/s.
const STIFF_HZ: f32 = 8000.0;
/// Overlapping things are pushed apart no faster than this, m/s.
const EASE_M_S: f32 = 5.0;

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

/// What moves as one: its solid cells in boxes (first corner, last corner, in its own frame, mm),
/// its mass, kg, where that is centred and how hard it is to spin, kg m^2.
#[derive(Clone, Debug, Default)]
pub struct Lump {
    pub boxes: Vec<(V2, V2)>,
    pub kg: f64,
    pub com: V2,
    pub inertia: f64,
}

impl Lump {
    /// A lattice `w` by `h` cells with its lower left corner at `lo`, given the mass of each cell
    /// there is.
    pub fn new(w: usize, h: usize, lo: V2, cell: f64, kg: impl Fn(usize) -> Option<f64>) -> Lump {
        let mut out = Lump::default();
        let center = |q: usize| lo + V2::new((q % w) as f64 + 0.5, (q / w) as f64 + 0.5) * cell;
        for (q, m) in (0..w * h).filter_map(|q| Some((q, kg(q)?))) {
            out.kg += m;
            out.com = out.com + center(q) * m;
        }
        out.kg = out.kg.max(1e-6);
        out.com = out.com * (1.0 / out.kg);
        for (q, m) in (0..w * h).filter_map(|q| Some((q, kg(q)?))) {
            let r2 = (center(q) - out.com).len2() + cell * cell / 6.0;
            out.inertia += m * r2 * 1e-6;
        }
        let at = |x: usize, y: usize| lo + V2::new(x as f64, y as f64) * cell;
        let boxes = boxes(w, h, |i, j| kg(j * w + i).is_some()).into_iter();
        let corners = |b: [u16; 4]| b.map(|v| v as usize);
        out.boxes = boxes
            .map(corners)
            .map(|b| (at(b[0], b[2]), at(b[1] + 1, b[3] + 1)))
            .collect();
        out
    }

    fn shape(&self) -> Option<ColliderBuilder> {
        compound(&self.boxes).map(|c| c.density(0.0))
    }

    /// How far from its middle it reaches, mm.
    fn reach(&self) -> f64 {
        let ends = self
            .boxes
            .iter()
            .flat_map(|b| [b.0, b.1, V2::new(b.0.x, b.1.y), V2::new(b.1.x, b.0.y)]);
        ends.map(|p| (p - self.com).len()).fold(0.0, f64::max)
    }

    fn mass(&self) -> MassProperties {
        MassProperties::new(
            metres(self.com),
            self.kg as f32,
            self.inertia.max(1e-9) as f32,
        )
    }
}

/// Something that dummies run into, but not shells and chunks.
fn wall(c: ColliderBuilder) -> ColliderBuilder {
    let groups = InteractionGroups::new(WALLS, LIMBS, InteractionTestMode::And);
    c.collision_groups(groups)
}

fn compound(boxes: &[(V2, V2)]) -> Option<ColliderBuilder> {
    let part = |&(lo, hi): &(V2, V2)| {
        let half = metres((hi - lo) * 0.5);
        let mid = Pose::from_translation(metres((lo + hi) * 0.5));
        (mid, SharedShape::cuboid(half.x, half.y))
    };
    let parts: Vec<_> = boxes.iter().map(part).collect();
    (!parts.is_empty()).then(|| ColliderBuilder::compound(parts).friction(FRICTION))
}

/// A piece of a dummy in here.
#[derive(Clone)]
struct Limb {
    body: RigidBodyHandle,
    collider: Option<ColliderHandle>,
    /// The version of its cells that was made from.
    shape: u32,
    held: bool,
    /// The piece it hangs from, and the hinge: where on that, m, and how far it turns, rad.
    hinge: Option<(usize, ImpulseJointHandle)>,
    at: Vector,
    turn: [f32; 2],
    /// How far from its middle it reaches, m.
    reach: f32,
}

/// A piece of a dummy as it should be in here.
pub struct Wanted<'a> {
    pub motion: Motion,
    pub shape: u32,
    pub lump: &'a dyn Fn() -> Lump,
    /// Stays where it is, whatever pulls at it.
    pub held: bool,
    /// The piece it hangs from, where on that, mm, and how far it turns, rad.
    pub hinge: Option<(usize, V2, [f64; 2])>,
}

/// Something pushes a piece of a dummy: at `at`, mm, with `impulse`, N s, while it moves that way
/// at `speed`, m/s.
#[derive(Clone, Copy, Debug)]
pub struct Push {
    pub piece: usize,
    pub at: V2,
    pub impulse: V2,
    pub speed: f64,
}

/// A shell or chunk in here.
#[derive(Clone)]
struct Thing {
    body: RigidBodyHandle,
    cells: usize,
    held: bool,
    /// How fast it came, m/s and rad/s.
    came: (Vector, f32),
}

/// The plates in one chunk of the grid.
#[derive(Clone, Default)]
struct Block {
    /// The chunk's version this was made from.
    version: Option<u32>,
    /// Its solid cells in boxes: first and last cell across and up, in the chunk.
    boxes: Vec<[u16; 4]>,
    collider: Option<ColliderHandle>,
}

/// The solid ones of `nx` by `ny` cells in boxes: first and last cell across and up. Every box is
/// as thick as fits there, so they overlap: what has got a little way into one is pushed back out
/// the way it came. (From a box one cell thick it would as soon be pushed out on the other side.)
fn boxes(nx: usize, ny: usize, solid: impl Fn(usize, usize) -> bool) -> Vec<[u16; 4]> {
    let there: Vec<bool> = (0..nx * ny).map(|q| solid(q % nx, q / nx)).collect();
    if !there.contains(&true) {
        return Vec::new();
    }
    let is = |x: i32, y: i32| {
        x >= 0 && y >= 0 && x < nx as i32 && y < ny as i32 && there[y as usize * nx + x as usize]
    };
    // The largest square that has each cell in one of its corners: its size, and which way it goes.
    let mut best = vec![(0i32, 1i32, 1i32); nx * ny];
    for (dx, dy) in [(1, 1), (-1, 1), (1, -1), (-1, -1)] {
        let mut size = vec![0i32; nx * ny];
        for n in 0..nx * ny {
            let x = if dx > 0 { nx - 1 - n % nx } else { n % nx } as i32;
            let y = if dy > 0 { ny - 1 - n / nx } else { n / nx } as i32;
            if !is(x, y) {
                continue;
            }
            let at = |x: i32, y: i32| {
                if is(x, y) {
                    size[y as usize * nx + x as usize]
                } else {
                    0
                }
            };
            let s = 1 + at(x + dx, y).min(at(x, y + dy)).min(at(x + dx, y + dy));
            let q = y as usize * nx + x as usize;
            size[q] = s;
            if s > best[q].0 {
                best[q] = (s, dx, dy);
            }
        }
    }
    let mut order: Vec<u32> = (0..(nx * ny) as u32)
        .filter(|&q| there[q as usize])
        .collect();
    order.sort_by_key(|&q| std::cmp::Reverse(best[q as usize].0));
    let mut covered = vec![false; nx * ny];
    let mut out = Vec::new();
    for q in order.into_iter().map(|q| q as usize) {
        if covered[q] {
            continue;
        }
        let (s, dx, dy) = best[q];
        let (x, y) = ((q % nx) as i32, (q / nx) as i32);
        let (x2, y2) = (x + dx * (s - 1), y + dy * (s - 1));
        let mut b = [x.min(x2), x.max(x2), y.min(y2), y.max(y2)];
        while (b[2]..=b[3]).all(|y| is(b[0] - 1, y)) {
            b[0] -= 1;
        }
        while (b[2]..=b[3]).all(|y| is(b[1] + 1, y)) {
            b[1] += 1;
        }
        while (b[0]..=b[1]).all(|x| is(x, b[2] - 1)) {
            b[2] -= 1;
        }
        while (b[0]..=b[1]).all(|x| is(x, b[3] + 1)) {
            b[3] += 1;
        }
        for y in b[2]..=b[3] {
            let row = y as usize * nx;
            covered[row + b[0] as usize..=row + b[1] as usize].fill(true);
        }
        out.push(b.map(|v| v as u16));
    }
    out
}

/// Is grid cell (i, j) solid? One at an edge is if half of it is, or if it is the fullest one there
/// (a thin plate has no full cells).
pub(crate) fn is_solid(g: &Grid, i: usize, j: usize) -> bool {
    let plate = |k: usize| g.mat[k] != AIR && g.owner[k] != 0;
    let k = g.idx(i, j);
    let fuller = |on: bool, n: usize| on && plate(n) && g.cover[n] > g.cover[k];
    plate(k)
        && (g.cover[k] >= 0.5
            || !(fuller(i > 0, k.wrapping_sub(1))
                || fuller(i + 1 < g.w, k + 1)
                || fuller(j > 0, k.wrapping_sub(g.stride()))
                || fuller(j + 1 < g.h, k + g.stride())))
}

/// The solid cells of chunk `c`.
fn plate_boxes(g: &Grid, c: usize) -> Vec<[u16; 4]> {
    if g.mat.is_blank(g.tile(c)) {
        return Vec::new();
    }
    let (x0, y0) = (c % g.chunks_w * CHUNK, c / g.chunks_w * CHUNK);
    let (nx, ny) = (CHUNK.min(g.w - x0), CHUNK.min(g.h - y0));
    boxes(nx, ny, |x, y| is_solid(g, x0 + x, y0 + y))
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
    /// By dummy and piece.
    dolls: Vec<Vec<Option<Limb>>>,
    /// By the body's id.
    things: BTreeMap<u32, Thing>,
}

/// What the state hash sees of it: how every piece moves and what its hinges carry.
impl std::fmt::Debug for Ragdolls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (k, doll) in self.dolls.iter().enumerate() {
            for (i, limb) in doll.iter().enumerate() {
                let Some(limb) = limb else { continue };
                let b = &self.bodies[limb.body];
                let load = limb.hinge.and_then(|(_, h)| self.hinges.get(h));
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

impl Ragdolls {
    /// The range is `width_mm` wide.
    pub fn new(width_mm: f64) -> Self {
        let mut colliders = ColliderSet::new();
        // The ground, and the edges of the range to both sides, as thick blocks: their lower left and
        // upper right corners, m. (Not half-spaces: those are near everything, always.)
        const THICK: f32 = 2.0;
        const HIGH: f32 = 1000.0;
        let wide = (width_mm * 1e-3) as f32;
        for (lo, hi) in [
            ((-THICK, -THICK), (wide + THICK, 0.0)),
            ((-THICK, 0.0), (0.0, HIGH)),
            ((wide, 0.0), (wide + THICK, HIGH)),
        ] {
            let block = ColliderBuilder::cuboid(0.5 * (hi.0 - lo.0), 0.5 * (hi.1 - lo.1));
            let mid = Vector::new(0.5 * (lo.0 + hi.0), 0.5 * (lo.1 + hi.1));
            colliders.insert(wall(block.translation(mid).friction(FRICTION)));
        }
        Ragdolls {
            settings: IntegrationParameters {
                dt: STEP_S as f32,
                normalized_max_corrective_velocity: EASE_M_S,
                normalized_allowed_linear_error: 2e-4,
                // (Much stiffer and more thorough than usual: nothing may give way to the weight of a
                // falling body, not even by a cell.)
                contact_softness: SpringCoefficients::new(STIFF_HZ, 5.0),
                static_contact_softness: SpringCoefficients::new(STIFF_HZ, 5.0),
                num_solver_iterations: 32,
                num_internal_pgs_iterations: 3,
                warmstart_joints: true,
                // (Nothing moves further in a step than it sees ahead, see `step`.)
                normalized_prediction_distance: AHEAD_M,
                max_ccd_substeps: 0,
                // (Those are for things metres wide: what is only cells wide does not stay apart.)
                contact_recycling: false,
                contact_clustering: false,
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
            things: BTreeMap::new(),
        }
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
            let new = plate_boxes(g, c);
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
            let corners = |b: &[u16; 4]| {
                let b = b.map(|v| v as usize);
                (at(b[0], b[2]), at(b[1] + 1, b[3] + 1))
            };
            let solid: Vec<_> = new.iter().map(corners).collect();
            block.collider = compound(&solid).map(|c| self.colliders.insert(wall(c)));
            block.boxes = new;
            changed.push((at(0, 0), at(CHUNK, CHUNK)));
        }
        changed
    }

    /// Bring dummy `k` in line with what is wanted: piece by piece, none where it has no cells.
    pub fn suit(&mut self, k: usize, pieces: &[Option<Wanted>]) {
        if self.dolls.len() <= k {
            self.dolls.resize_with(k + 1, Vec::new);
        }
        let mut doll = std::mem::take(&mut self.dolls[k]);
        doll.resize(pieces.len(), None);
        for (limb, want) in doll.iter_mut().zip(pieces) {
            let Some(want) = want else {
                if let Some(old) = limb.take() {
                    self.take_out(old.body);
                }
                continue;
            };
            let new = limb.is_none();
            let l = limb.get_or_insert_with(|| {
                let m = &want.motion;
                let b = RigidBodyBuilder::dynamic()
                    .translation(metres(m.place.pos))
                    .rotation(m.place.angle as f32)
                    .angular_damping(SWING_DAMPING)
                    .can_sleep(false)
                    .build();
                Limb {
                    body: self.bodies.insert(b),
                    collider: None,
                    shape: 0,
                    held: false,
                    hinge: None,
                    at: Vector::ZERO,
                    turn: [0.0; 2],
                    reach: 0.0,
                }
            });
            if new || l.shape != want.shape {
                // (Changed in place, it keeps its contacts.)
                let lump = (want.lump)();
                match (l.collider, lump.shape()) {
                    (Some(c), Some(new)) => self.colliders[c].set_shape(new.shape),
                    (_, new) => {
                        if let Some(c) = l.collider.take() {
                            self.colliders.remove(
                                c,
                                &mut self.islands,
                                &mut self.bodies,
                                &mut self.soft,
                                true,
                            );
                        }
                        l.collider = new.map(|c| {
                            let groups =
                                InteractionGroups::new(LIMBS, Group::ALL, InteractionTestMode::And);
                            let c = c.contact_skin(SKIN_M).collision_groups(groups);
                            self.colliders
                                .insert_with_parent(c, l.body, &mut self.bodies)
                        });
                    }
                }
                let b = &mut self.bodies[l.body];
                b.set_additional_mass_properties(lump.mass(), true);
                b.recompute_mass_properties_from_colliders(&self.colliders);
                l.shape = want.shape;
                l.reach = lump.reach() as f32 * 1e-3;
            }
            let b = &mut self.bodies[l.body];
            if new {
                let m = &want.motion;
                b.set_angvel(m.spin as f32, true);
                let arm = b.center_of_mass() - b.translation();
                let turn = Vector::new(-arm.y, arm.x) * m.spin as f32;
                b.set_linvel(Vector::new(m.vel.x as f32, m.vel.y as f32) + turn, true);
            }
            if l.held != want.held {
                let kind = match want.held {
                    true => RigidBodyType::Fixed,
                    false => RigidBodyType::Dynamic,
                };
                b.set_body_type(kind, true);
                l.held = want.held;
            }
        }
        for n in 0..pieces.len() {
            let want = pieces[n].as_ref().and_then(|w| w.hinge);
            let Some(had) = doll[n].as_ref().map(|l| l.hinge) else {
                continue;
            };
            if had.map(|h| h.0) == want.map(|w| w.0) {
                continue;
            }
            if let Some((_, h)) = had {
                self.hinges.remove(h, true);
            }
            let hinge = want.and_then(|(on, at, limits)| {
                let bodies = (doll[on].as_ref()?.body, doll[n].as_ref()?.body);
                let hinge = RevoluteJointBuilder::new()
                    .local_anchor1(metres(at))
                    .local_anchor2(Vector::ZERO)
                    .limits(limits.map(|a| a as f32))
                    .contacts_enabled(false)
                    .build();
                Some((on, self.hinges.insert(bodies.0, bodies.1, hinge, true)))
            });
            let l = doll[n].as_mut().expect("it is there");
            l.hinge = hinge;
            if let Some((_, at, turn)) = want {
                (l.at, l.turn) = (metres(at), turn.map(|a| a as f32));
            }
        }
        self.dolls[k] = doll;
    }

    fn take_out(&mut self, h: RigidBodyHandle) {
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

    /// Take dummy `k` out (it keeps its number).
    pub fn remove(&mut self, k: usize) {
        let doll = self.dolls.get_mut(k).map(std::mem::take);
        for limb in doll.into_iter().flatten().flatten() {
            self.take_out(limb.body);
        }
    }

    /// Take dummy `k` out, and number the later ones down.
    pub fn delete(&mut self, k: usize) {
        self.remove(k);
        if k < self.dolls.len() {
            self.dolls.remove(k);
        }
    }

    /// The shells and chunks near the dummies: id, number of cells, where each is, how fast it
    /// goes, whether it lies fast, and what it is made of. Gravity, plates and the ground move them
    /// elsewhere: in here they only push, and are pushed by, dummies (see `pushed`).
    pub fn meet(&mut self, near: Vec<(u32, usize, Motion, bool, Lump)>) {
        let gone: Vec<u32> = (self.things.iter())
            .filter(|(id, t)| {
                !near
                    .iter()
                    .any(|n| n.0 == **id && n.1 == t.cells && n.3 == t.held)
            })
            .map(|(id, _)| *id)
            .collect();
        for id in gone {
            let t = self.things.remove(&id).expect("it was found");
            self.take_out(t.body);
        }
        for (id, cells, m, held, lump) in near {
            let (bodies, colliders) = (&mut self.bodies, &mut self.colliders);
            let t = self.things.entry(id).or_insert_with(|| {
                let b = match held {
                    true => RigidBodyBuilder::fixed(),
                    false => RigidBodyBuilder::dynamic(),
                };
                let b = b.can_sleep(false).gravity_scale(0.0);
                let body = bodies.insert(b.additional_mass_properties(lump.mass()).build());
                if let Some(c) = lump.shape() {
                    let groups = InteractionGroups::new(THINGS, LIMBS, InteractionTestMode::And);
                    colliders.insert_with_parent(c.collision_groups(groups), body, bodies);
                }
                let b = &mut bodies[body];
                b.recompute_mass_properties_from_colliders(colliders);
                Thing {
                    body,
                    cells,
                    held,
                    came: (Vector::ZERO, 0.0),
                }
            });
            let b = &mut self.bodies[t.body];
            b.set_position(Pose::new(metres(m.place.pos), m.place.angle as f32), true);
            if held {
                continue;
            }
            b.set_angvel(m.spin as f32, true);
            let arm = b.center_of_mass() - b.translation();
            let turn = Vector::new(-arm.y, arm.x) * m.spin as f32;
            b.set_linvel(Vector::new(m.vel.x as f32, m.vel.y as f32) + turn, true);
            t.came = (b.linvel(), b.angvel());
        }
    }

    /// The shells and chunks that dummies have pushed in the last step: id, and by how much each is
    /// faster now, at its centre of mass, m/s, and in its spin, rad/s.
    pub fn pushed(&self) -> impl Iterator<Item = (u32, V2, f64)> + '_ {
        self.things
            .iter()
            .filter(|(_, t)| !t.held)
            .filter_map(|(id, t)| {
                let b = &self.bodies[t.body];
                let (v, spin) = (b.linvel() - t.came.0, b.angvel() - t.came.1);
                (v != Vector::ZERO || spin != 0.0).then(|| (*id, v2(v), spin as f64))
            })
    }

    fn limb(&self, k: usize, n: usize) -> Option<&Limb> {
        self.dolls.get(k)?.get(n)?.as_ref()
    }

    /// Push a piece: but that point of it no faster than what pushes it.
    pub fn push(&mut self, k: usize, p: &Push) {
        let Some(h) = self.limb(k, p.piece).map(|l| l.body) else {
            return;
        };
        let b = &mut self.bodies[h];
        let (at, mass) = (metres(p.at), b.mass_properties());
        let dir = p.impulse.norm();
        let dir = Vector::new(dir.x as f32, dir.y as f32);
        let arm = at - b.center_of_mass();
        let turn = arm.x * dir.y - arm.y * dir.x;
        let m = &mass.local_mprops;
        let inv = m.inv_mass + turn * turn * m.inv_principal_inertia;
        let room = p.speed as f32 - b.velocity_at_point(at).dot(dir);
        let j = (p.impulse.len() as f32).min(room.max(0.0) / inv.max(1e-9));
        b.apply_impulse_at_point(dir * j, at, true);
    }

    /// Kinetic energy of every piece of every dummy, J (for the energy ledger).
    pub fn kinetic_energy_j(&self) -> f64 {
        let limbs = self.dolls.iter().flatten().flatten();
        let each = limbs.map(|l| {
            let b = &self.bodies[l.body];
            let m = &b.mass_properties().local_mprops;
            let spin = if m.inv_principal_inertia > 0.0 {
                b.angvel() * b.angvel() / m.inv_principal_inertia
            } else {
                0.0
            };
            0.5 * (b.mass() * b.linvel().length_squared() + spin) as f64
        });
        each.sum()
    }

    /// Stop a dummy dead.
    pub fn halt(&mut self, k: usize) {
        for limb in self.dolls.get(k).into_iter().flatten().flatten() {
            let b = &mut self.bodies[limb.body];
            if b.is_dynamic() {
                b.set_linvel(Vector::ZERO, true);
                b.set_angvel(0.0, true);
            }
        }
    }

    /// How hard the pieces of dummy `k` that are held were pushed in the last step, N s.
    pub fn knock(&self, k: usize) -> f64 {
        let limbs = || self.dolls.get(k).into_iter().flatten().flatten();
        let own = |c: ColliderHandle| limbs().any(|l| l.collider == Some(c));
        // (What has come off it does not count: that only drops off it.)
        let held = limbs().filter(|l| l.held).filter_map(|l| l.collider);
        let pairs = held.flat_map(|c| self.narrow.contact_pairs_with(c).map(move |p| (c, p)));
        let pairs = pairs.filter(|(c, p)| {
            let other = if p.collider1 == *c {
                p.collider2
            } else {
                p.collider1
            };
            !own(other)
        });
        pairs.map(|(_, p)| p.total_impulse_magnitude() as f64).sum()
    }

    pub fn motion(&self, k: usize, n: usize) -> Option<Motion> {
        let b = &self.bodies[self.limb(k, n)?.body];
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
        let mut top = 0.0f32;
        for l in self.dolls.iter().flatten().flatten() {
            let b = &mut self.bodies[l.body];
            if b.is_dynamic() {
                let most = TEAR_M_S / l.reach.max(1e-3);
                b.set_angvel(b.angvel().clamp(-most, most), false);
                // (Its ends may be as far from its middle as a man is tall.)
                let v = b.linvel().length() + b.angvel().abs() * l.reach;
                top = top.max(v);
                let far = (v * STEP_S as f32).min(FARTHEST_M);
                b.set_soft_ccd_prediction(AHEAD_M + 1.5 * far);
            }
        }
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
            self.join();
        }
    }

    /// The solver lets hinges give a little. Nothing keeps two pieces apart there but that each stays
    /// in its place on the other, so put them back: from the one that hangs from none outward, and
    /// then all together so that their common centre is where the solver had it.
    fn join(&mut self) {
        for doll in &self.dolls {
            // The piece at the root of what each hangs on, once it is in its place, and how far each
            // was moved.
            let mut root: Vec<Option<usize>> = Vec::new();
            root.extend(doll.iter().enumerate().map(|(n, l)| {
                let l = l.as_ref()?;
                l.hinge.is_none().then_some(n)
            }));
            let mut off = vec![(Vector::ZERO, 0.0f32); doll.len()];
            let mut joined = false;
            loop {
                let next = doll.iter().enumerate().find_map(|(n, l)| {
                    let l = l.as_ref().filter(|_| root[n].is_none())?;
                    let on = l.hinge?.0;
                    Some((n, l, doll[on].as_ref()?, root[on]?))
                });
                let Some((n, l, on, r)) = next else { break };
                root[n] = Some(r);
                let on = *self.bodies[on.body].position();
                let b = &mut self.bodies[l.body];
                if !b.is_dynamic() {
                    continue;
                }
                joined = true;
                let turn = (on.rotation.inverse() * *b.rotation()).angle();
                let turn = turn.clamp(l.turn[0], l.turn[1]);
                let mut place = Pose::from_translation(on * l.at);
                place.rotation = Rotation::new(on.rotation.angle() + turn);
                let was = b.center_of_mass();
                b.set_position(place, false);
                let com = place * b.mass_properties().local_mprops.local_com;
                off[r].0 += (com - was) * b.mass();
                off[r].1 += b.mass();
            }
            if !joined {
                continue;
            }
            for (l, r) in doll.iter().zip(&root) {
                let (Some(l), Some(r)) = (l, *r) else {
                    continue;
                };
                let base = &self.bodies[doll[r].as_ref().expect("it is a root").body];
                if !base.is_dynamic() || off[r].1 == 0.0 {
                    continue;
                }
                let all = off[r].1 + base.mass();
                let by = off[r].0 * (1.0 / all);
                let b = &mut self.bodies[l.body];
                let mut place = *b.position();
                place.translation -= by;
                b.set_position(place, false);
            }
        }
    }
}
