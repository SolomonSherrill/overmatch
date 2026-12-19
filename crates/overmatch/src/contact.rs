//! Contact shadows: a dark band of whole cells on the ground under each run of a tank's cells
//! that rests on it (the floor, terrain, anything solid that is not the tank), a little wider
//! than the run, worked out from the cells as they are now. Visual only.

use crate::player::Player;
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use overmatch_core::grid::CHUNK;
use overmatch_core::tank::owner;
use overmatch_core::{AIR, V2};
use std::collections::BTreeMap;

/// Over the cells (and the ground under them), under the bodies and the crew.
const Z: f32 = 0.5;
/// How dark the shadow is in its first and second row of cells (placeholders).
const DARK: [f32; 2] = [0.55, 0.3];
/// How much wider than the run it is on each side, and how far above a tank's lowest point its
/// cells are looked for, mm.
const WIDER_MM: f32 = 12.0;
const LOOK_MM: f32 = 120.0;

/// What a cell is, for this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Under the range: the floor.
    Floor,
    Air,
    Tank,
    /// Anything else solid: terrain, a plate, settled debris.
    Other,
}

/// The shadow's cells and how dark each is (row 0 or 1 under the contact), for the tanks whose
/// lowest cells lie in `bands` (columns i0..i1, rows j0..j1), cells read through `kind`.
pub fn cells(
    bands: &[(isize, isize, isize, isize)],
    wider: isize,
    kind: impl Fn(isize, isize) -> Kind,
) -> BTreeMap<(isize, isize), u8> {
    let mut out = BTreeMap::new();
    for &(i0, i1, j0, j1) in bands {
        for i in i0..i1 {
            // The lowest cell of the tank in this column, if something holds it up.
            let Some(j) = (j0.max(0)..j1).find(|&j| kind(i, j) == Kind::Tank) else {
                continue;
            };
            if !matches!(kind(i, j - 1), Kind::Floor | Kind::Other) {
                continue;
            }
            for x in i - wider..=i + wider {
                for (row, y) in [j - 1, j - 2].into_iter().enumerate() {
                    if matches!(kind(x, y), Kind::Floor | Kind::Other) {
                        let d = out.entry((x, y)).or_insert(row as u8);
                        *d = (*d).min(row as u8);
                    }
                }
            }
        }
    }
    out
}

#[derive(Resource)]
pub struct Contact {
    image: Handle<Image>,
    sprite: Entity,
    key: Option<Vec<u64>>,
}

pub fn setup(mut commands: Commands, mut images: ResMut<Assets<Image>>) {
    let image = images.add(image(1, 1, &[0; 4]));
    let sprite = Sprite {
        image: image.clone(),
        custom_size: Some(Vec2::ONE),
        ..default()
    };
    let at = Transform::from_xyz(0.0, 0.0, Z);
    let sprite = commands
        .spawn((
            sprite,
            Anchor::BOTTOM_LEFT,
            at,
            Visibility::Hidden,
            NoFrustumCulling,
        ))
        .id();
    commands.insert_resource(Contact {
        image,
        sprite,
        key: None,
    });
}

fn image(w: usize, h: usize, bytes: &[u8]) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes.to_vec(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    backdrop: Res<crate::backdrop::Backdrop>,
    mut contact: ResMut<Contact>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<(&mut Sprite, &mut Transform, &mut Visibility)>,
) {
    let s = &player.scene;
    let Ok((mut sprite, mut tf, mut shown)) = sprites.get_mut(contact.sprite) else {
        return;
    };
    if settings.view != View::Normal || s.w == 0 {
        shown.set_if_neq(Visibility::Hidden);
        // (Worked out anew when it is shown again.)
        contact.key = None;
        return;
    }
    let cell = s.cell_mm;
    let to_cell = |v: f64| (v / cell as f64).floor() as isize;
    let look = (LOOK_MM / cell).ceil() as isize + 2;
    let bands: Vec<_> = (0..range.setup.tanks.len())
        .filter_map(|t| {
            let (mut lo, mut hi) = range.section(t)?.bounds()?;
            let spec = &range.setup.tanks[t];
            let at = spec.at;
            // (Lengthwise its tracks are drawn beside the cut, down to the ground.)
            let gear = range
                .data
                .tank(&spec.tank)
                .and_then(|d| d.running_gear.as_ref());
            if let Some(g) = gear.filter(|_| spec.facing == overmatch_core::Facing::Front) {
                for p in g.outline() {
                    lo = V2::new(lo.x.min(p.x), lo.y.min(p.y));
                    hi = V2::new(hi.x.max(p.x), hi.y.max(p.y));
                }
            }
            let j0 = to_cell(lo.y + at.y) - 1;
            Some((
                to_cell(lo.x + at.x),
                to_cell(hi.x + at.x) + 1,
                j0,
                j0 + look,
            ))
        })
        .collect();
    // Drawn anew when the cells it is worked out from change.
    let (w, h) = (s.w as isize, s.h as isize);
    let mut key = vec![s.generation(), cell.to_bits() as u64, backdrop.version];
    for &(i0, i1, j0, j1) in &bands {
        key.extend([i0, i1, j0, j1].map(|v| v as u64));
        let rows =
            (j0 - 2).clamp(0, h - 1) as usize / CHUNK..=(j1.clamp(0, h - 1) as usize / CHUNK);
        for cy in rows {
            for cx in i0.clamp(0, w - 1) as usize / CHUNK..=(i1.clamp(0, w - 1) as usize / CHUNK) {
                key.push(s.version[cy * s.chunks_w + cx] as u64);
            }
        }
    }
    if contact.key.as_ref() == Some(&key) {
        return;
    }
    contact.key = Some(key);
    let kind = |i: isize, j: isize| {
        if j < 0 {
            return Kind::Floor;
        }
        if i < 0 || i >= w || j >= h {
            return Kind::Air;
        }
        let (i, j) = (i as usize, j as usize);
        let c = s
            .chunk(j / CHUNK * s.chunks_w + i / CHUNK)
            .map(|l| l.at(j % CHUNK * CHUNK + i % CHUNK).0);
        match c {
            Some(c) if c.mat == AIR && backdrop.track(i, j) => Kind::Tank,
            Some(c) if c.mat == AIR => Kind::Air,
            Some(c) if owner::tank(c.owner).is_some() => Kind::Tank,
            Some(_) => Kind::Other,
            None if backdrop.track(i, j) => Kind::Tank,
            None => Kind::Air,
        }
    };
    let wider = (WIDER_MM / cell).round().max(1.0) as isize;
    let shade = cells(&bands, wider, kind);
    let (Some(x0), Some(x1)) = (
        shade.keys().map(|k| k.0).min(),
        shade.keys().map(|k| k.0).max(),
    ) else {
        shown.set_if_neq(Visibility::Hidden);
        return;
    };
    let (y0, y1) = (
        shade.keys().map(|k| k.1).min().unwrap_or(0),
        shade.keys().map(|k| k.1).max().unwrap_or(0),
    );
    let (iw, ih) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    let mut bytes = vec![0u8; iw * ih * 4];
    for (&(x, y), &row) in &shade {
        // (Rows top down.)
        let n = ((y1 - y) as usize * iw + (x - x0) as usize) * 4;
        bytes[n + 3] = (DARK[row as usize] * 255.0).round() as u8;
    }
    if let Some(mut img) = images.get_mut(&contact.image) {
        *img = image(iw, ih, &bytes);
    } else {
        contact.image = images.add(image(iw, ih, &bytes));
    }
    if sprite.image != contact.image {
        sprite.image = contact.image.clone();
    }
    sprite.custom_size = Some(Vec2::new(iw as f32, ih as f32) * cell);
    tf.translation = Vec3::new(x0 as f32 * cell, y0 as f32 * cell, Z);
    shown.set_if_neq(Visibility::Inherited);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A grid drawn in text, bottom row last: T tank, # other, . air; below it the floor.
    fn grid(rows: &[&str]) -> impl Fn(isize, isize) -> Kind {
        let rows: Vec<Vec<u8>> = rows.iter().rev().map(|r| r.bytes().collect()).collect();
        move |i, j| {
            if j < 0 {
                return Kind::Floor;
            }
            match rows.get(j as usize).and_then(|r| r.get(i as usize)) {
                Some(b'T') => Kind::Tank,
                Some(b'#') => Kind::Other,
                _ => Kind::Air,
            }
        }
    }

    /// Under a track run on the floor: two rows, one cell wider each side; nothing under the part
    /// of the hull that is in the air, and a gap where the run is shot through.
    #[test]
    fn under_what_rests_on_the_ground() {
        let kind = grid(&[
            "....TTTTTTTTTTTTTT....",
            "....T............T....",
            "....TTTT..TTTT........",
        ]);
        let s = cells(&[(0, 22, 0, 5)], 1, kind);
        let row = |y: isize| {
            (0..22)
                .filter(|&x| s.contains_key(&(x, y)))
                .collect::<Vec<_>>()
        };
        assert_eq!(row(-1), vec![3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]);
        assert_eq!(row(-2), row(-1));
        assert!(s.iter().all(|(&(_, y), &d)| d == (-1 - y) as u8));
    }

    /// A tank on a berm: the shadow darkens the berm's cells under it, and none in the air.
    #[test]
    fn on_terrain_too() {
        let kind = grid(&[
            "..TTTT..", //
            "..####..", "########",
        ]);
        let s = cells(&[(0, 8, 0, 4)], 1, kind);
        let got: Vec<_> = s.keys().copied().collect();
        // (Row 1 is the berm's top, as wide as the tank; row 0 has ground a cell further out.)
        let mut want: Vec<_> = (2..6)
            .map(|x| (x, 1))
            .chain((1..7).map(|x| (x, 0)))
            .collect();
        want.sort();
        assert_eq!(got, want);
    }

    /// A hull in the air casts nothing.
    #[test]
    fn nothing_in_the_air() {
        let kind = grid(&["..TTTT..", "........", "........"]);
        assert!(cells(&[(0, 8, 0, 4)], 1, kind).is_empty());
    }
}
