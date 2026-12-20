//! Shells: data -> cells at the sim resolution, and the rigid body that carries them.
//!
//! 2.5D: the cells are a 2D slice through the shell axis, but every cell carries the real
//! 3D mass and frontal area of the strip of the body of revolution it represents (the
//! chord of the circular cross-section integrated over the cell width). Summed over a
//! column the areas give pi r^2 at any resolution.

use crate::data::{GameData, MatId, ShellDef};
use crate::geom::V2;

#[derive(Clone, Debug)]
pub struct ShellCell {
    /// Body-frame position (mm): a along the axis (nose toward +a), b lateral.
    pub a: f64,
    pub b: f64,
    /// Integer lattice coordinates (for connectivity).
    pub ka: i32,
    pub kb: i32,
    pub mat: MatId,
    pub mass: f64,
    /// Frontal 3D area represented by this cell, mm^2.
    pub area_mm2: f64,
    pub penetrator: bool,
    pub integ: f32,
    pub temp: f32,
    pub alive: bool,
    /// Plate the material came from (0 for shell material).
    pub owner: u16,
    /// Share of the cell's original mass melted off its surface (0..1).
    pub melted: f32,
    /// Share of the cell's slice area that is material (plate edge cells carry their
    /// grid coverage into a chunk and back).
    pub cover: f32,
}

impl ShellCell {
    /// Where its leading face is, from its centre along the way it moves, mm: half a cell
    /// ahead, or further back once it has worn.
    pub fn face_mm(&self, cell: f64) -> f64 {
        (self.integ.clamp(0.0, 1.0) as f64 - 0.5) * cell
    }
    /// Slice area of material this cell stands for, in cells (coverage less what has
    /// melted off).
    pub fn slice_area(&self) -> f32 {
        self.cover * (1.0 - self.melted)
    }
}

/// Strip integral of a circle of radius r: area of the part of the disc with lateral
/// coordinate in [y0, y1].
pub fn strip_area(r: f64, y0: f64, y1: f64) -> f64 {
    if r <= 0.0 {
        return 0.0;
    }
    let a = y0.clamp(-r, r);
    let b = y1.clamp(-r, r);
    if b <= a {
        return 0.0;
    }
    let f = |y: f64| y * (r * r - y * y).max(0.0).sqrt() + r * r * (y / r).clamp(-1.0, 1.0).asin();
    f(b) - f(a)
}

struct Profile {
    cols: usize,
    rows: usize,
    length: f64,
    caliber: f64,
    chars: Vec<Vec<char>>,
    r_outer: Vec<f64>,
    r_pen: Vec<f64>,
}

impl Profile {
    fn new(def: &ShellDef) -> Self {
        let chars: Vec<Vec<char>> = def.layout.iter().map(|r| r.chars().collect()).collect();
        let rows = chars.len();
        let cols = chars[0].len();
        let row_h = def.caliber_mm / rows as f64;
        let mut r_outer = vec![0.0; cols];
        let mut r_pen = vec![0.0; cols];
        for c in 0..cols {
            for (r, row) in chars.iter().enumerate() {
                let ch = row[c];
                if ch == '.' {
                    continue;
                }
                let y = def.caliber_mm * 0.5 - (r as f64 + 0.5) * row_h;
                let ext = y.abs() + row_h * 0.5;
                r_outer[c] = f64::max(r_outer[c], ext);
                if def.legend_for(ch).is_some_and(|e| e.penetrator) {
                    r_pen[c] = f64::max(r_pen[c], ext);
                }
            }
        }
        Profile {
            cols,
            rows,
            length: def.length_mm,
            caliber: def.caliber_mm,
            chars,
            r_outer,
            r_pen,
        }
    }
    fn col(&self, a: f64) -> Option<usize> {
        if a < 0.0 || a >= self.length {
            return None;
        }
        Some(((a / self.length) * self.cols as f64) as usize)
    }
    fn ch(&self, a: f64, b: f64) -> char {
        let Some(c) = self.col(a) else { return '.' };
        let r = ((self.caliber * 0.5 - b) / self.caliber * self.rows as f64).floor();
        if r < 0.0 || r >= self.rows as f64 {
            return '.';
        }
        self.chars[r as usize][c]
    }
}

/// Where the front of each lateral strip of a new shell really is. The cells can only end at
/// whole steps, and the coarser the cells, the steeper those make a nearly flat nose.
#[derive(Clone, Default)]
pub struct Tips {
    /// By strip, of the whole shell and of its penetrator: the lattice place of the foremost
    /// cell, and how far ahead of that cell's own face the surface is on average, mm.
    front: [Vec<(i32, f64)>; 2],
    /// What the cap over its nose is made of, if it has one.
    pub(crate) cap: Option<MatId>,
    /// It is a long rod that wears away as it digs (`calibration::is_long_rod`).
    pub(crate) long_rod: bool,
    /// It is a squash head: a soft case round putty, made to squash flat on the armor.
    pub(crate) squash: bool,
}

/// (As derived, but a cap is only mentioned where there is one: golden runs hash this text.)
impl std::fmt::Debug for Tips {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Tips {
            front,
            cap,
            long_rod,
            squash,
        } = self;
        let mut s = f.debug_struct("Tips");
        s.field("front", front);
        if let Some(cap) = cap {
            s.field("cap", cap);
        }
        if *long_rod {
            s.field("long_rod", long_rod);
        }
        if *squash {
            s.field("squash", squash);
        }
        s.finish()
    }
}

/// Material of a shell's cap.
pub(crate) fn cap_of(def: &ShellDef, data: &GameData) -> Option<MatId> {
    let e = def.legend.iter().find(|e| e.cap)?;
    data.material_id(&e.material)
}

impl Tips {
    fn new(def: &ShellDef, data: &GameData, cells: &[ShellCell], cell_mm: f64) -> Self {
        let prof = Profile::new(def);
        let (na, nb) = lattice_size(def, cell_mm);
        let col_mm = prof.length / prof.cols as f64;
        let strip = |kb: i32, pen: bool| {
            let mine = cells
                .iter()
                .filter(|c| c.kb == kb && (c.penetrator || !pen));
            let ka = mine.map(|c| c.ka).max()?;
            let r = if pen { &prof.r_pen } else { &prof.r_outer };
            // The drawing's outline at places across the strip.
            let b = (kb as f64 - (nb - 1) as f64 * 0.5) * cell_mm;
            let (mut sum, mut n) = (0.0, 0);
            for s in 0..16 {
                let y = (b + ((s as f64 + 0.5) / 16.0 - 0.5) * cell_mm).abs();
                if let Some(c) = r.iter().rposition(|r| *r > y) {
                    sum += (c + 1) as f64 * col_mm;
                    n += 1;
                }
            }
            let face = def.length_mm * 0.5 + (ka as f64 - na as f64 * 0.5 + 1.0) * cell_mm;
            Some((ka, if n > 0 { sum / n as f64 - face } else { 0.0 }))
        };
        let all = |pen| {
            let each = (0..nb).map(|kb| strip(kb, pen).unwrap_or((i32::MIN, 0.0)));
            each.collect()
        };
        Tips {
            front: [all(false), all(true)],
            cap: cap_of(def, data),
            long_rod: crate::calibration::is_long_rod(data, def),
            squash: def.fuze.is_some_and(|f| f.squash),
        }
    }

    /// Is cell `c` the foremost one of its strip as the shell was drawn?
    pub(crate) fn is_drawn_tip(&self, c: &ShellCell) -> bool {
        let strip = &self.front[c.penetrator as usize];
        let at = usize::try_from(c.kb).ok().and_then(|q| strip.get(q));
        at.is_some_and(|&(ka, _)| ka == c.ka)
    }

    /// How far ahead of the centre of cell `c` the surface is, mm. The foremost cell of a strip
    /// ends where the drawing does, and any cell where it has worn back to.
    pub(crate) fn face(&self, c: &ShellCell, cell_mm: f64) -> f64 {
        let strip = &self.front[c.penetrator as usize];
        let at = usize::try_from(c.kb).ok();
        let worn = c.face_mm(cell_mm);
        match at.and_then(|q| strip.get(q)) {
            Some(&(ka, off)) if ka == c.ka && off > 0.0 => worn + off,
            Some(&(ka, off)) if ka == c.ka => worn.min(0.5 * cell_mm + off),
            _ => worn,
        }
    }
}

/// Cells along and across a shell.
fn lattice_size(def: &ShellDef, cell_mm: f64) -> (i32, i32) {
    let n = |mm: f64| (mm / cell_mm).ceil().max(1.0) as i32;
    (n(def.length_mm), n(def.caliber_mm))
}

/// Build the shell's cells at a given cell size. Positions are relative to the centre of
/// mass. Returns (cells, total mass, transverse moment of inertia kg m^2).
/// The painted outside of a fresh round (visual only): each cell of its outline, by lattice
/// coordinates, with the colour of the paint band it lies in. The driving band (bare metal) and
/// cells no band covers are left out.
pub fn painted_skin(
    def: &ShellDef,
    data: &GameData,
    cell_mm: f64,
) -> std::collections::BTreeMap<(i32, i32), (f32, f32, f32)> {
    let mut out = std::collections::BTreeMap::new();
    if def.paint.is_empty() {
        return out;
    }
    let cells = build_cells(def, data, cell_mm);
    let there: std::collections::BTreeSet<(i32, i32)> =
        cells.iter().map(|c| (c.ka, c.kb)).collect();
    let bare = def
        .profile
        .as_ref()
        .and_then(|p| p.band)
        .and_then(|b| def.legend_for(b.ch))
        .and_then(|e| data.material_id(&e.material));
    let (na, nb) = lattice_size(def, cell_mm);
    // The air outside it, from the edge of the lattice in (a hollow inside is not outside).
    let mut outside = std::collections::BTreeSet::new();
    let mut todo = vec![(-1, -1)];
    while let Some((a, b)) = todo.pop() {
        if a < -1 || b < -1 || a > na || b > nb || there.contains(&(a, b)) {
            continue;
        }
        if outside.insert((a, b)) {
            todo.extend([(a + 1, b), (a - 1, b), (a, b + 1), (a, b - 1)]);
        }
    }
    for c in &cells {
        let (ka, kb) = (c.ka, c.kb);
        let edge = [(0, 1), (0, -1), (1, 0), (-1, 0)]
            .iter()
            .any(|(da, db)| outside.contains(&(ka + da, kb + db)));
        if !edge || Some(c.mat) == bare {
            continue;
        }
        let a = def.length_mm * 0.5 + (ka as f64 - (na - 1) as f64 * 0.5) * cell_mm;
        if let Some(p) = def
            .paint
            .iter()
            .rev()
            .find(|p| a >= p.from_mm && a <= p.to_mm)
        {
            out.insert((ka, kb), p.colour);
        }
    }
    out
}

pub fn build_cells(def: &ShellDef, data: &GameData, cell_mm: f64) -> Vec<ShellCell> {
    let prof = Profile::new(def);
    // Frontal area belongs to the whole lateral strip: in 3D the strip at lateral b
    // reaches back over the nose at larger out-of-plane offsets, so every cell of a
    // column carries the strip area of the full body radius (penetrator part and
    // carrier part separately). Mass still follows the local volume.
    let r_pen_max = prof.r_pen.iter().cloned().fold(0.0, f64::max);
    let r_out_max = prof.r_outer.iter().cloned().fold(0.0, f64::max);
    let (na, nb) = lattice_size(def, cell_mm);
    let mut cells = Vec::new();
    // (The legend entry of each cell whose part has a weight of its own.)
    let mut fixed: Vec<Option<char>> = Vec::new();
    const SUB: usize = 4;
    for ka in 0..na {
        let a = def.length_mm * 0.5 + (ka as f64 - (na - 1) as f64 * 0.5) * cell_mm;
        for kb in 0..nb {
            let b = (kb as f64 - (nb - 1) as f64 * 0.5) * cell_mm;
            let (y0, y1) = (b - cell_mm * 0.5, b + cell_mm * 0.5);
            let mut area_pen = 0.0;
            let mut area_out = 0.0;
            let mut n = 0.0;
            let mut r_pen_c: f64 = 0.0;
            let mut r_out_c: f64 = 0.0;
            for s in 0..SUB {
                let aa = a - cell_mm * 0.5 + (s as f64 + 0.5) * cell_mm / SUB as f64;
                n += 1.0;
                if let Some(c) = prof.col(aa) {
                    area_pen += strip_area(prof.r_pen[c], y0, y1);
                    area_out += strip_area(prof.r_outer[c], y0, y1);
                    r_pen_c = r_pen_c.max(prof.r_pen[c]);
                    r_out_c = r_out_c.max(prof.r_outer[c]);
                }
            }
            area_pen /= n;
            area_out /= n;
            let (penetrator, area, ch) = if area_pen > 1e-6 {
                let bb = b.clamp(-(r_pen_c * 0.95), r_pen_c * 0.95);
                (
                    true,
                    area_pen,
                    prof.ch(a.clamp(0.0, def.length_mm - 1e-6), bb),
                )
            } else if area_out > 1e-6 {
                let mut ch = prof.ch(a.clamp(0.0, def.length_mm - 1e-6), b);
                if ch == '.' {
                    // Partially covered edge cell: look toward the axis.
                    let bb = b.clamp(-(r_out_c * 0.95), r_out_c * 0.95);
                    ch = prof.ch(a.clamp(0.0, def.length_mm - 1e-6), bb);
                    // A hollow (e.g. windscreen cavity) at the cell centre stays hollow.
                    if prof.ch(a.clamp(0.0, def.length_mm - 1e-6), b * 0.5) == '.'
                        && b.abs() < r_out_c * 0.5
                    {
                        ch = '.';
                    }
                }
                (false, area_out - area_pen, ch)
            } else {
                continue;
            };
            if ch == '.' {
                continue;
            }
            let Some(entry) = def.legend_for(ch) else {
                continue;
            };
            // A penetrator-region cell whose char is not a penetrator char counts as body.
            let penetrator = penetrator && entry.penetrator;
            let mat = data.material_id(&entry.material).expect("validated");
            let rho = data.mat(mat).density as f64;
            let mass = rho * area * cell_mm * 1e-9;
            let pen_strip = strip_area(r_pen_max, y0, y1);
            fixed.push(entry.kg.map(|_| entry.ch));
            // (What a cap meets it passes on to the nose behind it, over its whole width.)
            let frontal = if penetrator {
                pen_strip
            } else if entry.cap {
                strip_area(r_out_max, y0, y1)
            } else {
                (strip_area(r_out_max, y0, y1) - pen_strip)
                    .max(strip_area(r_out_max, y0, y1) * 0.25)
            };
            cells.push(ShellCell {
                a,
                b,
                ka,
                kb,
                mat,
                mass,
                area_mm2: frontal,
                melted: 0.0,
                cover: 1.0,
                penetrator,
                integ: 1.0,
                temp: crate::grid::AMBIENT_K,
                alive: true,
                owner: 0,
            });
        }
    }
    // Parts with a weight of their own get it.
    let mut fixed_kg = 0.0;
    for e in def.legend.iter() {
        let Some(kg) = e.kg else { continue };
        let mine = |n: &usize| fixed[*n] == Some(e.ch);
        let has: f64 = (0..cells.len()).filter(mine).map(|n| cells[n].mass).sum();
        for n in (0..cells.len()).filter(mine) {
            cells[n].mass *= kg / has.max(1e-12);
        }
        // (A part too small to get a cell at this size leaves its weight to the others.)
        if has > 0.0 {
            fixed_kg += kg;
        }
    }
    // Normalise the rest to the data's total mass while keeping the penetrator's
    // geometric 3D mass (the rest of the mass is carrier / body).
    let total = def.mass_kg - fixed_kg;
    let free: Vec<usize> = (0..cells.len()).filter(|&n| fixed[n].is_none()).collect();
    let (pen, body): (Vec<usize>, Vec<usize>) = free.iter().partition(|&&n| cells[n].penetrator);
    let m_pen: f64 = pen.iter().map(|&n| cells[n].mass).sum();
    let m_body: f64 = body.iter().map(|&n| cells[n].mass).sum();
    let (s, which) = if m_body <= 1e-12 || m_pen >= total * 0.95 {
        (total / (m_pen + m_body), &free)
    } else {
        ((total - m_pen) / m_body, &body)
    };
    for &n in which {
        cells[n].mass *= s;
    }
    // Re-centre on the centre of mass.
    let m: f64 = cells.iter().map(|c| c.mass).sum();
    let ca = cells.iter().map(|c| c.a * c.mass).sum::<f64>() / m;
    let cb = cells.iter().map(|c| c.b * c.mass).sum::<f64>() / m;
    for c in &mut cells {
        c.a -= ca;
        c.b -= cb;
    }
    cells
}

/// How deep (in lattice steps) below the body surface a cell can still be touching.
pub const SURFACE_DEPTH: i32 = 4;

/// Cached rigid transform of a body.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub pos: V2,
    pub d: V2,
    pub p: V2,
    pub com: V2,
    pub vel: V2,
    pub omega: f64,
}

impl Frame {
    #[inline]
    pub fn world(&self, c: &ShellCell) -> V2 {
        V2::new(
            self.pos.x + self.d.x * c.a + self.p.x * c.b,
            self.pos.y + self.d.y * c.a + self.p.y * c.b,
        )
    }
    #[inline]
    pub fn point_vel(&self, w: V2) -> V2 {
        let r = (w - self.com) * 1e-3;
        self.vel + r.perp() * self.omega
    }
    /// World point to body-frame (a, b).
    #[inline]
    pub fn local(&self, w: V2) -> (f64, f64) {
        let r = w - self.pos;
        (r.dot(self.d), r.dot(self.p))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    /// A fired shell (or the main piece of one).
    Shell,
    /// Detached material: plugs, plate pieces, shell fragments.
    Chunk,
}

/// No cell at this place (see `BodyShape::occ`).
const NO_CELL: u32 = u32::MAX;

/// A body's cells as an occupancy grid in its own frame, for collisions with other
/// bodies and debris.
#[derive(Clone, Debug, Default)]
pub struct BodyShape {
    amin: f64,
    bmin: f64,
    na: usize,
    nb: usize,
    /// Index of the live cell at each place, or `NO_CELL`.
    occ: Vec<u32>,
    /// Cells on the outline (a lattice neighbour is missing).
    pub rim: Vec<u32>,
    /// Distance from the centre of mass to the farthest cell centre, mm.
    radius: f64,
}

impl BodyShape {
    /// Is the body-frame point (a, b) inside a live cell?
    #[inline]
    pub fn contains(&self, a: f64, b: f64, cell: f64) -> bool {
        self.cell_at(a, b, cell).is_some()
    }
    /// The live cell at a place in the body frame.
    fn cell_at(&self, a: f64, b: f64, cell: f64) -> Option<usize> {
        let ia = ((a - self.amin) / cell + 0.5).floor();
        let ib = ((b - self.bmin) / cell + 0.5).floor();
        if ia < 0.0 || ib < 0.0 || ia as usize >= self.na || ib as usize >= self.nb {
            return None;
        }
        let ci = self.occ[ib as usize * self.na + ia as usize];
        (ci != NO_CELL).then_some(ci as usize)
    }
    /// Centre of the place in the occupancy grid that body-frame point (a, b) falls into. (In
    /// a bent shell the cells no longer sit exactly on it.)
    pub(crate) fn place(&self, a: f64, b: f64, cell: f64) -> V2 {
        let snap = |x: f64, min: f64| min + ((x - min) / cell).round() * cell;
        V2::new(snap(a, self.amin), snap(b, self.bmin))
    }
    /// Cells across the body, perpendicular to its axis.
    pub fn width_cells(&self) -> usize {
        self.nb
    }
}

/// Where each cell of a body sits in its lattice. Cells never change lattice place.
#[derive(Clone, Debug, Default)]
pub struct Lattice {
    amin: i32,
    bmin: i32,
    na: i32,
    nb: i32,
    /// Cell index per place; u32::MAX where there never was a cell.
    cell: Vec<u32>,
}

impl Lattice {
    fn new(cells: &[ShellCell]) -> Self {
        let (mut amin, mut amax, mut bmin, mut bmax) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for c in cells {
            amin = amin.min(c.ka);
            amax = amax.max(c.ka);
            bmin = bmin.min(c.kb);
            bmax = bmax.max(c.kb);
        }
        if cells.is_empty() {
            return Self::default();
        }
        let (na, nb) = (amax - amin + 1, bmax - bmin + 1);
        let mut l = Self {
            amin,
            bmin,
            na,
            nb,
            cell: vec![u32::MAX; (na * nb) as usize],
        };
        for (ci, c) in cells.iter().enumerate() {
            l.cell[((c.ka - amin) * nb + c.kb - bmin) as usize] = ci as u32;
        }
        l
    }

    /// The cell at lattice place (ka, kb), dead or alive.
    #[inline]
    pub fn get(&self, ka: i32, kb: i32) -> Option<usize> {
        let (a, b) = (ka - self.amin, kb - self.bmin);
        if a < 0 || b < 0 || a >= self.na || b >= self.nb {
            return None;
        }
        let c = self.cell[(a * self.nb + b) as usize];
        (c != u32::MAX).then_some(c as usize)
    }
}

/// Extents and first materials of a body's live cells, read many times every substep.
/// Kept up to date by `recompute_mass` and `recompute_motion`.
#[derive(Clone, Debug, Default)]
pub struct Extent {
    /// Rearmost and foremost cell centre along the axis, mm.
    pub tail_a: f64,
    pub nose_a: f64,
    /// Radius of the penetrator, mm: that of a disc with the frontal area of its live
    /// columns, so it does not depend on how the cells happen to line up with its sides.
    /// (For a piece of plate, its half width.)
    pub pen_r: f64,
    /// Largest distance of a penetrator cell's edge from the axis through the centre of
    /// mass, mm: how far out its cells reach.
    pub half_width: f64,
    /// Frontal area of the penetrator in each lateral column, from `kb_min` up, mm^2.
    pen_area: Vec<f64>,
    /// Foremost cell of each lateral column, from column `kb_min` up.
    pub front: Vec<f64>,
    pub kb_min: i32,
    /// Half the width of the body at each lattice place along the axis, from `ka_min` up, mm.
    pub half_at: Vec<f64>,
    pub ka_min: i32,
    /// Material of the first live cell, and of the first live penetrator cell.
    pub mat: MatId,
    pub pen_mat: Option<MatId>,
    /// Some live cells are part of neither the penetrator nor a cap on it.
    pub carrier: bool,
}

/// A rigid body made of cells: a shell, a broken-off piece of one, or a chunk of plate.
#[derive(Clone, Debug)]
pub struct Body {
    /// Never reused within one world (set by the sim).
    pub id: u32,
    pub kind: BodyKind,
    /// Time spent in contact (s), used to settle slow chunks.
    pub contact_time: f64,
    pub shell_id: String,
    pub caliber_mm: f64,
    pub cells: Vec<ShellCell>,
    /// World position of the body-frame origin, mm.
    pub pos: V2,
    /// Axis direction, radians.
    pub angle: f64,
    /// Centre-of-mass velocity, m/s.
    pub vel: V2,
    /// rad/s
    pub omega: f64,
    /// Centre of mass in body frame, mm.
    pub com: V2,
    pub mass: f64,
    /// kg m^2
    pub inertia: f64,
    pub pen_mass: f64,
    pub initial_pen_mass: f64,
    pub alive: bool,
    pub primary: bool,
    /// At rest: not integrated and held in place until something hits it hard enough or
    /// takes away what it rests on. It stays a rigid body (see `rest.rs`).
    pub asleep: bool,
    pub exited: bool,
    /// A shear plug punched out whole (it never settles into the grid, whatever its size).
    pub plug: bool,
    /// Has come to a stop inside a plate (so waking and stopping again is not reported twice).
    pub embedded: bool,
    /// Time spent nearly still while touching something, s.
    pub rest_time: f64,
    /// Touched the ground or another body this step.
    pub touching: bool,
    /// Some cells are above ambient temperature (the body still has to cool).
    pub hot: bool,
    /// Size of one lattice cell, mm.
    pub cell_mm: f64,
    /// Outline and occupancy in the body frame, rebuilt with the mass.
    pub shape: BodyShape,
    /// The cells have moved (bending) since `shape` was built.
    pub(crate) shape_stale: bool,
    pub lattice: Lattice,
    /// The true outline of its nose, for a fired shell.
    pub tips: std::sync::Arc<Tips>,
    /// The live cells are known to hang together (a shell may be built with stray cells).
    pub joined: bool,
    /// Per cell: it is in `surface`.
    pub(crate) near_surface: Vec<bool>,
    pub extent: Extent,
    /// Some live cell may have no integrity left and must be broken off.
    pub cracked: bool,
    // Outcome tracking.
    pub in_contact: bool,
    pub contact_owner: u16,
    /// The contact with plate `contact_owner` has not been judged yet (it has neither
    /// gone through nor glanced off).
    pub episode_open: bool,
    pub contact_entry: V2,
    /// The plates it has met, in order.
    pub met: Vec<Met>,
    /// It has got inside a tank (its centre of mass was in there, with armor all round): its
    /// speed as it was first found there.
    pub inside: Option<f64>,
    /// Where that was last looked into.
    pub(crate) looked_at: V2,
    pub contact_dir: V2,
    pub contact_speed: f64,
    pub free_dist_mm: f64,
    pub path_mm: f64,
    /// Plate material pushed ahead of the nose (kg) and its temperature.
    pub pool_mass: f64,
    pub pool_temp: f32,
    pub pool_mat: MatId,
    /// Mean speed its pressure will give it when it lets go, m/s.
    pub pool_release: f64,
    /// Plate it was cut from.
    pub pool_owner: u16,
    /// Rubble on its way out: the pool, broken into pieces as the nose breaks through.
    pub pushed: Vec<crate::pushed::Pushed>,
    /// Contact heat owed to the crater wall this substep, J (spent by the crater response).
    pub heat_wall_j: f64,
    /// Kinetic energy that the contact has taken from it and that has not turned into heat yet, J,
    /// and how much heat the last step asked for.
    pub heat_credit_j: f64,
    pub heat_asked_j: f64,
    /// Molten shell material not yet thrown off as droplets, kg.
    pub molten_kg: f64,
    pub ever_contact: bool,
    /// Low-pass filtered side-load bending moment, N m (a shell responds on the
    /// time a stress wave needs to cross it, not to per-substep contact noise).
    pub bend_filt: f64,
    /// How far a crack across the body has run (0..1); it snaps in two there at 1.
    pub snap: f64,
    /// How far cracks through its nose have run (0..1), from hitting something too hard for it; the
    /// nose goes to pieces at 1.
    pub nose_crack: f64,
    /// Bending stress over strength, less 1, when the crack last grew.
    pub snap_over: f64,
    /// Cells within two lattice steps of the body's surface: the only ones that can
    /// touch anything. Rebuilt whenever cells are lost.
    pub surface: Vec<u32>,
    /// Largest contact/impact force on the body this step (N) and where it acted;
    /// drives chunk fracture. Reset every step.
    pub load_force: V2,
    pub load_at: V2,
    /// The same of the hardest hit by another shell (on shells only).
    pub strike: (V2, V2),
    /// The way out of the last body it ran into (on the fired shell only).
    pub knocked: Option<V2>,
    /// Force of the plate on the body in its last step, N (zero when it touches none).
    /// Only read for display.
    pub push: V2,
    /// Speed of the body's fastest point before this step's contact forces (and after any
    /// knock from another body), m/s: the most it can give a piece that breaks off it.
    pub source_speed: f64,
    /// Time since the current grid contact began (0 when not touching), s.
    pub touch_time: f64,
    /// Accumulated plastic bend, rad.
    pub bent: f64,
    /// Outward surface normal where the current contact episode began.
    pub contact_normal: V2,
    /// Nose position where the current contact episode began (on the entry face).
    pub contact_point: V2,
    /// How far a shear plug ahead of the nose has formed (0..1); cut free at 1.
    pub plug_progress: f64,
    /// What the plate pushes on its nose with, as far as it is still to come.
    pub nose_load: crate::nose::NoseLoad,
    /// Centre of mass and tip when it last cleared the space it moves into (`make_room`).
    pub(crate) room_made: (V2, V2),
    /// Bumped whenever the cell layout changes (cells lost, moved or bent), so
    /// anything caching the body's shape knows to redraw it.
    pub shape_version: u32,
    /// Where it is in a dummy it is passing through.
    pub passage: crate::dummy::Passage,
}

/// A plate a body has run into.
#[derive(Clone, Debug)]
pub struct Met {
    pub owner: u16,
    /// Outward normal of the face it came to first. (Later, in its own hole, the nearest face may
    /// be the other one.)
    pub face: V2,
    /// Centre of mass and speed then.
    pub entry: V2,
    pub speed: f64,
    /// What came of it has yet to be judged.
    pub open: bool,
    /// Which of the shot's interactions records that it went through.
    pub through: Option<usize>,
}

impl Body {
    /// A body of nothing, at rest at the origin: what the constructors start from.
    pub(crate) fn blank() -> Self {
        Body {
            id: 0,
            kind: BodyKind::Chunk,
            contact_time: 0.0,
            shell_id: String::new(),
            caliber_mm: 0.0,
            cells: Vec::new(),
            pos: V2::ZERO,
            angle: 0.0,
            vel: V2::ZERO,
            omega: 0.0,
            com: V2::ZERO,
            mass: 0.0,
            inertia: 0.0,
            pen_mass: 0.0,
            initial_pen_mass: 0.0,
            alive: true,
            primary: false,
            asleep: false,
            exited: false,
            plug: false,
            embedded: false,
            rest_time: 0.0,
            touching: false,
            hot: false,
            cell_mm: 1.0,
            shape: BodyShape::default(),
            shape_stale: false,
            lattice: Lattice::default(),
            tips: Default::default(),
            joined: false,
            near_surface: Vec::new(),
            extent: Extent::default(),
            cracked: false,
            in_contact: false,
            contact_owner: 0,
            episode_open: false,
            contact_entry: V2::ZERO,
            met: Vec::new(),
            inside: None,
            looked_at: V2::ZERO,
            contact_dir: V2::ZERO,
            contact_speed: 0.0,
            free_dist_mm: 0.0,
            path_mm: 0.0,
            pool_mass: 0.0,
            pool_temp: crate::grid::AMBIENT_K,
            pool_mat: crate::data::AIR,
            pool_release: 0.0,
            pool_owner: 0,
            pushed: Vec::new(),
            heat_wall_j: 0.0,
            heat_credit_j: 0.0,
            heat_asked_j: 0.0,
            molten_kg: 0.0,
            ever_contact: false,
            bend_filt: 0.0,
            snap: 0.0,
            nose_crack: 0.0,
            snap_over: 0.0,
            knocked: None,
            surface: Vec::new(),
            load_force: V2::ZERO,
            push: V2::ZERO,
            load_at: V2::ZERO,
            strike: Default::default(),
            source_speed: 0.0,
            touch_time: 0.0,
            bent: 0.0,
            contact_normal: V2::ZERO,
            contact_point: V2::ZERO,
            plug_progress: 0.0,
            nose_load: Default::default(),
            room_made: (V2::ZERO, V2::ZERO),
            shape_version: 0,
            passage: Default::default(),
        }
    }

    pub fn new(
        def: &ShellDef,
        data: &GameData,
        cell_mm: f64,
        pos: V2,
        vel: V2,
        angle: f64,
    ) -> Self {
        let cells = build_cells(def, data, cell_mm);
        let mut b = Body {
            tips: std::sync::Arc::new(Tips::new(def, data, &cells, cell_mm)),
            kind: BodyKind::Shell,
            shell_id: def.id.clone(),
            caliber_mm: def.caliber_mm,
            cells,
            pos,
            angle,
            vel,
            primary: true,
            cell_mm,
            source_speed: vel.len(),
            ..Body::blank()
        };
        b.recompute_mass();
        b.initial_pen_mass = b.pen_mass;
        b
    }

    /// Recompute mass, centre of mass and inertia from the alive cells. Cells stay where
    /// they are in the world; only the body-frame centre of mass moves.
    pub fn recompute_mass(&mut self) {
        self.recompute_motion();
        if self.alive {
            self.rebuild_surface();
        }
    }

    /// `recompute_mass` after losing just the cells `lost` (now dead): only cells close to
    /// one of them can have become part of the surface.
    pub fn recompute_after_loss(&mut self, lost: &[usize]) {
        self.recompute_motion();
        if !self.alive {
            return;
        }
        for &l in lost {
            self.near_surface[l] = false;
            let (ka, kb) = (self.cells[l].ka, self.cells[l].kb);
            for da in -SURFACE_DEPTH..=SURFACE_DEPTH {
                let reach = SURFACE_DEPTH - da.abs();
                for db in -reach..=reach {
                    if let Some(q) = self.lattice.get(ka + da, kb + db)
                        && self.cells[q].alive
                    {
                        self.near_surface[q] = true;
                    }
                }
            }
        }
        self.surface.clear();
        let near = self.near_surface.iter().enumerate();
        self.surface
            .extend(near.filter(|(_, n)| **n).map(|(ci, _)| ci as u32));
    }

    /// Whether losing cell `ci` (already dead) certainly leaves the body in one piece: its
    /// live neighbours are joined through the eight places around it.
    pub fn loss_is_harmless(&self, ci: usize) -> bool {
        const RING: [(i32, i32); 8] = [
            (1, 0),
            (1, 1),
            (0, 1),
            (-1, 1),
            (-1, 0),
            (-1, -1),
            (0, -1),
            (1, -1),
        ];
        let (ka, kb) = (self.cells[ci].ka, self.cells[ci].kb);
        let live = RING.map(|(a, b)| {
            self.lattice
                .get(ka + a, kb + b)
                .is_some_and(|q| self.cells[q].alive)
        });
        // Runs of live places around the ring that contain a face neighbour (the even
        // ones): more than one run means the neighbours may only have met here.
        let mut runs = 0;
        for x in 0..8 {
            if live[x] && !live[(x + 7) % 8] {
                let len = (0..8).take_while(|d| live[(x + d) % 8]).count();
                runs += (0..len).any(|d| (x + d) % 2 == 0) as u32;
            }
        }
        // A lone cell (no live neighbour) is not harmless: nothing may be left.
        runs == 1 || live == [true; 8]
    }

    /// `recompute_mass` for when the cells only moved or got lighter: the set of live
    /// cells, and with it the surface, is the same. The occupancy grid is left for
    /// `fresh_shape` to rebuild when something needs it.
    pub fn recompute_motion(&mut self) {
        let old_com = self.com;
        let mut m = 0.0;
        let mut pm = 0.0;
        let mut ca = 0.0;
        let mut cb = 0.0;
        for c in self.cells.iter().filter(|c| c.alive) {
            m += c.mass;
            ca += c.a * c.mass;
            cb += c.b * c.mass;
            if c.penetrator {
                pm += c.mass;
            }
        }
        if m <= 0.0 {
            self.alive = false;
            self.mass = 0.0;
            self.pen_mass = 0.0;
            return;
        }
        let com = V2::new(ca / m, cb / m);
        let mut inertia = 0.0;
        let mut radius2 = 0.0f64;
        let e = &mut self.extent;
        e.tail_a = f64::MAX;
        e.nose_a = f64::MIN;
        e.half_width = 0.0;
        e.pen_mat = None;
        e.carrier = false;
        e.mat = self.cells.iter().find(|c| c.alive).map_or(0, |c| c.mat);
        let cap = self.tips.cap;
        let (mut kb0, mut kb1, mut ka0, mut ka1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for c in &self.cells {
            (kb0, kb1) = (kb0.min(c.kb), kb1.max(c.kb));
            (ka0, ka1) = (ka0.min(c.ka), ka1.max(c.ka));
        }
        e.kb_min = kb0;
        e.ka_min = ka0;
        // (Lowest and highest row first, half of what is between them at the end.)
        let mut rows = vec![(i32::MAX, i32::MIN); (ka1 - ka0 + 1) as usize];
        e.front.clear();
        e.front.resize((kb1 - kb0 + 1) as usize, f64::MIN);
        e.pen_area.clear();
        e.pen_area.resize((kb1 - kb0 + 1) as usize, 0.0);
        for c in self.cells.iter().filter(|c| c.alive) {
            let d = V2::new(c.a - com.x, c.b - com.y);
            let d2 = d.len2();
            inertia += c.mass * d2 * 1e-6;
            radius2 = radius2.max(d2);
            e.tail_a = e.tail_a.min(c.a);
            e.nose_a = e.nose_a.max(c.a);
            let f = &mut e.front[(c.kb - kb0) as usize];
            *f = f.max(c.a);
            let row = &mut rows[(c.ka - ka0) as usize];
            *row = (row.0.min(c.kb), row.1.max(c.kb));
            if c.penetrator {
                e.half_width = e.half_width.max((c.b - com.y).abs() + self.cell_mm * 0.5);
                e.pen_mat = e.pen_mat.or(Some(c.mat));
                let area = &mut e.pen_area[(c.kb - kb0) as usize];
                *area = area.max(c.area_mm2);
            } else if cap != Some(c.mat) {
                e.carrier = true;
            }
        }
        e.half_at.clear();
        let wide = |(lo, hi): &(i32, i32)| 0.5 * (hi.saturating_sub(*lo) as f64 + 1.0).max(0.0);
        e.half_at
            .extend(rows.iter().map(|r| wide(r) * self.cell_mm));
        e.pen_r = if self.shell_id.is_empty() {
            e.half_width
        } else {
            (e.pen_area.iter().sum::<f64>() / std::f64::consts::PI).sqrt()
        };
        self.shape.radius = radius2.sqrt();
        self.shape_stale = true;
        // Add the out-of-plane spread of each strip (a disc slice has r^2/4 about a diameter).
        inertia += m * (self.caliber_mm * 0.5e-3).powi(2) * 0.25 * 0.25;
        self.shape_version = self.shape_version.wrapping_add(1);
        self.mass = m;
        self.pen_mass = pm;
        self.inertia = inertia.max(1e-9);
        // Velocity of the new centre of mass (rigid-body point velocity).
        let shift = self.body_to_world_vec(com - old_com) * 1e-3;
        self.vel = self.vel + shift.perp() * self.omega;
        self.com = com;
    }

    /// A chunk of material cut out of the grid. `cells` are (world centre, material,
    /// mass kg, frontal area mm^2, integrity, temperature, owner, lattice i, lattice j).
    #[allow(clippy::type_complexity)]
    pub fn chunk(
        cells: &[(V2, MatId, f64, f64, f32, f32, u16, i32, i32, f32)],
        vel: V2,
        omega: f64,
        caliber_mm: f64,
        cell_mm: f64,
    ) -> Self {
        let mut m = 0.0;
        let mut c = V2::ZERO;
        for &(p, _, mass, ..) in cells {
            m += mass;
            c = c + p * mass;
        }
        let origin = if m > 0.0 { c * (1.0 / m) } else { V2::ZERO };
        let cells: Vec<ShellCell> = cells
            .iter()
            .map(
                |&(p, mat, mass, area, integ, temp, owner, i, j, cover)| ShellCell {
                    a: p.x - origin.x,
                    b: p.y - origin.y,
                    ka: i,
                    kb: j,
                    mat,
                    mass,
                    area_mm2: area,
                    penetrator: true,
                    integ,
                    temp,
                    alive: true,
                    owner,
                    melted: 0.0,
                    cover,
                },
            )
            .collect();
        let mut b = Body {
            caliber_mm,
            cells,
            pos: origin,
            vel,
            omega,
            cell_mm,
            ..Body::blank()
        };
        b.hot = b
            .cells
            .iter()
            .any(|c| c.temp > crate::grid::AMBIENT_K + 5.0);
        b.recompute_mass();
        b.initial_pen_mass = b.pen_mass;
        b.source_speed = b.top_speed();
        b
    }

    /// Rebuild the occupancy grid if the cells have moved since it was built.
    #[inline]
    pub fn fresh_shape(&mut self) {
        if self.shape_stale && self.alive {
            self.rebuild_shape();
        }
    }

    fn rebuild_shape(&mut self) {
        self.shape_stale = false;
        let cell = self.cell_mm;
        let s = &mut self.shape;
        s.occ.clear();
        s.rim.clear();
        let (mut amin, mut amax, mut bmin, mut bmax) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
        for c in self.cells.iter().filter(|c| c.alive) {
            amin = amin.min(c.a);
            amax = amax.max(c.a);
            bmin = bmin.min(c.b);
            bmax = bmax.max(c.b);
        }
        s.amin = amin;
        s.bmin = bmin;
        s.na = ((amax - amin) / cell).round() as usize + 1;
        s.nb = ((bmax - bmin) / cell).round() as usize + 1;
        s.occ.resize(s.na * s.nb, NO_CELL);
        let slot = |c: &ShellCell| {
            let ia = (((c.a - amin) / cell).round() as usize).min(s.na - 1);
            let ib = (((c.b - bmin) / cell).round() as usize).min(s.nb - 1);
            (ia, ib)
        };
        for (ci, c) in self.cells.iter().enumerate().filter(|(_, c)| c.alive) {
            let (ia, ib) = slot(c);
            s.occ[ib * s.na + ia] = ci as u32;
        }
        // Of the near-surface cells, the outermost ones.
        for &ci in &self.surface {
            let (ia, ib) = slot(&self.cells[ci as usize]);
            let edge = ia == 0
                || ib == 0
                || ia + 1 == s.na
                || ib + 1 == s.nb
                || s.occ[ib * s.na + ia - 1] == NO_CELL
                || s.occ[ib * s.na + ia + 1] == NO_CELL
                || s.occ[(ib - 1) * s.na + ia] == NO_CELL
                || s.occ[(ib + 1) * s.na + ia] == NO_CELL;
            if edge {
                s.rim.push(ci);
            }
        }
    }

    fn rebuild_surface(&mut self) {
        let (mut amin, mut amax, mut bmin, mut bmax) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for c in self.cells.iter().filter(|c| c.alive) {
            amin = amin.min(c.ka);
            amax = amax.max(c.ka);
            bmin = bmin.min(c.kb);
            bmax = bmax.max(c.kb);
        }
        self.surface.clear();
        if self.lattice.cell.is_empty() {
            self.lattice = Lattice::new(&self.cells);
        }
        self.near_surface.clear();
        self.near_surface.resize(self.cells.len(), false);
        if amin > amax {
            return;
        }
        // Lattice distance (|da| + |db|) from each cell to the nearest empty place, in two
        // sweeps over a grid with an empty border.
        let na = (amax - amin + 3) as usize;
        let nb = (bmax - bmin + 3) as usize;
        let slot = |c: &ShellCell| (c.ka - amin + 1) as usize * nb + (c.kb - bmin + 1) as usize;
        let mut dist = vec![0u16; na * nb];
        for c in self.cells.iter().filter(|c| c.alive) {
            dist[slot(c)] = u16::MAX - 1;
        }
        for q in nb..dist.len() {
            if dist[q] > 0 {
                dist[q] = dist[q].min(dist[q - 1].min(dist[q - nb]) + 1);
            }
        }
        for q in (0..dist.len() - nb).rev() {
            if dist[q] > 0 {
                dist[q] = dist[q].min(dist[q + 1].min(dist[q + nb]) + 1);
            }
        }
        for (ci, c) in self.cells.iter().enumerate() {
            if c.alive && dist[slot(c)] <= SURFACE_DEPTH as u16 {
                self.surface.push(ci as u32);
                self.near_surface[ci] = true;
            }
        }
    }

    /// Live carrier cells (not those of a cap) that share a lattice face with a live penetrator cell.
    pub fn bonded_cells(&self) -> Vec<usize> {
        let (mut a0, mut a1, mut b0, mut b1) = (i32::MAX, i32::MIN, i32::MAX, i32::MIN);
        for c in self.cells.iter().filter(|c| c.alive && c.penetrator) {
            a0 = a0.min(c.ka);
            a1 = a1.max(c.ka);
            b0 = b0.min(c.kb);
            b1 = b1.max(c.kb);
        }
        if a0 > a1 {
            return Vec::new();
        }
        let nb = (b1 - b0 + 1) as usize;
        let mut pen = vec![false; (a1 - a0 + 1) as usize * nb];
        for c in self.cells.iter().filter(|c| c.alive && c.penetrator) {
            pen[(c.ka - a0) as usize * nb + (c.kb - b0) as usize] = true;
        }
        let is_pen = |a: i32, b: i32| {
            (a0..=a1).contains(&a)
                && (b0..=b1).contains(&b)
                && pen[(a - a0) as usize * nb + (b - b0) as usize]
        };
        (0..self.cells.len())
            .filter(|&i| {
                let c = &self.cells[i];
                c.alive
                    && !c.penetrator
                    && !self.is_cap(c)
                    && (is_pen(c.ka - 1, c.kb)
                        || is_pen(c.ka + 1, c.kb)
                        || is_pen(c.ka, c.kb - 1)
                        || is_pen(c.ka, c.kb + 1))
            })
            .collect()
    }

    /// How long a long rod takes to bend all along, s: the first mode of a free beam of its length
    /// and width. Until then a side load at one end is not felt at the other. (0 for anything
    /// stubbier, where that is over before a wave along it has come back.)
    pub(crate) fn flexing_time(&self) -> f64 {
        const C: f64 = 5000.0;
        let long = (self.extent.nose_a - self.extent.tail_a) * 1e-3;
        let gyration = 0.5e-3 * self.penetrator_radius();
        if self.extent.carrier || gyration <= 0.0 {
            return 0.0;
        }
        long * long / (22.4 * gyration * C)
    }

    /// Is this cell part of the cap over its nose?
    pub(crate) fn is_cap(&self, c: &ShellCell) -> bool {
        !c.penetrator && self.tips.cap == Some(c.mat)
    }

    pub fn alive_cells(&self) -> usize {
        self.cells.iter().filter(|c| c.alive).count()
    }

    /// Precomputed transform for hot loops (one sin/cos per body per step).
    #[inline]
    pub fn frame(&self) -> Frame {
        let d = self.dir();
        let pos = self.pos;
        let com = pos + d * self.com.x + d.perp() * self.com.y;
        Frame {
            pos,
            d,
            p: d.perp(),
            com,
            vel: self.vel,
            omega: self.omega,
        }
    }

    #[inline]
    pub fn dir(&self) -> V2 {
        V2::from_angle(self.angle)
    }
    #[inline]
    pub fn body_to_world_vec(&self, v: V2) -> V2 {
        let d = self.dir();
        d * v.x + d.perp() * v.y
    }
    #[inline]
    pub fn cell_world(&self, c: &ShellCell) -> V2 {
        self.pos + self.body_to_world_vec(V2::new(c.a, c.b))
    }
    pub fn com_world(&self) -> V2 {
        self.pos + self.body_to_world_vec(self.com)
    }
    /// Velocity of a world point attached to the body, m/s.
    pub fn point_vel(&self, p: V2) -> V2 {
        let r = (p - self.com_world()) * 1e-3;
        self.vel + r.perp() * self.omega
    }
    pub fn nose_world(&self) -> V2 {
        let max_a = self.extent.nose_a;
        self.pos + self.body_to_world_vec(V2::new(max_a, self.com.y))
    }
    /// Bounding radius around the centre of mass, mm (cached by `recompute_mass`).
    #[inline]
    pub fn radius(&self) -> f64 {
        self.shape.radius
    }
    /// Slice area of the body's material, mm^2.
    pub fn area_mm2(&self) -> f64 {
        let n: f64 = self
            .cells
            .iter()
            .filter(|c| c.alive)
            .map(|c| c.slice_area() as f64)
            .sum();
        n * self.cell_mm * self.cell_mm
    }
    /// Is the world point inside the body (given its current frame)?
    #[inline]
    pub fn covers(&self, fr: &Frame, w: V2) -> bool {
        let (a, b) = fr.local(w);
        self.shape.contains(a, b, self.cell_mm)
    }
    /// Share of the grid cell centred at `c` that the body fills (0..1), from 4 x 4 points.
    /// A cell at the front, or a worn one, only reaches as far as its surface (`Tips::face`),
    /// which is where contact looks for the plate: room made any further ahead would be dug for
    /// nothing.
    pub fn share_of_cell(&self, fr: &Frame, c: V2) -> f64 {
        let cell = self.cell_mm;
        let at = |n: i32| (n as f64 - 1.5) * 0.25 * cell;
        let filled = |n: &i32| {
            let w = c + V2::new(at(n % 4), at(n / 4));
            let (a, b) = fr.local(w);
            self.shape.cell_at(a, b, cell).is_some_and(|ci| {
                let q = &self.cells[ci];
                let face = self.tips.face(q, cell);
                face >= 0.5 * cell || {
                    let at = fr.world(q);
                    (w - at).dot(fr.point_vel(at).norm()) <= face
                }
            })
        };
        (0..16).filter(filled).count() as f64 / 16.0
    }
    /// Change in velocity of the contact point, along unit vector `n`, per unit of
    /// impulse along `n` applied at `w` (1/kg).
    pub fn inv_mass_at(&self, w: V2, n: V2) -> f64 {
        let rn = ((w - self.com_world()) * 1e-3).cross(n);
        1.0 / self.mass + rn * rn / self.inertia
    }
    /// Share (0..1) of a resisting contact load, held for `dt`, that the body can take before
    /// it has nothing left to resist: the push after which its kinetic energy is smallest.
    /// Less than 1 when the full load would stop the body within `dt` and then throw it back.
    pub fn stopping_share(&self, force: V2, torque: f64, dt: f64) -> f64 {
        // Kinetic energy after share x of the load: E0 + x * power * dt + x^2 * gain / 2.
        let power = self.vel.dot(force) + self.omega * torque;
        let gain = (force.len2() / self.mass + torque * torque / self.inertia) * dt;
        if gain <= 0.0 {
            return 1.0;
        }
        (-power / gain).clamp(0.0, 1.0)
    }
    /// Outward normal of the face at which it came to the plate it touched last. (On its way out
    /// the nearest face may be the rear one: leaving that is not glancing off.)
    pub(crate) fn face_met(&self) -> V2 {
        let met = self
            .met
            .iter()
            .find(|m| m.open && m.owner == self.contact_owner);
        met.map_or(self.contact_normal, |m| m.face)
    }
    /// Apply impulse `j` (N s) at world point `w`.
    pub fn apply_impulse(&mut self, w: V2, j: V2) {
        let r = (w - self.com_world()) * 1e-3;
        self.vel = self.vel + j * (1.0 / self.mass);
        self.omega += r.cross(j) / self.inertia;
    }
    pub fn speed(&self) -> f64 {
        self.vel.len()
    }
    /// Speed of the body's fastest point, m/s.
    pub fn top_speed(&self) -> f64 {
        self.speed() + self.omega.abs() * self.radius() * 1e-3
    }
    /// Penetrator radius, mm (see `Extent::pen_r`).
    pub fn penetrator_radius(&self) -> f64 {
        let r = self.extent.pen_r;
        if r == 0.0 { self.caliber_mm * 0.5 } else { r }
    }
    /// How far out from the axis the penetrator's cells reach, mm.
    pub fn half_width(&self) -> f64 {
        let r = self.extent.half_width;
        if r == 0.0 { self.caliber_mm * 0.5 } else { r }
    }
}

#[cfg(test)]
mod tests {
    /// The outline of a painted round is painted and its inside is not; the driving band stays bare.
    #[test]
    fn a_round_is_painted_on_its_outline_only() {
        let data = GameData::embedded();
        let def = data.shell("ap_75").unwrap();
        for cell in [2.0, 4.0] {
            let skin = painted_skin(def, &data, cell);
            let cells = build_cells(def, &data, cell);
            assert!(!skin.is_empty());
            assert!(
                skin.len() < cells.len() / 3,
                "{} of {}",
                skin.len(),
                cells.len()
            );
            let copper = data.material_id("copper").unwrap();
            assert!(
                cells
                    .iter()
                    .filter(|c| c.mat == copper)
                    .all(|c| !skin.contains_key(&(c.ka, c.kb)))
            );
            // (Inside the body, past the tracer's cavity.)
            let mid = cells.iter().map(|c| c.kb).sum::<i32>() / cells.len() as i32;
            let na = cells.iter().map(|c| c.ka).max().unwrap();
            let inner = |ka: i32| ka > na * 3 / 10 && ka < na * 6 / 10;
            assert!(!skin.keys().any(|&(ka, kb)| kb == mid && inner(ka)));
        }
    }

    use super::*;
    #[test]
    fn strip_areas_sum_to_disc() {
        let r = 38.1;
        for &h in &[2.0, 4.0, 7.3] {
            let n = (2.0f64 * r / h).ceil() as i32;
            let mut s = 0.0;
            for k in 0..n {
                let b = (k as f64 - (n - 1) as f64 * 0.5) * h;
                s += strip_area(r, b - h * 0.5, b + h * 0.5);
            }
            assert!(
                (s - std::f64::consts::PI * r * r).abs() < 1e-6,
                "h={h} s={s}"
            );
        }
    }
    /// The windscreen hangs together, and the cap under it is as thick as without it.
    #[test]
    fn a_ballistic_cap_sits_on_the_same_shot() {
        let data = GameData::embedded();
        for cell in [2.0, 4.0] {
            let build = |id: &str| build_cells(data.shell(id).unwrap(), &data, cell);
            let (apc, apcbc) = (build("apc"), build("apcbc"));
            // Over the middle half of the nose, where it meets the plate: how thick the cap is, mm.
            let thick = |cells: &[ShellCell]| {
                let cap = data.material_id("cap_steel");
                let middle = |c: &&ShellCell| c.b.abs() < 19.0;
                let of_cap = cells.iter().filter(middle).filter(|c| Some(c.mat) == cap);
                let rows: std::collections::BTreeSet<_> = of_cap.clone().map(|c| c.kb).collect();
                cell * of_cap.count() as f64 / rows.len() as f64
            };
            let (a, b) = (thick(&apc), thick(&apcbc));
            println!("{cell} mm cells: cap of {a:.1} and {b:.1} mm");
            assert!((a - b).abs() <= 2.0, "{cell} mm cells: {a} and {b} mm");
            let all: Vec<_> = apcbc.iter().map(|c| (c.ka, c.kb)).collect();
            let mut joined = vec![all[0]];
            let mut n = 0;
            while n < joined.len() {
                let (a, b) = joined[n];
                n += 1;
                for q in [(a - 1, b), (a + 1, b), (a, b - 1), (a, b + 1)] {
                    if all.contains(&q) && !joined.contains(&q) {
                        joined.push(q);
                    }
                }
            }
            assert_eq!(joined.len(), all.len(), "{cell} mm: loose cells");
        }
    }
    #[test]
    fn shell_mass_and_area_resolution_independent() {
        let data = GameData::embedded();
        for id in ["ap", "apcr", "apc", "apcbc", "apfsds_120", "apfsds_125"] {
            let def = data.shell(id).unwrap();
            let mut pen_masses = vec![];
            for &cell in &[2.0, 4.0] {
                let cells = build_cells(def, &data, cell);
                let m: f64 = cells.iter().map(|c| c.mass).sum();
                assert!((m - def.mass_kg).abs() < 1e-6, "{id} mass {m}");
                pen_masses.push(
                    cells
                        .iter()
                        .filter(|c| c.penetrator)
                        .map(|c| c.mass)
                        .sum::<f64>(),
                );
            }
            let lo = pen_masses.iter().cloned().fold(f64::MAX, f64::min);
            let hi = pen_masses.iter().cloned().fold(f64::MIN, f64::max);
            assert!(
                hi / lo < 1.15,
                "{id} penetrator mass varies: {pen_masses:?}"
            );
        }
    }
}
