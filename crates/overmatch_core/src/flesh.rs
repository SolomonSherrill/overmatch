//! What meets a dummy: fragments, flecks, shells and chunks.
//!
//! The cells of a dummy are as solid as those of a plate: nothing is ever where one of them is.
//! What comes in fast destroys the cells in its way, one after the other, and pays for each what it
//! costs: the pressure with which the tissue resists at that speed (its strength, and its inertia;
//! see `contact::punch`) times the volume destroyed. It flies on with what is left, or stops in
//! front of a cell it cannot pay for, which is then worse for what it did pay. So a
//! wound is as large as the energy that went into it, whatever the size of the cells.
//!
//! What is slower than `SLOWEST_M_S` destroys nothing: flecks bounce off or lie on the surface,
//! chunks and shells push and are pushed.

use crate::contact::punch;
use crate::crew::{BodyPart, PARTS, Place};
use crate::data::{AIR, MatId};
use crate::debris::Debris;
use crate::dummy::{Crew, KNOCK_NS, Part, Passage, Spot, Stance, TILE, around};
use crate::events::EventKind;
use crate::geom::V2;
use crate::params::{SLICE_MM, fragment_mm};
use crate::ragdoll::{Lump, Motion, Push, STEP_S, is_solid};
use crate::shell::Body;
use crate::sim::Sim;

/// Below this speed nothing hurts, m/s.
const SLOWEST_M_S: f64 = 15.0;
/// Less than this is no hit, J.
const LEAST_HIT_J: f64 = 1.0;
/// The channel something small tears is at least this wide, mm, so that it is as wide and as deep at
/// every cell size.
const CHANNEL_MM: f64 = 8.0;
/// A fleck slower than this stays where it has come down, m/s.
const LIES_M_S: f64 = 3.0;
/// Bounce and grip of what is too slow to hurt.
const BOUNCE: f64 = 0.1;
const GRIP: f64 = 0.5;
/// Overlapping things are eased apart no faster than this, m/s.
const EASE_M_S: f64 = 1.0;
/// How near something is left to the surface it has come to, mm.
const TOUCH_MM: f64 = 0.02;
/// Share of a cell that may be in something else: less is how closely things can be told apart.
const SHARE: f64 = 0.4;
/// More than this is crushed: less, as they get on a little until it is looked at again.
const CRUSH_SHARE: f64 = 0.3;

/// What it costs to destroy a square millimetre of some tissue, J, and how much of that is its
/// strength (the rest goes into flinging it away).
#[derive(Clone, Copy)]
struct Cost {
    joules: f64,
    strength: f64,
}

/// What does the cutting.
#[derive(Clone, Copy)]
struct Cutter {
    mat: MatId,
    mass: f64,
    /// How deep into the picture it pushes, mm, and how much stronger material is against
    /// something this small.
    depth_mm: f64,
    size: f32,
}

/// What may be in the way of a piece of a dummy: pieces, bodies, plates, the edges of the range.
struct Others<'a> {
    spots: Vec<(&'a Spot, &'a Part)>,
    bodies: Vec<(&'a Body, crate::shell::Frame)>,
    /// Boxes round all of those as the piece sees them, in its frame, with half a cell to spare.
    boxes: Vec<(V2, V2)>,
    /// The chunks that have anything in them, likewise but in the world.
    plates: Vec<(V2, V2)>,
    edge: bool,
}

impl Others<'_> {
    /// Leave out other bodies than those.
    fn only(&mut self, counts: impl Fn(&Body) -> bool) {
        let from = self.spots.len();
        let keep: Vec<bool> = self.bodies.iter().map(|(b, _)| counts(b)).collect();
        let mut n = 0;
        self.boxes.retain(|_| {
            n += 1;
            n <= from || keep[n - 1 - from]
        });
        self.bodies.retain(|(b, _)| counts(b));
    }

    fn none(&self) -> bool {
        self.spots.is_empty() && self.bodies.is_empty() && self.plates.is_empty() && !self.edge
    }
}

/// Do two boxes meet?
fn meet(a: (V2, V2), b: (V2, V2)) -> bool {
    a.0.x <= b.1.x && a.1.x >= b.0.x && a.0.y <= b.1.y && a.1.y >= b.0.y
}

/// The first cell of piece `p` on the way from `a` to `b` (in its frame): how far along, 0 to 1, and
/// which.
fn first_cell(p: &Part, a: V2, b: V2) -> Option<(f64, usize)> {
    let c = &p.cells;
    let cell = c.cell_mm;
    let (a, b) = ((a - c.lo) * (1.0 / cell), (b - c.lo) * (1.0 / cell));
    let d = b - a;
    let (mut x, mut y) = (a.x.floor() as i64, a.y.floor() as i64);
    let next = |at: f64, n: i64, d: f64| match d {
        d if d > 0.0 => ((n + 1) as f64 - at) / d,
        d if d < 0.0 => (n as f64 - at) / d,
        _ => f64::INFINITY,
    };
    let (mut tx, mut ty) = (next(a.x, x, d.x), next(a.y, y, d.y));
    let (dx, dy) = (1.0 / d.x.abs(), 1.0 / d.y.abs());
    let mut t = 0.0;
    loop {
        if x >= 0 && y >= 0 && x < c.w as i64 && y < c.h as i64 {
            let q = y as usize * c.w + x as usize;
            if p.has(q) {
                return Some((t, q));
            }
        }
        t = tx.min(ty);
        if t > 1.0 || !t.is_finite() {
            return None;
        }
        if tx < ty {
            x += if d.x > 0.0 { 1 } else { -1 };
            tx += dx;
        } else {
            y += if d.y > 0.0 { 1 } else { -1 };
            ty += dy;
        }
    }
}

/// The shells and chunks a dummy may come to lie on, or under, as `Ragdolls::meet` takes them. Not
/// those that are fast: they go through.
pub(crate) fn bodies_near(
    crew: &Crew,
    bodies: &[Body],
    cell: f64,
) -> Vec<(u32, usize, Motion, bool, Lump)> {
    const NEAR_MM: f64 = 60.0;
    let near = |b: &&Body| {
        let at = b.com_world();
        let box_ = around(at, at, b.radius() + NEAR_MM);
        b.alive
            && !b.exited
            && b.speed() < SLOWEST_M_S
            && crew
                .stances
                .iter()
                .any(|s| s.spots.iter().any(|s| s.near(box_)))
    };
    let thing = |b: &Body| {
        let fr = b.frame();
        let m = Motion {
            place: Place {
                pos: fr.pos,
                angle: fr.d.angle(),
            },
            vel: fr.point_vel(fr.pos),
            spin: fr.omega,
        };
        let alive = || b.cells.iter().filter(|c| c.alive && c.cover >= 0.5);
        let low = |f: fn(&crate::shell::ShellCell) -> i32| alive().map(f).min().unwrap_or(0);
        let high = |f: fn(&crate::shell::ShellCell) -> i32| alive().map(f).max().unwrap_or(0);
        let (a0, b0) = (low(|c| c.ka), low(|c| c.kb));
        let (w, h) = (
            (high(|c| c.ka) - a0 + 1) as usize,
            (high(|c| c.kb) - b0 + 1) as usize,
        );
        let mut kg = vec![0.0; w * h];
        let mut lo = V2::ZERO;
        for c in alive() {
            let (i, j) = ((c.ka - a0) as usize, (c.kb - b0) as usize);
            kg[j * w + i] = c.mass;
            lo = V2::new(c.a - (i as f64 + 0.5) * cell, c.b - (j as f64 + 0.5) * cell);
        }
        let lump = Lump::new(w, h, lo, cell, |q| Some(kg[q]).filter(|m| *m > 0.0));
        (b.id, alive().count(), m, b.asleep, lump)
    };
    bodies.iter().filter(near).map(thing).collect()
}

impl Sim {
    /// What tissue of this kind costs something that comes at `v`.
    fn cost(&self, (mat, tough): (MatId, f32), by: &Cutter, v: f64) -> Cost {
        let mut tissue = self.props[mat as usize];
        tissue.resist_pa *= by.size * tough;
        let own = &self.props[by.mat as usize];
        let p = punch(
            self.params.dyn_coeff,
            own,
            &tissue,
            by.mass as f32,
            v as f32,
            1.0,
            1.0,
        );
        Cost {
            joules: p.press as f64 * by.depth_mm * 1e-9 / p.eff.max(1e-3) as f64,
            strength: (tissue.resist_pa / p.press).min(1.0) as f64,
        }
    }

    /// What does it moves at `speed` that way.
    fn push_dummy(&mut self, k: usize, piece: usize, at: V2, impulse: V2, speed: f64) {
        let push = Push {
            piece,
            at,
            impulse,
            speed,
        };
        self.crew.pushes.push((k, push));
    }

    /// Something with energy `ke` goes for `cells` of piece `n` of dummy `k`, all at once. Returns
    /// what it cost it, J, and how much of that was strength; less than all of them go if it cannot
    /// pay.
    fn destroy(
        &mut self,
        (k, n): (usize, usize),
        cells: &[usize],
        by: &Cutter,
        (v, ke): (f64, f64),
    ) -> (f64, f64, bool) {
        let p = &self.crew.dummies[k].parts[n];
        let (c, area) = (&p.cells, p.cells.cell_mm2());
        let mut known: Vec<(MatId, f32, Cost)> = Vec::new();
        let mut price = |mat: MatId, tough: f32| {
            let had = known.iter().find(|w| (w.0, w.1) == (mat, tough));
            had.map(|w| w.2).unwrap_or_else(|| {
                let cost = self.cost((mat, tough), by, v);
                known.push((mat, tough, cost));
                cost
            })
        };
        // Skin is on the outside, so it goes first: in a coarse cell too, of which it is only a part.
        let mut ways: Vec<(f64, Cost, f64, Cost)> = Vec::with_capacity(cells.len());
        let (mut all, mut strength) = (0.0, 0.0);
        for &q in cells {
            let left = p.left.get(q) as f64;
            let skin = (left + c.skin[q] as f64 - 1.0).max(0.0);
            let of_skin = price(c.skin_mat, 1.0);
            let inner = price(c.mat[q], c.tough[q]);
            for (share, cost) in [(skin, of_skin), (left - skin, inner)] {
                all += cost.joules * area * share;
                strength += cost.joules * area * share * cost.strength;
            }
            ways.push((skin, of_skin, left - skin, inner));
        }
        if all <= 0.0 {
            return (0.0, 0.0, true);
        }
        let paid = (ke / all).min(1.0);
        let p = &mut self.crew.dummies[k].parts[n];
        for (&q, (skin, of_skin, rest, inner)) in cells.iter().zip(ways) {
            if paid >= 1.0 {
                p.take(q, 1.0);
                continue;
            }
            // (Every cell gets the same share of what there is to spend.)
            let mut joules = paid * area * (skin * of_skin.joules + rest * inner.joules);
            let mut share = 0.0;
            for (most, each) in [(skin, of_skin.joules * area), (rest, inner.joules * area)] {
                let part = (joules / each).min(most);
                (share, joules) = (share + part, joules - part * each);
            }
            p.take(q, share as f32);
        }
        self.hurt(k, n);
        (all * paid, strength / all, paid >= 1.0)
    }

    /// Something has left a part (or got stuck in it): that was one hit.
    fn end_hit(&mut self, p: &mut Passage, at: V2, dir: V2) {
        let (part, joules) = (p.part, p.joules);
        p.part = 0;
        p.joules = 0.0;
        if part == 0 || joules < LEAST_HIT_J {
            return;
        }
        let (dummy, part) = (p.dummy, BodyPart::ALL[part as usize - 1]);
        let Some(state) = self.crew.dummies.get(dummy as usize - 1).map(|d| d.state) else {
            return;
        };
        let first = !std::mem::replace(&mut p.counted, true);
        let r = self.report.crew_result(dummy);
        r.hits += first as u32;
        r.state = state;
        let speed = p.speed;
        self.emit(
            at,
            EventKind::CrewHit {
                dummy,
                part,
                speed,
                energy_j: joules,
                dir,
            },
        );
    }

    /// Something that came in at `speed` has left `joules` in a part of dummy `k`.
    fn pass(
        &mut self,
        p: &mut Passage,
        (k, of): (usize, usize),
        (joules, speed): (f64, f64),
        (at, dir): (V2, V2),
    ) {
        let (dummy, part) = (k as u16 + 1, of as u8 + 1);
        if p.dummy != dummy {
            self.end_hit(p, at, dir);
            *p = Passage {
                dummy,
                ..Default::default()
            };
        }
        if p.part != part {
            self.end_hit(p, at, dir);
            (p.part, p.speed) = (part, speed);
        }
        p.joules += joules;
        self.report.crew_result(dummy).energy_j += joules;
    }

    /// A particle on its way from `from` to where it is now: it tears through what it can, and stops
    /// or bounces off where it cannot.
    pub(crate) fn fragment_meets_crew(&mut self, d: &mut Debris, from: V2) {
        let mut at = from;
        let to = V2::new(d.x as f64, d.y as f64);
        let stances = self.crew.stances.clone();
        let mut met = false;
        loop {
            let dir = (to - at).norm();
            let path = around(at, to, 0.0);
            let mut first: Option<(f64, usize, &Spot, usize)> = None;
            for (k, st) in stances.iter().enumerate().filter(|s| s.1.near(path)) {
                for s in st.spots.iter().filter(|s| s.near(path)) {
                    let p = &self.crew.dummies[k].parts[s.n];
                    if let Some((t, q)) = first_cell(p, s.local(at), s.local(to))
                        && first.is_none_or(|f| t < f.0)
                    {
                        first = Some((t, k, s, q));
                    }
                }
            }
            let Some((t, k, s, q)) = first else {
                // (Free again: what it has gone through is one hit.)
                if !met && d.passage.inside() {
                    let mut p = d.passage;
                    self.end_hit(&mut p, from, dir);
                    d.passage = p;
                }
                return;
            };
            at = at + (to - at) * t;
            let p = &self.crew.dummies[k].parts[s.n];
            let own = p.point_vel(at);
            let rel = V2::new(d.vx as f64, d.vy as f64) - own;
            let speed = rel.len();
            let rests = at - dir * TOUCH_MM;
            if speed < SLOWEST_M_S {
                (d.x, d.y) = (rests.x as f32, rests.y as f32);
                let mut n = s.turn(p.normal(q));
                if rel.dot(n) >= 0.0 {
                    n = -dir;
                }
                let into = rel.dot(n);
                let along = rel - n * into;
                let v = along * GRIP - n * (into * BOUNCE);
                d.resting = v.len() < LIES_M_S;
                let v = if d.resting { V2::ZERO } else { v + own };
                (d.vx, d.vy) = (v.x as f32, v.y as f32);
                let mut p = d.passage;
                self.end_hit(&mut p, at, dir);
                d.passage = p;
                return;
            }
            // Everything across the channel, as far as the cell it has come to reaches.
            let width = fragment_mm(d.mass as f64, self.props[d.mat as usize].rho as f64);
            let half = 0.5 * width.max(CHANNEL_MM);
            let c = &p.cells;
            let (here, way) = (s.local(at), V2::new(dir.dot(s.x), dir.dot(s.x.perp())));
            let far = (c.center(q) - here).dot(way) + 0.5 * c.cell_mm;
            let reach = (half / c.cell_mm).ceil() as i64 + 1;
            let mut cells = vec![q];
            for j in -reach..=reach {
                for i in -reach..=reach {
                    let (x, y) = ((q % c.w) as i64 + i, (q / c.w) as i64 + j);
                    if x < 0 || y < 0 || x >= c.w as i64 || y >= c.h as i64 {
                        continue;
                    }
                    let o = y as usize * c.w + x as usize;
                    let off = c.center(o) - here;
                    let (ahead, aside) = (off.dot(way), off.dot(way.perp()).abs());
                    let in_way = aside < half && ahead > -c.cell_mm && ahead <= far;
                    if o != q && in_way && p.has(o) {
                        cells.push(o);
                    }
                }
            }
            let of = p.of;
            let by = Cutter {
                mat: d.mat,
                mass: d.mass as f64,
                depth_mm: SLICE_MM,
                size: 1.0,
            };
            let ke = 0.5 * by.mass * speed * speed;
            let (paid, strength, through) = self.destroy((k, s.n), &cells, &by, (speed, ke));
            met = true;
            let mut pass = d.passage;
            self.pass(&mut pass, (k, of), (paid, speed), (at, dir));
            // It is pushed by what its strength took. (The rest of the push went into the tissue that
            // was flung out of the way.)
            let slower = (1.0 - paid / ke).max(0.0).sqrt();
            let push = by.mass * speed * (1.0 - slower) * strength;
            self.push_dummy(k, s.n, at, rel.norm() * push, (own + rel).dot(rel.norm()));
            if !through || slower * speed < 1.0 {
                self.end_hit(&mut pass, at, dir);
                d.passage = pass;
                // (It drops from there.)
                (d.x, d.y) = (rests.x as f32, rests.y as f32);
                (d.vx, d.vy) = (own.x as f32, own.y as f32);
                return;
            }
            d.passage = pass;
            let v = own + rel * slower;
            (d.vx, d.vy) = (v.x as f32, v.y as f32);
        }
    }

    /// Does anything of a dummy hold up a particle that lies here?
    pub(crate) fn lies_on_crew(&self, d: &Debris) -> bool {
        let p = V2::new(d.x as f64, d.y as f64);
        let cell = self.cell_mm;
        let sides = [(0.0, -1.0), (1.0, 0.0), (-1.0, 0.0), (0.0, 1.0)];
        let near = self.crew.stances.iter().any(|s| s.near(around(p, p, cell)));
        near && sides
            .iter()
            .any(|&(x, y)| self.crew.at(p + V2::new(x, y) * (0.5 * cell)).is_some())
    }

    /// Is there anything of a dummy in grid cell (i, j)?
    pub(crate) fn crew_in_cell(&self, i: usize, j: usize) -> bool {
        let c = self.grid.center_mm(i, j);
        let half = 0.5 * self.cell_mm;
        if !self.crew.stances.iter().any(|s| s.near(around(c, c, half))) {
            return false;
        }
        (0..25).any(|n| {
            let at = |n: i32| (n as f64 * 0.5 - 1.0) * 0.98 * half;
            self.crew.at(c + V2::new(at(n % 5), at(n / 5))).is_some()
        })
    }

    /// A particle where a dummy is goes to the nearest free place, along with the surface that
    /// pushes it. Returns false if there is none.
    pub(crate) fn step_out_of_crew(&self, d: &mut Debris) -> bool {
        /// How far it looks, in cells.
        const FAR: i64 = 8;
        let w = V2::new(d.x as f64, d.y as f64);
        let Some((k, n, q)) = self.crew.at(w) else {
            return true;
        };
        let stances = &self.crew.stances;
        let s = stances[k]
            .spots
            .iter()
            .find(|s| s.n == n)
            .expect("it is there");
        let p = &self.crew.dummies[k].parts[n];
        let c = p.cells.center(q);
        let mut best: Option<(f64, V2)> = None;
        for j in -FAR..=FAR {
            for i in -FAR..=FAR {
                let off = V2::new(i as f64, j as f64) * self.cell_mm;
                // (Where it will be, as a particle keeps it: a spot on the very edge of another
                // piece's cell can fall inside it once rounded.)
                let to = s.world(c + off);
                let to = V2::new(to.x as f32 as f64, to.y as f32 as f64);
                if best.is_some_and(|b| off.len2() >= b.0) || p.cell_at(c + off).is_some() {
                    continue;
                }
                let air = |(i, j)| self.grid.mat[self.grid.idx(i, j)] == AIR;
                let open = self.grid.cell_at(to.x, to.y).is_some_and(air);
                if open && self.crew.at(to).is_none() {
                    best = Some((off.len2(), to));
                }
            }
        }
        let Some((_, to)) = best else { return false };
        let v = p.point_vel(w);
        (d.x, d.y) = (to.x as f32, to.y as f32);
        (d.vx, d.vy) = (v.x as f32, v.y as f32);
        d.source_speed = d.source_speed.max(v.len() as f32);
        d.resting = false;
        true
    }

    /// Dummies have moved: nothing may be where they are now.
    pub(crate) fn make_room_for_crew(&mut self) {
        for di in 0..self.debris.len() {
            let d = &self.debris[di];
            let p = V2::new(d.x as f64, d.y as f64);
            if d.alive && self.crew.stances.iter().any(|s| s.near((p, p))) {
                let mut d = d.clone();
                d.alive = self.step_out_of_crew(&mut d);
                self.debris[di] = d;
            }
        }
        // What a moving dummy pushes against lies no longer still.
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            if b.alive && b.asleep && !b.exited && self.moving_crew_touches(si) {
                self.wake_body(si);
            }
        }
    }

    /// Cells of a dummy that have got into something all the same are crushed. (Looking for that
    /// takes long: only pieces are looked at that have moved by `least`, mm, since they last were.)
    /// With `ahead`, where they will be at the end of the ragdolls' step.
    pub(crate) fn crush_all(&mut self, least: f64, ahead: bool) {
        for k in 0..self.crew.dummies.len() {
            let d = &self.crew.dummies[k];
            if d.parts.iter().any(|p| p.strayed_mm >= least) {
                if ahead {
                    self.crew.look_ahead(STEP_S);
                }
                while self.crush(k, least, ahead) {
                    if ahead {
                        self.crew.look_ahead(STEP_S);
                    }
                }
                let strayed = self.crew.dummies[k].parts.iter_mut();
                strayed
                    .filter(|p| p.strayed_mm >= least)
                    .for_each(|p| p.strayed_mm = 0.0);
            }
        }
    }

    /// Make sure everyone has room where they have been put: whoever is in a plate, a body or somebody
    /// else is moved to the nearest place that is free, sideways or up. (Done at the next step, or
    /// once all that is to be put on the range is there.)
    pub fn seat_crew(&mut self) {
        if !std::mem::take(&mut self.crew.unseated) {
            return;
        }
        for b in &mut self.bodies {
            b.fresh_shape();
        }
        let cell = self.cell_mm;
        for k in 0..self.crew.dummies.len() {
            if self.has_room(k, V2::ZERO) {
                continue;
            }
            // (Finely at first, then in longer strides, as far as the range goes.)
            let mut far = 0.0;
            let free = std::iter::from_fn(|| {
                far += if far < 400.0 { cell } else { 5.0 * cell };
                (far < self.grid.w as f64 * cell).then_some(far)
            })
            .flat_map(|far| [(far, 0.0), (-far, 0.0), (0.0, far)])
            .map(|(x, y)| V2::new(x, y))
            .find(|&by| self.has_room(k, by));
            if let Some(by) = free {
                self.crew.shift(k, by);
            }
        }
        self.crew.unseated = false;
    }

    /// Would dummy `k` have room if it were moved by so much?
    fn has_room(&self, k: usize, by: V2) -> bool {
        let d = &self.crew.dummies[k];
        let on = d.connected();
        let stances = self.crew.stances.clone();
        stances[k].spots.iter().filter(|s| on[s.n]).all(|s| {
            let s = Spot {
                pos: s.pos + by,
                lo: s.lo + by,
                hi: s.hi + by,
                ..s.clone()
            };
            let p = &d.parts[s.n];
            let others = self.others(k, &s, &|n| !on[n]);
            let free = |&q: &u32| self.shared((&s, p), q as usize, &others) <= SHARE;
            p.rim.iter().all(free)
        })
    }

    /// Returns false if there was nothing to crush.
    fn crush(&mut self, k: usize, least: f64, ahead: bool) -> bool {
        // (Where they will be, of the bodies only what lies still surely is too.)
        let counts = |b: &Body| b.asleep || !ahead;
        for b in &mut self.bodies {
            b.fresh_shape();
        }
        let mut gone: Vec<(usize, usize)> = Vec::new();
        for s in &self.crew.stances[k].spots {
            let p = &self.crew.dummies[k].parts[s.n];
            if p.strayed_mm < least {
                continue;
            }
            let mut others = self.others(k, s, &|_| true);
            others.only(counts);
            if others.none() {
                continue;
            }
            // (Most of it is nowhere near anything.)
            let mut near: Vec<Option<bool>> = vec![None; p.tiles()];
            let mut near = |q: usize| {
                let (tile, mid) = p.tile(q);
                *near[tile].get_or_insert_with(|| self.near_others(s, mid, &others))
            };
            for &q in p.rim.iter().filter(|&&q| near(q as usize)) {
                if self.shared((s, p), q as usize, &others) > CRUSH_SHARE {
                    gone.push((s.n, q as usize));
                }
            }
        }
        if gone.is_empty() {
            return false;
        }
        let d = &mut self.crew.dummies[k];
        for &(n, q) in &gone {
            let share = d.parts[n].take(q, 1.0);
            d.crushed_mm2 += share as f64 * self.cell_mm * self.cell_mm;
        }
        for (n, _) in gone {
            self.hurt(k, n);
        }
        self.after_hits();
        true
    }

    /// What else there is where a piece of dummy `k` is. Of its own pieces those count that are
    /// `own`.
    fn others(&self, k: usize, s: &Spot, own: &dyn Fn(usize) -> bool) -> Others<'_> {
        let cell = self.cell_mm;
        let box_ = (s.lo - V2::new(cell, cell), s.hi + V2::new(cell, cell));
        let spots = self.crew.stances.iter().enumerate();
        let spots = spots.filter(|(_, st)| st.near(box_)).flat_map(|(o, st)| {
            let parts = &self.crew.dummies[o].parts;
            let others = st.spots.iter().filter(move |t| {
                let other = if o == k { own(t.n) && t.n != s.n } else { true };
                other && t.near(box_)
            });
            others.map(move |t| (t, &parts[t.n]))
        });
        let near = |b: &&Body| {
            let (at, r) = (b.com_world(), b.radius());
            b.alive && !b.exited && s.near(around(at, at, r + cell))
        };
        let g = &self.grid;
        let chunk = |x: f64, n: usize| {
            let c = (x / (cell * crate::grid::CHUNK as f64)).floor();
            (c.max(0.0) as usize).min(n - 1)
        };
        let across = chunk(box_.0.x, g.chunks_w)..=chunk(box_.1.x, g.chunks_w);
        let up = chunk(box_.0.y, g.chunks_h)..=chunk(box_.1.y, g.chunks_h);
        let width = g.w as f64 * cell;
        let mut spots: Vec<(&Spot, &Part)> = spots.collect();
        let seen = |(t, p): &(&Spot, &Part)| {
            let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
            for p in p.hull.iter().map(|&p| s.local(t.world(p))) {
                (lo.x, lo.y) = (lo.x.min(p.x), lo.y.min(p.y));
                (hi.x, hi.y) = (hi.x.max(p.x), hi.y.max(p.y));
            }
            let more = V2::new(0.5 * cell, 0.5 * cell);
            (lo - more, hi + more)
        };
        let mut boxes: Vec<(V2, V2)> = spots.iter().map(seen).collect();
        // (Two that lie at a slant may be well apart though the boxes round them are not.)
        let own = self.crew.dummies[k].parts[s.n].span;
        let mut keep = boxes
            .iter()
            .map(|b| own.is_some_and(|o| meet(*b, o)))
            .collect::<Vec<_>>()
            .into_iter();
        spots.retain(|_| keep.next() == Some(true));
        boxes.retain(|b| own.is_some_and(|o| meet(*b, o)));
        let bodies: Vec<_> = self
            .bodies
            .iter()
            .filter(near)
            .map(|b| (b, b.frame()))
            .collect();
        boxes.extend(bodies.iter().map(|(b, _)| {
            let at = s.local(b.com_world());
            around(at, at, b.radius() + 0.5 * cell)
        }));
        Others {
            spots,
            bodies,
            boxes,
            plates: up
                .flat_map(|j| across.clone().map(move |i| j * g.chunks_w + i))
                .filter(|&c| !g.mat.is_blank(g.tile(c)))
                .map(|c| {
                    let wide = crate::grid::CHUNK as f64 * cell;
                    let (i, j) = ((c % g.chunks_w) as f64, (c / g.chunks_w) as f64);
                    let lo = V2::new(i * wide, j * wide);
                    let more = V2::new(0.5 * cell, 0.5 * cell);
                    (lo - more, lo + V2::new(wide, wide) + more)
                })
                .collect(),
            edge: box_.0.y < 0.0 || box_.0.x < 0.0 || box_.1.x > width,
        }
    }

    /// May any of that be in the tile of a piece with its middle at `c`?
    fn near_others(&self, s: &Spot, c: V2, by: &Others) -> bool {
        // (Half of it, at a slant, is 5.7 cells: less than a tile.)
        let r = 0.75 * TILE as f64 * self.cell_mm;
        let (at, mid) = (around(c, c, r), s.world(c));
        let round = around(mid, mid, r);
        let width = self.grid.w as f64 * self.cell_mm;
        let edge = || round.0.y < 0.0 || round.0.x < 0.0 || round.1.x > width;
        let pieces = by.spots.len();
        let piece = || {
            let mut each = by.spots.iter().zip(&by.boxes);
            each.any(|((t, p), b)| meet(at, *b) && p.near_tile(t.local(mid)))
        };
        by.edge && edge()
            || by.plates.iter().any(|b| meet(round, *b))
            || by.boxes[pieces..].iter().any(|b| meet(at, *b))
            || piece()
    }

    /// Share of cell `q` of a piece that is taken up by any of that.
    fn shared(&self, (s, p): (&Spot, &Part), q: usize, by: &Others) -> f64 {
        const LOOKS: usize = 5;
        if by.none() {
            return 0.0;
        }
        let (c, cell) = (p.cells.center(q), self.cell_mm);
        let width = self.grid.w as f64 * cell;
        // (Most are nowhere near anything.)
        let boxes = |from: usize| by.boxes.iter().enumerate().skip(from);
        let met = |b: &(V2, V2)| meet((c, c), *b);
        let pieces = by.spots.len();
        let body = boxes(pieces).any(|(_, b)| met(b));
        let piece = boxes(0).take(pieces).any(|(n, b)| {
            let (t, p) = by.spots[n];
            met(b) && p.near_cell(t.local(s.world(c)))
        });
        let (mut plate, mut edge) = (false, false);
        if by.edge || !by.plates.is_empty() {
            let mid = s.world(c);
            edge = by.edge && (mid.y < cell || mid.x < cell || mid.x > width - cell);
            plate = by.plates.iter().any(|b| meet((mid, mid), *b)) && {
                let g = &self.grid;
                let (i, j) = (mid.x / cell - 0.5, mid.y / cell - 0.5);
                let (i, j) = (i.floor().max(0.0) as usize, j.floor().max(0.0) as usize);
                (j..(j + 2).min(g.h))
                    .any(|j| (i..(i + 2).min(g.w)).any(|i| g.mat[g.idx(i, j)] != AIR))
            };
        }
        if !(body || piece || plate || edge) {
            return 0.0;
        }
        let taken = |w: V2| {
            (edge && (w.y < 0.0 || w.x < 0.0 || w.x > width))
                || (plate
                    && (self.grid.cell_at(w.x, w.y))
                        .is_some_and(|(i, j)| is_solid(&self.grid, i, j)))
                || (body && by.bodies.iter().any(|(b, fr)| b.covers(fr, w)))
                || (piece
                    && (by.spots.iter())
                        .any(|(t, p)| t.near((w, w)) && p.cell_at(t.local(w)).is_some()))
        };
        let point = |n: usize| {
            let at = |n: usize| ((n as f64 + 0.5) / LOOKS as f64 - 0.5) * cell;
            s.world(c + V2::new(at(n % LOOKS), at(n / LOOKS)))
        };
        // (What has none of these has less than CRUSH_SHARE, however it is turned.)
        let off = 0.3 * cell;
        let ends = [(off, 0.0), (-off, 0.0), (0.0, off), (0.0, -off)];
        if !ends.iter().any(|&(x, y)| taken(s.world(c + V2::new(x, y)))) {
            return 0.0;
        }
        let n = (0..LOOKS * LOOKS).filter(|&n| taken(point(n))).count();
        n as f64 / (LOOKS * LOOKS) as f64
    }

    /// Points of body `si`'s outline, and the cell each belongs to.
    fn outline(b: &Body, cell: f64) -> impl Iterator<Item = V2> + '_ {
        let fr = b.frame();
        let half = 0.45 * cell;
        b.shape.rim.iter().flat_map(move |&ci| {
            let w = fr.world(&b.cells[ci as usize]);
            let (a, c) = (fr.d * half, fr.p * half);
            [w, w + a + c, w + a - c, w - a + c, w - a - c]
        })
    }

    /// Does body `si` touch a dummy (within a cell)?
    pub(crate) fn touches_crew(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        let (at, cell) = (b.com_world(), self.cell_mm);
        let near = around(at, at, b.radius() + 2.0 * cell);
        if !self.crew.stances.iter().any(|s| s.near(near)) {
            return false;
        }
        Self::outline(b, 2.5 * cell).any(|w| self.crew.at(w).is_some())
    }

    fn moving_crew_touches(&self, si: usize) -> bool {
        let any = self
            .crew
            .dummies
            .iter()
            .zip(self.crew.stances.iter())
            .any(|(d, st)| {
                let b = &self.bodies[si];
                let at = b.com_world();
                d.moving() && st.near(around(at, at, b.radius() + 2.0 * self.cell_mm))
            });
        any && Self::outline(&self.bodies[si], 2.5 * self.cell_mm).any(|w| {
            let hit = self.crew.at(w);
            hit.is_some_and(|(k, n, _)| {
                let d = &self.crew.dummies[k];
                d.moving() && d.parts[n].point_vel(w).len() > 0.05
            })
        })
    }

    /// Shells and chunks that have just moved: they tear through the dummies in their way, or push
    /// them if they are slow. (They are not worn by it: no tissue is as strong as what they are made
    /// of.)
    pub(crate) fn bodies_meet_crew(&mut self, dt: f64) {
        if self.crew.dummies.is_empty() {
            return;
        }
        let stances = self.crew.stances.clone();
        for si in 0..self.bodies.len() {
            let b = &self.bodies[si];
            if !b.alive || b.exited || b.asleep {
                continue;
            }
            let at = b.com_world();
            let near = around(at, at, b.radius() + self.cell_mm);
            let mut met = false;
            let was = self.marks.begin(self.marks.body(b.id));
            for (k, st) in stances.iter().enumerate().filter(|s| s.1.near(near)) {
                met |= self.body_meets_dummy(si, k, st, dt);
            }
            self.marks.end(was, false);
            if met {
                self.arm_fuze(si);
            }
            let b = &mut self.bodies[si];
            if !met && b.passage.inside() {
                let (mut p, dir) = (b.passage, b.vel.norm());
                self.end_hit(&mut p, at, dir);
                self.bodies[si].passage = p;
            }
        }
        self.after_hits();
    }

    fn body_meets_dummy(&mut self, si: usize, k: usize, st: &Stance, dt: f64) -> bool {
        self.bodies[si].fresh_shape();
        let mut met = false;
        for s in &st.spots {
            let b = &self.bodies[si];
            let (fr, at) = (b.frame(), b.com_world());
            if !s.near(around(at, at, b.radius() + self.cell_mm)) {
                continue;
            }
            let p = &self.crew.dummies[k].parts[s.n];
            let hits = Self::outline(b, self.cell_mm).filter_map(|w| p.cell_at(s.local(w)));
            let mut cells: Vec<usize> = hits.collect();
            cells.sort_unstable();
            cells.dedup();
            if cells.is_empty() {
                continue;
            }
            met = true;
            let mid = cells
                .iter()
                .fold(V2::ZERO, |sum, &q| sum + p.cells.center(q));
            let mid = s.world(mid * (1.0 / cells.len() as f64));
            let own = p.point_vel(mid);
            let rel = fr.point_vel(mid) - own;
            let (speed, dir) = (rel.len(), rel.norm());
            if speed < SLOWEST_M_S {
                let n = cells.iter().fold(V2::ZERO, |sum, &q| sum + p.normal(q));
                let n = s.turn(n.norm());
                self.body_pushes_dummy(si, (k, s.n), (mid, n), rel, dt);
                continue;
            }
            // A slanting front parts what it meets at less than its own speed.
            let n = b.outline_normal(&fr, mid);
            let face = if n == V2::ZERO {
                1.0
            } else {
                n.dot(dir).abs().max(0.2)
            };
            let caliber = 2.0 * b.penetrator_radius();
            let size = self.params.size_ref_mm as f64 / caliber.max(1.0);
            let by = Cutter {
                mat: b.extent.pen_mat.unwrap_or(b.extent.mat),
                mass: 1.0 / b.inv_mass_at(mid, dir),
                depth_mm: b.depth_mm(),
                size: size.powf(self.params.size_exponent as f64) as f32,
            };
            let of = p.of;
            let ke = 0.5 * by.mass * speed * speed;
            let (paid, strength, _) = self.destroy((k, s.n), &cells, &by, (speed * face, ke));
            let mut pass = self.bodies[si].passage;
            self.pass(&mut pass, (k, of), (paid, speed), (mid, dir));
            self.bodies[si].passage = pass;
            let push = by.mass * speed * (1.0 - (1.0 - paid / ke).max(0.0).sqrt());
            self.bodies[si].apply_impulse(mid, dir * -push);
            self.push_dummy(k, s.n, mid, dir * (push * strength), (own + rel).dot(dir));
        }
        met
    }

    /// A body too slow to hurt leans on a piece at `mid`, whose surface faces `n` there.
    fn body_pushes_dummy(
        &mut self,
        si: usize,
        (k, piece): (usize, usize),
        (mid, n): (V2, V2),
        rel: V2,
        dt: f64,
    ) {
        let b = &self.bodies[si];
        let n = if n == V2::ZERO {
            (b.com_world() - mid).norm()
        } else {
            n
        };
        let into = -rel.dot(n);
        let inv = b.inv_mass_at(mid, n);
        if into > 0.0 {
            let d = &self.crew.dummies[k];
            // One that holds its pose stands like a wall, unless it is pushed over.
            let give = 1.0 / d.parts[piece].kg();
            let holds = !d.limp && into / (inv + give) < KNOCK_NS;
            let give = if holds || d.still && into < 0.3 {
                0.0
            } else {
                give
            };
            let bounce = if into > 1.0 { BOUNCE } else { 0.0 };
            let j = (1.0 + bounce) * into / (inv + give);
            let slide = rel + n * into;
            let grip = (GRIP * j).min(slide.len() / (inv + give));
            let j = n * j - slide.norm() * grip;
            self.bodies[si].apply_impulse(mid, j);
            if give > 0.0 {
                self.let_go(k);
                self.push_dummy(k, piece, mid, -j, f64::MAX);
            }
        }
        let b = &mut self.bodies[si];
        b.pos = b.pos + n * (EASE_M_S * dt * 1e3).min(0.25 * self.cell_mm);
        b.touching = true;
    }

    /// Largest step in which no shell or chunk gets deep into a dummy, s.
    pub(crate) fn body_crew_dt(&self) -> f64 {
        let cell = self.cell_mm;
        let mut dt = f64::MAX;
        for b in self
            .bodies
            .iter()
            .filter(|b| b.alive && !b.exited && !b.asleep)
        {
            let (at, r) = (b.com_world(), b.radius());
            for st in self.crew.stances.iter() {
                let out = |x: f64, lo: f64, hi: f64| (lo - x).max(x - hi).max(0.0);
                let off = V2::new(out(at.x, st.lo.x, st.hi.x), out(at.y, st.lo.y, st.hi.y));
                let gap = off.len() - r - cell;
                let v = (b.vel.len() + b.omega.abs() * r * 1e-3).max(1.0);
                dt = dt.min((0.5 * gap).max(0.3 * cell) * 1e-3 / v);
            }
        }
        dt
    }
}

/// Every cell of a dummy that shares more of its space than that with something else: who, where
/// and how much (for tests and tools).
pub fn crew_overlaps(sim: &mut Sim) -> Vec<(usize, V2, f64)> {
    for b in &mut sim.bodies {
        b.fresh_shape();
    }
    let mut out = Vec::new();
    for (k, st) in sim.crew.stances.iter().enumerate() {
        for s in &st.spots {
            let p = &sim.crew.dummies[k].parts[s.n];
            let others = sim.others(k, s, &|_| true);
            for &q in &p.rim {
                let share = sim.shared((s, p), q as usize, &others);
                if share > SHARE {
                    out.push((k, s.world(p.cells.center(q as usize)), share));
                }
            }
        }
    }
    out
}

/// How many particles are where a dummy is (for tests and tools).
pub fn particles_in_crew(sim: &Sim) -> usize {
    let there = |d: &&Debris| d.alive && sim.crew.at(V2::new(d.x as f64, d.y as f64)).is_some();
    sim.debris.iter().filter(there).count()
}

const _: () = assert!(PARTS <= u8::MAX as usize);
