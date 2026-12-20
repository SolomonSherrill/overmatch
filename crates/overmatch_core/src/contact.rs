//! Shell-versus-cell contact: resistance, erosion, turning moments and cell consumption.
//!
//! Each substep every alive shell cell looks up the grid cell under it. For each touched
//! target cell (counted once) the contact pressure is
//!     P = cover * (integrity * R + dyn_coeff * 0.5 * rho * v_n^2)
//! acting along the target surface normal (from vector geometry, or recomputed from
//! neighbours once damaged; straight against the motion when fully embedded). The force
//! uses the shell cell's real 3D frontal area: a shell keeps its mass and caliber.
//! Off-centre forces create torque, which is where normalisation, ricochet and tumbling
//! come from. Target cells are consumed as the shell advances through them; shell cells
//! erode when the pressure exceeds their own strength.

use crate::data::AIR;
use crate::debris::{DebrisKind, scatter};
use crate::fire::Striker;
use crate::geom::V2;
use crate::nose::{NosePush, Outline};
use crate::params::{SLICE_MM, fragment_mm};
use crate::probe::{Part, Probe};
use crate::rest::JAMMED_S;
use crate::shell::Met;
use crate::sim::{MatProps, Sim};

/// Interface speed of an eroding penetrator (Tate): the u in [0, v] that solves
///     1/2 rho_p (v - u)^2 + Y_p = C/2 rho_t u^2 + R_t      (ct = C rho_t).
/// 0 when the penetrator cannot push the interface at all (it just splashes).
pub(crate) fn tate_eroding_u(rho_p: f64, yp: f64, rt: f64, ct: f64, vn: f64) -> f64 {
    let a = 0.5 * (rho_p - ct);
    let b = -rho_p * vn;
    let c = 0.5 * rho_p * vn * vn + yp - rt;
    if c <= 0.0 {
        0.0
    } else if a.abs() < 1e-6 {
        (-c / b).clamp(0.0, vn)
    } else {
        let disc = (b * b - 4.0 * a * c).max(0.0).sqrt();
        let r1 = (-b - disc) / (2.0 * a);
        let r2 = (-b + disc) / (2.0 * a);
        if (0.0..=vn).contains(&r1) {
            r1
        } else {
            r2.clamp(0.0, vn)
        }
    }
}

/// Interface speed of a penetrator of the given material hitting a target cell: v if it
/// stays rigid, the Tate solution if it erodes.
pub(crate) fn tate_u(rho_p: f64, yp: f64, rt: f64, ct: f64, vn: f64) -> f64 {
    if rt + 0.5 * ct * vn * vn <= yp {
        vn
    } else {
        tate_eroding_u(rho_p, yp, rt, ct, vn)
    }
}

/// What a small penetrator does to a cell it runs into.
pub(crate) struct Punch {
    /// Share of its energy that goes into the target. By Tate, one softer or slower than the
    /// target can resist erodes itself instead (an aluminium sabot piece splashes on steel).
    pub eff: f32,
    /// Pressure where they meet, Pa.
    pub press: f32,
    /// Its frontal area, m^2.
    pub area: f32,
}

/// A fragment of `fp` hits a cell of `tp` that is filled and whole by `cover` and `integ`.
pub(crate) fn punch(
    dyn_coeff: f32,
    fp: &MatProps,
    tp: &MatProps,
    mass: f32,
    speed: f32,
    cover: f32,
    integ: f32,
) -> Punch {
    let area = (fragment_mm(mass as f64, fp.rho as f64) * SLICE_MM * 1e-6) as f32;
    let rt = tp.resist_pa * cover * integ.max(0.05);
    let ct = dyn_coeff * tp.rho * cover;
    let yp = fp.resist_pa / (tp.hardness / fp.hardness.max(1.0)).sqrt();
    let u = tate_u(fp.rho as f64, yp as f64, rt as f64, ct as f64, speed as f64) as f32;
    let eff = if speed > 1e-3 {
        (u / speed).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let press = rt + 0.5 * ct * u * u;
    Punch { eff, press, area }
}

/// A body makes room for itself again after moving this far, in cells.
const ROOM_STEP: f64 = 0.2;

/// How near a free surface has to be to steer the contact toward it, mm (but no further than
/// the body's own radius). A distance and not a number of cells: otherwise a slanting plate
/// pushes a shell aside for longer the coarser the grid is.
const SURFACE_REACH_MM: f64 = 16.0;

/// A body this many times longer than wide, or more, can snap by bending.
const SLENDER: f64 = 2.0;

/// How far a fuze reaches into a shell from behind, mm.
const BASE_MM: f64 = 10.0;

/// Friction of plate material sliding along a body that bores through it.
pub(crate) const SLIDING_FRICTION: f64 = 0.08;

impl Sim {
    pub(crate) fn step_bodies(&mut self, dt: f64, probe: &mut impl Probe) {
        for si in 0..self.bodies.len() {
            if !self.bodies[si].alive || self.bodies[si].asleep || self.bodies[si].exited {
                continue;
            }
            let marked = self.marks.body(self.bodies[si].id);
            let (was, n0) = (self.marks.begin(marked), self.removed_since_islands);
            self.step_body(si, dt, probe);
            // (What it hits rings with waves it started.)
            self.marks.waves |= marked && self.bodies[si].in_contact;
            self.marks.end(was, self.removed_since_islands > n0);
        }
    }

    fn step_body(&mut self, si: usize, dt_move: f64, probe: &mut impl Probe) {
        // The body moves for the whole step, but a coarse step in which it touches something
        // can only be the one on which contact began, somewhere in its span: contact acts
        // for one fine step of it (as the stress field does), not for all of it.
        let dt = dt_move.min(self.dt_fine);
        self.bodies[si].source_speed = self.bodies[si].top_speed();
        let cell = self.cell_mm;
        let cellf = cell as f32;
        let params = self.params.clone();
        // ---- gather contacts ----
        let mut contacts = std::mem::take(&mut self.contacts);
        contacts.clear();
        let fr = self.bodies[si].frame();
        // (The columns of a long rod need not line up with the rows of the grid, and it wears away
        // over many of them: each half of a column meets what lies ahead of that half, so the rows
        // it straddles are both cut, each by as much of it as covers them.)
        let flowing = self.is_flowing_rod(si);
        let probes: &[(f64, f32)] = if flowing {
            &[(-0.25, 0.5), (0.25, 0.5)]
        } else {
            &[(0.0, 1.0)]
        };
        {
            let s = &self.bodies[si];
            for &ci in &s.surface {
                let ci = ci as usize;
                let c = &s.cells[ci];
                if !c.alive {
                    continue;
                }
                // A cell meets what is ahead of it with its leading face: half a cell in front
                // of its centre, or where the shell's surface is (a coarse nose is as pointed as
                // a fine one), or further back once it has worn. (Looking from the centre
                // lets the body sink half a cell into the plate before they touch, and stay
                // that far inside it; ignoring the wear lets a coarse nose reach further than
                // a fine one, which loses its worn cells sooner.)
                let at = fr.world(c);
                let ahead = at + fr.point_vel(at).norm() * s.tips.face(c, cell);
                for &(off, w) in probes {
                    let p = ahead + fr.p * (off * cell);
                    if let Some((i, j)) = self.grid.cell_at(p.x, p.y) {
                        let k = self.grid.idx(i, j);
                        if self.grid.mat[k] != AIR {
                            contacts.push((k as u32, ci as u32, w));
                        }
                    }
                }
            }
        }
        contacts.sort_unstable_by_key(|c| (c.0, c.1));
        if flowing {
            // (Two columns can each have half of one grid cell ahead of them.)
            contacts.dedup_by(|this, kept| {
                let same = (this.0, this.1) == (kept.0, kept.1);
                if same {
                    kept.2 += this.2;
                }
                same
            });
        } else {
            contacts.dedup_by_key(|c| c.0);
        }
        if contacts.is_empty() {
            self.bodies[si].touch_time = 0.0;
        }

        let com = self.bodies[si].com_world();
        let mut force = V2::ZERO;
        let mut torque = 0.0f64;
        // Plates touched: cells of each, and the first of them.
        let mut owner_votes: [(u16, u32); 4] = [(0, 0); 4];
        let mut touched = [V2::ZERO; 4];
        // Bending moment about the centre of mass from side loads only.
        let mut bend = 0.0f64;
        let (axis, side, com_a, size_factor, nose_a) = {
            let s = &self.bodies[si];
            let d = 2.0 * s.penetrator_radius();
            // (Not for a rod that wears away: how deep that gets goes with its length, at any size,
            // as Lanz and Odermatt found with rods of one shape and different sizes.)
            let sf = if flowing {
                1.0
            } else {
                (params.size_ref_mm as f64 / d.max(1.0)).powf(params.size_exponent as f64)
            };
            let nose_a = s.extent.nose_a;
            (s.dir(), s.dir().perp(), s.com.x, sf, nose_a)
        };
        let chunk = self.bodies[si].kind == crate::shell::BodyKind::Chunk;
        // A shell's nose opens a cavity in a metal plate (`SimParams::shot_k`, with the plate's
        // `MatProps::flow`); anything else that presses on the plate (a loose chunk, a plug, a
        // broken-off piece of the shell) pushes on it flat, as a fragment does (`resist_pa`).
        let nose_in = self.bodies[si].kind == crate::shell::BodyKind::Shell;
        let opens = |tp: &crate::sim::MatProps| -> f64 {
            if !nose_in {
                tp.resist_pa
            } else if flowing {
                tp.rod_pa
            } else {
                tp.shot_pa
            }
            .into()
        };
        let chunk_of_plate = self.bodies[si].shell_id.is_empty();
        let only_knocks = self.drifts(&self.bodies[si]);
        // (A slow loose piece during a fire takes longer steps while it touches something, too: it
        // is held back for all of each, or it would creep through what holds it.)
        let hold = if only_knocks { dt_move } else { dt };
        let mut nose_contact = false;
        let mut carrier_force = 0.0f64;
        let mut first_n: Option<V2> = None;
        let mut first_mat: crate::data::MatId = 0;
        // Grid cell, area of the body that cut it, mm^2, and the pressure it was cut at, Pa.
        let mut consumed: Vec<(usize, usize, f64)> = Vec::new();
        // Grid cells being cut in this step, in order.
        let mut cutting: Vec<usize> = Vec::new();
        let mut shell_failed = false;
        // (The part of the nose that lies behind the slice is still to be pushed on, so the plate
        // has not got all of this work out of the body yet: heat waits until it has.)
        let ready = {
            let b = &mut self.bodies[si];
            let asked = std::mem::take(&mut b.heat_asked_j);
            if contacts.is_empty() || asked == 0.0 {
                b.heat_credit_j = 0.0;
                0.0
            } else {
                (b.heat_credit_j / asked).clamp(0.0, 1.0)
            }
        };
        // Pressure on the nose past what it bears (as a share of that), times how hard its own
        // inertia drives it (its dynamic pressure over its strength), times the speed at which it
        // goes into what presses, over its area.
        let mut too_hard = 0.0f64;
        // A nose that its cap still holds from both sides does not crack before it gives way. (It
        // holds or it does not: how much of the cap is left makes no difference.)
        let held = {
            let b = &self.bodies[si];
            let cap = |side: f64| {
                let mut cells = b.cells.iter();
                cells.any(|c| c.alive && b.is_cap(c) && c.b * side > 0.0)
            };
            b.tips.cap.is_some() && cap(1.0) && cap(-1.0)
        };
        let mut contacts_maxp = 0.0f64;
        // The same on the nose alone: what bores into the plate (its flank, sweeping along the
        // plate after the nose has left, neither opens a crater ahead of it nor punches a plug).
        let mut nose_maxp = 0.0f64;
        let mut nose_push = NosePush::default();
        let mut on_nose: Vec<(i32, u16, V2)> = Vec::new();
        let reach = SURFACE_REACH_MM.min(self.bodies[si].penetrator_radius());
        let reach = (reach / cell).round().max(1.0) as i32;

        let outline =
            if chunk_of_plate || (contacts.is_empty() && !self.bodies[si].nose_load.pending()) {
                Outline::default()
            } else {
                Outline::of(&self.bodies[si])
            };
        let forward = self.bodies[si].vel.dot(axis) >= 0.0;
        for &(k, ci, share) in &contacts {
            let k = k as usize;
            let ci = ci as usize;
            let share = share as f64;
            let (i, j) = self.grid.ij(k);
            let m = self.grid.mat[k];
            let tp = self.props[m as usize];
            let (p_world, v_i, cmat, carea, c_a) = {
                let c = &self.bodies[si].cells[ci];
                let p = fr.world(c);
                (p, fr.point_vel(p), c.mat, c.area_mm2 * share, c.a)
            };
            if c_a >= nose_a - cell * 1.01 {
                nose_contact = true;
            }
            let sp = v_i.len();
            // (A surface behind what the body is pushing on, like the rear face, steers nothing
            // until the body is right at it.)
            let mut n_out = self.grid.normal_around(i, j, reach);
            if reach > 1 && n_out.dot(v_i) >= 0.0 {
                n_out = self.grid.normal_around(i, j, 1);
            }
            if n_out.len2() < 0.25 {
                n_out = if sp > 1e-9 {
                    -(v_i * (1.0 / sp))
                } else {
                    V2::ZERO
                };
            }
            if first_n.is_none() {
                first_n = Some(n_out);
                first_mat = m;
            }
            // (Only at the front of each lateral column.)
            let frontmost = {
                let s = &self.bodies[si];
                let c = &s.cells[ci];
                c.a >= s.extent.front[(c.kb - s.extent.kb_min) as usize] - 0.5 * cell
            };
            // A nose cuts its own shape: it is pushed along its own normal. (That of the ragged
            // hole ahead of it changes with the cell size.)
            let boring = frontmost && !outline.is_empty() && v_i.dot(axis) > 0.0;
            if boring {
                let (x, y) = outline.normal(self.bodies[si].cells[ci].b);
                n_out = -(axis * x + side * y);
                // (Once its drawn tip has worn away, a rod that wears away is a stump that flows at
                // its end and pushes straight back along itself, as Tate has it. The worn ends of
                // its cells are ragged by a cell, and would tilt it by as much as that.)
                let b = &self.bodies[si];
                if flowing && !b.tips.is_drawn_tip(&b.cells[ci]) {
                    n_out = -axis;
                }
            }
            // The flank of a round body can only be pushed sideways, whatever the hole looks
            // like, and over its own width.
            let across = v_i.dot(side);
            let flank = !chunk_of_plate && !frontmost && v_i.dot(axis) > 0.0 && across != 0.0 && {
                let b = &self.bodies[si];
                let (c, out) = (&b.cells[ci], across.signum());
                let next = b.lattice.get(c.ka, c.kb + out as i32);
                let beside = (self.grid.center_mm(i, j) - p_world).dot(side) * out;
                next.is_none_or(|q| !b.cells[q].alive) && beside > 0.25 * cell
            };
            let carea = if flank {
                n_out = side * -across.signum();
                self.flank_area(si, ci, k, n_out) * share
            } else {
                carea
            };
            // (In a rod that wears away, a cell with another ahead of it in its column, reaching
            // further, only meets what lies beside it: ahead is the rod itself, or plate that the
            // nose of the column next to it has still to cut. The foremost cell of a pointed tip
            // may end short of the one behind it, which is then the front.)
            if flowing && !frontmost && !flank && {
                let b = &self.bodies[si];
                let c = &b.cells[ci];
                let reach = |q: &crate::shell::ShellCell| q.a + b.tips.face(q, cell);
                let next = b.lattice.get(c.ka + 1, c.kb).map(|q| &b.cells[q]);
                next.is_some_and(|q| q.alive && reach(q) >= reach(c))
            } {
                continue;
            }
            let vn = -v_i.dot(n_out);
            // vote for owner
            let o = self.grid.owner[k];
            if let Some(q) = owner_votes.iter().position(|v| v.0 == o || v.1 == 0) {
                if owner_votes[q].1 == 0 {
                    touched[q] = self.grid.center_of(k);
                }
                owner_votes[q].0 = o;
                owner_votes[q].1 += 1;
            }
            if vn <= 0.0 {
                // Overlapping a cell it is sliding past or moving away from (say, a hole
                // narrower than the body): ream it out with a shearing drag instead of
                // passing through it. (A loose chunk lifting off a surface it lay against is
                // free to go.)
                if sp > 1e-6 && !(chunk && -vn > 0.3 * sp) {
                    let tp_r = self.props[m as usize];
                    let rt = self.grid.cover[k] as f64
                        * self.grid.integ[k].max(0.0) as f64
                        * opens(&tp_r)
                        * size_factor;
                    let f = v_i * (-0.5 * rt * carea * 1e-6 / sp);
                    force = force + f;
                    torque += ((p_world - com) * 1e-3).cross(f);
                    self.grid.eat[k] += (share * sp * dt * 1000.0 / cell) as f32;
                    cutting.push(k);
                    self.grid.touch(i, j);
                    if self.grid.eat[k] >= 1.0 {
                        consumed.push((i, j, 0.5 * rt));
                    }
                }
                continue;
            }
            let cover = self.grid.cover[k] as f64;
            let integ = self.grid.integ[k].max(0.0) as f64;
            let area = carea * 1e-6;
            // Tate-style contact. Target resists with R_t + C/2 rho_t u^2 at interface
            // speed u; the shell cell withstands its own strength Y_p (scaled down against
            // harder targets). If the rigid-body pressure exceeds Y_p the cell erodes and
            // the interface slows to the u that solves
            //     1/2 rho_p (v - u)^2 + Y_p = C/2 rho_t u^2 + R_t.
            let sp_props = self.props[cmat as usize];
            let hard_ratio = (tp.hardness / sp_props.hardness).sqrt() as f64;
            // (Nothing holds a cap from the side: it gives way at its plain strength, not at what a
            // nose bears that is as wide as what pushes it. Nor the thin case of a squash head, with
            // only putty inside it. Nor a flowing rod, but for its own inertia: Tate (1986) puts
            // that at 1.7 times its strength.)
            let rod = self.is_flowing_rod(si) && Some(cmat) == self.bodies[si].extent.pen_mat;
            let unheld =
                self.bodies[si].is_cap(&self.bodies[si].cells[ci]) || self.bodies[si].tips.squash;
            let bears = if unheld {
                sp_props.yield_pa
            } else if rod {
                1.7 * sp_props.yield_pa
            } else {
                sp_props.resist_pa
            };
            let rho_p = sp_props.rho as f64;
            let wide = if self.bodies[si].cells[ci].penetrator {
                self.bodies[si].penetrator_radius()
            } else {
                0.5 * self.bodies[si].caliber_mm
            };
            // Both sides deform about as fast as the nose goes in over its radius (`MatProps::flow`).
            // The plate softens with the heat of the plastic zone that resists the nose, about one
            // radius ahead of it: in the microseconds of a shot heat spreads a few hundredths of a
            // millimetre, so that zone is as warm as it was (a fire can have heated it), never the
            // contact cell's flash heat, which would make finer cells softer. (Through a plate
            // thinner than that, or where something else lies there, the cell itself.) The heat that softens a nose lies in a skin far
            // thinner than a cell of it, so the shell's cells, warm all through, would soften it as a
            // whole: it is taken at room temperature.
            let rate = vn / (wide.max(1.0) * 1e-3);
            let yp = bears as f64 / hard_ratio * sp_props.flow(rate, crate::grid::AMBIENT_K);
            let backing = self.backing(k, -n_out, wide);
            let soft = if nose_in {
                let ahead = self.grid.center_of(k) - n_out * wide;
                let zone = self
                    .grid
                    .cell_at(ahead.x, ahead.y)
                    .map(|(i, j)| self.grid.idx(i, j));
                let zone = zone
                    .filter(|&z| self.grid.mat[z] == self.grid.mat[k])
                    .unwrap_or(k);
                tp.flow(rate, self.grid.temp[zone])
            } else {
                1.0
            };
            let rt = cover * integ * opens(&tp) * size_factor * backing * soft;
            let ct = params.dyn_coeff as f64 * cover * tp.rho as f64;
            let p_rigid = rt + 0.5 * ct * vn * vn;
            let (u, p_iface, p_body, eroding) = if p_rigid <= yp {
                (vn, p_rigid, p_rigid, false)
            } else {
                let u = tate_eroding_u(rho_p, yp, rt, ct, vn);
                (u, rt + 0.5 * ct * u * u, yp, true)
            };
            contacts_maxp = contacts_maxp.max(p_iface);
            let at_nose = frontmost && !flank;
            if at_nose && self.bodies[si].cells[ci].penetrator {
                // (A cell that is partly air is as hard as any where there is steel: the nose meets
                // all of its pressure for a part of the way, not less of it all the way.)
                let full = p_rigid / cover.max(0.05);
                let bears = if held { 1.0 } else { params.nose_bears as f64 };
                let over = full / (bears * yp) - 1.0;
                let driven = 0.5 * rho_p * vn * vn / yp;
                too_hard += over.max(0.0) * driven * cover * area * vn;
            }
            if at_nose {
                nose_maxp = nose_maxp.max(p_iface);
            }
            let fmag = p_body * area;
            let on_carrier = {
                let b = &self.bodies[si];
                !b.cells[ci].penetrator && !b.is_cap(&b.cells[ci])
            };
            if on_carrier {
                carrier_force += fmag;
            }
            // The strip area is the projected frontal area; on an inclined surface the real
            // contact patch is larger by 1/cos, so the push along the axis stays P * A.
            let incl = if at_nose {
                n_out.dot(axis).abs().max(0.3)
            } else {
                1.0
            };
            let fmag = fmag / incl;
            let mut f = n_out * fmag;
            // Sliding friction.
            let vt = v_i + n_out * vn;
            let vt_len = vt.len();
            if vt_len > 1e-6 {
                f = f - vt * (SLIDING_FRICTION * fmag / vt_len);
            }
            // (The tip of a ductile rod that wears away flows: it passes on the push along the rod,
            // but nothing holds it from the side, where it gives way at its plain strength.)
            if at_nose && eroding && rod && boring {
                let held = (sp_props.yield_pa / sp_props.resist_pa) as f64;
                f = axis * f.dot(axis) + side * (held * f.dot(side));
            }
            if boring && forward {
                let f = V2::new(f.dot(axis), f.dot(side));
                on_nose.push((self.bodies[si].cells[ci].kb, o, f));
            } else {
                force = force + f;
                let r = (p_world - com) * 1e-3;
                torque += r.cross(f);
                // (A carrier only holds its core by a press fit, and crushes or lets go long
                // before it could pass on a load that bends the core.)
                if !on_carrier {
                    let lever = (p_world - com).dot(axis) * 1e-3;
                    bend += lever * f.dot(side);
                }
                if at_nose {
                    nose_push.add(o, f);
                }
            }
            // Mechanical work drawn from the body through this contact (normal push plus
            // sliding friction): the budget every bit of contact heat is paid from.
            let work = fmag * (vn + SLIDING_FRICTION * vt_len) * dt;

            // Stress source: drive the contact cell toward the interface pressure.
            // (An impact cannot load the plate harder than rho c v, however strong it is: a
            // creeping splinter makes no shock.)
            let p_mpa = (p_iface.min(tp.rho as f64 * tp.c as f64 * vn) / 1e6) as f32;
            if !only_knocks {
                let gp = &mut self.grid.p[k];
                *gp += (p_mpa - *gp) * 0.5;
                self.grid.activate(i, j);
            }

            // Heat, paid out of the contact work. The plate's share goes partly into the
            // cell being cut (it leaves as hot ejecta) and partly into the crater wall
            // beside the nose (spent by the crater response, where the wall yields). The
            // temperature field holds a cell's heat in all of the cell, as deep as the slice, so
            // the heat warms no less than that: a thin layer of the cell (as it once was: twice
            // the heat in a 4 mm cell), or a strip narrower than the slice (a rod's), would hold
            // more than was made. A strip wider than the slice warms as deep as it is.
            // Heat past the melting point melts the cell instead of heating it.
            self.strike(Striker::Body(self.bodies[si].id), k, m, work);
            let asked = work * params.heat_fraction.min(0.5) as f64;
            let q_plate = ready * asked;
            let q_wall = q_plate * params.wall_heat_share as f64;
            let strip = tp.rho as f64 * cover.max(0.05) * area.max(1e-8) * cell * 1e-3;
            let slice = tp.rho as f64 * cover.max(0.05) * (cell * 1e-3).powi(2) * SLICE_MM * 1e-3;
            let m_cell = strip.max(slice);
            // (Melting the cell being cut just turns it into molten ejecta; it is cut at the
            // interface rate either way.)
            let _molten = self.heat_grid_cell(k, q_plate - q_wall, m_cell, m_cell);
            self.bodies[si].heat_wall_j += q_wall;
            self.grid.heat_flag(i, j);
            // The shell heats by its own plastic work (where it erodes, or wears below
            // the erosion threshold) and half the sliding friction; the rest of the
            // contact work is the plate's.
            let shell_plastic = if eroding {
                yp * area * (vn - u) * dt
            } else if self.bodies[si].cells[ci].penetrator && p_rigid > sp_props.yield_pa as f64 {
                let over = (p_rigid / sp_props.yield_pa as f64 - 1.0).min(4.0);
                sp_props.yield_pa as f64 * area * params.wear_k as f64 * over * vn * dt
            } else {
                0.0
            };
            let q_shell = (params.shell_heat_fraction as f64
                * (shell_plastic + 0.5 * SLIDING_FRICTION * fmag * vt_len * dt))
                .min(0.5 * work);
            let b = &mut self.bodies[si];
            b.heat_asked_j += asked + q_shell;
            b.heat_credit_j -= ready * (asked + q_shell);
            let q_shell = ready * q_shell;
            if self.heat_body_cell(si, ci, q_shell, self.grid.center_mm(i, j)) {
                shell_failed = true;
            }

            // Consume the target cell as the interface advances through it. Across a slanting
            // face it advances at u along the normal, but crosses the cell along the way the
            // body moves, which takes it less time (the force above is charged the same way:
            // pressure times frontal area, over the distance the body goes).
            // A flank sinks in at u however fast it slides along. (How steep the shell's own face is
            // is known; the plate's normal is an estimate, and not trusted to be steeper than so.)
            let least = if boring { 0.02 } else { 0.3 };
            let slant = if flank { 1.0 } else { (vn / sp).max(least) };
            let swept = u / slant;
            self.grid.eat[k] += (share * swept * dt * 1000.0 / cell) as f32;
            // (A wall the flank slides along more than it sinks into is in the way of the body's
            // length, which nothing here cuts: that gets out of the way like any wall beside it,
            // see `make_room`.)
            if !flank || across.abs() > v_i.dot(axis) {
                cutting.push(k);
            }
            self.grid.touch(i, j);
            if self.grid.eat[k] >= 1.0 {
                consumed.push((i, j, p_iface));
            }

            // Erode the shell cell at the rate the interface lags the shell (its face goes back
            // along the way it moves, like the face it cuts).
            let s = &mut self.bodies[si];
            let c = &mut s.cells[ci];
            if eroding {
                c.integ -= (share * (vn - u) / slant * dt * 1000.0 / cell) as f32;
                if c.integ <= 0.0 {
                    shell_failed = true;
                }
            } else if c.penetrator && p_rigid > sp_props.yield_pa as f64 {
                // Below the erosion threshold the nose still flows plastically and wears
                // away: worn length (mm) = wear_k * overpressure * distance travelled, so
                // it is the same at every cell size. Fully worn cells become debris.
                let over = (p_rigid / sp_props.yield_pa as f64 - 1.0).min(4.0);
                c.integ -= (share * params.wear_k as f64 * over * vn * dt * 1000.0 / cell) as f32;
                if c.integ <= 0.0 {
                    shell_failed = true;
                }
            }
        }
        if !outline.is_empty() {
            let push = self.bodies[si].push_on_nose(&outline, &on_nose, hold);
            force = force + push.force;
            push.from.iter().for_each(|&(o, f)| nose_push.add(o, f));
            torque += push.torque;
            bend += push.bend;
        }
        if !contacts.is_empty() {
            self.diag = (contacts.len(), force.len(), contacts_maxp);
            {
                let mut c = V2::ZERO;
                for &(k, _, _) in &contacts {
                    c = c + self.grid.center_of(k as usize);
                }
                let c = c * (1.0 / contacts.len() as f64);
                // Only the impact pulse (about one wave transit after contact begins)
                // can fracture a loose body; sustained pushing is handled by erosion.
                let c_wave = {
                    let b = &self.bodies[si];
                    self.prop(b.extent.mat).c.max(100.0) as f64
                };
                // A body the contact stops within this very step never feels the full
                // force: only its own momentum, over the time a wave takes to load it.
                let part = self.bodies[si].stopping_share(force, torque, dt);
                let load = if part < 1.0 {
                    let over = self.transit_time(si).max(dt);
                    force * (part * dt / over)
                } else {
                    force
                };
                let b = &mut self.bodies[si];
                let pulse = 2.0 * b.radius().max(cell) * 1e-3 / c_wave;
                if b.touch_time <= pulse && load.len() > b.load_force.len() {
                    b.load_force = load;
                    b.load_at = c;
                }
                b.touch_time += dt_move;
            }
            if self.bodies[si].primary || self.stress_source.is_none() {
                let mut c = V2::ZERO;
                for &(k, _, _) in &contacts {
                    c = c + self.grid.center_of(k as usize);
                }
                let c = c * (1.0 / contacts.len() as f64);
                let r0 = self.bodies[si].penetrator_radius();
                self.stress_source = Some((c, r0));
            }
        }

        // ---- bending fracture under side load ----
        // A free body under a side load at lever l carries roughly a third of F*l as
        // internal moment near its middle (the rest goes into angular acceleration).
        let bending = if self.is_flowing_rod(si) {
            self.bodies[si].flexing_time()
        } else {
            0.0
        };
        {
            let s = &mut self.bodies[si];
            let len = s.extent.nose_a - s.extent.tail_a;
            let tau = (len * 1e-3 / 5000.0).max(5e-6).max(bending);
            let k = (dt / tau).min(1.0);
            // (One that hardly moves is not loaded with all that the material could bear: a lodged
            // core does not snap because a crumb has nudged it.)
            let bend = bend * s.stopping_share(force, torque, dt);
            s.bend_filt += (bend - s.bend_filt) * k;
        }
        if !contacts.is_empty() {
            let s = &self.bodies[si];
            let r_pen = s.penetrator_radius() * 1e-3;
            let section = std::f64::consts::PI * r_pen.powi(3) / 4.0;
            let sigma = params.bending_k as f64 * 0.35 * s.bend_filt.abs() / section;
            // strength of the penetrator material
            let pen_mat = s.extent.pen_mat;
            // (Only a slender body bends like a beam; a stub is crushed, which is the contact's
            // business.)
            let len = s.extent.nose_a - s.extent.tail_a + cell;
            if let Some(pm) = pen_mat
                && len * 1e-3 > SLENDER * 2.0 * r_pen
            {
                // Ductile shells have plastic reserve (they bend before they snap).
                let pp = self.props[pm as usize];
                let uts = pp.uts_pa as f64 * (1.0 + 3.0 * (1.0 - pp.brittleness as f64));
                // Between yield and fracture the shell bends plastically: the part ahead
                // of the critical section (the centre of mass) rotates a little each step.
                let ys = pp.yield_pa as f64;
                let room = params.max_plastic_bend as f64 - self.bodies[si].bent.abs();
                if sigma > ys && sigma <= uts && room > 0.0 && pp.brittleness < 0.9 {
                    let s = &mut self.bodies[si];
                    let dth = (s.bend_filt.signum()
                        * params.plastic_bend_rate as f64
                        * (sigma / ys - 1.0).min(2.0)
                        * dt)
                        .clamp(-room, room);
                    let pivot = s.com;
                    let (sn, cs) = dth.sin_cos();
                    for c in s.cells.iter_mut().filter(|c| c.alive && c.a > pivot.x) {
                        let (ra, rb) = (c.a - pivot.x, c.b - pivot.y);
                        c.a = pivot.x + ra * cs - rb * sn;
                        c.b = pivot.y + ra * sn + rb * cs;
                    }
                    s.bent += dth;
                    s.recompute_motion();
                }
                if sigma > uts {
                    if std::env::var("OM_DEBUG").is_ok() {
                        eprintln!(
                            "bend t={:.1}us sigma={:.0}MPa uts={:.0} bend={:.0}",
                            self.time * 1e6,
                            sigma / 1e6,
                            uts / 1e6,
                            bend
                        );
                    }
                    // The crack runs across where the moment is largest, and takes a while
                    // to: the same at every cell size, as is what is left of the body.
                    let over = (sigma / uts - 1.0).min(3.0);
                    self.bodies[si].snap += over * dt / 4e-6;
                    self.bodies[si].snap_over = over;
                }
            }
        }

        // ---- a nose that meets something too hard for it ----
        // Where the plate resists with more than the nose bears, cracks run into it as it is driven
        // on: at any speed on a hard face, but slowly if it comes slowly; on softer armor only where
        // that is thick enough to hold firm and the shell so fast that its inertia adds the rest. One
        // that stops early, or is through the hard part first, keeps its nose; else the
        // nose goes to pieces, for the length of a calibre, and the stump carries on.
        // (Not into a ductile rod: that flows, and wears away. Nor into a squash head: its soft
        // case and putty squash flat against the plate, cell by cell, as they are made to.)
        let cracks = !self.is_flowing_rod(si) && !self.bodies[si].tips.squash;
        if cracks && too_hard > 0.0 && self.bodies[si].kind == crate::shell::BodyKind::Shell {
            let b = &self.bodies[si];
            let r = b.penetrator_radius();
            let full = std::f64::consts::PI * (r * 1e-3).powi(2);
            let b = &mut self.bodies[si];
            b.nose_crack += too_hard / full * dt / (params.nose_crack_k as f64 * 2.0 * r * 1e-3);
            if b.nose_crack >= 1.0 {
                b.nose_crack = 0.0;
                let nose = b.cells.iter().filter(|c| c.alive && c.penetrator);
                let from = nose.map(|c| c.a).fold(f64::MIN, f64::max) - 2.0 * r;
                for c in b.cells.iter_mut() {
                    if c.alive && c.penetrator && c.a > from {
                        c.integ = 0.0;
                    }
                }
                shell_failed = true;
            }
        }

        // ---- carrier stripping ----
        // Non-penetrator parts (sabot bodies, windscreens) are crushed by their own
        // inertia when the shell decelerates: the column of material behind a cell
        // loads it with rho * length * deceleration. (Not a cap: the nose behind it bears that.)
        let carrier = self.bodies[si].extent.carrier;
        if !contacts.is_empty() && carrier {
            let s = &self.bodies[si];
            let decel = -(force.dot(axis)) / s.mass;
            if decel > 0.0 {
                let tail = s.extent.tail_a;
                let props = &self.props;
                let s = &mut self.bodies[si];
                let cap = s.tips.cap;
                let carrier = |c: &&mut crate::shell::ShellCell| {
                    c.alive && !c.penetrator && cap != Some(c.mat)
                };
                for c in s.cells.iter_mut().filter(carrier) {
                    let mp = props[c.mat as usize];
                    let sigma = mp.rho as f64 * (c.a - tail + cell) * 1e-3 * decel;
                    let uts = mp.uts_pa as f64;
                    if sigma > uts {
                        c.integ -= ((sigma / uts - 1.0).min(3.0) * dt / 3e-6) as f32;
                        if c.integ <= 0.0 {
                            shell_failed = true;
                        }
                    }
                }
            }
        }
        // Core-carrier interface shear: a core sits in its carrier by press fit and
        // friction, far weaker than the carrier alloy itself. When the carrier's own
        // contact load (or its inertia) shears the interface past that, the bond fails
        // and the penetrator goes on alone.
        if !contacts.is_empty() && carrier {
            let s = &self.bodies[si];
            let decel = -(force.dot(axis)) / s.mass;
            let body_mass: f64 = s
                .cells
                .iter()
                .filter(|c| c.alive && !c.penetrator && !s.is_cap(c))
                .map(|c| c.mass)
                .sum();
            if body_mass > 0.0 && s.pen_mass > 0.0 {
                let pen_a: Vec<f64> = s
                    .cells
                    .iter()
                    .filter(|c| c.alive && c.penetrator)
                    .map(|c| c.a)
                    .collect();
                let len = pen_a.iter().cloned().fold(f64::MIN, f64::max)
                    - pen_a.iter().cloned().fold(f64::MAX, f64::min)
                    + cell;
                let d = 2.0 * s.penetrator_radius();
                let area = std::f64::consts::PI * d * len * 1e-6;
                let shear = (body_mass * decel.max(0.0)).max(carrier_force) / area.max(1e-6);
                let body_mat = s
                    .cells
                    .iter()
                    .find(|c| c.alive && !c.penetrator && !s.is_cap(c))
                    .map(|c| c.mat)
                    .unwrap_or(0);
                let cap =
                    params.carrier_bond_factor as f64 * self.props[body_mat as usize].uts_pa as f64;
                if shear > cap {
                    let dmg = ((shear / cap - 1.0).min(3.0) * dt / 3e-6) as f32;
                    // The load enters at the front, so the bond lets go from the front
                    // backwards: the sabot peels off over several substeps.
                    let pen_front = pen_a.iter().cloned().fold(f64::MIN, f64::max);
                    let bonded = s.bonded_cells();
                    let s = &mut self.bodies[si];
                    for ci in bonded {
                        let c = &mut s.cells[ci];
                        let x = ((pen_front - c.a) / len).clamp(0.0, 1.0) as f32;
                        c.integ -= dmg * (2.0 - x);
                        if c.integ <= 0.0 {
                            shell_failed = true;
                        }
                    }
                }
            }
        }
        let _ = com_a;

        probe.lap(Part::Contact);
        // ---- the plate yields, cracks and flows around the nose ----
        if self.bodies[si].kind == crate::shell::BodyKind::Shell && !contacts.is_empty() {
            self.crater_response(si, nose_maxp, dt);
        }

        // ---- shear plugging ----
        if self.bodies[si].kind == crate::shell::BodyKind::Shell && !contacts.is_empty() {
            self.try_plug(si, &nose_push, dt);
        }
        probe.lap(Part::Crater);

        // ---- integrate the rigid body ----
        {
            let s = &mut self.bodies[si];
            // Contact is resistance: it can stop the body, never drive it. The force is what
            // the material bears at most; a light body is stopped by less.
            let share = s.stopping_share(force, torque, hold);
            let ke = 0.5 * (s.mass * s.vel.len2() + s.inertia * s.omega * s.omega);
            s.push = force * share;
            s.vel = s.vel + force * (share * hold / s.mass);
            s.omega += torque / s.inertia * (share * hold);
            let left = 0.5 * (s.mass * s.vel.len2() + s.inertia * s.omega * s.omega);
            s.heat_credit_j = (s.heat_credit_j + ke - left).max(0.0);
            s.vel.y -= 9.81 * dt_move;
            // An off-centre push turns speed into spin: the rim can get faster than anything
            // was, up to what the body's energy from before the push allows.
            let r = s.radius() * 1e-3;
            let rim = (2.0 * ke * (1.0 / s.mass + r * r / s.inertia)).sqrt();
            s.source_speed = s.source_speed.max(s.top_speed().min(rim));
            let old_com = s.com_world();
            let new_com = old_com + s.vel * (dt_move * 1000.0);
            s.angle += s.omega * dt_move;
            s.pos = new_com - s.body_to_world_vec(s.com);
            if nose_contact {
                s.path_mm += s.vel.len() * dt_move * 1000.0;
            }
        }

        // ---- consumed target cells ----
        let push = params.push_ahead_fraction as f64;
        let mut removed_any = false;
        let hardest = |q: &(usize, usize, f64)| (self.grid.owner[self.grid.idx(q.0, q.1)], q.2);
        let pressed = consumed
            .iter()
            .map(hardest)
            .max_by(|x, y| x.1.total_cmp(&y.1));
        if let Some((owner, pressure)) = pressed {
            self.bodies[si].ease_pushed(owner, pressure, &self.props);
        }
        for (i, j, p_cut) in consumed {
            let k = self.grid.idx(i, j);
            let m = self.grid.mat[k];
            if m == AIR {
                continue;
            }
            let tp = self.props[m as usize];
            let (vel, dir) = (self.bodies[si].vel, self.bodies[si].dir());
            let mass = self.cell_kg(k);
            let temp = self.grid.temp[k];
            let owner = self.grid.owner[k];
            let pos = self.grid.center_mm(i, j);
            self.grid.clear_cell(i, j);
            self.grid.recompute_normals(i, j, 2);
            self.report.cells_destroyed += 1;
            self.removed_since_islands += 1;
            removed_any = true;
            let s = &self.bodies[si];
            // Into the next plate: what it pushed out of the last one is a pool of its own.
            if owner > 0 && s.pool_owner > 0 && owner != s.pool_owner && s.pool_mass > 0.0 {
                let from = s.pool_owner;
                let heading = s.vel.norm();
                self.break_up_pool(si, from, heading);
            }
            if tp.woven {
                continue;
            }
            let release = p_cut / (tp.rho as f64 * tp.c as f64);
            self.bodies[si].push_ahead(mass * push, temp, m, owner, release);
            // Back-splash: a share of consumed cells throw sparks back out of the crater.
            if self.rng.f32() < 0.35 {
                // Back out of the crater, never forward into the plate.
                let spread = (self.rng.normal() as f64 * 0.7).clamp(-1.2, 1.2);
                let speed = vel.len() * (0.08 + 0.25 * self.rng.f64());
                let v = (-dir).rotate(spread) * speed;
                self.shed(
                    pos,
                    v,
                    self.bodies[si].source_speed,
                    (mass * (1.0 - push) / 0.35) as f32,
                    m,
                    temp,
                    DebrisKind::Ejecta,
                );
            }
        }
        let _ = removed_any;
        let _ = cellf;

        self.make_room(si, &cutting);

        // ---- failed shell cells (including those broken by a knock) ----
        shell_failed |= std::mem::take(&mut self.bodies[si].cracked);
        if shell_failed {
            self.fail_shell_cells(si);
        }
        if self.bodies[si].snap >= 1.0 {
            self.snap_in_two(si);
        }

        // ---- contact bookkeeping ----
        let in_contact = !contacts.is_empty();
        let owner = owner_votes
            .iter()
            .max_by_key(|v| v.1)
            .map(|v| v.0)
            .unwrap_or(0);
        self.contacts = contacts;
        if !self.bodies[si].alive {
            return;
        }
        if !chunk_of_plate {
            self.meet_plates(si, &owner_votes, &touched);
        }
        let s = &mut self.bodies[si];
        if in_contact {
            s.contact_time += dt_move;
            // Brushing loose rubble (owner 0) inside a hole is not a new plate: keep
            // judging the episode against the plate the shell is going through.
            // Likewise when it touches that plate again before it has left it (the nose broke
            // into the open and the body brushed the rim of the hole).
            if !s.in_contact
                && s.contact_owner > 0
                && (owner == 0 || (owner == s.contact_owner && s.episode_open))
            {
                s.in_contact = true;
            } else if !s.in_contact {
                s.in_contact = true;
                s.episode_open = true;
                s.contact_owner = owner;
                // The plate's own face normal where the nose touched (the grid normal of
                // a single corner cell can point anywhere at coarse resolution).
                let nose = s.nose_world();
                let face = self.shape_of(owner).map(|x| x.outward_normal_near(nose));
                let s = &mut self.bodies[si];
                s.contact_point = nose;
                s.plug_progress = 0.0;
                s.contact_normal = face.or(first_n).unwrap_or(-s.vel.norm());
                s.contact_entry = s.com_world();
                s.contact_dir = s.vel.norm();
                s.contact_speed = s.speed();
                if s.kind == crate::shell::BodyKind::Shell {
                    let (p, sp, m) = (s.nose_world(), s.speed(), s.mass);
                    let obl = first_n
                        .map(|n: V2| {
                            (-(n.dot(s.vel.norm())))
                                .clamp(-1.0, 1.0)
                                .acos()
                                .to_degrees()
                        })
                        .unwrap_or(0.0);
                    self.emit(
                        p,
                        crate::events::EventKind::Impact {
                            owner,
                            material: first_mat,
                            speed: sp,
                            energy_j: 0.5 * m * sp * sp,
                            obliquity_deg: obl,
                        },
                    );
                }
                let s = &mut self.bodies[si];
                if s.primary && self.report.first_contact_s.is_none() {
                    self.report.first_contact_s = Some(self.time);
                }
            }
            let s = &mut self.bodies[si];
            s.ever_contact = true;
            s.free_dist_mm = 0.0;
            // Stopped once it is nearly still, or once its kinetic energy could not push
            // it through even a twentieth of another cell of the plate it is touching
            // (otherwise gravity and contact jitter keep it creeping at a few m/s). Not so a
            // length of barrel that is only held at one end: it tips over, unless it is jammed.
            let creep_j = {
                let r = s.penetrator_radius() * 1e-3;
                0.05 * self.props[first_mat as usize].resist_pa as f64
                    * std::f64::consts::PI
                    * r
                    * r
                    * cell
                    * 1e-3
            };
            let s = &self.bodies[si];
            let ke = 0.5 * s.mass * s.speed() * s.speed();
            let slow = s.speed() < 1.0 || (s.speed() < 20.0 && ke < creep_j);
            let jammed = s.contact_time > JAMMED_S;
            if slow && (!s.is_length() || jammed || self.is_carried(si)) {
                let s = &mut self.bodies[si];
                let first = !std::mem::replace(&mut s.embedded, true);
                let p = s.com_world();
                let shell = s.kind == crate::shell::BodyKind::Shell;
                self.sleep_body(si);
                if shell && first {
                    self.emit(p, crate::events::EventKind::Embedded { owner });
                }
                let s = &self.bodies[si];
                // (Once: a shell that is nudged awake and stops again is still the same hit.)
                let known = self.report.interactions.last().is_some_and(|i| {
                    i.owner == owner && i.kind == crate::outcome::InteractionKind::Embedded
                });
                if s.primary && self.report.outcome.is_none() && !known {
                    let path = s.path_mm;
                    let entry = s.contact_entry;
                    self.report.interactions.push(crate::outcome::Interaction {
                        owner,
                        kind: crate::outcome::InteractionKind::Embedded,
                        entry,
                        entry_speed: 0.0,
                        exit_speed: 0.0,
                        path_mm: path,
                    });
                }
            }
        } else if s.in_contact {
            s.free_dist_mm += s.speed() * dt_move * 1000.0;
            if s.free_dist_mm > (2.0 * cell).max(6.0) {
                self.end_contact(si);
            }
        }
        self.release_pushed(si, dt_move);
        probe.lap(Part::Contact);
    }

    /// Is this a long rod that wears away as it digs (slender, its core ductile enough to flow at
    /// its nose instead of cracking)? (A piece broken off it is a chunk, and is not.)
    fn is_flowing_rod(&self, si: usize) -> bool {
        let b = &self.bodies[si];
        b.kind == crate::shell::BodyKind::Shell && b.tips.long_rod
    }

    /// Share of its full resistance with which the plate meets something of radius `r` mm that
    /// pushes on cell `k` toward `dir`. Deep inside, the steel round a hole yields out to
    /// `yield_reach` radii, held by what lies beyond. Where a free surface is nearer than that,
    /// nothing holds it there, and it gives way to less: what it takes to open a cavity of radius
    /// r in a shell of thickness h (Hill), 2 Y ln(1 + h/r) + 2/3 Y (1 - (1 + h/r)^-3). So a plate
    /// thinner than a shell is wide holds it up much less than it does a slim core.
    fn backing(&self, k: usize, dir: V2, r: f64) -> f64 {
        let cell = self.cell_mm;
        let hold = |x: f64| 2.0 * (1.0 + x).ln() + 2.0 / 3.0 * (1.0 - (1.0 + x).powi(-3));
        let most = self.params.yield_reach as f64 - 1.0;
        let own = self.props[self.grid.mat[k] as usize].resist_pa;
        let (at, n) = (self.grid.center_of(k), (most * r / cell).ceil() as usize);
        let mut h = 0.0;
        for q in 0..=n {
            let p = at + dir * (q as f64 * cell);
            let Some((i, j)) = self.grid.cell_at(p.x, p.y) else {
                break;
            };
            let q = self.grid.idx(i, j);
            let m = self.grid.mat[q];
            if m == AIR {
                break;
            }
            // (What is weaker than the plate holds it up by as much less.)
            let holds = (self.props[m as usize].resist_pa / own).min(1.0);
            h += cell * (self.grid.cover[q] * holds) as f64;
        }
        self.params.deep_k as f64 * hold((h / r).min(most)) / hold(most)
    }

    /// Note the plates body `si` touches (`votes`: owner and how many cells; `at`: one of them).
    fn meet_plates(&mut self, si: usize, votes: &[(u16, u32)], at: &[V2]) {
        for (&(owner, n), &at) in votes.iter().zip(at) {
            if n == 0 || owner == 0 {
                continue;
            }
            if let Some(m) = self.bodies[si].met.iter_mut().find(|m| m.owner == owner) {
                m.open = true;
                continue;
            }
            let Some(face) = self.shape_of(owner).map(|x| x.outward_normal_near(at)) else {
                continue;
            };
            let b = &mut self.bodies[si];
            let (entry, speed) = (b.com_world(), b.speed());
            b.met.push(Met {
                owner,
                face,
                entry,
                speed,
                open: true,
                through: None,
            });
        }
    }

    /// Area with which the flank of a round body bears on grid cell `k`, mm^2. The slice shows a
    /// line of contact, but the deeper a cylinder lies in its groove, the wider it bears on it:
    /// over the chord at that depth, up to its full width. (A cell's own frontal area is that
    /// of its strip of the nose, and the outermost strip of a disc is a sliver.)
    /// `out`: from the cell toward the body's axis.
    fn flank_area(&self, si: usize, ci: usize, k: usize, out: V2) -> f64 {
        let b = &self.bodies[si];
        let c = &b.cells[ci];
        // (On the taper of the nose the body is narrower than further back.)
        let r = b.extent.half_at[(c.ka - b.extent.ka_min) as usize].min(if c.penetrator {
            b.penetrator_radius()
        } else {
            0.5 * b.caliber_mm
        });
        let at = self.grid.center_of(k);
        let plate = self.shape_of(self.grid.owner[k]);
        let depth = plate.and_then(|p| p.ray_hit(at, out)).unwrap_or(0.0);
        let s = (depth + 0.5 * self.cell_mm).min(r);
        2.0 * (s * (2.0 * r - s)).sqrt() * self.cell_mm
    }

    /// Is there no room in grid cell `k` for another cell's material (`cover` of it), because a
    /// body is there?
    pub(crate) fn body_in_the_way(&self, k: usize, cover: f32) -> bool {
        let c = self.grid.center_of(k);
        self.bodies.iter().any(|b| {
            let r = b.radius() + 2.0 * self.cell_mm;
            b.alive
                && !b.exited
                && (b.com_world() - c).len2() <= r * r
                && b.share_of_cell(&b.frame(), c) as f32 + cover > 1.1
        })
    }

    /// Clear the plate's material out of the space body `si` has moved into. The cells ahead of
    /// it are cut by the contact; this is for the wall beside it: a body's side rarely lines up
    /// with the grid, so it covers part of a row of cells that nothing cuts. They keep what
    /// fits beside the body. The rest is squeezed into the wall; the shell has paid for it, as
    /// its frontal area is that of the round body, not of whole rows of cells.
    /// `cutting`: the cells being cut right now, in order; those are left alone.
    fn make_room(&mut self, si: usize, cutting: &[usize]) {
        let cell = self.cell_mm;
        let b = &self.bodies[si];
        let tip = b.com_world() + b.dir() * b.radius();
        let moved = (b.com_world() - b.room_made.0)
            .len()
            .max((tip - b.room_made.1).len());
        if moved < ROOM_STEP * cell || !b.alive {
            return;
        }
        self.bodies[si].room_made = (b.com_world(), tip);
        self.bodies[si].fresh_shape();
        let b = &self.bodies[si];
        let fr = b.frame();
        // Grid cells the outline runs through.
        let mut near: Vec<usize> = Vec::new();
        for &ci in &b.shape.rim {
            let c = &b.cells[ci as usize];
            let at = b.shape.place(c.a, c.b, cell);
            let p = fr.pos + fr.d * at.x + fr.p * at.y;
            for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                let q = p + (fr.d * x + fr.p * y) * cell;
                if let Some((i, j)) = self.grid.cell_at(q.x, q.y) {
                    let k = self.grid.idx(i, j);
                    if self.grid.mat[k] != AIR {
                        near.push(k);
                    }
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        for k in near {
            let (i, j) = self.grid.ij(k);
            let room = 1.0 - self.bodies[si].share_of_cell(&fr, self.grid.center_mm(i, j)) as f32;
            let (cover, eat) = (self.grid.cover[k], self.grid.eat[k]);
            let being_cut = cutting.binary_search(&k).is_ok();
            if being_cut || cover * (1.0 - eat) <= room {
                continue;
            }
            if eat > 0.0 && room >= 0.1 {
                // Cut part of the way, then passed by.
                self.grid.eat[k] = 1.0 - room / cover;
                self.grid.touch(i, j);
                continue;
            }
            if room < 0.1 {
                self.grid.clear_cell(i, j);
                self.removed_since_islands += 1;
            } else {
                self.grid.cover[k] = room;
                self.grid.touch(i, j);
            }
            self.grid.recompute_normals(i, j, 1);
        }
    }

    /// Remove failed shell cells (as fragments), and
    /// split the shell into separate bodies if it broke apart.
    pub(crate) fn fail_shell_cells(&mut self, si: usize) {
        let mut failed: Vec<usize> = Vec::new();
        for (ci, c) in self.bodies[si].cells.iter().enumerate() {
            if c.alive && c.integ <= 0.0 {
                failed.push(ci);
            }
        }
        if failed.is_empty() {
            return;
        }
        let mut in_one_piece = self.bodies[si].joined;
        for &ci in &failed {
            let source = self.bodies[si].source_speed;
            let (pos, vel, mass, mat, temp, brit) = {
                let s = &self.bodies[si];
                let c = &s.cells[ci];
                let p = s.cell_world(c);
                (
                    p,
                    s.point_vel(p),
                    c.mass,
                    c.mat,
                    c.temp,
                    self.props[c.mat as usize].brittleness,
                )
            };
            self.bodies[si].cells[ci].alive = false;
            in_one_piece &= self.bodies[si].loss_is_harmless(ci);
            let jitter = V2::new(self.rng.normal() as f64, self.rng.normal() as f64)
                * (20.0 + 60.0 * brit as f64);
            if self.squash(si, ci) {
                continue;
            }
            // Eroded shell cells carry the heat the contact work put in them.
            let (temp, kind) = if self.bodies[si].kind == crate::shell::BodyKind::Shell {
                (temp, DebrisKind::ShellFragment)
            } else {
                (temp, DebrisKind::Ejecta)
            };
            // (Against armor the plate holds the cells back and throws them about; a piece
            // cracking in the open sheds them at the speed they had, keeping momentum and energy.)
            let v = if self.bodies[si].in_contact {
                scatter(vel * 0.9, jitter, vel.len())
            } else {
                vel
            };
            self.shed(pos, v, source, mass as f32, mat, temp, kind);
        }
        if in_one_piece {
            self.bodies[si].recompute_after_loss(&failed);
            return;
        }
        self.part_body(si);
    }

    /// What is left of body `si` may no longer hang together: make each piece a body of its own.
    pub(crate) fn part_body(&mut self, si: usize) {
        let cells_len = self.bodies[si].cells.len();
        let mut comp = vec![u32::MAX; cells_len];
        let mut comps: Vec<(f64, f64, Vec<usize>)> = Vec::new(); // (pen mass, mass, cells)
        let mut stack = Vec::new();
        for start in 0..cells_len {
            if !self.bodies[si].cells[start].alive || comp[start] != u32::MAX {
                continue;
            }
            let id = comps.len() as u32;
            let mut list = Vec::new();
            let (mut pm, mut m) = (0.0, 0.0);
            comp[start] = id;
            stack.push(start);
            while let Some(q) = stack.pop() {
                list.push(q);
                let c = &self.bodies[si].cells[q];
                m += c.mass;
                if c.penetrator {
                    pm += c.mass;
                }
                for (da, db) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                    if let Some(n) = self.bodies[si].lattice.get(c.ka + da, c.kb + db)
                        && self.bodies[si].cells[n].alive
                        && comp[n] == u32::MAX
                    {
                        comp[n] = id;
                        stack.push(n);
                    }
                }
            }
            comps.push((pm, m, list));
        }
        // (One piece, or about to be: the others are split off.)
        self.bodies[si].joined = true;
        self.split_body(si, comps);
    }

    /// Snap body `si` across its centre of mass. A tough shell parts in a clean crack; a
    /// brittle one shatters there, over a length that goes with its width and with how far
    /// the load was past what it can bear. Either way the bending is relieved: each piece starts again without the load that broke the whole.
    fn snap_in_two(&mut self, si: usize) {
        let (mat, cell) = (self.bodies[si].extent.pen_mat, self.cell_mm);
        let brit = mat.map_or(0.0, |m| self.props[m as usize].brittleness as f64);
        let b = &mut self.bodies[si];
        (b.snap, b.bend_filt) = (0.0, 0.0);
        let at = b.com.x;
        let half = self.params.snap_crush as f64 * brit * b.snap_over * b.penetrator_radius();
        for c in b.cells.iter_mut().filter(|c| c.alive && c.penetrator) {
            let (lo, hi) = (c.a - 0.5 * cell, c.a + 0.5 * cell);
            let within = (hi.min(at + half) - lo.max(at - half)).max(0.0) / cell;
            c.integ -= within as f32;
        }
        self.fail_shell_cells(si);
        let b = &mut self.bodies[si];
        if !b.alive {
            return;
        }
        let mut halves = vec![(0.0, 0.0, Vec::new()), (0.0, 0.0, Vec::new())];
        for (ci, c) in b.cells.iter().enumerate().filter(|(_, c)| c.alive) {
            let (pen, mass, cells) = &mut halves[(c.a > at) as usize];
            *pen += if c.penetrator { c.mass } else { 0.0 };
            *mass += c.mass;
            cells.push(ci);
        }
        halves.retain(|h| !h.2.is_empty());
        // (Either half may be in several pieces by now: look when it next loses a cell.)
        b.joined = false;
        self.split_body(si, halves);
    }

    /// Make the pieces `comps` of body `si` (penetrator mass, mass, cells) bodies of their
    /// own, or debris if they are small. The most forward large one carries on as `si`.
    fn split_body(&mut self, si: usize, comps: Vec<(f64, f64, Vec<usize>)>) {
        if comps.len() > 1 {
            // Keep the component with the most penetrator (then mass) in this body.
            let keep = (0..comps.len())
                .max_by(|&a, &b| {
                    comps[a]
                        .0
                        .partial_cmp(&comps[b].0)
                        .unwrap()
                        .then(comps[a].1.partial_cmp(&comps[b].1).unwrap())
                        .then(b.cmp(&a))
                })
                .unwrap();
            // A shell that snaps into comparable pieces carries on with its front piece
            // (the rear one is what gets stopped), so that is the one the shot follows.
            let front = |ix: usize| {
                comps[ix]
                    .2
                    .iter()
                    .map(|&q| self.bodies[si].cells[q].a)
                    .fold(f64::MIN, f64::max)
            };
            let keep = (0..comps.len())
                .filter(|&ix| comps[ix].0 > 0.0 && comps[ix].0 >= 0.6 * comps[keep].0)
                .max_by(|&a, &b| front(a).partial_cmp(&front(b)).unwrap().then(b.cmp(&a)))
                .unwrap_or(keep);
            let total0: f64 = self.bodies[si].cells.iter().map(|c| c.mass).sum();
            // The one with most of its base, where a fuze is.
            let base = {
                let at = |q: &usize| self.bodies[si].cells[*q].a;
                let all = comps.iter().flat_map(|c| &c.2);
                let rear = all.map(at).fold(f64::MAX, f64::min) + BASE_MM;
                let of_base = |ix: usize| comps[ix].2.iter().filter(|q| at(q) < rear).count();
                (0..comps.len())
                    .rev()
                    .max_by_key(|&ix| of_base(ix))
                    .unwrap()
            };
            for (idx, (_, m, list)) in comps.iter().enumerate() {
                if idx == keep {
                    continue;
                }
                if *m > 0.03 * total0 && list.len() >= 4 {
                    // Becomes its own rigid body.
                    let mut nb_body = self.bodies[si].clone();
                    for c in nb_body.cells.iter_mut() {
                        c.alive = false;
                    }
                    for &q in list {
                        nb_body.cells[q].alive = true;
                    }
                    nb_body.primary = false;
                    nb_body.plug = false;
                    nb_body.embedded = false;
                    nb_body.kind = crate::shell::BodyKind::Chunk;
                    nb_body.in_contact = false;
                    nb_body.drop_rubble();
                    nb_body.nose_load = Default::default();
                    nb_body.recompute_mass();
                    for &q in list {
                        self.bodies[si].cells[q].alive = false;
                    }
                    // (A piece of something that burns goes on burning, for as long as that had
                    // left, with its share of the fuel.)
                    let share = nb_body.mass / self.bodies[si].mass.max(1e-12);
                    let whole = self.bodies[si].id;
                    // (A piece of the shot is the shot's, wherever it breaks.)
                    let was = self.marks.begin(self.marks.on || self.marks.body(whole));
                    self.add_body(nb_body);
                    self.marks.end(was, false);
                    let piece = self.bodies.last().expect("it was just added").id;
                    self.arm_fuze(si);
                    self.fuzes.pass_on(whole, piece, idx == base);
                    self.fire.split_off(whole, piece, share);
                } else {
                    for &q in list {
                        let (pos, vel, mass, mat, temp) = {
                            let s = &self.bodies[si];
                            let c = &s.cells[q];
                            let p = s.cell_world(c);
                            (p, s.point_vel(p), c.mass, c.mat, c.temp)
                        };
                        self.bodies[si].cells[q].alive = false;
                        let jitter =
                            V2::new(self.rng.normal() as f64, self.rng.normal() as f64) * 30.0;
                        let source = self.bodies[si].source_speed;
                        self.shed(
                            pos,
                            scatter(vel, jitter, vel.len()),
                            source,
                            mass as f32,
                            mat,
                            temp,
                            DebrisKind::ShellFragment,
                        );
                    }
                }
            }
        }
        self.bodies[si].recompute_mass();
    }
}
