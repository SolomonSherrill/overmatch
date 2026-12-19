//! Draws the crew dummies from their cells: each part is a small picture, one texel per world
//! pixel, turned with the part. It is painted anew only when something happens to it. Everything here is for the
//! eye: how much blood is shown never reaches the simulation.

use crate::canvas::Canvas;
use crate::overlay::Hover;
use crate::palette::{MatCols, Palettes};
use crate::player::Player;
use crate::render::{C3, DOLLS_Z, Shapes, damage_step, hash, mix};
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use overmatch_core::crew::{
    Anatomy, BodyDef, BodyPart, CrewDef, ORGANS, Organ, PARTS, PartCells, PartDef, PartKind, Side,
};
use overmatch_core::dummy::{Look, PieceLook};
use overmatch_core::recording::{Figure, Scene};
use overmatch_core::{AIR, DummySpec, EventKind, GameData, V2};
use std::sync::Arc;

/// The dummies as they are to be drawn: as on screen, or where an edit that has not reached
/// the sim yet has put them.
pub fn figures(range: &Range, player: &Player) -> Vec<Figure> {
    let scene = &player.scene.crew;
    if player.replay.as_ref().is_some_and(|r| r.past) {
        return scene.clone();
    }
    let figure = |(k, spec): (usize, &DummySpec)| match scene.get(k) {
        Some(f) if f.look.spec == *spec => f.clone(),
        // (Being dragged: as it is, wounds and all.)
        Some(f)
            if f.look.spec
                == (DummySpec {
                    at: f.look.spec.at,
                    ..spec.clone()
                }) =>
        {
            Figure {
                places: f.look.moved(&f.places, spec.at),
                look: f.look.clone(),
            }
        }
        _ => Figure {
            places: range.data.crew.posture(spec).to_vec(),
            look: Arc::new(Look::untouched(&range.data.crew, spec.clone())),
        },
    };
    range.setup.dummies.iter().enumerate().map(figure).collect()
}

/// The dummy at a point, and which part of it.
pub fn at(range: &Range, player: &Player, p: V2) -> Option<(usize, usize)> {
    let all = figures(range, player);
    let bodies = &range.data.crew.bodies.bodies;
    let hit = |(k, f): (usize, &Figure)| {
        let mut pieces = f.look.pieces.iter().zip(&f.places);
        let piece = pieces.find(|(x, place)| {
            let p = place.local(p);
            let part = bodies.get(x.body).and_then(|b| b.part(x.of));
            part.is_some_and(|b| b.covers(p)) && within(&x.hull, p)
        })?;
        Some((k, piece.0.of))
    };
    all.iter().enumerate().rev().find_map(hit)
}

/// Is a point between the corners of a piece?
fn within(hull: &[V2], p: V2) -> bool {
    let next = hull.iter().cycle().skip(1);
    !hull.is_empty()
        && hull
            .iter()
            .zip(next)
            .all(|(&a, &b)| (b - a).cross(p - a) >= 0.0)
}

/// From back to front: the body, then the limbs. (No cut shows two that lie behind each other.)
const ORDER: [(PartKind, Side); PARTS] = [
    (PartKind::Head, Side::Middle),
    (PartKind::Torso, Side::Middle),
    (PartKind::LowerLeg, Side::Right),
    (PartKind::UpperLeg, Side::Right),
    (PartKind::LowerArm, Side::Right),
    (PartKind::UpperArm, Side::Right),
    (PartKind::LowerLeg, Side::Left),
    (PartKind::UpperLeg, Side::Left),
    (PartKind::LowerArm, Side::Left),
    (PartKind::UpperArm, Side::Left),
];

/// What the pictures depend on besides the dummy itself.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Style {
    gore: Gore,
    /// Cells to a world pixel, each way, and their size, mm.
    block: usize,
    cell: f32,
    palette: u64,
    /// Data views show a plain shape.
    plain: bool,
    /// The Damage view also shows what is broken in it.
    damage: bool,
}

/// How bright a plain shape is.
const PLAIN: f32 = 0.35;

impl Style {
    fn px(&self) -> f32 {
        self.cell * self.block as f32
    }
}

/// The bodies in the cells of what is shown, as far as they have been needed.
#[derive(Default)]
pub struct Bodies {
    def: Option<CrewDef>,
    cell: f32,
    made: Vec<Option<Anatomy>>,
}

impl Bodies {
    /// Returns whether what has been drawn so far still holds.
    fn suit(&mut self, def: &CrewDef, cell: f32) -> bool {
        let same = self.cell == cell && self.def.as_ref() == Some(def);
        if !same {
            let made = def.bodies.bodies.iter().map(|_| None).collect();
            *self = Bodies {
                def: Some(def.clone()),
                cell,
                made,
            };
        }
        same
    }

    fn cells(&mut self, def: &CrewDef, p: &PieceLook) -> Option<&PartCells> {
        let cell = self.cell as f64;
        // (A moment after the data files have changed it can be a body that is no more.)
        let made = self.made.get_mut(p.body)?;
        let made = made.get_or_insert_with(|| def.bodies.anatomy(p.body, cell));
        made.parts[p.of].as_deref()
    }
}

/// What to paint with (linear).
struct Paints {
    mats: Vec<MatCols>,
    organs: [C3; ORGANS],
    body: C3,
    dark: C3,
    blood: C3,
    blood_dark: C3,
    bone: C3,
    /// The Damage view's ramp.
    damage: Vec<C3>,
}

impl Paints {
    fn new(pal: &Palettes, data: &GameData) -> Paints {
        let c = &pal.file.crew;
        let organs = Organ::ALL.map(|o| match o {
            Organ::Brain => c.brain,
            Organ::Spine => c.spine,
            Organ::Heart => c.heart,
            Organ::Lungs => c.lungs,
            Organ::Artery => c.artery,
        });
        Paints {
            mats: pal.mat_cols(data),
            organs: organs.map(|c| c.lin()),
            body: c.body.lin(),
            dark: c.dark.lin(),
            blood: c.blood.lin(),
            blood_dark: c.blood_dark.lin(),
            bone: c.bone.lin(),
            damage: pal.file.ramps.damage.iter().map(|c| c.lin()).collect(),
        }
    }
}

#[derive(Component)]
pub struct Limb {
    dummy: usize,
    piece: usize,
    made_for: Option<(Style, Arc<Look>)>,
    /// Lower left corner of the picture in the part's frame, mm.
    corner: V2,
}

/// A part's picture: size, lower left corner (mm), and sRGB pixels from the top row down.
struct Picture {
    w: usize,
    h: usize,
    corner: V2,
    rgba: Vec<u8>,
}

fn srgb8(c: C3) -> [u8; 4] {
    let f = |v: f32| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
    [f(c[0]), f(c[1]), f(c[2]), 255]
}

/// For every texel how far the nearest of those at 0 is, in texels (about).
fn spread(far: &mut [f32], w: usize) {
    const NEAR: [(i32, i32, f32); 4] = [(-1, 0, 1.0), (0, -1, 1.0), (-1, -1, 1.41), (1, -1, 1.41)];
    let h = far.len() / w;
    for back in [false, true] {
        for n in 0..far.len() {
            let q = if back { far.len() - 1 - n } else { n };
            for (dx, dy, d) in NEAR {
                let (dx, dy) = if back { (-dx, -dy) } else { (dx, dy) };
                let (x, y) = ((q % w) as i32 + dx, (q / w) as i32 + dy);
                if (0..w as i32).contains(&x) && (0..h as i32).contains(&y) {
                    far[q] = far[q].min(far[y as usize * w + x as usize] + d);
                }
            }
        }
    }
}

/// Limbs that have come off at the joint from the part that piece `i` is of: where, and the limb.
fn torn_off<'a>(body: &'a BodyDef, look: &'a Look, i: usize) -> impl Iterator<Item = &'a PartDef> {
    let p = &look.pieces[i];
    let gone = move |n: usize| !look.pieces.iter().any(|q| q.of == n && q.on);
    let limbs = body
        .parts()
        .filter(move |(n, _)| body.parent(*n) == Some(p.of) && gone(*n));
    limbs.map(|(_, limb)| limb).filter(move |_| p.on)
}

/// Piece `i` of a dummy, of a part made of the cells `c`.
fn paint(
    body: &BodyDef,
    c: &PartCells,
    paints: &Paints,
    look: &Look,
    i: usize,
    style: Style,
) -> Picture {
    let k = style.block;
    let px = style.px() as f64;
    let (w, h) = (c.w.div_ceil(k), c.h.div_ceil(k));
    let gone = look.pieces[i].wear.as_ref().map(|w| w.gone());
    // (Of other cells right after the data files have changed.)
    let gone = gone.filter(|g| g.len() == c.mat.len());
    // Of each texel: the cell that stands for it, and how much of it is there and was.
    let mut texels = vec![(0, 0.0, 0.0); w * h];
    let mut most = vec![0.0; w * h];
    for q in (0..c.mat.len()).filter(|&q| c.mat[q] != AIR) {
        let t = q / c.w / k * w + q % c.w / k;
        let lost = gone.as_ref().map_or(0.0, |g| g[q] as f32 / 255.0);
        texels[t].1 += 1.0 - lost;
        texels[t].2 += 1.0;
        // (Organs show even where they are thin.)
        let shows = if c.organ[q] > 0 { 2.0 } else { 1.0 };
        if shows > most[t] {
            most[t] = shows;
            texels[t].0 = q;
        }
    }
    let all = (k * k) as f32;
    let there = |t: usize| texels[t].1 >= 0.5 * all;
    let hurt = |t: usize| texels[t].2 >= 0.5 * all && texels[t].1 < 0.88 * texels[t].2;
    // (The Damage view shows what is worn as it is, and marks only the edges of holes.)
    let hole = |t: usize| texels[t].2 >= 0.5 * all && !there(t);
    let wound = |t: usize| if style.damage { hole(t) } else { hurt(t) };
    let mut far: Vec<f32> = (0..w * h)
        .map(|t| if wound(t) { 0.0 } else { f32::MAX })
        .collect();
    spread(&mut far, w);
    // Where something has come off: place and size.
    let torn: Vec<(V2, f64)> = torn_off(body, look, i)
        .map(|limb| {
            let (lo, hi) = limb.span();
            (limb.hinge, 0.5 * (hi.x - lo.x).min(hi.y - lo.y))
        })
        .collect();
    let gory = style.gore != Gore::Off;
    let colour = |t: usize| -> C3 {
        if style.damage {
            let (_, is, was) = texels[t];
            let lost = if far[t] < 1.2 { 1.0 } else { 1.0 - is / was };
            let step = damage_step(lost, paints.damage.len());
            return step.map_or(paints.body.map(|c| c * PLAIN), |n| paints.damage[n]);
        }
        if style.plain {
            return paints.body;
        }
        let (x, y) = (t % w, t / w);
        let n = hash(x, y + 977 * look.pieces[i].of);
        let q = texels[t].0;
        let m = &paints.mats[c.mat[q] as usize];
        let own = match c.organ[q] {
            o if o > 0 && style.gore == Gore::Full => paints.organs[o as usize - 1],
            _ => m.base,
        };
        let shade = if n < 0.0 { [0.0; 3] } else { [1.0; 3] };
        let own = mix(own, shade, 0.12 * m.amount * n.abs());
        let p = c.lo + V2::new(x as f64 + 0.5, y as f64 + 0.5) * px;
        for &(at, r) in &torn {
            let off = (p - at).len();
            if off < 0.95 * r {
                return match gory {
                    true if off < 0.3 * r => paints.bone,
                    true => mix(paints.blood_dark, paints.blood, 0.5 + 0.5 * n),
                    false => mix(paints.dark, [0.0; 3], 0.35),
                };
            }
        }
        // The edge of a wound, and a few pixels of blood round it, or a good deal of it.
        let (wide, thick) = match style.gore {
            Gore::Full => (28.0, -0.1),
            _ => (10.0, 0.45),
        };
        let off = far[t] as f64 * px;
        if far[t] < 1.2 {
            if gory { paints.blood_dark } else { paints.dark }
        } else if gory && off < wide + px && n > thick {
            paints.blood
        } else {
            own
        }
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in (0..h).rev() {
        for t in row * w..(row + 1) * w {
            match there(t) {
                true => rgba.extend(srgb8(colour(t))),
                false => rgba.extend([0; 4]),
            }
        }
    }
    Picture {
        w,
        h,
        corner: c.lo,
        rgba,
    }
}

/// Would this piece be drawn the same?
fn same(def: &CrewDef, a: &Look, b: &Look, i: usize) -> bool {
    let (Some(p), Some(q)) = (a.pieces.get(i), b.pieces.get(i)) else {
        return false;
    };
    let wear = match (&p.wear, &q.wear) {
        (Some(a), Some(b)) => Arc::ptr_eq(a, b) || a == b,
        (a, b) => a.is_none() && b.is_none(),
    };
    let torn = |look: &Look| -> Vec<V2> {
        let body = &def.bodies.bodies[look.pieces[i].body];
        torn_off(body, look, i).map(|limb| limb.hinge).collect()
    };
    wear && (p.of, p.body) == (q.of, q.body) && torn(a) == torn(b)
}

pub fn draw(
    mut commands: Commands,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    pal: Res<Palettes>,
    canvas: Res<Canvas>,
    mut bodies: Local<Bodies>,
    mut images: ResMut<Assets<Image>>,
    mut limbs: Query<(
        Entity,
        &mut Limb,
        &mut Sprite,
        &mut Transform,
        &mut Visibility,
    )>,
) {
    let figures = figures(&range, &player);
    let def = &range.data.crew;
    let plain = settings.view != View::Normal;
    let style = Style {
        gore: settings.gore,
        block: canvas.block.max(1) as usize,
        cell: player.scene.cell_mm.max(0.5),
        palette: pal.generation,
        plain,
        damage: settings.view == View::Damage,
    };
    let mut paints = None;
    let fits = bodies.suit(def, style.cell);
    // How many pieces of each there are pictures of.
    let mut there = vec![0; figures.len()];
    for (e, mut limb, mut sprite, mut tf, mut shown) in &mut limbs {
        let i = limb.piece;
        let Some((f, piece)) = figures
            .get(limb.dummy)
            .and_then(|f| Some((f, f.look.pieces.get(i)?)))
        else {
            commands.entity(e).despawn();
            continue;
        };
        there[limb.dummy] = there[limb.dummy].max(i + 1);
        let Some(cells) = bodies.cells(def, piece) else {
            shown.set_if_neq(Visibility::Hidden);
            continue;
        };
        let known = match &limb.made_for {
            Some((s, l)) if fits => {
                *s == style && (Arc::ptr_eq(l, &f.look) || same(def, l, &f.look, i))
            }
            _ => false,
        };
        if !known {
            let paints = paints.get_or_insert_with(|| Paints::new(&pal, &range.data));
            let body = &def.bodies.bodies[piece.body];
            let p = paint(body, cells, paints, &f.look, i, style);
            let (w, h) = (p.w as f32 * style.px(), p.h as f32 * style.px());
            limb.corner = p.corner;
            let mut img = Image::new(
                Extent3d {
                    width: p.w as u32,
                    height: p.h as u32,
                    depth_or_array_layers: 1,
                },
                TextureDimension::D2,
                p.rgba,
                TextureFormat::Rgba8UnormSrgb,
                RenderAssetUsages::RENDER_WORLD,
            );
            img.sampler = ImageSampler::nearest();
            sprite.image = images.add(img);
            sprite.custom_size = Some(Vec2::new(w, h));
        }
        if !matches!(&limb.made_for, Some((_, l)) if known && Arc::ptr_eq(l, &f.look)) {
            limb.made_for = Some((style, f.look.clone()));
        }
        let place = &f.places[i];
        let seen = canvas.sees(place.pos, 500.0);
        shown.set_if_neq(match seen {
            true => Visibility::Inherited,
            false => Visibility::Hidden,
        });
        if !seen {
            continue;
        }
        let part = BodyPart::ALL[piece.of];
        let rank = ORDER.iter().position(|&o| o == (part.kind, part.side));
        let z = DOLLS_Z + (limb.dummy % 50) as f32 * 0.02 + rank.unwrap_or(0) as f32 * 0.001;
        *tf = Transform {
            translation: v2(place.world(limb.corner)).extend(z),
            rotation: Quat::from_rotation_z(place.angle as f32),
            ..default()
        };
        let size = V2::new(cells.w as f64, cells.h as f64) * cells.cell_mm;
        let middle = cells.lo + size * 0.5;
        let light = match plain {
            true if style.damage => [1.0; 3],
            true => [PLAIN; 3],
            // (At most full colour, so that nothing on a dummy blooms.)
            false => canvas.light_on(v2(place.world(middle))).map(|l| l.min(1.0)),
        };
        let [r, g, b] = light;
        sprite.color = Color::linear_rgb(r, g, b);
    }
    for (dummy, f) in figures.iter().enumerate() {
        for piece in there[dummy]..f.look.pieces.len() {
            commands.spawn((
                Limb {
                    dummy,
                    piece,
                    made_for: None,
                    corner: V2::ZERO,
                },
                Sprite {
                    custom_size: Some(Vec2::ZERO),
                    ..default()
                },
                Anchor::BOTTOM_LEFT,
            ));
        }
    }
}

/// The outline of a dummy, a piece at a time: most of it is under the pictures.
pub fn rim(shapes: &mut Shapes, f: &Figure, width: f32, color: Color) {
    let c = color.to_linear().to_f32_array();
    for (p, place) in f.look.pieces.iter().zip(&f.places) {
        let corners: Vec<Vec2> = p.hull.iter().map(|&q| v2(place.world(q))).collect();
        let next = corners.iter().cycle().skip(1);
        for (&a, &b) in corners.iter().zip(next) {
            let side = (b - a).normalize_or(Vec2::X).perp() * width;
            shapes.disc(a, width, color);
            shapes.quad([a - side, b - side, b + side, a + side], [c; 4]);
        }
    }
}

/// Outlines of the selected dummy and of the one under the mouse.
pub fn outlines(
    lines: &mut Shapes,
    range: &Range,
    player: &Player,
    hover: &Hover,
    pal: &Palettes,
    width: f32,
) {
    let chosen = range.dummy();
    let under = hover.dummy.map(|d| d.0);
    if chosen.or(under).is_none() {
        return;
    }
    for (k, f) in figures(range, player).iter().enumerate() {
        let color = if Some(k) == chosen {
            pal.file.ui.brass.color()
        } else if Some(k) == under {
            pal.file.scene.hover.color().darker(0.35)
        } else {
            continue;
        };
        rim(lines, f, 1.5 * width, color);
    }
}

/// A drop of blood: from where and when it flies, and where it ends up.
#[derive(Clone, Copy, Debug)]
struct Drop {
    from: Vec2,
    /// mm/s.
    vel: Vec2,
    /// Sim time, s.
    start: f64,
    end: f64,
    at: Vec2,
    floor: bool,
}

/// Blood on the plates and the floor (gore setting Full). It follows from the events shown so
/// far and the time on screen, so that scrubbing back takes it away again.
#[derive(Resource, Default)]
pub struct Blood {
    run: u64,
    seen: usize,
    drops: Vec<Drop>,
    /// Left from before the current run.
    old: Vec<Drop>,
}

const MAX_DROPS: usize = 2500;
const FALL: Vec2 = Vec2::new(0.0, -9810.0);

impl Drop {
    /// Follow it to the plate or floor it lands on; none if it flies off.
    fn land(mut self, scene: &Scene) -> Option<Drop> {
        const DT: f32 = 2e-3;
        for n in 1..600 {
            let t = n as f32 * DT;
            let p = self.from + self.vel * t + FALL * (0.5 * t * t);
            let floor = p.y <= 0.0;
            if floor || scene.cell_at(p.x, p.y).is_some_and(|k| !scene.is_air(k)) {
                // (What starts in a plate was never in the air.)
                self.end = self.start + t as f64;
                self.at = if floor { Vec2::new(p.x, 0.0) } else { p };
                self.floor = floor;
                return (n > 1).then_some(self);
            }
        }
        None
    }
}

fn splash(n: usize, e: &overmatch_core::SimEvent, scene: &Scene, out: &mut Vec<Drop>) {
    let (count, dir, spread) = match &e.kind {
        EventKind::CrewHit { energy_j, dir, .. } => {
            let count = energy_j.max(1.0).powf(0.35).round().clamp(1.0, 14.0);
            (count as usize, v2(*dir), 0.7)
        }
        EventKind::CrewSevered { .. } => (16, Vec2::Y, 2.6),
        _ => return,
    };
    for q in 0..count {
        let h = |salt: usize| hash(n * 37 + q, n * 11 + salt);
        let turned = Vec2::from_angle(spread * h(1)).rotate(dir);
        let drop = Drop {
            from: v2(e.pos),
            vel: turned * 1e3 * (1.0 + 6.0 * h(2).abs()),
            start: e.time,
            end: 0.0,
            at: Vec2::ZERO,
            floor: false,
        };
        if out.len() < MAX_DROPS {
            out.extend(drop.land(scene));
        }
    }
}

pub fn blood(
    player: Res<Player>,
    settings: Res<Settings>,
    pal: Res<Palettes>,
    canvas: Res<Canvas>,
    mut blood: ResMut<Blood>,
    mesh: Res<crate::render::BloodMesh>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let mut shapes = Shapes::default();
    let blood = &mut *blood;
    if settings.gore != Gore::Full {
        if blood.run != 0 {
            *blood = Blood::default();
            shapes.show(&mut meshes, &mesh.0);
        }
        return;
    }
    let (Some(take), Some(frame)) = (player.shown(), player.frame()) else {
        return;
    };
    let scene = &player.scene;
    if take.id != blood.run {
        let new = std::mem::take(&mut blood.drops);
        if take.fresh || take.id < blood.run {
            blood.old.clear();
        } else {
            blood.old.extend(new);
            let many = blood.old.len().saturating_sub(MAX_DROPS);
            blood.old.drain(..many);
        }
        (blood.run, blood.seen) = (take.id, 0);
    }
    let events = take.rec.events.iter().enumerate().take(frame.events);
    for (n, e) in events.skip(blood.seen) {
        splash(n, e, scene, &mut blood.drops);
    }
    blood.seen = blood.seen.max(frame.events);
    if settings.view == View::Normal {
        let px = scene.cell_mm * canvas.block.max(1) as f32;
        let [wet, dark] = [pal.file.crew.blood, pal.file.crew.blood_dark].map(|c| c.lin());
        let now = scene.time;
        for (n, d) in blood.old.iter().chain(&blood.drops).enumerate() {
            let old = n < blood.old.len();
            if !old && now < d.start {
                continue;
            }
            let landed = old || now >= d.end;
            let p = if landed {
                d.at
            } else {
                let t = (now - d.start) as f32;
                d.from + d.vel * t + FALL * (0.5 * t * t)
            };
            // (A plate that is shot away takes its stains with it.)
            let gone = |p: Vec2| scene.cell_at(p.x, p.y).is_none_or(|k| scene.is_air(k));
            if landed && !d.floor && gone(p) {
                continue;
            }
            let mut c = (p / px).floor() * px;
            if landed && d.floor {
                c.y = -px;
            }
            let shade = mix(wet, dark, 0.5 + 0.5 * hash(n, 5));
            let light = canvas.light_on(p).map(|l| l.min(1.0));
            let rgb = [0, 1, 2].map(|i| shade[i] * light[i]);
            let corners = [(0.0, 0.0), (px, 0.0), (px, px), (0.0, px)];
            let corners = corners.map(|(x, y)| c + Vec2::new(x, y));
            shapes.quad(corners, [[rgb[0], rgb[1], rgb[2], 1.0]; 4]);
        }
    }
    shapes.show(&mut meshes, &mesh.0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::{Cut, RangeSetup, Resolution, Sim, SimParams};

    /// A dummy in a cut, and what is done to it.
    fn hurt(
        cut: Cut,
        cell: f32,
        harm: impl Fn(&mut overmatch_core::dummy::Dummy, &CrewDef),
    ) -> Look {
        let data = GameData::embedded();
        let setup = RangeSetup {
            dummies: vec![DummySpec {
                role: "none".into(),
                pose: "standing".into(),
                cut,
                at: V2::new(800.0, 0.0),
            }],
            plates: Vec::new(),
            ..RangeSetup::single_plate(Resolution { cell_mm: cell }, "rha", 80.0, 0.0)
        };
        let mut sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        harm(&mut sim.crew.dummies[0], &data.crew);
        sim.crew.dummies[0].look(&data.crew, None)
    }

    fn picture(look: &Look, i: usize, gore: Gore, cell: f32, block: usize) -> Picture {
        let style = Style {
            gore,
            block,
            cell,
            palette: 0,
            plain: false,
            damage: false,
        };
        let data = GameData::embedded();
        let mut bodies = Bodies::default();
        bodies.suit(&data.crew, cell);
        let cells = bodies.cells(&data.crew, &look.pieces[i]).unwrap();
        let paints = Paints::new(&Palettes::embedded(), &data);
        paint(data.crew.body(&look.spec), cells, &paints, look, i, style)
    }

    fn reds(p: &Picture) -> usize {
        let red = |c: &&[u8]| c[3] > 0 && c[0] as i32 > c[1] as i32 + 40;
        p.rgba.chunks(4).filter(red).count()
    }

    fn solid(p: &Picture) -> f64 {
        let n = p.rgba.chunks(4).filter(|c| c[3] > 0).count();
        n as f64 * 1e6 / (p.w * p.h) as f64
    }

    /// Red is seen only where there is a wound, more of it the higher the setting, and none at
    /// all when it is off: then everything is grey, inside and out.
    #[test]
    fn the_gore_setting_decides_how_much_blood_is_drawn() {
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let whole = hurt(cut, 4.0, |_, _| ());
            let wounded = hurt(cut, 4.0, |d, crew| {
                d.destroy(crew, 0, |p| (p.y - 150.0).abs() < 8.0 && p.x < 40.0);
                d.destroy(crew, 1, |p| p.y < 50.0);
            });
            let data = GameData::embedded();
            let head = data.crew.bodies.bodies[wounded.pieces[0].body]
                .part(1)
                .unwrap()
                .hinge;
            let body = data.crew.body(&wounded.spec);
            assert!(torn_off(body, &wounded, 0).any(|limb| limb.hinge == head));
            for i in (0..PARTS).filter(|&i| whole.conditions[i].is_some()) {
                for (look, gore) in [
                    (&whole, Gore::Off),
                    (&whole, Gore::Pixel),
                    (&wounded, Gore::Off),
                ] {
                    let p = picture(look, i, gore, 4.0, 1);
                    let grey = |c: &[u8]| c[0].abs_diff(c[1]).max(c[1].abs_diff(c[2])) < 24;
                    assert!(p.rgba.chunks(4).all(grey), "{cut:?} {i} {gore:?}");
                }
            }
            let [off, pixel, full] = Gore::ALL.map(|g| reds(&picture(&wounded, 0, g, 4.0, 1)));
            assert_eq!(off, 0);
            assert!(pixel > 4 && full > 2 * pixel, "{pixel}, {full}");
            // Organs are in colour at the highest setting only.
            let organs = Gore::ALL.map(|g| reds(&picture(&whole, 0, g, 4.0, 1)));
            assert!(
                organs[0] == 0 && organs[1] == 0 && organs[2] > 20,
                "{organs:?}"
            );
            // The wound and the stump show in every setting.
            for i in [0, 1] {
                let was = picture(&whole, i, Gore::Off, 4.0, 1);
                assert_ne!(was.rgba, picture(&wounded, i, Gore::Off, 4.0, 1).rgba);
            }
        }
    }

    /// What is destroyed is not drawn; and the picture is that of the cells whatever the size of
    /// a world pixel.
    #[test]
    fn pictures_show_the_cells_that_are_left() {
        for cell in overmatch_core::testing::cells() {
            let whole = hurt(Cut::SideOn, cell, |_, _| ());
            let cut = hurt(Cut::SideOn, cell, |d, crew| {
                d.destroy(crew, 0, |p| (p.y - 300.0).abs() < 40.0);
            });
            for block in [1, 2] {
                let [a, b] = [&whole, &cut].map(|l| {
                    let of = |n: &usize| l.pieces[*n].of == 0;
                    let torso = (0..l.pieces.len()).filter(of);
                    let solid = |n| solid(&picture(l, n, Gore::Off, cell, block));
                    torso.map(solid).sum::<f64>()
                });
                // (A part 645 mm high, and the torso is widest there.)
                let lost = (a - b) / a;
                assert!((0.1..0.2).contains(&lost), "{cell} mm, {block}: {lost}");
            }
        }
    }

    /// A part shot through is drawn as two pieces, each with its own cells only.
    #[test]
    fn each_piece_is_drawn_with_its_own_cells() {
        for cut in [Cut::SideOn, Cut::FrontOn] {
            let whole = hurt(cut, 4.0, |_, _| ());
            let look = hurt(cut, 4.0, |d, crew| {
                d.destroy(crew, 0, |p| (p.y - 300.0).abs() < 12.0);
            });
            let torso = |l: &Look| -> Vec<usize> {
                let of = |n: &usize| l.pieces[*n].of == 0;
                (0..l.pieces.len()).filter(of).collect()
            };
            assert_eq!((torso(&whole).len(), torso(&look).len()), (1, 2), "{cut:?}");
            let area = |l: &Look, n: usize| solid(&picture(l, n, Gore::Off, 4.0, 1));
            let all = area(&whole, 0);
            let halves: Vec<f64> = torso(&look).iter().map(|&n| area(&look, n)).collect();
            assert!(halves.iter().all(|h| *h > 0.2 * all), "{halves:?} of {all}");
            assert!(halves.iter().sum::<f64>() < all, "{halves:?} of {all}");
            // What the mouse finds is the piece that is there.
            for n in torso(&look) {
                let (other, hull) = (torso(&look)[0] + torso(&look)[1] - n, &look.pieces[n].hull);
                let sum = hull.iter().fold(V2::ZERO, |s, p| s + *p);
                let middle = sum * (1.0 / hull.len() as f64);
                assert!(within(hull, middle));
                assert!(!within(&look.pieces[other].hull, middle));
            }
        }
    }

    /// Blood ends up on the plate it is thrown at, or on the floor; what never comes down on
    /// either is not drawn.
    #[test]
    fn drops_land_on_plates_and_floor() {
        use overmatch_core::recording::Recording;
        let setup = RangeSetup::single_plate(Resolution { cell_mm: 4.0 }, "rha", 80.0, 0.0);
        let data = GameData::embedded();
        let sim = Sim::new(&data, SimParams::test_range(), &setup, 1);
        let rec = Recording::still(&sim);
        let mut scene = Scene::default();
        scene.switch(&rec);
        scene.show(&rec, 0, 0.0);
        let drop = |from: Vec2, vel: Vec2| Drop {
            from,
            vel,
            start: 1.0,
            end: 0.0,
            at: Vec2::ZERO,
            floor: false,
        };
        let face = 800.0 - 40.0;
        let d = drop(Vec2::new(300.0, 500.0), Vec2::new(5000.0, 0.0)).land(&scene);
        let d = d.unwrap();
        assert!(!d.floor && (d.at.x - face).abs() < 16.0, "{d:?}");
        let d = drop(Vec2::new(1200.0, 500.0), Vec2::new(1000.0, 500.0)).land(&scene);
        let d = d.unwrap();
        assert!(
            d.floor && d.at.y == 0.0 && d.at.x > 1300.0 && d.end > 1.2,
            "{d:?}"
        );
        assert!(
            drop(Vec2::new(800.0, 450.0), Vec2::X)
                .land(&scene)
                .is_none()
        );
    }

    #[test]
    fn every_part_is_drawn_once() {
        for p in BodyPart::ALL {
            let n = ORDER.iter().filter(|&&o| o == (p.kind, p.side)).count();
            assert_eq!(n, 1, "{p:?}");
        }
    }
}
