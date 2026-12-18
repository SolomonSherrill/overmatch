//! Where a shot fired now first meets something, for the aim marker: the game only draws it.
//!
//! The shell is laid out as `Sim::fire` lays it out (its own cells) and moved as free flight moves
//! it (gravity, no spin), in steps of a quarter cell, over the cells as they are now; it meets
//! something where a cell's leading face first lies in a cell that is not air, as contact finds it
//! in the sim, or in a loose body (a chunk, a shell lying about) or a dummy. Where nothing can be
//! within reach (empty chunks, no body near), it goes on in long steps.

use crate::crew::{PartCells, PartDef, Place};
use crate::data::{AIR, GameData, MatId, ShellDef};
use crate::dummy::Crew;
use crate::geom::V2;
use crate::grid::{CHUNK, Grid};
use crate::gun::Gun;
use crate::recording::Scene;
use crate::shell::Body;
use crate::sim::Sim;
use crate::tank::owner;

/// What a shot fired now meets first.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Met {
    /// A cell of tank `tank`, of this material.
    Tank { tank: usize, material: MatId },
    /// A cell of plate `plate` (the test range).
    Plate { plate: usize, material: MatId },
    /// A crew dummy.
    Dummy { dummy: usize },
    /// A cell of neither: a piece of terrain (a berm, rock, sandbags; `piece` in the setup's
    /// terrain), or, with no piece, rubble that has settled into the grid.
    Terrain {
        piece: Option<usize>,
        material: MatId,
    },
    /// Something loose: a chunk, or a shell lying about.
    Loose { material: MatId },
    /// The floor of the world.
    Ground,
    /// Nothing: the shot leaves the world, or does not reach it.
    Nothing,
}

impl Met {
    /// A tank, a plate or a dummy: what is meant to be shot at.
    pub fn is_target(&self) -> bool {
        matches!(
            self,
            Met::Tank { .. } | Met::Plate { .. } | Met::Dummy { .. }
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FirstContact {
    /// Where the shot comes into the world (the edge marker), mm.
    pub entry: V2,
    /// Its direction there.
    pub dir: V2,
    /// Where the line of fire from its nose meets what it touched first, or where it reaches the
    /// floor or leaves the world, mm.
    pub at: V2,
    /// Where its nose is when it first touches something (as the sim's impact event has it), mm.
    pub nose: V2,
    pub met: Met,
}

/// The cells a shot can meet, and what lies loose among them.
pub trait Cells {
    /// Columns, rows and cell size, mm.
    fn size(&self) -> (usize, usize, f64);
    /// Material and owner of the cell in column `i`, row `j`.
    fn at(&self, i: usize, j: usize) -> (MatId, u16);
    /// Of a cell at a surface: the share of it that is filled, and the outward normal there.
    fn face(&self, _i: usize, _j: usize) -> (f32, Option<V2>) {
        (1.0, None)
    }
    /// Nothing but air in the chunk in chunk column `ci`, row `cj`. (False if not known.)
    fn empty_chunk(&self, _ci: usize, _cj: usize) -> bool {
        false
    }
    /// What lies loose among the cells: bodies at rest or slow, and dummies.
    fn loose<'a>(&'a self, _data: &'a GameData) -> Vec<Loose<'a>> {
        Vec::new()
    }
}

/// Something loose that a shot can meet: a circle round it (middle and radius, mm), and what it
/// is.
pub struct Loose<'a> {
    pub at: V2,
    pub r: f64,
    what: What<'a>,
}

enum What<'a> {
    /// A body, by its live cells (cell size, mm).
    Body(&'a Body, f64),
    /// Dummy `k` of the sim's crew.
    Crew(&'a Crew, usize),
    /// Dummy `k` as it is shown: each of its pieces.
    Shown(usize, Vec<ShownPiece<'a>>),
}

/// A piece of a dummy as it is shown: where it is, what it is drawn from, its corners, and (if it
/// is wounded) its cells and how much of each is gone.
struct ShownPiece<'a> {
    place: Place,
    part: &'a PartDef,
    hull: &'a [V2],
    wounds: Option<(PartCells, Vec<u8>)>,
}

impl Loose<'_> {
    /// What it is, if it has something at `p`.
    fn at(&self, p: V2) -> Option<Met> {
        if (p - self.at).len() > self.r {
            return None;
        }
        match &self.what {
            What::Body(b, cell) => {
                let (a, bb) = b.frame().local(p);
                let half = 0.5 * cell;
                let mut alive = b.cells.iter().filter(|c| c.alive);
                let hit = alive.find(|c| (a - c.a).abs() <= half && (bb - c.b).abs() <= half)?;
                Some(Met::Loose { material: hit.mat })
            }
            What::Crew(crew, k) => crew
                .at(p)
                .filter(|d| d.0 == *k)
                .map(|_| Met::Dummy { dummy: *k }),
            // (As the game finds the dummy under the mouse: the piece's cells, within its
            // corners; and not where a wound has taken them.)
            What::Shown(k, pieces) => pieces
                .iter()
                .any(|s| {
                    let q = s.place.local(p);
                    let whole = s.wounds.as_ref().is_none_or(|(cells, gone)| {
                        cells
                            .at(q)
                            .is_none_or(|i| gone.get(i).is_none_or(|&g| g < 255))
                    });
                    s.part.covers(q) && within(s.hull, q) && whole
                })
                .then_some(Met::Dummy { dummy: *k }),
        }
    }

    /// Whether it has anything at `p`.
    pub fn meets(&self, p: V2) -> bool {
        self.at(p).is_some()
    }

    /// For a body: how far along a band from `from` going `dir`, `half` to either side, its
    /// first live cell begins, mm, if any is in the band (one pass over its cells). None for the
    /// crew, which is found by point.
    pub fn body_ahead(&self, from: V2, dir: V2, half: f64) -> Option<Option<f64>> {
        let What::Body(b, cell) = &self.what else {
            return None;
        };
        let fr = b.frame();
        let alive = b.cells.iter().filter(|c| c.alive);
        let ahead = alive
            .map(|c| fr.world(c) - from)
            .filter(|to| to.dot(dir) > -cell && to.dot(dir.perp()).abs() <= half + 0.5 * cell);
        Some(ahead.map(|to| to.dot(dir) - 0.5 * cell).reduce(f64::min))
    }

    /// How far along a ray from `from` going `dir` it begins, if the ray meets its circle, mm.
    fn ahead(&self, from: V2, dir: V2) -> Option<f64> {
        let to = self.at - from;
        let along = to.dot(dir);
        let off2 = to.len2() - along * along;
        (off2 <= self.r * self.r).then(|| along - (self.r * self.r - off2).sqrt())
    }
}

/// A body moving faster than this is on its way somewhere else (a shot under way), m/s.
const MOVING_M_S: f64 = 20.0;

/// The bodies that are in the way, as they lie: by their live cells.
fn lying(bodies: &[Body], cell: f64) -> impl Iterator<Item = Loose<'_>> {
    let lying = bodies
        .iter()
        .filter(|b| b.alive && b.vel.len() < MOVING_M_S);
    lying.filter_map(move |b| {
        let fr = b.frame();
        let at: Vec<V2> = b
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| fr.world(c))
            .collect();
        let n = at.len() as f64;
        let mid = at.iter().fold(V2::ZERO, |s, &p| s + p) * (1.0 / n.max(1.0));
        let r = at.iter().map(|&p| (p - mid).len()).fold(0.0, f64::max);
        (!at.is_empty()).then_some(Loose {
            at: mid,
            r: r + cell,
            what: What::Body(b, cell),
        })
    })
}

impl Cells for Grid {
    fn size(&self) -> (usize, usize, f64) {
        (self.w, self.h, self.cell_mm as f64)
    }

    fn at(&self, i: usize, j: usize) -> (MatId, u16) {
        let k = self.idx(i, j);
        (self.mat[k], self.owner[k])
    }

    fn empty_chunk(&self, ci: usize, cj: usize) -> bool {
        self.mat.uniform(self.tile(cj * self.chunks_w + ci)) == Some(AIR)
    }

    fn face(&self, i: usize, j: usize) -> (f32, Option<V2>) {
        let k = self.idx(i, j);
        let n = V2::new(self.nx[k] as f64, self.ny[k] as f64);
        (self.cover[k], (n.len() > 0.5).then_some(n))
    }
}

/// The running sim: its grid, its bodies and its crew.
impl Cells for Sim {
    fn size(&self) -> (usize, usize, f64) {
        self.grid.size()
    }

    fn at(&self, i: usize, j: usize) -> (MatId, u16) {
        self.grid.at(i, j)
    }

    fn face(&self, i: usize, j: usize) -> (f32, Option<V2>) {
        self.grid.face(i, j)
    }

    fn empty_chunk(&self, ci: usize, cj: usize) -> bool {
        self.grid.empty_chunk(ci, cj)
    }

    fn loose<'a>(&'a self, _data: &'a GameData) -> Vec<Loose<'a>> {
        let cell = self.grid.cell_mm as f64;
        // (A dummy with nothing left standing has no box.)
        let stances = self
            .crew
            .stances
            .iter()
            .enumerate()
            .filter(|(_, s)| s.lo.x <= s.hi.x);
        let crew = stances.map(|(k, s)| Loose {
            at: (s.lo + s.hi) * 0.5,
            r: (s.hi - s.lo).len() * 0.5 + cell,
            what: What::Crew(&self.crew, k),
        });
        lying(&self.bodies, cell).chain(crew).collect()
    }
}

/// What is on screen: the cells, bodies and crew as they are shown.
impl Cells for Scene {
    fn size(&self) -> (usize, usize, f64) {
        (self.w, self.h, self.cell_mm as f64)
    }

    fn at(&self, i: usize, j: usize) -> (MatId, u16) {
        let c = self.look(self.cell(i, j));
        (c.mat, c.owner)
    }

    fn empty_chunk(&self, ci: usize, cj: usize) -> bool {
        self.chunk_is_air(ci, cj)
    }

    fn face(&self, i: usize, j: usize) -> (f32, Option<V2>) {
        let c = self.look(self.cell(i, j));
        let n = c.normal().map(|(x, y)| V2::new(x as f64, y as f64));
        (c.cover(), n)
    }

    fn loose<'a>(&'a self, data: &'a GameData) -> Vec<Loose<'a>> {
        let cell = self.cell_mm as f64;
        let bodies = &data.crew.bodies;
        let crew = self.crew.iter().enumerate().filter_map(|(k, f)| {
            let pieces: Vec<ShownPiece> = (f.look.pieces.iter().zip(&f.places))
                .filter_map(|(x, place)| {
                    let part = bodies.bodies.get(x.body)?.part(x.of)?;
                    let wounds = x.wear.as_ref().and_then(|w| {
                        let made = bodies.anatomy(x.body, cell);
                        let cells = made.parts.get(x.of)?.as_deref()?.clone();
                        Some((cells, w.gone()))
                    });
                    Some(ShownPiece {
                        place: *place,
                        part,
                        hull: &x.hull,
                        wounds,
                    })
                })
                .collect();
            let corners = pieces
                .iter()
                .flat_map(|s| s.hull.iter().map(|&p| s.place.world(p)));
            let (lo, hi) = corners.fold(None, |b: Option<(V2, V2)>, p| {
                Some(b.map_or((p, p), |(lo, hi)| {
                    (
                        V2::new(lo.x.min(p.x), lo.y.min(p.y)),
                        V2::new(hi.x.max(p.x), hi.y.max(p.y)),
                    )
                }))
            })?;
            Some(Loose {
                at: (lo + hi) * 0.5,
                r: (hi - lo).len() * 0.5 + cell,
                what: What::Shown(k, pieces),
            })
        });
        lying(&self.bodies, cell).chain(crew).collect()
    }
}

/// Is a point between the corners of a piece (going round)?
fn within(hull: &[V2], p: V2) -> bool {
    let next = hull.iter().cycle().skip(1);
    !hull.is_empty()
        && hull
            .iter()
            .zip(next)
            .all(|(&a, &b)| (b - a).cross(p - a) >= 0.0)
}

/// The first place within `reach` mm from `from` along `dir` that is not air, to an eighth of a
/// cell. In a cell at a surface the material is taken to lie on the inner side of a line across
/// it, along the surface, that leaves as much of the cell filled as it is.
pub fn along(cells: &impl Cells, from: V2, dir: V2, reach: f64) -> Option<V2> {
    let (w, h, cell) = cells.size();
    let step = 0.125 * cell;
    let inside = |p: V2| {
        let (i, j) = ((p.x / cell).floor(), (p.y / cell).floor());
        if i < 0.0 || j < 0.0 || i >= w as f64 || j >= h as f64 {
            return false;
        }
        let (i, j) = (i as usize, j as usize);
        if cells.at(i, j).0 == AIR {
            return false;
        }
        match cells.face(i, j) {
            (cover, Some(n)) if cover < 1.0 => {
                let middle = V2::new((i as f64 + 0.5) * cell, (j as f64 + 0.5) * cell);
                let line = (cover as f64 - 0.5) * (n.x.abs() + n.y.abs()) * cell;
                (p - middle).dot(n) <= line
            }
            _ => true,
        }
    };
    let steps = (reach / step) as usize;
    (0..=steps)
        .map(|n| from + dir * (n as f64 * step))
        .find(|&p| inside(p))
}

/// What a cell of `owner` is, met.
fn what(owner_: u16, material: MatId) -> Met {
    match (owner::tank(owner_), owner::plate(owner_)) {
        (Some((tank, _)), _) => Met::Tank { tank, material },
        (_, Some(plate)) => Met::Plate { plate, material },
        _ => Met::Terrain {
            piece: owner::terrain(owner_).map(|(piece, _)| piece),
            material,
        },
    }
}

/// Where a shot of `shell` from `gun` first meets something in `cells`, a world `window_h_mm`
/// high (the sim's window).
pub fn first_contact(
    cells: &impl Cells,
    data: &GameData,
    gun: &Gun,
    shell: &ShellDef,
    window_h_mm: f64,
) -> FirstContact {
    first_contact_laid(cells, data, gun, shell, window_h_mm, None)
}

/// The shell laid out in cells of `cell_mm`, as `Sim::fire` lays it out (anywhere): for
/// `first_contact_laid`.
pub fn lay_out(shell: &ShellDef, data: &GameData, cell_mm: f64) -> Body {
    Body::new(shell, data, cell_mm, V2::ZERO, V2::new(1.0, 0.0), 0.0)
}

/// The same, with the shell already laid out (`lay_out`): at fine cells that costs more than the
/// rest, so a caller that asks again and again keeps it. (One laid out for another shell or cell
/// size is not used.)
pub fn first_contact_laid(
    cells: &impl Cells,
    data: &GameData,
    gun: &Gun,
    shell: &ShellDef,
    window_h_mm: f64,
    laid: Option<&Body>,
) -> FirstContact {
    let (w, h, cell) = cells.size();
    let flight = gun.flight(shell);
    let fired = (w > 0 && h > 0 && cell > 0.0)
        .then(|| gun.fire_command(shell, window_h_mm, cell))
        .flatten();
    let Some(cmd) = fired else {
        // It comes down before the world, or passes over it (or nothing is laid out yet).
        let entry = V2::new(0.0, (flight.height_m * 1e3).clamp(0.0, window_h_mm));
        let met = if w > 0 && (flight.grounded || flight.height_m < 0.0) {
            Met::Ground
        } else {
            Met::Nothing
        };
        let dir = flight.velocity.norm();
        return FirstContact {
            entry,
            dir,
            at: entry,
            nose: entry,
            met,
        };
    };
    let dir = cmd.vel.norm();
    let entry = cmd.pos_mm - dir * (shell.length_mm * 0.5 + 2.0 * cell);
    let angle = cmd.vel.angle() + cmd.yaw_deg.to_radians();
    let laid = laid.filter(|b| b.shell_id == shell.id && b.cell_mm == cell);
    let mut body = match laid {
        // (`Body::new` puts the cells where the shell is, as they are: nothing else depends on
        // where it is or which way it goes.)
        Some(b) => Body {
            pos: cmd.pos_mm,
            vel: cmd.vel,
            angle,
            source_speed: cmd.vel.len(),
            ..b.clone()
        },
        None => Body::new(shell, data, cell, cmd.pos_mm, cmd.vel, angle),
    };
    let (world_w, world_h) = (w as f64 * cell, h as f64 * cell);
    let chunk_mm = CHUNK as f64 * cell;
    let (chunks_w, chunks_h) = (w.div_ceil(CHUNK), h.div_ceil(CHUNK));
    let loose = cells.loose(data);
    let found = |met, at, nose| FirstContact {
        entry,
        dir,
        at,
        nose,
        met,
    };
    let solid = |p: V2| {
        let (i, j) = ((p.x / cell).floor(), (p.y / cell).floor());
        let inside = i >= 0.0 && j >= 0.0 && i < w as f64 && j < h as f64;
        inside && cells.at(i as usize, j as usize).0 != AIR
    };
    let r = body.radius();
    let half_width = body.half_width().max(0.5 * cell);
    // (Further than any shot can go in the world: a bound, never reached.)
    for _ in 0..1_000_000 {
        let nose = body.nose_world();
        if nose.y <= 0.0 {
            return found(Met::Ground, V2::new(nose.x, 0.0), nose);
        }
        if nose.x < -chunk_mm || nose.x > world_w || nose.y > world_h {
            let at = V2::new(nose.x.clamp(0.0, world_w), nose.y.min(world_h));
            return found(Met::Nothing, at, nose);
        }
        let com = body.com_world();
        let ahead = body.vel.norm();
        // Long steps while every chunk within reach of the shell, and of the step, is empty and
        // nothing loose is near.
        let far = 0.5 * chunk_mm;
        let (lo, hi) = (
            com - V2::new(r + far, r + far),
            com + V2::new(r + far, r + far),
        );
        let span = |a: f64, b: f64, n: usize| {
            let f = |v: f64| ((v / chunk_mm).floor().max(0.0) as usize).min(n.saturating_sub(1));
            f(a)..=f(b)
        };
        let clear = |l: &Loose| (l.at - com).len() > l.r + r + far;
        let empty = loose.iter().all(clear)
            && span(lo.x, hi.x, chunks_w)
                .all(|ci| span(lo.y, hi.y, chunks_h).all(|cj| cells.empty_chunk(ci, cj)));
        let step_mm = if empty {
            far
        } else {
            // How far it can go before anything could touch it: rays across its width, no more
            // than a cell apart, from its middle on, as far as a chunk.
            let n = (2.0 * half_width / cell).ceil().max(1.0) as usize;
            let mut clearance = chunk_mm;
            for k in 0..=n {
                let o = com + ahead.perp() * (-half_width + 2.0 * half_width * k as f64 / n as f64);
                let mut t = 0.0;
                while t - r < clearance {
                    if solid(o + ahead * t) {
                        clearance = clearance.min(t - r);
                        break;
                    }
                    t += 0.5 * cell;
                }
                for l in &loose {
                    if let Some(t) = l.ahead(o, ahead) {
                        clearance = clearance.min(t - r);
                    }
                }
            }
            (clearance - 2.0 * cell).max(0.25 * cell)
        };
        if step_mm <= 0.25 * cell {
            let fr = body.frame();
            let mut votes: Vec<(u16, u32, MatId)> = Vec::new();
            // The touching place nearest the line of fire.
            let mut touched = nose;
            let mut nearest = f64::MAX;
            // Something loose that it touches, if no cell.
            let mut loose_met = None;
            for &ci in &body.surface {
                let c = &body.cells[ci as usize];
                if !c.alive {
                    continue;
                }
                let p = fr.world(c) + ahead * body.tips.face(c, cell);
                let (i, j) = ((p.x / cell).floor(), (p.y / cell).floor());
                if i < 0.0 || j < 0.0 || i >= w as f64 || j >= h as f64 {
                    continue;
                }
                let (mat, own) = cells.at(i as usize, j as usize);
                if mat == AIR {
                    if loose_met.is_none() {
                        loose_met = loose.iter().find_map(|l| l.at(p)).map(|m| (m, p));
                    }
                    continue;
                }
                let off = (p - nose).cross(ahead).abs();
                if off < nearest {
                    (nearest, touched) = (off, p);
                }
                match votes.iter_mut().find(|v| v.0 == own) {
                    Some(v) => v.1 += 1,
                    None => votes.push((own, 1, mat)),
                }
            }
            // (Whose cells it touches most, as the sim judges which plate it met.)
            if let Some(&(own, _, mat)) = votes.iter().max_by_key(|v| v.1) {
                // The marker goes where the line of fire meets it: a nose that touches with its
                // flank first (a sloped face) stops short of that.
                let at = along(cells, nose, ahead, shell.length_mm).unwrap_or(touched);
                return found(what(own, mat), at, nose);
            }
            if let Some((met, p)) = loose_met {
                return found(met, p, nose);
            }
        }
        let dt = step_mm / (body.vel.len() * 1e3).max(1.0);
        body.vel.y -= 9.81 * dt;
        body.pos = body.pos + body.vel * (dt * 1e3);
    }
    let nose = body.nose_world();
    found(Met::Nothing, nose, nose)
}
