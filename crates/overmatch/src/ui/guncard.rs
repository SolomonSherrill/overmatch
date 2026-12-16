//! The picture in the firing panel: the tank that fires, with its gun at the height and
//! elevation set, the recoil and the muzzle flash. Drawn pixel by pixel, and only anew when
//! something about it changes.

use super::art::{Art, image};
use crate::palette::{Palettes, Rgb};
use crate::state::*;
use bevy::prelude::*;

/// Size in pixels; each is shown two logical pixels wide.
pub const SIZE: (usize, usize) = (72, 45);
/// Pixels per metre.
const SCALE: f32 = 9.0;
/// The ground's height in the picture.
const GROUND: f32 = 3.0;
/// Where the gun turns, and how long it is.
const TRUNNION: f32 = 30.0;
const BARREL: f32 = 29.0;

/// What the picture shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    /// Height of the gun, in pixels over the ground.
    high: f32,
    elevation_deg: f32,
    /// Pixels the barrel is back.
    recoil: f32,
    /// Size of the muzzle flash, 0 to 3.
    flash: u8,
    palette: u64,
}

impl Card {
    pub fn of(range: &Range, feel: &Feel, palette: u64) -> Card {
        let t = feel.fired_s.unwrap_or(f32::MAX);
        // Back at once, then slowly forward again.
        let recoil = (6.0 * (1.0 - t / 0.6).clamp(0.0, 1.0)).round();
        let flash = match t {
            t if t < 0.05 => 3,
            t if t < 0.10 => 2,
            t if t < 0.16 => 1,
            _ => 0,
        };
        Card {
            high: (range.gun.height_m as f32 * SCALE).round(),
            elevation_deg: (range.gun.elevation_deg as f32 * 20.0).round() / 20.0,
            recoil,
            flash,
            palette,
        }
    }

    fn muzzle(&self) -> Vec2 {
        self.along(BARREL - self.recoil, 0.0)
    }

    /// A point along the barrel, and to its left.
    fn along(&self, far: f32, side: f32) -> Vec2 {
        let way = Vec2::from_angle(self.elevation_deg.to_radians());
        Vec2::new(TRUNNION, GROUND + self.high) + way * far + way.perp() * side
    }

    /// The colour at a pixel (its middle; up is up), if there is anything.
    fn at(&self, p: Vec2, pal: &Palettes) -> Option<[f32; 3]> {
        let rgb = |c: Rgb| [c.0, c.1, c.2];
        let dim = |c: Rgb, k: f32| [c.0 * k, c.1 * k, c.2 * k];
        let cols = &pal.file.scene;
        let (tank, wheel) = (cols.tank, cols.tank_wheel);
        // Flash: a hot core and shorter side jets.
        let f = self.flash as f32;
        let q = p - self.muzzle();
        if f > 0.0 {
            let way = Vec2::from_angle(self.elevation_deg.to_radians());
            let (a, s) = (q.dot(way), q.dot(way.perp()).abs());
            if a > 0.0 && a < 3.0 * f && s < 0.4 * f * (1.0 - a / (3.0 * f)) + 0.6 {
                return Some(if a < f {
                    [1.0, 0.93, 0.75]
                } else {
                    [1.0, 0.6, 0.2]
                });
            }
            if a.abs() < 1.0 && s < 1.3 * f {
                return Some([1.0, 0.6, 0.2]);
            }
        }
        // The gun: barrel, and a thicker mantlet.
        let way = Vec2::from_angle(self.elevation_deg.to_radians());
        let g = p - Vec2::new(TRUNNION, GROUND + self.high);
        let (a, s) = (g.dot(way), g.dot(way.perp()).abs());
        if a > 5.0 && a < BARREL - self.recoil && s < 1.0 {
            return Some(rgb(tank));
        }
        if a > 3.0 && a < 8.0 - 0.5 * self.recoil && s < 2.1 {
            return Some(dim(tank, 0.8));
        }
        // Turret, hull and running gear, as high as the gun needs them.
        let y = p.y - GROUND;
        let h = self.high;
        let wide = |from: f32, to: f32| p.x > from && p.x < to;
        let (belly, deck) = ((0.22 * h).max(1.0), (0.62 * h).max(2.0));
        let roof = h + 4.0;
        if y > deck && y < roof {
            let up = (y - deck) / (roof - deck);
            if wide(13.0 + 2.5 * up, 36.0 - 3.5 * up) {
                let edge = y > roof - 1.0;
                return Some(if edge { rgb(tank) } else { dim(tank, 0.72) });
            }
        }
        // (A hatch on top.)
        if y >= roof && y < roof + 1.5 && wide(18.0, 23.0) {
            return Some(dim(tank, 0.72));
        }
        let wheels = (0.5 * deck).clamp(1.5, 6.0);
        if y > 0.0 && y < 2.0 * wheels {
            for n in 0..5 {
                let c = Vec2::new(10.0 + 8.5 * n as f32, wheels);
                let d = (Vec2::new(p.x, y) - c).length();
                if d < wheels.min(4.0) {
                    return Some(if d < 1.2 { rgb(tank) } else { rgb(wheel) });
                }
            }
        }
        if y > belly && y < deck {
            let up = (y - belly) / (deck - belly);
            let nose = 47.0 + 4.0 * (1.0 - (2.0 * up - 1.0).abs());
            if wide(3.0, nose) {
                let edge = y > deck - 1.0;
                return Some(if edge { rgb(tank) } else { dim(tank, 0.6) });
            }
        }
        // Ground, and at the edge a scale with a mark every metre and one for the gun.
        if y <= 0.0 && y > -1.0 {
            return Some(rgb(wheel));
        }
        if p.x > SIZE.0 as f32 - 2.0 && y > 0.0 && (y % SCALE) < 1.0 && y > 1.0 {
            return Some(rgb(wheel));
        }
        if p.x > SIZE.0 as f32 - 4.0 && (y - h).abs() < 0.6 {
            let c = pal.file.ui.white;
            return Some(rgb(c));
        }
        None
    }

    /// Rows top down.
    fn pixels(&self, pal: &Palettes) -> Vec<u8> {
        let (w, h) = SIZE;
        let place = (0..h).flat_map(|row| (0..w).map(move |x| (x, h - 1 - row)));
        place
            .flat_map(|(x, y)| {
                let p = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
                let c = self.at(p, pal);
                c.map_or([0; 4], |c| [byte(c[0]), byte(c[1]), byte(c[2]), 255])
            })
            .collect()
    }
}

/// Keep the picture up to date.
pub fn refresh(
    range: Res<Range>,
    feel: Res<Feel>,
    pal: Res<Palettes>,
    art: Res<Art>,
    mut images: ResMut<Assets<Image>>,
    mut shown: Local<Option<Card>>,
) {
    let card = Card::of(&range, &feel, pal.generation);
    if *shown == Some(card) {
        return;
    }
    let new = image(SIZE.0, SIZE.1, card.pixels(&pal));
    if images.insert(&art.gun_card, new).is_ok() {
        *shown = Some(card);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::GameData;

    /// The first pixel from the right that is neither ground nor scale: the muzzle (or its
    /// flash).
    fn tip(c: &Card, pal: &Palettes) -> Option<(usize, usize)> {
        let px = c.pixels(pal);
        let solid = |x: usize, row: usize| px[(row * SIZE.0 + x) * 4 + 3] > 0;
        let rows = SIZE.1 - GROUND as usize - 1;
        let (mut best, mut at) = (0, None);
        for row in 0..rows {
            for x in 0..SIZE.0 - 4 {
                if solid(x, row) && x > best {
                    (best, at) = (x, Some((x, SIZE.1 - 1 - row)));
                }
            }
        }
        at
    }

    #[test]
    fn the_gun_is_where_it_is_set_and_moves_when_it_fires() {
        let pal = Palettes::embedded();
        let mut range = Range::new(GameData::embedded());
        let mut feel = Feel::default();
        let mut last = 0;
        for height in [0.5, 1.2, 2.0, 3.0, 4.0] {
            range.gun.height_m = height;
            range.gun.elevation_deg = 0.0;
            let (x, y) = tip(&Card::of(&range, &feel, 0), &pal).unwrap();
            assert!(y > last, "{height} m: the muzzle is at {x}, {y}");
            last = y;
            range.gun.elevation_deg = 10.0;
            let up = tip(&Card::of(&range, &feel, 0), &pal).unwrap();
            assert!(up.1 > y + 2, "{height} m: {up:?} at 10 degrees");
        }
        range.gun.height_m = 1.8;
        range.gun.elevation_deg = 0.3;
        let rest = Card::of(&range, &feel, 0);
        feel.fired_s = Some(0.01);
        let fired = Card::of(&range, &feel, 0);
        assert!(fired.flash == 3 && fired.recoil > 4.0);
        let dark = Card { flash: 0, ..fired };
        assert!(tip(&dark, &pal).unwrap().0 + 3 < tip(&rest, &pal).unwrap().0);
        // It comes to rest again.
        feel.fired_s = Some(0.7);
        assert_eq!(Card::of(&range, &feel, 0), rest);
    }
}
