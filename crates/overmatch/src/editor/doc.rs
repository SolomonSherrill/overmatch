//! The tank on the drawing board: what can be done to it, and taken back again. Nothing in here
//! knows about the mouse or the screen.

use super::snap::Snap;
use overmatch_core::tank::{
    Facing, Fill, Group, Module, ModuleKind, Outline, Piece, Seat, default_critical, into,
};
use overmatch_core::{Section, Shape, TankDef, V2};

/// Something in the cross-section, by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Armor(usize),
    Module(usize),
    Seat(usize),
}

/// A point of a part that can be pulled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// The ends of a plate's outer face.
    From,
    To,
    /// The inner face of a plate or arc.
    Inner,
    Corner(usize),
    /// Between corner `i` and the next: pulling it makes a new corner.
    Between(usize),
    Radius,
    Start,
    End,
}

/// How an array repeats what is picked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Array {
    /// With the original.
    pub count: usize,
    pub gap: f64,
    /// One behind the other, instead of side by side along the face.
    pub behind: bool,
}

impl Default for Array {
    fn default() -> Self {
        Array {
            count: 3,
            gap: 50.0,
            behind: false,
        }
    }
}

/// Limits of what can be drawn, mm.
pub const PIECE_MM: (f64, f64) = (2.0, 1000.0);
pub const PIECE_LENGTH: (f64, f64) = (10.0, 8000.0);
pub const RADIUS: (f64, f64) = (20.0, 4000.0);
pub const COUNT: (f64, f64) = (2.0, 12.0);
pub const GAP: (f64, f64) = (0.0, 500.0);

/// Steps that can be taken back.
const STEPS: usize = 200;

type State = (TankDef, Facing);

#[derive(Clone, Debug)]
pub struct Doc {
    pub tank: TankDef,
    /// The cross-section on the board.
    pub facing: Facing,
    pub picked: Vec<Part>,
    /// Mirrors go to the other side of this line, mm.
    pub axis: f64,
    /// Goes up with every change, and on showing another cross-section.
    pub version: u64,
    past: Vec<State>,
    future: Vec<State>,
    /// What it was before the change in progress.
    before: Option<State>,
    /// What is in the store.
    kept: TankDef,
}

impl Doc {
    pub fn new(tank: TankDef) -> Self {
        let mut doc = Doc {
            kept: tank.clone(),
            tank,
            facing: Facing::Front,
            picked: Vec::new(),
            axis: 0.0,
            version: 0,
            past: Vec::new(),
            future: Vec::new(),
            before: None,
        };
        doc.centre_axis();
        doc
    }

    pub fn section(&self) -> &Section {
        self.tank.section(self.facing)
    }

    fn section_mut(&mut self) -> &mut Section {
        self.tank.section_mut(self.facing)
    }

    pub fn unsaved(&self) -> bool {
        self.tank != self.kept
    }

    pub fn saved(&mut self) {
        self.kept = self.tank.clone();
    }

    fn centre_axis(&mut self) {
        let bounds = self.section().bounds();
        self.axis = bounds.map_or(0.0, |(lo, hi)| 0.5 * (lo.x + hi.x));
    }

    /// Put the other cross-section on the board.
    pub fn show(&mut self, facing: Facing) {
        if self.facing != facing {
            self.settle();
            self.facing = facing;
            self.picked.clear();
            self.version += 1;
            self.centre_axis();
        }
    }

    /// Change the tank. The change can go on (a drag) until `settle`; it is taken back as one.
    pub fn change<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        if self.before.is_none() {
            self.before = Some((self.tank.clone(), self.facing));
        }
        let out = f(self);
        self.version += 1;
        out
    }

    /// A change in progress is done.
    pub fn settle(&mut self) {
        if let Some(before) = self.before.take()
            && before.0 != self.tank
        {
            self.past.push(before);
            if self.past.len() > STEPS {
                self.past.remove(0);
            }
            self.future.clear();
        }
    }

    /// A change in progress is dropped.
    pub fn give_up(&mut self) {
        if let Some((tank, _)) = self.before.take() {
            self.tank = tank;
            self.version += 1;
            self.check_picked();
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    pub fn undo(&mut self) {
        self.settle();
        if let Some(state) = self.past.pop() {
            let now = self.go_to(state);
            self.future.push(now);
        }
    }

    pub fn redo(&mut self) {
        if let Some(state) = self.future.pop() {
            let now = self.go_to(state);
            self.past.push(now);
        }
    }

    /// (The cross-section goes along, so that what changes is on screen.)
    fn go_to(&mut self, (tank, facing): State) -> State {
        let now = (std::mem::replace(&mut self.tank, tank), facing);
        // (Where it is kept is not part of what can be taken back.)
        self.tank.id = now.0.id.clone();
        self.show(facing);
        self.version += 1;
        self.check_picked();
        now
    }

    fn check_picked(&mut self) {
        let s = self.tank.section(self.facing);
        self.picked.retain(|p| match *p {
            Part::Armor(i) => i < s.armor.len(),
            Part::Module(i) => i < s.modules.len(),
            Part::Seat(i) => i < s.crew.len(),
        });
    }

    /// The one part that is picked, if it is just one.
    pub fn one(&self) -> Option<Part> {
        match self.picked[..] {
            [p] => Some(p),
            _ => None,
        }
    }

    pub fn piece(&self) -> Option<&Piece> {
        match self.one()? {
            Part::Armor(i) => self.section().armor.get(i),
            _ => None,
        }
    }

    pub fn piece_mut(&mut self) -> Option<&mut Piece> {
        match self.one()? {
            Part::Armor(i) => self.section_mut().armor.get_mut(i),
            _ => None,
        }
    }

    pub fn module_mut(&mut self) -> Option<&mut Module> {
        match self.one()? {
            Part::Module(i) => self.section_mut().modules.get_mut(i),
            _ => None,
        }
    }

    pub fn seat_mut(&mut self) -> Option<&mut Seat> {
        match self.one()? {
            Part::Seat(i) => self.section_mut().crew.get_mut(i),
            _ => None,
        }
    }

    /// Add a piece of armor and pick it.
    pub fn add_piece(&mut self, outline: Outline, fill: Fill) {
        let what = match outline {
            Outline::Plate { .. } => "Plate",
            Outline::Polygon(_) => "Block",
            Outline::Arc { .. } => "Arc",
        };
        // (Part of whatever was worked on last.)
        let armor = &mut self.section_mut().armor;
        let group = armor.last().map_or(Group::Hull, |p| p.group);
        armor.push(Piece {
            name: format!("{what} {}", armor.len() + 1),
            group,
            outline,
            fill,
        });
        self.picked = vec![Part::Armor(self.section().armor.len() - 1)];
    }

    /// Add a module, a box between two corners, and pick it.
    pub fn add_module(&mut self, kind: ModuleKind, a: V2, b: V2) {
        let (lo, hi) = (
            V2::new(a.x.min(b.x), a.y.min(b.y)),
            V2::new(a.x.max(b.x), a.y.max(b.y)),
        );
        let points = vec![lo, V2::new(hi.x, lo.y), hi, V2::new(lo.x, hi.y)];
        let shape = Shape::Polygon { points };
        self.section_mut().modules.push(Module {
            kind,
            material: stuff(kind).into(),
            critical: default_critical(kind, &shape, None),
            shape,
            barrel: None,
            rack: None,
            loaded: None,
            round: None,
            parts: Vec::new(),
            casing: None,
        });
        self.picked = vec![Part::Module(self.section().modules.len() - 1)];
    }

    pub fn add_seat(&mut self, role: &str, pose: &str, at: V2) {
        self.section_mut().crew.push(Seat {
            role: role.into(),
            pose: pose.into(),
            at,
        });
        self.picked = vec![Part::Seat(self.section().crew.len() - 1)];
    }

    pub fn remove_picked(&mut self) {
        let mut picked = std::mem::take(&mut self.picked);
        // (From the last on, so that the numbers of the others stay right.)
        picked.sort_by_key(|p| match *p {
            Part::Armor(i) | Part::Module(i) | Part::Seat(i) => std::cmp::Reverse(i),
        });
        let s = self.section_mut();
        for p in picked {
            match p {
                Part::Armor(i) => drop(s.armor.remove(i)),
                Part::Module(i) => drop(s.modules.remove(i)),
                Part::Seat(i) => drop(s.crew.remove(i)),
            }
        }
    }

    pub fn shift_picked(&mut self, by: V2) {
        for p in self.picked.clone() {
            let s = self.section_mut();
            match p {
                Part::Armor(i) => s.armor[i].outline = s.armor[i].outline.shifted(by),
                Part::Module(i) => s.modules[i].shift(by),
                Part::Seat(i) => s.crew[i].at = s.crew[i].at + by,
            }
        }
    }

    /// Copy what is picked, each copy changed by `f`. The copies are picked then.
    fn copy_picked(&mut self, f: impl Fn(&mut Section, Part)) {
        let picked = std::mem::take(&mut self.picked);
        let s = self.section_mut();
        let mut new = Vec::new();
        for p in picked {
            let copy = match p {
                Part::Armor(i) => {
                    s.armor.push(s.armor[i].clone());
                    Part::Armor(s.armor.len() - 1)
                }
                Part::Module(i) => {
                    s.modules.push(s.modules[i].clone());
                    Part::Module(s.modules.len() - 1)
                }
                Part::Seat(i) => {
                    s.crew.push(s.crew[i].clone());
                    Part::Seat(s.crew.len() - 1)
                }
            };
            f(s, copy);
            new.push(copy);
        }
        self.picked = new;
    }

    /// A copy beside the original.
    pub fn duplicate(&mut self) {
        self.copy_picked(|_, _| ());
        self.shift_picked(V2::new(100.0, 100.0));
    }

    /// A copy on the other side of the mirror line.
    pub fn mirror(&mut self) {
        let x = self.axis;
        let m = move |p: V2| V2::new(2.0 * x - p.x, p.y);
        self.copy_picked(|s, p| match p {
            Part::Armor(i) => s.armor[i].outline = s.armor[i].outline.mirrored(x),
            Part::Seat(i) => s.crew[i].at = m(s.crew[i].at),
            Part::Module(i) => s.modules[i] = s.modules[i].mirrored(x),
        });
    }

    /// From one copy in an array to the next.
    pub fn array_step(&self, a: &Array) -> Option<V2> {
        let first = *self.picked.first()?;
        let s = self.section();
        // (A single plate goes by its own directions, anything else by the box round it.)
        if self.picked.len() == 1
            && let Part::Armor(i) = first
            && let Outline::Plate { from, to, mm } = &s.armor[i].outline
        {
            let (along, n) = (*to - *from, into(*from, *to));
            return Some(if a.behind {
                n * (mm + a.gap)
            } else {
                along.norm() * (along.len() + a.gap)
            });
        }
        let points = self.picked.iter().flat_map(|&p| match p {
            Part::Armor(i) => s.armor[i].outline.shape().outline(),
            Part::Module(i) => s.modules[i].shape.outline(),
            Part::Seat(i) => vec![s.crew[i].at],
        });
        let (mut lo, mut hi) = (V2::new(f64::MAX, f64::MAX), V2::new(f64::MIN, f64::MIN));
        for p in points {
            lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
            hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
        }
        Some(if a.behind {
            V2::new(hi.x - lo.x + a.gap, 0.0)
        } else {
            V2::new(0.0, hi.y - lo.y + a.gap)
        })
    }

    /// Repeat what is picked. All of it is picked then.
    pub fn array(&mut self, a: &Array) {
        let Some(step) = self.array_step(a) else {
            return;
        };
        let mut all = self.picked.clone();
        for _ in 1..a.count {
            self.copy_picked(|_, _| ());
            self.shift_picked(step);
            all.extend(&self.picked);
        }
        self.picked = all;
    }

    /// Make a part of something else. Err says why not.
    pub fn paint(&mut self, part: Part, fill: &Fill) -> Result<(), String> {
        let s = self.section_mut();
        match (part, fill) {
            (Part::Armor(i), Fill::Recipe(_)) if s.armor[i].outline.mm().is_none() => {
                Err("layers need a plate or an arc: a block has no outside to start from".into())
            }
            (Part::Armor(i), _) => {
                s.armor[i].fill = fill.clone();
                Ok(())
            }
            (Part::Module(i), Fill::Solid(id)) => {
                s.modules[i].material = id.clone();
                Ok(())
            }
            (Part::Module(_), _) => Err("a module is made of one material".into()),
            (Part::Seat(_), _) => Err("crew is not made of armor".into()),
        }
    }

    /// The point of a part that is kept on the grid when it is moved.
    pub fn reference(&self, p: Part) -> V2 {
        let s = self.section();
        let of_shape = |shape: &Shape| match shape {
            Shape::Polygon { points } => points[0],
            Shape::Arc { center, .. } => *center,
        };
        match p {
            Part::Armor(i) => match &s.armor[i].outline {
                Outline::Plate { from, .. } => *from,
                Outline::Polygon(points) => points[0],
                Outline::Arc { center, .. } => *center,
            },
            Part::Module(i) => of_shape(&s.modules[i].shape),
            Part::Seat(i) => s.crew[i].at,
        }
    }

    /// The points by which the picked part can be pulled, if it is just one.
    pub fn handles(&self) -> Vec<(Handle, V2)> {
        let s = self.section();
        match self.one() {
            Some(Part::Armor(i)) => match &s.armor[i].outline {
                Outline::Plate { from, to, mm } => vec![
                    (Handle::From, *from),
                    (Handle::To, *to),
                    (Handle::Inner, (*from + *to) * 0.5 + into(*from, *to) * *mm),
                ],
                Outline::Polygon(points) => corners(points),
                Outline::Arc {
                    center,
                    radius,
                    mm,
                    start_deg,
                    end_deg,
                } => {
                    let at = |deg: f64, r: f64| *center + V2::from_angle(deg.to_radians()) * r;
                    let middle = 0.5 * (start_deg + end_deg);
                    vec![
                        (Handle::Start, at(*start_deg, *radius)),
                        (Handle::End, at(*end_deg, *radius)),
                        (Handle::Radius, at(middle, *radius)),
                        (Handle::Inner, at(middle, radius - mm)),
                    ]
                }
            },
            Some(Part::Module(i)) => match &s.modules[i].shape {
                Shape::Polygon { points } => corners(points),
                Shape::Arc { .. } => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    /// Pull a handle of the picked part to `p`. `corner`: there is a corner of another part
    /// right there to join it to. The outer face stays where it is when the thickness changes.
    pub fn pull(&mut self, h: Handle, p: V2, corner: Option<V2>, snap: &Snap) {
        if let Some(piece) = self.piece_mut() {
            pull_outline(&mut piece.outline, h, p, corner, snap);
        } else if let Some(m) = self.module_mut()
            && let Handle::Corner(i) = h
        {
            let before = m.shape.clone();
            if let Shape::Polygon { points } = &mut m.shape {
                points[i] = corner.unwrap_or_else(|| snap.point(p));
            }
            m.refit(&before);
        }
    }

    /// Make a corner between corner `i` and the next, and say its number.
    pub fn split(&mut self, i: usize) -> usize {
        if let Some(points) = self.corners_mut() {
            let next = points[(i + 1) % points.len()];
            let mid = (points[i] + next) * 0.5;
            points.insert(i + 1, mid);
        }
        i + 1
    }

    pub fn remove_corner(&mut self, i: usize) {
        let before = self.module_mut().map(|m| m.shape.clone());
        if let Some(points) = self.corners_mut()
            && points.len() > 3
        {
            points.remove(i);
        }
        if let (Some(before), Some(m)) = (before, self.module_mut()) {
            m.refit(&before);
        }
    }

    fn corners_mut(&mut self) -> Option<&mut Vec<V2>> {
        match self.one()? {
            Part::Armor(i) => match &mut self.section_mut().armor[i].outline {
                Outline::Polygon(points) => Some(points),
                _ => None,
            },
            Part::Module(i) => match &mut self.section_mut().modules[i].shape {
                Shape::Polygon { points } => Some(points),
                _ => None,
            },
            Part::Seat(_) => None,
        }
    }

    /// Corners of everything but what is picked: places to join things to.
    pub fn joints(&self) -> Vec<V2> {
        let s = self.section();
        let armor = s.armor.iter().enumerate();
        let armor = armor.filter(|(i, _)| !self.picked.contains(&Part::Armor(*i)));
        let mut out = Vec::new();
        for (_, p) in armor {
            match &p.outline {
                Outline::Arc {
                    center,
                    radius,
                    mm,
                    start_deg,
                    end_deg,
                } => {
                    for deg in [start_deg, end_deg] {
                        let way = V2::from_angle(deg.to_radians());
                        out.extend([radius, &(radius - mm)].map(|&r| *center + way * r));
                    }
                }
                o => out.extend(o.shape().outline()),
            }
        }
        let modules = s.modules.iter().enumerate();
        let modules = modules.filter(|(i, _)| !self.picked.contains(&Part::Module(*i)));
        for (_, m) in modules {
            if let Shape::Polygon { points } = &m.shape {
                out.extend(points);
            }
        }
        out
    }
}

/// What a new module is made of until it is painted.
fn stuff(kind: ModuleKind) -> &'static str {
    match kind {
        ModuleKind::Engine => "engine_metal",
        ModuleKind::FuelTank => "fuel",
        ModuleKind::AmmoRack => "propellant",
        ModuleKind::Transmission
        | ModuleKind::Breech
        | ModuleKind::TurretRing
        | ModuleKind::Barrel
        | ModuleKind::RoadWheel
        | ModuleKind::Suspension => "mild_steel",
        ModuleKind::Track => "manganese_steel",
        ModuleKind::Driveshaft | ModuleKind::Battery => "mild_steel",
        ModuleKind::Radiator => "water",
        ModuleKind::Radio | ModuleKind::Sight => "aluminium",
        ModuleKind::Generator => "petrol",
        ModuleKind::Traverse => "hydraulic_oil",
    }
}

fn corners(points: &[V2]) -> Vec<(Handle, V2)> {
    let n = points.len();
    let at = |i: usize| points[i % n];
    let on = (0..n).map(|i| (Handle::Corner(i), at(i)));
    let between = (0..n).map(|i| (Handle::Between(i), (at(i) + at(i + 1)) * 0.5));
    on.chain(between).collect()
}

fn pull_outline(o: &mut Outline, h: Handle, p: V2, corner: Option<V2>, snap: &Snap) {
    let joined = |fixed: V2| corner.unwrap_or_else(|| snap.end(fixed, p));
    let thick = |v: f64| snap.mm(v).clamp(PIECE_MM.0, PIECE_MM.1);
    match (o, h) {
        (Outline::Plate { from, to, .. }, Handle::From | Handle::To) => {
            let (end, fixed) = if h == Handle::From {
                (from, *to)
            } else {
                (to, *from)
            };
            let new = joined(fixed);
            if (new - fixed).len() >= PIECE_LENGTH.0 {
                *end = new;
            }
        }
        (Outline::Plate { from, to, mm }, Handle::Inner) => {
            *mm = thick((p - *from).dot(into(*from, *to)));
        }
        (Outline::Polygon(points), Handle::Corner(i)) => {
            points[i] = corner.unwrap_or_else(|| snap.point(p));
        }
        (
            Outline::Arc {
                center,
                radius,
                mm,
                start_deg,
                end_deg,
            },
            _,
        ) => {
            let way = p - *center;
            let deg = snap.degrees(way.angle().to_degrees());
            match h {
                Handle::Radius => {
                    *radius = snap.mm(way.len()).clamp(RADIUS.0, RADIUS.1);
                    *mm = mm.min(*radius);
                }
                Handle::Inner => *mm = thick(*radius - way.len()).min(*radius),
                // (Always less than once round, from start to end against the clock.)
                Handle::Start => *start_deg = *end_deg - turn(*end_deg - deg),
                Handle::End => *end_deg = *start_deg + turn(deg - *start_deg),
                _ => {}
            }
        }
        _ => {}
    }
}

/// An angle as one turn at most, and not nothing.
fn turn(deg: f64) -> f64 {
    let t = deg.rem_euclid(360.0);
    if t < 1.0 { 360.0 } else { t }
}

/// Angle of a plate as on the range: from vertical, positive when its top leans away from the
/// gun. (A roof is at 90, a rear plate at 180 or -180.)
pub fn plate_angle(from: V2, to: V2) -> f64 {
    let d = to - from;
    d.x.atan2(d.y).to_degrees()
}

/// Turn a plate about the middle of its outer face.
pub fn turn_plate(from: &mut V2, to: &mut V2, deg: f64) {
    let (mid, half) = ((*from + *to) * 0.5, (*to - *from).len() * 0.5);
    let a = deg.to_radians();
    let way = V2::new(a.sin(), a.cos()) * half;
    (*from, *to) = (mid - way, mid + way);
}

/// Make a plate longer or shorter, equally at both ends.
pub fn stretch_plate(from: &mut V2, to: &mut V2, mm: f64) {
    let mid = (*from + *to) * 0.5;
    let way = (*to - *from).norm() * (mm * 0.5);
    (*from, *to) = (mid - way, mid + way);
}

/// A plain box of a hull, to have something to start from.
pub fn blank(id: String, name: String) -> TankDef {
    let hull = |long: f64| {
        let plate = |name: &str, from: (f64, f64), to: (f64, f64)| Piece {
            name: name.into(),
            group: Group::Hull,
            outline: Outline::Plate {
                from: V2::new(from.0, from.1),
                to: V2::new(to.0, to.1),
                mm: 30.0,
            },
            fill: Fill::Solid("rha".into()),
        };
        let (lo, hi) = (400.0, 1400.0);
        Section {
            armor: vec![
                plate("Front", (0.0, lo), (0.0, hi)),
                plate("Roof", (30.0, hi), (long - 30.0, hi)),
                plate("Rear", (long, hi), (long, lo)),
                plate("Floor", (long - 30.0, lo), (30.0, lo)),
            ],
            ..Default::default()
        }
    };
    TankDef {
        id,
        short: short(&name),
        name,
        // (One of the player's own designs: no real nation's colour code.)
        nation: "Fictional".into(),
        description: "One of your own.".into(),
        // (Light grey, until there is a way to pick it.)
        interior_paint: Some("#C8CACA".into()),
        running_gear: None,
        front: hull(5000.0),
        side: hull(2600.0),
        outlines: None,
    }
}

/// A few letters for the slot: the first of every word, and whole numbers.
pub fn short(name: &str) -> String {
    let words = name.split_whitespace();
    let part = |w: &str| -> String {
        if w.starts_with(|c: char| c.is_ascii_digit()) {
            w.chars().take(3).collect()
        } else {
            w.chars().take(1).flat_map(char::to_uppercase).collect()
        }
    };
    let s: String = words.map(part).collect();
    s.chars().take(5).collect()
}
