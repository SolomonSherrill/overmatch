//! Draws the crew dummies: each part is a small picture, one texel per world pixel, turned with
//! the part. It is painted anew only when something happens to it. Everything here is for the
//! eye: how much blood is shown never reaches the simulation.

use crate::canvas::Canvas;
use crate::overlay::Hover;
use crate::palette::{CrewCols, Palettes};
use crate::player::Player;
use crate::render::{C3, DOLLS_Z, Shapes, hash, mix};
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use overmatch_core::crew::{BodyPart, CrewDef, PARTS, PartKind, Side};
use overmatch_core::dummy::Look;
use overmatch_core::recording::{Figure, Scene};
use overmatch_core::{EventKind, V2};
use std::sync::Arc;

/// The dummies as they are to be drawn: as on screen, or where an edit that has not reached
/// the sim yet has put them.
pub fn figures(range: &Range, player: &Player) -> Vec<Figure> {
    let scene = &player.scene.crew;
    if player.replay.as_ref().is_some_and(|r| r.past) {
        return scene.clone();
    }
    let figure = |(k, spec): (usize, &overmatch_core::DummySpec)| match scene.get(k) {
        Some(f) if f.look.spec == *spec => f.clone(),
        // (Being dragged: as it is, wounds and all.)
        Some(f) if (&f.look.spec.role, &f.look.spec.pose) == (&spec.role, &spec.pose) => {
            let (crew, look) = (&range.data.crew, &f.look);
            let on = crew.connected(&look.attached);
            Figure {
                places: crew.moved(&look.spec, &f.places, &on, spec.at),
                look: look.clone(),
            }
        }
        _ => Figure {
            places: range.data.crew.posture(spec),
            look: Arc::new(Look::untouched(spec.clone())),
        },
    };
    range.setup.dummies.iter().enumerate().map(figure).collect()
}

/// The dummy at a point, and which part of it.
pub fn at(range: &Range, player: &Player, p: V2) -> Option<(usize, usize)> {
    let all = figures(range, player);
    let hit = |(k, f): (usize, &Figure)| Some((k, range.data.crew.part_at(&f.places, p)?));
    all.iter().enumerate().rev().find_map(hit)
}

/// From back to front: the far limbs, the body, the near ones.
const ORDER: [(PartKind, Side); PARTS] = [
    (PartKind::LowerArm, Side::Right),
    (PartKind::UpperArm, Side::Right),
    (PartKind::LowerLeg, Side::Right),
    (PartKind::UpperLeg, Side::Right),
    (PartKind::Head, Side::Middle),
    (PartKind::Torso, Side::Middle),
    (PartKind::LowerLeg, Side::Left),
    (PartKind::UpperLeg, Side::Left),
    (PartKind::LowerArm, Side::Left),
    (PartKind::UpperArm, Side::Left),
];

/// What the pictures depend on besides the dummy itself.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Style {
    gore: Gore,
    /// Size of a world pixel, mm.
    px: f32,
    palette: u64,
    /// Data views show a plain shape.
    plain: bool,
}

#[derive(Component)]
pub struct Limb {
    dummy: usize,
    part: usize,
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

fn paint(def: &CrewDef, cols: &CrewCols, look: &Look, i: usize, style: Style) -> Picture {
    let d = def.part(BodyPart::ALL[i]);
    let px = style.px as f64;
    let (lo, hi) = d.bbox();
    let (x0, y0) = ((lo.x / px).floor(), (lo.y / px).floor());
    let w = ((hi.x / px).ceil() - x0).max(1.0) as usize;
    let h = ((hi.y / px).ceil() - y0).max(1.0) as usize;
    let [body, dark, light] = [cols.body, cols.dark, cols.light].map(|c| c.lin());
    let [blood, deep_red, bone] = [cols.blood, cols.blood_dark, cols.bone].map(|c| c.lin());
    // Where it is joined to others, and where something has come off: place, size, torn.
    let mut joints: Vec<(V2, f64, bool)> = Vec::new();
    if i > 0 {
        joints.push((V2::ZERO, d.shape[0].2, !look.attached[i]));
    }
    for c in (0..PARTS).filter(|&c| def.parent(c) == Some(i)) {
        let child = def.part(BodyPart::ALL[c]);
        if let Some(j) = &child.joint {
            let at = V2::new(j.at.0, j.at.1);
            joints.push((at, child.shape[0].2, !look.attached[c]));
        }
    }
    let gory = style.gore != Gore::Off;
    let colour = |p: V2, under: f64, a: usize, b: usize| -> C3 {
        if style.plain {
            return body;
        }
        let n = hash(a, b);
        let mut c = mix(body, if n < 0.0 { dark } else { light }, 0.3 * n.abs());
        if under < 1.1 * px {
            c = mix(c, dark, 0.75);
        }
        for &(at, r, torn) in &joints {
            let off = (p - at).len();
            if torn && off < 0.95 * r {
                return match gory {
                    true if off < 0.3 * r => bone,
                    true => mix(deep_red, blood, 0.5 + 0.5 * n),
                    false => mix(dark, [0.0; 3], 0.35),
                };
            }
            if !torn && off < (0.22 * r).max(0.6 * px) {
                c = dark;
            }
        }
        let mut near = f64::MAX;
        for m in &look.wounds[i] {
            let off = (p - V2::new(m.x as f64, m.y as f64)).len();
            near = near.min(off - (m.r as f64).max(0.6 * px));
        }
        // A few pixels of blood round a wound, or a good deal of it.
        let (wide, thick) = match style.gore {
            Gore::Full => (28.0, -0.1),
            _ => (10.0, 0.45),
        };
        if near < 0.0 {
            c = if gory { deep_red } else { mix(dark, c, 0.3) };
        } else if gory && near < wide + px && n > thick {
            c = blood;
        }
        c
    };
    let mut rgba = Vec::with_capacity(w * h * 4);
    for row in (0..h).rev() {
        for col in 0..w {
            let (gx, gy) = (x0 + col as f64, y0 + row as f64);
            let p = V2::new(gx + 0.5, gy + 0.5) * px;
            let under = d.depth(p);
            if under <= 0.0 {
                rgba.extend([0; 4]);
            } else {
                let key = |v: f64, salt: i64| ((v as i64 + salt) & 0xFFFF) as usize;
                let c = colour(p, under, key(gx, 977 * i as i64), key(gy, 4096));
                rgba.extend(srgb8(c));
            }
        }
    }
    Picture {
        w,
        h,
        corner: V2::new(x0, y0) * px,
        rgba,
    }
}

/// Would this part be drawn the same?
fn same(def: &CrewDef, a: &Look, b: &Look, i: usize) -> bool {
    let own = |c: usize| c == i || def.parent(c) == Some(i);
    a.wounds[i] == b.wounds[i]
        && (0..PARTS)
            .filter(|&c| own(c))
            .all(|c| a.attached[c] == b.attached[c])
}

pub fn draw(
    mut commands: Commands,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    pal: Res<Palettes>,
    canvas: Res<Canvas>,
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
        px: player.scene.cell_mm.max(0.5) * canvas.block.max(1) as f32,
        palette: pal.generation,
        plain,
    };
    let mut there = 0;
    for (e, mut limb, mut sprite, mut tf, mut shown) in &mut limbs {
        let Some(f) = figures.get(limb.dummy) else {
            commands.entity(e).despawn();
            continue;
        };
        there = there.max(limb.dummy + 1);
        let i = limb.part;
        let known = match &limb.made_for {
            Some((s, l)) => *s == style && (Arc::ptr_eq(l, &f.look) || same(def, l, &f.look, i)),
            None => false,
        };
        if !known {
            let p = paint(def, &pal.file.crew, &f.look, i, style);
            let (w, h) = (p.w as f32 * style.px, p.h as f32 * style.px);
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
        let part = BodyPart::ALL[i];
        let rank = ORDER.iter().position(|&o| o == (part.kind, part.side));
        let z = DOLLS_Z + (limb.dummy % 50) as f32 * 0.02 + rank.unwrap_or(0) as f32 * 0.001;
        *tf = Transform {
            translation: v2(place.world(limb.corner)).extend(z),
            rotation: Quat::from_rotation_z(place.angle as f32),
            ..default()
        };
        let far = if part.side == Side::Right { 0.72 } else { 1.0 };
        let (lo, hi) = def.part(part).bbox();
        let light = match plain {
            true => [0.35; 3],
            // (At most full colour, so that nothing on a dummy blooms.)
            false => canvas
                .light_on(v2(place.world((lo + hi) * 0.5)))
                .map(|l| l.min(1.0)),
        };
        let [r, g, b] = light.map(|l| l * far);
        sprite.color = Color::linear_rgb(r, g, b);
    }
    for dummy in there..figures.len() {
        for part in 0..PARTS {
            commands.spawn((
                Limb {
                    dummy,
                    part,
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

/// The shape of a dummy a little larger than it is: drawn under it, it shows as an outline.
fn rim(shapes: &mut Shapes, def: &CrewDef, f: &Figure, width: f32, color: Color) {
    for (i, place) in f.places.iter().enumerate() {
        for rod in &def.part(BodyPart::ALL[i]).shape {
            let (a, b) = rod.ends();
            let (a, b) = (v2(place.world(a)), v2(place.world(b)));
            let (ra, rb) = (rod.2 as f32 + width, rod.3 as f32 + width);
            shapes.disc(a, ra, color);
            shapes.disc(b, rb, color);
            let side = (b - a).normalize_or(Vec2::X).perp();
            let c = color.to_linear().to_f32_array();
            let corners = [a - side * ra, b - side * rb, b + side * rb, a + side * ra];
            shapes.quad(corners, [c; 4]);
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
        rim(lines, &range.data.crew, f, 1.5 * width, color);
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
    use overmatch_core::dummy::Wound;
    use overmatch_core::{DummySpec, GameData};

    fn look() -> Look {
        Look::untouched(DummySpec {
            role: "none".into(),
            pose: "standing".into(),
            at: V2::ZERO,
        })
    }

    fn picture(look: &Look, i: usize, gore: Gore) -> Picture {
        let style = Style {
            gore,
            px: 8.0,
            palette: 0,
            plain: false,
        };
        let cols = &Palettes::embedded().file.crew;
        paint(&GameData::embedded().crew, cols, look, i, style)
    }

    fn reds(p: &Picture) -> usize {
        let red = |c: &&[u8]| c[3] > 0 && c[0] as i32 > c[1] as i32 + 40;
        p.rgba.chunks(4).filter(red).count()
    }

    /// Red is seen only where there is a wound, more of it the higher the setting, and none at
    /// all when it is off.
    #[test]
    fn the_gore_setting_decides_how_much_blood_is_drawn() {
        for i in 0..PARTS {
            assert_eq!(reds(&picture(&look(), i, Gore::Full)), 0);
        }
        let mut hurt = look();
        let wound = |y: f32| Wound { x: 0.0, y, r: 8.0 };
        hurt.wounds[0] = vec![wound(120.0), wound(300.0)];
        hurt.attached[1] = false;
        let [off, pixel, full] = Gore::ALL.map(|g| reds(&picture(&hurt, 0, g)));
        assert_eq!(off, 0);
        assert!(pixel > 4 && full > 2 * pixel, "{pixel}, {full}");
        // The stump shows in every setting.
        let whole = picture(&look(), 1, Gore::Off);
        assert_ne!(whole.rgba, picture(&hurt, 1, Gore::Off).rgba);
    }

    /// Blood ends up on the plate it is thrown at, or on the floor; what never comes down on
    /// either is not drawn.
    #[test]
    fn drops_land_on_plates_and_floor() {
        use overmatch_core::recording::Recording;
        use overmatch_core::{RangeSetup, Resolution, Sim, SimParams};
        let setup = RangeSetup::single_plate(Resolution { cell_mm: 8.0 }, "rha", 80.0, 0.0);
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
