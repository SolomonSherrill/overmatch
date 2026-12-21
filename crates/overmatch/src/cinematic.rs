//! The cinematic shot (Solomon; CLAUDE.md, Phase 4, and the canvas boards ShotBoard and ShotCam,
//! which win over the older Cine and Bullet boards). When a shot is fired the camera whips to the
//! firing tank at the one zoom that frames all of it, settles on it, and it fires in slow motion
//! (flash, recoil, smoke, a small shake); as the round clears the muzzle the camera locks onto it
//! and keeps it in the middle of the screen, in both directions, at that same zoom, while time
//! speeds up along one smooth curve: the world races past (the tank slides away behind, the near
//! ground streaks, the hills slide at their parallax) across the true distance, and slows back
//! down to slow motion just before the hit, the target sliding in at the ground's speed. At the
//! first contact playback takes over exactly where and as the sim's shell is; the camera eases in
//! a touch and then moves smoothly to the view the player aimed from while the impact plays
//! slowly. The panels are hidden, thin bars close the top and bottom, and any key or click skips
//! to the hit. Visual only: the sim runs ahead underneath and nothing here reaches it; replays
//! never play it.

use crate::attacker::{Attacker, Screen};
use crate::backdrop;
use crate::player::Player;
use crate::render::CamState;
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use overmatch_core::Body;
use serde::Deserialize;

pub const EMBEDDED: &str = include_str!("../../../assets/data/player_tanks.ron");

/// The sequence, s of real time (placeholders): the whip pan to the firing tank; it settles on
/// the tank before it fires (Solomon: about half a second longer than at first); its flash and
/// recoil; the round leaving; the slow beat after firing, with the camera locking onto the round,
/// long enough to see the recoil and smoke while the tank is still in frame (Solomon: about
/// 0.8 s); the flight to the first contact, as long as the round's real flight time asks for
/// within the cap; then, while the impact plays, the ease in and the move to the aiming view.
pub const WHIP_S: f32 = 0.3;
const FIRE_AT_S: f32 = 0.95;
const FLASH_S: f32 = 0.12;
const RECOIL_S: f32 = 0.3;
const LAUNCH_S: f32 = FIRE_AT_S + 0.03;
const BEAT_END_S: f32 = FIRE_AT_S + 0.8;
/// The camera takes so long to lock onto the round once it is out.
const LOCK_S: f32 = 0.25;
/// The flight from the end of the beat to the first contact: so many seconds, and so many more
/// per second of the real flight, within these.
const FLY_BASE_S: f32 = 0.45;
const FLY_PER_S: f32 = 0.3;
const FLY_MIN_S: f32 = 0.6;
const FLY_MAX_S: f32 = 1.25;
/// The speed curve over the flight, as shares of its time: up from slow motion, held, down to
/// slow motion, and the last stretch to the contact in slow motion.
const UP: f32 = 0.3;
const DOWN: f32 = 0.3;
const LAST: f32 = 0.12;
/// From the first shot of the tank to the first contact it takes at most this long (Solomon:
/// about 3 s); the ease in and the move back play over the impact, which plays anyway.
pub const MOST_S: f32 = BEAT_END_S + FLY_MAX_S;
const _: () = assert!(MOST_S <= 3.0 + 1e-3);
// At the contact the camera eases in to the nearest clean pixel ratio about 1.7-2x the flight's
// zoom (Solomon, decision 20): a whole number of cells per screen point or of points per cell, so
// that the impact is drawn on a clean grid, over `IN_S`; then it moves to the aiming view over
// `BACK_S`. (See `clean_contact`.)
const IN_S: f32 = 0.3;
const BACK_S: f32 = 0.5;
/// The shake when it fires: from so long after, so many sprite pixels across and up (from the
/// design reference).
const SHAKE: [(f32, f32, f32); 5] = [
    (0.0, 0.0, 0.0),
    (0.03, -2.0, 0.0),
    (0.06, 2.0, 1.0),
    (0.09, -1.0, 0.0),
    (0.12, 0.0, -1.0),
];
const SHAKE_S: f32 = 0.15;
/// The smoke drifts up and back a pixel at a time and fades in as many steps, over so long.
const SMOKE_STEPS: f32 = 12.0;
const SMOKE_S: f32 = 1.3;
/// A sprite pixel of the player's tank, mm: they are drawn at about 38 pixels per metre, so the
/// tank stands at its true size in the world and its muzzle at its true height.
pub const SPRITE_MM: f32 = 1000.0 / 38.0;
/// On the tank: the room left in front of the muzzle for the round to come out into (sprite
/// pixels), and the share of the window the tank and that room may take.
const ROOM_PX: f32 = 60.0;
const TANK_ACROSS: f32 = 0.96;
/// Where the ground is on the screen while the camera is on the tank (share of the height from
/// the bottom).
const GROUND_UP: f32 = 0.22;
/// Each letterbox bar, as a share of the window's height.
const BAR: f32 = 0.07;
/// In front of the backdrop and its ground, behind the range's cells; the round over everything.
const TANK_Z: f32 = -0.8;
const SHELL_Z: f32 = 6.0;
/// The widest the barrel is drawn (sprite pixels): wider than that is the mantlet or the hull.
const BORE_MAX_PX: usize = 14;
/// Speed lines on the near ground while the world races past: how many, and how many picture
/// pixels they move per metre of the real flight (the nearest fastest).
const STREAKS: usize = 26;
const STREAK_PX_PER_M: f32 = 0.7;
/// Slow motion at both ends of the flight: the display's rate while a shell flies freely
/// (`recording::FLIGHT`), so the hand-over to playback is at the speed playback has there.
const SLOW_RATE: f32 = overmatch_core::recording::FLIGHT as f32;
/// APFSDS: the sabot petals come off so long after the round leaves the muzzle, drift apart at
/// so many m/s, and tumble through a quarter turn so often.
const PEEL_S: f32 = 0.06;
const PETAL_MS: f32 = 0.9;
const TUMBLE_S: f32 = 0.07;
const SABOT: [f32; 3] = [0.42, 0.43, 0.45];

/// The player's tank as drawn in the cinematic shot (assets/data/player_tanks.ron).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlayerTank {
    pub id: String,
    /// (For whoever reads the data; not shown yet.)
    #[allow(dead_code)]
    pub name: String,
    /// The calibre of its gun, mm: it is the tank for the shots of that gun.
    pub gun_mm: f64,
    pub size: (usize, usize),
    /// The row it stands on, and the middle of its muzzle (column, row).
    pub ground: usize,
    pub muzzle: (usize, usize),
    /// Key, colour (sRGB hex), opacity.
    pub palette: Vec<(String, String, f32)>,
    pub frames: Frames,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frames {
    pub idle: Vec<String>,
    pub flash: Vec<String>,
    pub recoil: Vec<String>,
    pub smoke: Vec<String>,
    pub smoke_fx: Vec<String>,
}

/// A frame of the firing tank; `Smoke` has the drifting smoke over it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Frame {
    Idle,
    Flash,
    Recoil,
    Smoke,
}

/// The layers of a tank's picture: its four frames, then the smoke.
const LAYERS: usize = 5;

impl PlayerTank {
    pub fn embedded() -> Vec<PlayerTank> {
        ron::from_str(EMBEDDED).expect("assets/data/player_tanks.ron")
    }

    /// The tank for the shots of a gun of `gun_mm`: the one whose gun is nearest in calibre.
    pub fn for_gun(all: &[PlayerTank], gun_mm: f64) -> Option<usize> {
        let off = |n: usize| (all[n].gun_mm - gun_mm).abs();
        (0..all.len()).min_by(|&a, &b| off(a).total_cmp(&off(b)))
    }

    fn rows(&self, layer: usize) -> &[String] {
        let f = &self.frames;
        [&f.idle, &f.flash, &f.recoil, &f.smoke, &f.smoke_fx][layer]
    }

    /// The run of opaque pixels in column `x` of `px` that holds row `y`, top and bottom row.
    fn run(&self, px: &[[u8; 4]], x: usize, y: usize) -> Option<(usize, usize)> {
        let (w, h) = self.size;
        let solid = |y: usize| px[y * w + x][3] > 0;
        if x >= w || y >= h || !solid(y) {
            return None;
        }
        let (mut top, mut bottom) = (y, y);
        while top > 0 && solid(top - 1) {
            top -= 1;
        }
        while bottom + 1 < h && solid(bottom + 1) {
            bottom += 1;
        }
        Some((top, bottom))
    }

    /// The first column of the barrel, where it leaves the mantlet: the barrel runs from there to
    /// the muzzle, no wider than `BORE_MAX_PX`.
    pub fn barrel_root(&self) -> usize {
        let Ok(idle) = self.pixels(0) else {
            return self.muzzle.0;
        };
        let mut root = self.muzzle.0;
        while root > 0 {
            match self.run(&idle, root - 1, self.muzzle.1) {
                Some((t, b)) if b - t < BORE_MAX_PX => root -= 1,
                _ => break,
            }
        }
        root
    }

    /// How many whole pixels column `x` of the barrel rises at `elevation_deg` (Solomon: the
    /// barrel is drawn at the shot's real elevation, re-drawn in whole pixels, never turned as a
    /// picture).
    fn rise(root: usize, x: usize, elevation_deg: f64) -> i32 {
        let tan = elevation_deg.to_radians().tan();
        ((x.saturating_sub(root) as f64 + 0.5) * tan).round() as i32
    }

    /// How many whole pixels the muzzle rises at `elevation_deg`.
    pub fn lift(&self, elevation_deg: f64) -> i32 {
        Self::rise(
            self.barrel_root(),
            self.muzzle.0.saturating_sub(1),
            elevation_deg,
        )
    }

    /// A layer with its barrel at `elevation_deg`: each column of the barrel moved up by its rise,
    /// and what is in front of the muzzle (the flash) with the muzzle.
    pub fn tilted(&self, layer: usize, elevation_deg: f64) -> Result<Vec<[u8; 4]>, String> {
        let px = self.pixels(layer)?;
        let (w, h) = self.size;
        let root = self.barrel_root();
        let mut out = px.clone();
        for x in root..w {
            let d = Self::rise(root, x.min(self.muzzle.0 - 1), elevation_deg);
            let rows = match x < self.muzzle.0 {
                true => match self.run(&px, x, self.muzzle.1) {
                    Some((t, b)) if b - t < BORE_MAX_PX => t..b + 1,
                    _ => continue,
                },
                false => 0..h,
            };
            if d == 0 {
                continue;
            }
            for y in rows.clone() {
                out[y * w + x] = [0; 4];
            }
            for y in rows {
                let to = y as i32 - d;
                if (0..h as i32).contains(&to) {
                    out[to as usize * w + x] = px[y * w + x];
                }
            }
        }
        Ok(out)
    }

    /// The pixels of a layer, RGBA, top row first.
    pub fn pixels(&self, layer: usize) -> Result<Vec<[u8; 4]>, String> {
        let (w, h) = self.size;
        let rows = self.rows(layer);
        if rows.len() != h {
            return Err(format!("{}: {} rows, not {h}", self.id, rows.len()));
        }
        let colors: Vec<(char, [u8; 4])> = (self.palette.iter())
            .map(|(k, hex, a)| {
                let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
                let alpha = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
                (
                    k.chars().next().unwrap_or('.'),
                    [(v >> 16) as u8, (v >> 8) as u8, v as u8, alpha],
                )
            })
            .collect();
        let mut out = Vec::with_capacity(w * h);
        for (y, row) in rows.iter().enumerate() {
            let (start, mut n) = (out.len(), 0usize);
            for c in row.chars() {
                if let Some(d) = c.to_digit(10) {
                    n = n * 10 + d as usize;
                    continue;
                }
                let px = match c {
                    '.' => [0; 4],
                    _ => {
                        colors
                            .iter()
                            .find(|p| p.0 == c)
                            .ok_or(format!("{}: no colour {c:?}", self.id))?
                            .1
                    }
                };
                out.extend(std::iter::repeat_n(px, n));
                n = 0;
            }
            if out.len() - start != w {
                return Err(format!(
                    "{}: row {y} is {} wide, not {w}",
                    self.id,
                    out.len() - start
                ));
            }
        }
        Ok(out)
    }
}

/// The shot's path as drawn: for points along it, the real distance flown to there (m), where it
/// is drawn in the world (mm) and which way the round points there (radians).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub pts: Vec<(f32, Vec2, f32)>,
}

impl Path {
    /// Its real length, m.
    pub fn len(&self) -> f32 {
        self.pts.last().map_or(0.0, |p| p.0)
    }

    /// Where the round is drawn `s` m into its flight, and which way it points.
    pub fn at(&self, s: f32) -> (Vec2, f32) {
        let n = self.pts.len();
        if n < 2 {
            return self.pts.first().map_or((Vec2::ZERO, 0.0), |p| (p.1, p.2));
        }
        let i = self.pts.partition_point(|p| p.0 < s).clamp(1, n - 1);
        let (a, b) = (self.pts[i - 1], self.pts[i]);
        let u = ((s - a.0) / (b.0 - a.0).max(1e-9)).clamp(0.0, 1.0);
        (a.1.lerp(b.1, u), a.2 + (b.2 - a.2) * u)
    }

    /// The shot from the muzzle, drawn at `muzzle` (world, mm) `gap` mm before the range's edge,
    /// along the gun's own flight `flight` (m from the gun's foot to the range's edge, as
    /// `Gun::path` has it), then through the range as the sim recorded it: `poses` (the shell's
    /// body-frame origin and angle, world mm, from the frame it is fired on). With `gap` the true
    /// distance (as the cinematic shot draws it) every point is where it really is; a shorter gap
    /// squeezes the distance (true near the muzzle and near the range, so neither end bends). The
    /// heights stay true; where the sprite's muzzle and the gun's real height differ, and where
    /// the shot came into the range off the gun's own line (dispersion), the difference is taken
    /// up evenly along the gap, so it is one smooth curve from the muzzle to the shell.
    pub fn new(
        flight: &[overmatch_core::V2],
        muzzle: Vec2,
        gap: f32,
        poses: &[(Vec2, f32)],
    ) -> Path {
        let (Some(first), Some(last), Some(&(p0, a0))) =
            (flight.first(), flight.last(), poses.first())
        else {
            return Path::default();
        };
        let x_end = last.x * 1000.0;
        let gap = (gap as f64).min(x_end).max(1.0);
        let squeeze = squeezer(x_end, gap);
        // The gun's own line at the range's edge, and where the shell is on it.
        let slope = match flight.len() {
            n if n >= 2 => {
                let d = flight[n - 1] - flight[n - 2];
                d.y / d.x.max(1e-9)
            }
            _ => 0.0,
        };
        let edge_y = p0.y as f64 - slope * p0.x as f64;
        let start = muzzle.y as f64 - first.y * 1000.0;
        let end = edge_y - last.y * 1000.0;
        let mut pts: Vec<(f32, Vec2, f32)> = Vec::with_capacity(flight.len() + poses.len());
        let (mut s, mut was) = (0.0f64, *first);
        for p in flight {
            s += (*p - was).len();
            was = *p;
            let along = squeeze(p.x * 1000.0);
            // (Eased in and out, so it leaves along the barrel and meets the shell's own line.)
            let u = along / gap;
            let u = u * u * (3.0 - 2.0 * u);
            let y = p.y * 1000.0 + start * (1.0 - u) + end * u;
            let at = Vec2::new((muzzle.x as f64 + along) as f32, y as f32);
            pts.push((s as f32, at, 0.0));
        }
        // (Which way it points: along the curve as drawn.)
        for i in 0..pts.len() {
            let (a, b) = (
                pts[i.saturating_sub(1)].1,
                pts[(i + 1).min(pts.len() - 1)].1,
            );
            let d = b - a;
            pts[i].2 = if d == Vec2::ZERO { 0.0 } else { d.y.atan2(d.x) };
        }
        // Into the range: as recorded.
        let mut at = pts.last().map_or(p0, |p| p.1);
        for &(p, angle) in poses {
            s += (p.distance(at) / 1000.0) as f64;
            at = p;
            pts.push((s as f32, p, angle));
        }
        // (The last point of the gun's flight turns to the shell's own angle.)
        if let Some(n) = pts.len().checked_sub(poses.len() + 1) {
            pts[n].2 = a0;
        }
        Path { pts }
    }
}

/// How far along the gap a point `x` mm from the gun is drawn, for a real distance `x_end` drawn
/// as `gap`: true distance near both ends, squeezed evenly between, smooth throughout.
fn squeezer(x_end: f64, gap: f64) -> impl Fn(f64) -> f64 {
    let l = gap / 4.0;
    let a = 1.0 - (-x_end / l).exp();
    let c = ((gap - 2.0 * l * a) / (x_end - 2.0 * l * a)).clamp(0.0, 1.0);
    move |x: f64| {
        if x_end <= gap {
            return x;
        }
        let x = x.clamp(0.0, x_end);
        let near = l * (1.0 - (-x / l).exp());
        let far = l * ((-(x_end - x) / l).exp() - (-x_end / l).exp());
        c * x + (1.0 - c) * (near + far)
    }
}

/// Where everything is for one cinematic shot, fixed when it starts (mm in the world).
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    /// The view the player aimed from: its middle and zoom (pixels per cell).
    pub aim: Vec2,
    pub aim_ppc: f32,
    /// The view on the firing tank, the whole tank in it, and its zoom: the one zoom of the whole
    /// shot, from the whip to the contact.
    pub tank_view: Vec2,
    pub hold_ppc: f32,
    /// The zoom at the contact (`clean_contact`), in physical pixels per cell.
    pub contact_ppc: f32,
    /// The top left corner of the firing tank's picture, and the middle of its muzzle: at the
    /// true distance from the range.
    pub corner: Vec2,
    pub muzzle: Vec2,
    /// A sprite pixel, mm.
    pub px: f32,
    /// Screen pixels per picture pixel (backdrop and sprite): as usual, and on the tank.
    pub k: f32,
    pub k_hold: f32,
    pub path: Path,
    /// The speed of the flight, m of it per s of the cinematic: in slow motion as it leaves the
    /// muzzle and before the contact, and the fastest between.
    pub slow_from: f32,
    pub slow_to: f32,
    pub fastest: f32,
    /// When the round meets the first thing (where playback takes over), and when it ends, s.
    pub contact_s: f32,
    pub end_s: f32,
    pub range_m: f32,
    /// The window, physical pixels; a cell, mm.
    pub window: Vec2,
    pub cell: f32,
    /// The round's length, mm, and whether it sheds a sabot (APFSDS).
    pub round_mm: f32,
    pub sabot: bool,
}

/// What is shown at one moment of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The middle of the view (mm), its zoom (pixels per cell) and the size of a picture pixel
    /// (screen pixels: backdrop and sprite).
    pub camera: Vec2,
    pub ppc: f32,
    pub picture_px: f32,
    pub frame: Frame,
    /// The smoke's offset (sprite pixels, back and up) and opacity, while there is any.
    pub smoke: Option<(Vec2, f32)>,
    /// The round: where its body-frame origin is drawn and which way it points.
    pub round: Option<(Vec2, f32)>,
    /// The real distance it has flown, m (for the readout).
    pub flown_m: f32,
    /// The ground streaks past (while the world races by).
    pub streaking: bool,
    pub done: bool,
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The integral of `smooth` from 0 to `x`.
fn smooth_area(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * x - 0.5 * x * x * x * x
}

/// How much closer than the flight's zoom the contact is framed, about (decision 20: 1.7-2x).
pub const CONTACT_IN: f32 = 1.85;

/// The zoom at the contact, physical pixels per cell, for the flight's `hold_ppc` on a screen of
/// `scale` pixels per point: of the zooms the renderer draws cleanly (`render::whole_scale`), those
/// that are a whole number of points per cell or of cells per point (one 4 mm cell per point at
/// Standard on a typical window, 2 x 2 cells per point at Fine, 2 x 2 points per cell on a very
/// large screen), the nearest to `CONTACT_IN` times closer, on a log scale; always closer than the
/// flight. (On a screen whose scale is not whole, any clean zoom.)
pub fn clean_contact(hold_ppc: f32, scale: f32) -> f32 {
    let scale = scale.max(0.1);
    let whole = |x: f32| x >= 1.0 - 1e-3 && (x - x.round()).abs() < 1e-3;
    let zooms = (1..=40)
        .map(|n| n as f32)
        .chain((1..=3).map(|n| 0.5f32.powi(n)))
        .filter(|&v| v > hold_ppc * 1.0001);
    let clean: Vec<f32> = zooms
        .clone()
        .filter(|&v| whole(v / scale) || whole(scale / v))
        .collect();
    let pick = if clean.is_empty() {
        zooms.collect()
    } else {
        clean
    };
    let off = |v: f32| ((v / hold_ppc).ln() - CONTACT_IN.ln()).abs();
    pick.into_iter()
        .min_by(|a, b| off(*a).total_cmp(&off(*b)))
        .unwrap_or(hold_ppc)
}

/// From `a` to `b` (pixels per cell) at `u`, in `steps` whole steps (on a log scale).
fn zoom(a: f32, b: f32, u: f32, steps: f32) -> f32 {
    let q = (u.clamp(0.0, 1.0) * steps).round() / steps.max(1.0);
    a * (b / a).powf(q)
}

/// The inputs of a plan that come from the game: the view aimed from, the window, the cell size.
#[derive(Clone, Copy, Debug)]
pub struct Setting {
    pub aim: Vec2,
    pub aim_ppc: f32,
    pub window: Vec2,
    pub cell: f32,
    /// Physical pixels per screen point (2 on a Retina screen).
    pub scale: f32,
}

/// How a shot flies, for its plan: the gun's own flight (m from its foot to the range's edge),
/// its real time, the speeds at the muzzle and at the range (m/s), and the elevation.
#[derive(Clone, Debug)]
pub struct Shot {
    pub flight: Vec<overmatch_core::V2>,
    pub flight_s: f32,
    pub muzzle_ms: f32,
    pub arrival_ms: f32,
    pub elevation_deg: f64,
}

impl Plan {
    /// For `shot`, recorded in the range as `poses` up to the hand-over; the round `round_mm`
    /// long; fired by `tank`.
    pub fn new(
        at: Setting,
        tank: &PlayerTank,
        shot: &Shot,
        poses: &[(Vec2, f32)],
        round_mm: f32,
        sabot: bool,
    ) -> Plan {
        let (pw, ph) = (at.window.x.max(1.0), at.window.y.max(1.0));
        let px = SPRITE_MM;
        let k = (pw / backdrop::W as f32)
            .ceil()
            .max((ph / backdrop::H as f32).ceil())
            .max(1.0);
        // All of the tank and room in front of it in frame, with whole screen pixels per sprite
        // pixel.
        let wide = tank.size.0 as f32 + ROOM_PX;
        let k_hold = (pw * TANK_ACROSS / wide).floor().clamp(1.0, k);
        let hold_ppc = k_hold * at.cell / px;
        let screen = Vec2::new(pw, ph) * px / k_hold;
        // The true distance from the muzzle to the range's edge.
        let range_m = shot.flight.last().map_or(0.0, |p| p.x as f32);
        let lift = tank.lift(shot.elevation_deg) as f32;
        let muzzle = Vec2::new(
            -range_m * 1000.0,
            (tank.ground as f32 - tank.muzzle.1 as f32 - 0.5 + lift) * px,
        );
        let corner = Vec2::new(
            muzzle.x - tank.muzzle.0 as f32 * px,
            tank.ground as f32 * px,
        );
        let tank_view = Vec2::new(corner.x + 0.5 * wide * px, (0.5 - GROUND_UP) * screen.y);
        let path = Path::new(&shot.flight, muzzle, range_m * 1000.0, poses);
        let fly = (FLY_BASE_S + FLY_PER_S * shot.flight_s).clamp(FLY_MIN_S, FLY_MAX_S);
        let contact_s = BEAT_END_S + fly;
        let (slow_from, slow_to) = (shot.muzzle_ms * SLOW_RATE, shot.arrival_ms * SLOW_RATE);
        // The fastest: what makes the curve cover the whole path by the contact.
        let beat = slow_from * (BEAT_END_S - LAUNCH_S);
        let rest = (path.len() - beat).max(0.0);
        let last = 1.0 - UP - DOWN - LAST;
        let fixed = slow_from * 0.5 * UP + slow_to * (0.5 * DOWN + LAST);
        let fastest = ((rest / fly - fixed) / (0.5 * UP + last + 0.5 * DOWN))
            .max(slow_from)
            .max(slow_to);
        Plan {
            aim: at.aim,
            aim_ppc: at.aim_ppc,
            tank_view,
            hold_ppc,
            contact_ppc: clean_contact(hold_ppc, at.scale),
            corner,
            muzzle,
            px,
            k,
            k_hold,
            range_m,
            path,
            slow_from,
            slow_to,
            fastest,
            contact_s,
            end_s: contact_s + IN_S + BACK_S,
            window: Vec2::new(pw, ph),
            cell: at.cell,
            round_mm,
            sabot,
        }
    }

    /// The flight's speed `u` of the way from the end of the beat to the contact, m per s.
    #[cfg(test)]
    fn rate(&self, u: f32) -> f32 {
        let (a, m, b) = (self.slow_from, self.fastest, self.slow_to);
        let hold = 1.0 - LAST - DOWN;
        if u < UP {
            a + (m - a) * smooth(u / UP)
        } else if u < hold {
            m
        } else if u < 1.0 - LAST {
            m + (b - m) * smooth((u - hold) / DOWN)
        } else {
            b
        }
    }

    /// How far (m) the curve has gone `u` of the way through the flight, in units of the flight's
    /// time: the integral of `rate`.
    fn area(&self, u: f32) -> f32 {
        let (a, m, b) = (self.slow_from, self.fastest, self.slow_to);
        let hold = 1.0 - LAST - DOWN;
        let up = |x: f32| UP * (a * x + (m - a) * smooth_area(x));
        let down = |x: f32| DOWN * (m * x + (b - m) * smooth_area(x));
        let u = u.clamp(0.0, 1.0);
        if u < UP {
            up(u / UP)
        } else if u < hold {
            up(1.0) + m * (u - UP)
        } else if u < 1.0 - LAST {
            up(1.0) + m * (hold - UP) + down((u - hold) / DOWN)
        } else {
            up(1.0) + m * (hold - UP) + down(1.0) + b * (u - 1.0 + LAST)
        }
    }

    /// How far the round has flown `t` s in, m along its path, once it has left the muzzle: slowly
    /// through the beat, then along one smooth curve of speed up to the fastest and back down to
    /// slow motion, reaching the first contact at `contact_s`. (Never backwards, never pulsing.)
    pub fn flown(&self, t: f32) -> Option<f32> {
        if t < LAUNCH_S {
            return None;
        }
        let beat = self.slow_from * (t.min(BEAT_END_S) - LAUNCH_S);
        if t < BEAT_END_S {
            return Some(beat);
        }
        let fly = self.contact_s - BEAT_END_S;
        let u = ((t - BEAT_END_S) / fly).clamp(0.0, 1.0);
        let all = self.area(1.0).max(1e-6);
        let rest = (self.path.len() - beat).max(0.0);
        Some(beat + rest * self.area(u) / all)
    }

    /// The round's speed on the screen at `t`, m of its flight per s.
    #[cfg(test)]
    pub fn speed(&self, t: f32) -> f32 {
        match t {
            t if t < LAUNCH_S || t >= self.contact_s => 0.0,
            t if t < BEAT_END_S => self.slow_from,
            t => {
                let fly = self.contact_s - BEAT_END_S;
                let rest = (self.path.len() - self.slow_from * (BEAT_END_S - LAUNCH_S)).max(0.0);
                let k = rest / self.area(1.0).max(1e-6);
                k * self.rate((t - BEAT_END_S) / fly) / fly
            }
        }
    }

    /// Where the round is drawn `t` s in, if it is out of the muzzle and has not met anything.
    pub fn round(&self, t: f32) -> Option<(Vec2, f32)> {
        let s = self.flown(t)?;
        (s >= 0.5e-3 * self.round_mm && t < self.contact_s).then(|| self.path.at(s))
    }

    /// The middle of the view locked onto the round at `t`: the round in the middle.
    fn locked(&self, t: f32) -> Vec2 {
        self.path.at(self.flown(t).unwrap_or(0.0)).0
    }

    /// What is shown `t` s in; `natural` is the view the camera would have by itself (middle,
    /// zoom), where it ends.
    pub fn at(&self, t: f32, natural: (Vec2, f32)) -> Moment {
        let lerp = |a: Vec2, b: Vec2, s: f32| a + (b - a) * s;
        let done = t >= self.end_s;
        let steps = (self.k - self.k_hold).abs().max(4.0);
        let lock = LAUNCH_S + 0.05;
        let back = self.contact_s + IN_S;
        let (camera, ppc, picture_px) = if done {
            (natural.0, natural.1, self.k)
        } else if t < WHIP_S {
            let u = smooth(t / WHIP_S);
            let kp = (self.k + (self.k_hold - self.k) * u).round();
            let q = match self.k != self.k_hold {
                true => (self.k - kp) / (self.k - self.k_hold),
                false => u,
            };
            let ppc = zoom(self.aim_ppc, self.hold_ppc, q, steps);
            (lerp(self.aim, self.tank_view, u), ppc, kp)
        } else if t < lock {
            (self.tank_view, self.hold_ppc, self.k_hold)
        } else if t < self.contact_s {
            // Locked onto the round (eased onto it as it clears the muzzle): one zoom throughout.
            let u = smooth((t - lock) / LOCK_S);
            let at = lerp(self.tank_view, self.locked(t), u);
            (at, self.hold_ppc, self.k_hold)
        } else if t < back {
            // At the contact: still, easing in to the clean grid (on a log scale, so the zoom's
            // speed eases in and out too).
            let u = smooth((t - self.contact_s) / IN_S);
            let at = self.locked(self.contact_s);
            let ppc = self.hold_ppc * (self.contact_ppc / self.hold_ppc).powf(u);
            (at, ppc, self.k_hold)
        } else {
            // Then smoothly to the aiming view, in whole steps of zoom.
            let u = smooth((t - back) / BACK_S);
            let from = self.contact_ppc;
            let ppc = crate::render::whole_scale(zoom(from, natural.1, u, 6.0));
            let kp = (self.k_hold + (self.k - self.k_hold) * u).round();
            let at = lerp(self.locked(self.contact_s), natural.0, u);
            (at, ppc, kp)
        };
        let fired = t - FIRE_AT_S;
        let shake = match fired {
            f if (0.0..SHAKE_S).contains(&f) && !done => {
                let s = SHAKE.iter().rev().find(|s| s.0 <= f).unwrap_or(&SHAKE[0]);
                Vec2::new(s.1, s.2) * self.px
            }
            _ => Vec2::ZERO,
        };
        let frame = match fired {
            f if f < 0.0 => Frame::Idle,
            f if f < FLASH_S => Frame::Flash,
            f if f < FLASH_S + RECOIL_S => Frame::Recoil,
            _ => Frame::Smoke,
        };
        let smoke = (frame == Frame::Smoke).then(|| {
            let step = ((fired - FLASH_S - RECOIL_S) / SMOKE_S * SMOKE_STEPS).floor();
            (Vec2::new(-step, step), 1.0 - step / SMOKE_STEPS)
        });
        let flown = self.flown(t.min(self.contact_s)).unwrap_or(0.0);
        // (The streaks show while the world races by: from half way up to half way down.)
        let fly = self.contact_s - BEAT_END_S;
        let (from, to) = (
            BEAT_END_S + 0.5 * UP * fly,
            self.contact_s - (LAST + 0.5 * DOWN) * fly,
        );
        Moment {
            camera: camera + shake,
            ppc,
            picture_px,
            frame,
            smoke: smoke.filter(|s| s.1 > 0.0 && !done),
            round: if done { None } else { self.round(t) },
            flown_m: flown.min(self.range_m),
            streaking: t >= from && t < to,
            done,
        }
    }

    /// The sabot petals `t` s in (APFSDS): where each one's middle is and how far it has turned
    /// (quarter turns), once the round has left the muzzle.
    pub fn petals(&self, t: f32) -> Vec<(Vec2, u32)> {
        if !self.sabot || t < LAUNCH_S || t >= self.contact_s {
            return Vec::new();
        }
        // (Once the round is out of the muzzle.)
        if self.round(t).is_none() {
            return Vec::new();
        }
        let free = (t - LAUNCH_S - PEEL_S).max(0.0);
        let peel = LAUNCH_S + PEEL_S;
        let (at, angle) = self.path.at(self.flown(t.min(peel)).unwrap_or(0.0));
        let ahead = Vec2::from_angle(angle);
        // (They lag behind the round from where they came off, drift apart and fall.)
        let speed = self.slow_from * 0.6;
        [1.0f32, -1.0]
            .into_iter()
            .map(|side| {
                let off = ahead.perp() * side * (self.round_mm / 12.0 + PETAL_MS * free * 1e3);
                let fall = Vec2::NEG_Y * 0.5 * 9.81e3 * free * free;
                let p = at + ahead * speed * free * 1e3 + off + fall;
                (p, (free / TUMBLE_S) as u32)
            })
            .collect()
    }
}

/// Whether a shot fired now plays the cinematic shot: in levels (Attacker only), also in the test
/// range (Everywhere), or never. Not on the drawing board.
pub fn wanted(mode: Cinematic, screen: Screen, editing: bool) -> bool {
    let place = match mode {
        Cinematic::AttackerOnly => screen == Screen::Level,
        Cinematic::Everywhere => matches!(screen, Screen::Level | Screen::Range),
        Cinematic::Off => false,
    };
    place && !editing
}

struct Run {
    t: f32,
    plan: Plan,
    tank: usize,
    /// Playback has taken over at the contact; the camera still eases in and moves back.
    handed: bool,
    /// The fired shell as it was laid out when the shot began: the round drawn along the path is
    /// these cells, at each pose.
    body: Body,
    /// The poses recorded up to the hand-over are in the plan (until then it ends where the shell
    /// came in, and is planned again once the sim has got that far).
    known: bool,
    again: Again,
}

/// What the plan is made from, kept to make it again once the recording has got further.
struct Again {
    setting: Setting,
    shot: Shot,
    start: (Vec2, f32),
}

/// What is on the screen for it, made the first time it is needed.
struct Looks {
    /// The firing tank's layers, with the barrel at the shot's elevation (for which tank and
    /// elevation, in thousandths of a degree).
    images: [Handle<Image>; LAYERS],
    made_for: Option<(usize, i64)>,
    tank: Entity,
    smoke: Entity,
    /// The round, its tracer trail, a sabot's petals and the streaks on the ground.
    mesh: Handle<Mesh>,
    bars: [Entity; 2],
    readout: Entity,
}

#[derive(Resource)]
pub struct Cine {
    pub tanks: Vec<PlayerTank>,
    run: Option<Run>,
    looks: Option<Looks>,
    /// The view the camera would have by itself (middle, pixels per cell): where it ends.
    natural: (Vec2, f32),
}

impl Default for Cine {
    fn default() -> Self {
        Cine {
            tanks: PlayerTank::embedded(),
            run: None,
            looks: None,
            natural: (Vec2::ZERO, 1.0),
        }
    }
}

/// The fired shell's poses from the frame the shot begins on to the one playback hands over at
/// (the first after it where the display slows down before the hit, as `Player::skip_flight`
/// finds it), if the recording has got that far.
fn handover_poses(take: &crate::player::Take) -> Option<Vec<(Vec2, f32)>> {
    use overmatch_core::recording::{FLIGHT, Motion};
    let frames = &take.rec.frames;
    let slow =
        |f: &&overmatch_core::recording::Frame| f.rate < FLIGHT || f.motion == Motion::Impact;
    let h = frames.iter().skip(1).position(|f| slow(&f))? + 1;
    let pose = |f: &overmatch_core::recording::Frame| {
        f.primary_pose()
            .map(|(p, a)| (Vec2::new(p.x as f32, p.y as f32), a as f32))
    };
    frames[..=h].iter().map(pose).collect()
}

impl Cine {
    /// It is playing up to the contact: playback of the shot is held, the round is drawn here.
    pub fn holds(&self) -> bool {
        self.run.as_ref().is_some_and(|r| !r.handed)
    }

    /// It is on the screen (up to the contact, and while the camera eases in and moves back to
    /// the aiming view): it has the camera, the panels are hidden.
    pub fn shows(&self) -> bool {
        self.run.is_some()
    }

    fn moment(&self) -> Option<Moment> {
        let r = self.run.as_ref()?;
        Some(r.plan.at(r.t, self.natural))
    }

    /// Where the camera looks and at which zoom, while it plays.
    pub fn view(&self) -> Option<(Vec2, f32)> {
        self.moment().map(|m| (m.camera, m.ppc))
    }

    /// Screen pixels per backdrop pixel while it plays (it zooms out with whole pixels).
    pub fn picture_px(&self) -> Option<f32> {
        self.moment().map(|m| m.picture_px)
    }

    /// The camera's own view, worked out each frame before it is overridden here: where this
    /// ends.
    pub fn set_natural(&mut self, at: Vec2, ppc: f32) {
        self.natural = (at, ppc);
    }

    /// Where the fired shell's middle will be when it hands over (for the camera's own view to
    /// follow it there, as it will after), while it plays.
    pub fn shell_target(&self) -> Option<Vec2> {
        let r = self.run.as_ref()?;
        let (at, angle) = r.plan.path.pts.last().map(|p| (p.1, p.2))?;
        let mut b = r.body.clone();
        (b.pos, b.angle) = (
            overmatch_core::V2::new(at.x as f64, at.y as f64),
            angle as f64,
        );
        let c = b.com_world();
        Some(Vec2::new(c.x as f32, c.y as f32))
    }

    fn begin(
        &self,
        range: &Range,
        attacker: &Attacker,
        cam: &CamState,
        player: &Player,
    ) -> Option<Run> {
        let take = player.take.as_ref().filter(|t| t.is_shot())?;
        let shell = range.shell();
        // The fired shell as the sim laid it out; in a level it may not be in the scene yet when
        // the shot is fired (bug: the cinematic shot never played in levels), so it is laid out
        // the same way at the range's edge, along the line it comes in on.
        let body = match player.scene.bodies.iter().find(|b| b.primary) {
            Some(b) => b.clone(),
            None => {
                let (at, vel) = range.entry()?;
                let angle = vel.y.atan2(vel.x);
                Body::new(shell, &range.data, range.cell_mm(), at, vel, angle)
            }
        };
        // A level's own gun (guns.ron) names its tank; in the test range, the nearest in calibre.
        let gun = match (attacker.screen, attacker.level()) {
            (Screen::Level, Some((_, level))) => level.player_gun(&range.data),
            _ => None,
        };
        let named = gun.and_then(|g| self.tanks.iter().position(|t| t.id == g.tank));
        let gun_mm = gun.map_or(shell.gun_mm.unwrap_or(shell.caliber_mm), |g| g.caliber_mm);
        let tank = named.or_else(|| PlayerTank::for_gun(&self.tanks, gun_mm))?;
        let flown = range.gun.flight(shell);
        let shot = Shot {
            flight: range.gun.path(shell),
            flight_s: flown.time_s as f32,
            muzzle_ms: shell.muzzle_velocity as f32,
            arrival_ms: flown.velocity.len() as f32,
            elevation_deg: range.gun.elevation_deg,
        };
        let start = (
            Vec2::new(body.pos.x as f32, body.pos.y as f32),
            body.angle as f32,
        );
        let again = Again {
            setting: Setting {
                aim: cam.at,
                aim_ppc: cam.ppc.max(1e-6),
                window: cam.window,
                cell: range.cell_mm() as f32,
                scale: cam.scale_factor,
            },
            shot,
            start,
        };
        let poses = handover_poses(take);
        let known = poses.is_some();
        let sabot = shell.gun_mm.is_some_and(|g| g > 1.5 * shell.caliber_mm)
            && shell.length_mm > 8.0 * shell.caliber_mm;
        let plan = Plan::new(
            again.setting,
            &self.tanks[tank],
            &again.shot,
            &poses.unwrap_or_else(|| vec![again.start]),
            shell.length_mm as f32,
            sabot,
        );
        Some(Run {
            t: 0.0,
            plan,
            tank,
            handed: false,
            body,
            known,
            again,
        })
    }

    /// Once the recording has got as far as the hand-over, the path ends exactly where the sim's
    /// shell is then.
    fn learn(&mut self, player: &Player) {
        let Some(r) = &mut self.run else { return };
        if r.known {
            return;
        }
        let Some(poses) = player.take.as_ref().and_then(handover_poses) else {
            return;
        };
        let a = &r.again;
        let (round_mm, sabot) = (r.plan.round_mm, r.plan.sabot);
        r.plan = Plan::new(
            a.setting,
            &self.tanks[r.tank],
            &a.shot,
            &poses,
            round_mm,
            sabot,
        );
        r.known = true;
    }

    /// At the contact (reached, or skipped to), hand over to playback just before the hit: as soon
    /// as the sim has got that far (it may not have yet, early on or on the web), or once the shot
    /// is all recorded without slowing down for anything. It ends once the camera is back on the
    /// aiming view, or at once if the shot is gone (a replay, a new setup).
    fn hand_over(&mut self, player: &mut Player) {
        let Some(r) = &mut self.run else { return };
        let gone = player.replay.is_some() || !player.take.as_ref().is_some_and(|t| t.is_shot());
        if gone || r.t >= r.plan.end_s {
            self.run = None;
            return;
        }
        if !r.handed
            && r.t >= r.plan.contact_s
            && (player.skip_flight() || player.take.as_ref().is_some_and(|t| t.complete))
        {
            r.handed = true;
        }
    }
}

/// Any key or click while it plays skips to the hit, and goes no further: nothing else sees it.
pub fn skip(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut mouse: ResMut<ButtonInput<MouseButton>>,
    mut cine: ResMut<Cine>,
    mut player: ResMut<Player>,
) {
    // (Past the contact, moving back to the aiming view as the impact plays, keys do what they
    // do as usual, such as Z for normal speed, and the camera goes on moving smoothly: no cut.)
    if !cine.holds() {
        return;
    }
    let pressed =
        keys.get_just_pressed().next().is_some() || mouse.get_just_pressed().next().is_some();
    if pressed && let Some(r) = &mut cine.run {
        r.t = r.t.max(r.plan.contact_s);
        cine.hand_over(&mut player);
    }
    keys.reset_all();
    mouse.reset_all();
}

/// Start it when a fired shot begins to be shown live (once for each shot, never in a replay),
/// move it on, and end it.
#[allow(clippy::too_many_arguments)]
pub fn tick(
    time: Res<Time>,
    settings: Res<Settings>,
    attacker: Res<Attacker>,
    editor: Res<crate::editor::Editor>,
    range: Res<Range>,
    cam: Res<CamState>,
    mut player: ResMut<Player>,
    mut cine: ResMut<Cine>,
    mut ui: ResMut<crate::ui::UiState>,
) {
    let c = &mut *cine;
    let fired =
        (player.news.iter()).any(|e| matches!(e.kind, overmatch_core::EventKind::Fired { .. }));
    let start = fired && player.replay.is_none() && c.run.is_none();
    if start && wanted(settings.cinematic, attacker.screen, editor.is_open()) {
        c.run = c.begin(&range, &attacker, &cam, &player);
    }
    c.learn(&player);
    if let Some(r) = &mut c.run {
        // (Up to the contact until playback has taken over there.)
        let to = if r.handed {
            r.plan.end_s
        } else {
            r.plan.contact_s
        };
        r.t = (r.t + time.delta_secs()).min(to);
        c.hand_over(&mut player);
    }
    let on = c.shows();
    if ui.cinematic != on {
        ui.cinematic = on;
    }
}

fn image(w: usize, h: usize, pixels: &[[u8; 4]]) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        pixels.iter().flatten().copied().collect(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::default(),
    );
    image.sampler = ImageSampler::nearest();
    image
}

/// A small mark on the world's pixel grid, of whole pixels `px` mm: `blocks` (offsets in pixels
/// from `at`) in one colour.
fn blocks(shapes: &mut crate::render::Shapes, at: Vec2, px: f32, blocks: &[IVec2], c: [f32; 4]) {
    let at = (at / px).floor() * px;
    for b in blocks {
        let p = at + b.as_vec2() * px;
        let corners = [p, p + Vec2::X * px, p + Vec2::splat(px), p + Vec2::Y * px];
        shapes.quad(corners, [c; 4]);
    }
}

/// The pixels of a sabot petal `long` x `thick` pixels, `turn` quarter turns round (the odd
/// ones on the diagonal, as a staircase).
fn petal(long: i32, thick: i32, turn: u32) -> Vec<IVec2> {
    let mut out = Vec::new();
    for a in -long / 2..(long + 1) / 2 {
        for b in 0..thick {
            out.push(match turn % 4 {
                0 => IVec2::new(a, b),
                1 => IVec2::new(a + b, a),
                2 => IVec2::new(b, a),
                _ => IVec2::new(a + b, -a),
            });
        }
    }
    out
}

/// Show the firing tank, its smoke, the round, the streaks, the letterbox bars and the range
/// readout while it plays.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub fn draw(
    mut commands: Commands,
    mut cine: ResMut<Cine>,
    fonts: Option<Res<crate::ui::kit::Fonts>>,
    (mut images, mut meshes, mut materials): (
        ResMut<Assets<Image>>,
        ResMut<Assets<Mesh>>,
        ResMut<Assets<ColorMaterial>>,
    ),
    (range, pal, canvas, backdrop): (
        Res<Range>,
        Res<crate::palette::Palettes>,
        Option<Res<crate::canvas::Canvas>>,
        Option<Res<backdrop::Backdrop>>,
    ),
    mut sprites: Query<(&mut Sprite, &mut Transform, &mut Visibility), Without<Node>>,
    mut nodes: Query<&mut Visibility, With<Node>>,
    mut texts: Query<&mut Text>,
) {
    if cine.looks.is_none() {
        if !cine.holds() {
            return;
        }
        let Some(fonts) = fonts else { return };
        let blank = |images: &mut Assets<Image>| images.add(image(1, 1, &[[0; 4]]));
        let layers: [Handle<Image>; LAYERS] = std::array::from_fn(|_| blank(&mut images));
        let mut sprite = |color: Color| {
            let s = Sprite {
                color,
                custom_size: Some(Vec2::ONE),
                ..default()
            };
            commands
                .spawn((
                    s,
                    Anchor::TOP_LEFT,
                    Transform::default(),
                    Visibility::Hidden,
                    NoFrustumCulling,
                ))
                .id()
        };
        let (tank, smoke) = (sprite(Color::WHITE), sprite(Color::WHITE));
        let mesh = meshes.add(crate::render::Shapes::default().mesh());
        commands.spawn((
            Mesh2d(mesh.clone()),
            MeshMaterial2d(materials.add(ColorMaterial {
                color: Color::WHITE,
                alpha_mode: bevy::sprite_render::AlphaMode2d::Blend,
                ..default()
            })),
            Transform::from_xyz(0.0, 0.0, SHELL_Z),
            NoFrustumCulling,
        ));
        let bar = |top: bool| Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0 * BAR),
            top: if top { Val::Px(0.0) } else { Val::Auto },
            bottom: if top { Val::Auto } else { Val::Px(0.0) },
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(18.0)),
            ..default()
        };
        let font = |f: &Handle<Font>, size: f32| TextFont {
            font: f.clone().into(),
            font_size: bevy::text::FontSize::Px(size),
            ..default()
        };
        let dim = TextColor(Color::srgb_u8(0xA0, 0xA4, 0xAA));
        let mut bars = [Entity::PLACEHOLDER; 2];
        let mut readout = Entity::PLACEHOLDER;
        for (n, top) in [true, false].into_iter().enumerate() {
            let mut e = commands.spawn((
                bar(top),
                BackgroundColor(Color::BLACK),
                GlobalZIndex(1000),
                Visibility::Hidden,
            ));
            if !top {
                e.with_children(|p| {
                    readout = p
                        .spawn((
                            Text::new(""),
                            font(&fonts.mono, 15.0),
                            TextColor(Color::srgb_u8(0xEC, 0xED, 0xEE)),
                        ))
                        .id();
                    p.spawn((
                        Text::new("Any key skips to the hit"),
                        font(&fonts.text, 13.0),
                        dim,
                    ));
                });
            }
            bars[n] = e.id();
        }
        cine.looks = Some(Looks {
            images: layers,
            made_for: None,
            tank,
            smoke,
            mesh,
            bars,
            readout,
        });
        // (Placed from the next frame on, once they are there.)
        return;
    }
    // The firing tank's pictures, with the barrel at this shot's elevation.
    let want = cine
        .run
        .as_ref()
        .map(|r| (r.tank, (r.again.shot.elevation_deg * 1e3).round() as i64));
    let c = &mut *cine;
    if let (Some(looks), Some((t, key))) = (c.looks.as_mut(), want)
        && looks.made_for != Some((t, key))
    {
        let tank = &c.tanks[t];
        let (w, h) = tank.size;
        for (layer, handle) in looks.images.iter_mut().enumerate() {
            let px = tank
                .tilted(layer, key as f64 * 1e-3)
                .unwrap_or_else(|_| vec![[0; 4]; w * h]);
            *handle = images.add(image(w, h, &px));
        }
        looks.made_for = Some((t, key));
    }
    let c = &*cine;
    let Some(looks) = &c.looks else { return };
    let moment = c.run.as_ref().map(|r| (r, r.plan.at(r.t, c.natural)));
    let mut show = |e: Entity, place: Option<(Handle<Image>, Vec2, Vec2, f32)>| {
        let Ok((mut s, mut tf, mut vis)) = sprites.get_mut(e) else {
            return;
        };
        match place {
            Some((image, at, size, alpha)) => {
                if s.image != image {
                    s.image = image;
                }
                s.custom_size = Some(size);
                s.color = s.color.with_alpha(alpha);
                tf.translation = at.extend(tf.translation.z);
                vis.set_if_neq(Visibility::Inherited);
            }
            None => {
                vis.set_if_neq(Visibility::Hidden);
            }
        }
    };
    let mut shapes = crate::render::Shapes::default();
    let mut said = None;
    match moment {
        Some((r, m)) => {
            let plan = &r.plan;
            let tank = &c.tanks[r.tank];
            let size = Vec2::new(tank.size.0 as f32, tank.size.1 as f32) * plan.px;
            let layer = m.frame as usize;
            show(
                looks.tank,
                Some((looks.images[layer].clone(), plan.corner, size, 1.0)),
            );
            let smoke = m.smoke.map(|(off, a)| {
                (
                    looks.images[4].clone(),
                    plan.corner + off * plan.px,
                    size,
                    a,
                )
            });
            show(looks.smoke, smoke);
            // The round: the sim's own shell, as the sim's shells are drawn.
            let look = crate::render::Look::new(&pal, &range.data);
            let n = canvas.as_ref().map_or(1, |c| c.block.max(1)) as i32;
            let world_px = plan.cell * n as f32;
            if let Some((at, angle)) = m.round {
                let mut b = r.body.clone();
                (b.pos, b.angle) = (
                    overmatch_core::V2::new(at.x as f64, at.y as f64),
                    angle as f64,
                );
                let light = |p: Vec2| {
                    canvas
                        .as_ref()
                        .map_or([crate::canvas::AMBIENT; 3], |c| c.light_on(p))
                };
                crate::render::body_quads(
                    &mut shapes,
                    &b,
                    (&look, View::Normal, None),
                    crate::render::paint_of(&range.data, &b, plan.cell).as_deref(),
                    (plan.cell, n),
                    &light,
                );
                // Its tracer trail, fading behind it.
                let axis = Vec2::from_angle(angle);
                let tail = at + axis * b.extent.tail_a as f32;
                for k in 2..8 {
                    let a = 0.8 * (1.0 - k as f32 / 8.0);
                    let c = crate::render::TRACER_TAIL;
                    let p = tail - axis * world_px * k as f32;
                    blocks(
                        &mut shapes,
                        p,
                        world_px,
                        &[IVec2::ZERO],
                        [c[0], c[1], c[2], a],
                    );
                }
            }
            // A sabot's petals, peeling off and tumbling away.
            let long = (plan.round_mm / 3.0 / world_px).round().max(2.0) as i32;
            let thick = (plan.round_mm / 24.0 / world_px).round().max(1.0) as i32;
            for (p, turn) in plan.petals(r.t) {
                let c = SABOT;
                blocks(
                    &mut shapes,
                    p,
                    world_px,
                    &petal(long, thick, turn),
                    [c[0], c[1], c[2], 1.0],
                );
            }
            // The near ground streaks past while the camera rides with the round.
            if m.streaking
                && let Some(earth) = backdrop.as_ref().and_then(|b| b.earth())
            {
                let lin = Color::srgb(earth[0], earth[1], earth[2]).to_linear();
                let e = [lin.red, lin.green, lin.blue];
                let pic = m.picture_px * plan.cell / m.ppc;
                let half = plan.window * 0.5 * plan.cell / m.ppc;
                let below = ((m.camera.y - half.y).min(0.0) / -pic).floor().max(0.0) as i32;
                let across = (plan.window.x / m.picture_px).ceil() + 24.0;
                for i in 0..STREAKS {
                    let hash = |k: usize| crate::render::hash(i, k) * 0.5 + 0.5;
                    let row = 1 + (hash(1) * below.max(1) as f32) as i32;
                    if row > below {
                        continue;
                    }
                    let near = row as f32 / below.max(1) as f32;
                    let speed = STREAK_PX_PER_M * (0.4 + 1.2 * near);
                    let x = (hash(2) * across - m.flown_m * speed).rem_euclid(across) - 12.0;
                    let stone = i % 4 == 0;
                    let len = if stone {
                        1
                    } else {
                        3 + (hash(3) * 10.0) as i32
                    };
                    let k = if stone { 0.5 } else { 1.45 };
                    let colour = [e[0] * k, e[1] * k, e[2] * k, if stone { 1.0 } else { 0.7 }];
                    let left = m.camera.x - half.x;
                    let at = Vec2::new(left + x.floor() * pic, -(row as f32) * pic);
                    let run: Vec<IVec2> = (0..len).map(|d| IVec2::new(d, 0)).collect();
                    blocks(&mut shapes, at, pic, &run, colour);
                }
            }
            said = Some(format!("{:.0} m", m.flown_m.max(0.0).floor()));
        }
        None => {
            for e in [looks.tank, looks.smoke] {
                show(e, None);
            }
        }
    }
    shapes.show(&mut meshes, &looks.mesh);
    for (e, z) in [(looks.tank, TANK_Z), (looks.smoke, TANK_Z + 0.01)] {
        if let Ok((_, mut tf, _)) = sprites.get_mut(e) {
            tf.translation.z = z;
        }
    }
    if let (Ok(mut text), Some(s)) = (texts.get_mut(looks.readout), said)
        && text.0 != s
    {
        text.0 = s;
    }
    let shown = if c.shows() {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for e in looks.bars {
        if let Ok(mut v) = nodes.get_mut(e) {
            v.set_if_neq(shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::Tick;
    use bevy::ecs::system::RunSystemOnce;

    /// The tanks' pictures are whole: every layer as big as it says, standing on its ground row,
    /// its muzzle drawn; and each gun has its tank (Solomon: the M4 Sherman with the long 76 mm for
    /// today's rounds, the M1 Abrams for the 120 mm).
    #[test]
    fn the_player_tanks_are_whole() {
        let all = PlayerTank::embedded();
        for t in &all {
            let (w, h) = t.size;
            for layer in 0..LAYERS {
                let px = t.pixels(layer).unwrap();
                assert_eq!(px.len(), w * h, "{} layer {layer}", t.id);
            }
            let idle = t.pixels(0).unwrap();
            let at = |x: usize, y: usize| idle[y * w + x];
            assert!(
                (0..w).any(|x| at(x, t.ground)[3] > 0),
                "{}: nothing on its ground row",
                t.id
            );
            assert!(
                (0..w).all(|x| (t.ground + 4..h).all(|y| at(x, y)[3] == 0)),
                "{}: below its ground",
                t.id
            );
            assert_eq!(
                at(t.muzzle.0 - 1, t.muzzle.1)[3],
                255,
                "{}: no muzzle",
                t.id
            );
            // (The flash is in front of the muzzle, on its own frame.)
            let flash = t.pixels(1).unwrap();
            assert!(
                (t.muzzle.0 + 2..w).any(|x| flash[t.muzzle.1 * w + x][3] > 0),
                "{}",
                t.id
            );
        }
        let tank = |gun: f64| &all[PlayerTank::for_gun(&all, gun).unwrap()].id;
        assert_eq!(tank(76.2), "sherman76");
        assert_eq!(tank(120.0), "abrams");
        // Every campaign gun (guns.ron) has its tank, and the gun's calibre finds it.
        let data = overmatch_core::GameData::embedded();
        for g in &data.guns {
            let t = all.iter().find(|t| t.id == g.tank);
            let t = t.unwrap_or_else(|| panic!("{}: no player tank {}", g.id, g.tank));
            assert!((t.gun_mm - g.caliber_mm).abs() < 0.5, "{}", g.id);
            assert_eq!(*tank(g.caliber_mm), g.tank, "{}", g.id);
        }
    }

    fn plan() -> Plan {
        plan_with("sherman76")
    }

    /// The shot of a 76.2 mm AP round at `range_m`, as the plan reads it.
    fn shot_at(range_m: f64, muzzle_ms: f64) -> Shot {
        // (Raised enough to reach the range: what the drop there asks for, roughly.)
        let t = range_m / (0.85 * muzzle_ms);
        let elevation = (0.5 * 9.81 * t * t / range_m).atan().to_degrees().max(0.12);
        let args = (range_m, 2.0, elevation, muzzle_ms, 7.0, 76.2, 0.3);
        let flown =
            overmatch_core::flight::fly(args.0, args.1, args.2, args.3, args.4, args.5, args.6);
        Shot {
            flight: overmatch_core::flight::fly_path(
                args.0, args.1, args.2, args.3, args.4, args.5, args.6,
            ),
            flight_s: flown.time_s as f32,
            muzzle_ms: muzzle_ms as f32,
            arrival_ms: flown.velocity.len() as f32,
            elevation_deg: elevation,
        }
    }

    /// The plan for a shot from one of the player's tanks, along a 76.2 mm gun's flight.
    fn plan_with(tank: &str) -> Plan {
        plan_at(tank, 500.0, 792.0)
    }

    fn plan_at(tank: &str, range_m: f64, muzzle_ms: f64) -> Plan {
        let all = PlayerTank::embedded();
        let tank = all.iter().find(|t| t.id == tank).expect("that tank");
        let at = Setting {
            aim: Vec2::new(3405.0, 903.0),
            aim_ppc: 2.0,
            window: Vec2::new(2880.0, 1800.0),
            cell: 4.0,
            scale: 2.0,
        };
        let shot = shot_at(range_m, muzzle_ms);
        let end = shot.flight.last().unwrap().y as f32 * 1000.0;
        // (Into the range a little off the gun's own line, as with dispersion.)
        let poses: Vec<(Vec2, f32)> = (0..12)
            .map(|n| {
                (
                    Vec2::new(150.0 + n as f32 * 90.0, end + 30.0 - n as f32 * 0.4),
                    -0.004,
                )
            })
            .collect();
        Plan::new(at, tank, &shot, &poses, 330.0, false)
    }

    /// The whole of it, up to the contact, fits in about 3 s and begins on the view the player
    /// aimed from. The camera whips to the firing tank, zooming out in whole steps until all of
    /// the tank is in frame with a sprite pixel the size of a backdrop pixel, settles there before
    /// it fires; from then on to the contact it keeps that one zoom (ShotBoard), locked onto the
    /// round in the middle of the screen once it is out, the tank still in frame through the slow
    /// beat; at the contact it eases in about 10 % and then ends on the camera's own view.
    #[test]
    fn the_shot_in_pictures() {
        let p = plan();
        let natural = (Vec2::new(3500.0, 950.0), 3.0);
        assert!(p.contact_s <= 3.0 + 1e-3);
        let first = p.at(0.0, natural);
        assert_eq!(
            (first.camera, first.ppc, first.picture_px),
            (p.aim, p.aim_ppc, p.k)
        );
        let end = p.at(p.end_s, natural);
        assert!(end.done && end.round.is_none());
        assert_eq!(
            (end.camera, end.ppc, end.picture_px),
            (natural.0, natural.1, p.k)
        );
        // On the tank: all of it in frame, a sprite pixel as big as a picture pixel.
        let on = p.at(WHIP_S + 0.01, natural);
        assert_eq!(
            (on.camera, on.ppc, on.picture_px),
            (p.tank_view, p.hold_ppc, p.k_hold)
        );
        assert!((p.px * p.hold_ppc / p.cell - p.k_hold).abs() < 1e-4);
        let half = p.window * 0.5 * p.cell / p.hold_ppc;
        let tank = PlayerTank::embedded().remove(0);
        let (lo, hi) = (
            Vec2::new(p.corner.x, p.corner.y - tank.size.1 as f32 * p.px),
            Vec2::new(p.corner.x + tank.size.0 as f32 * p.px, p.corner.y),
        );
        assert!(
            lo.x >= p.tank_view.x - half.x && hi.x <= p.tank_view.x + half.x,
            "{lo} {hi}"
        );
        assert!(
            lo.y >= p.tank_view.y - half.y && hi.y <= p.tank_view.y + half.y,
            "{lo} {hi}"
        );
        // The whip zooms out by whole picture pixels.
        let mut was = p.k;
        for n in 0..=30 {
            let m = p.at(n as f32 * WHIP_S / 30.0, natural);
            assert_eq!(m.picture_px, m.picture_px.round());
            assert!(m.picture_px <= was);
            was = m.picture_px;
        }
        // It settles before it fires.
        let mut frames = Vec::new();
        let mut fired = None;
        for n in 0..300 {
            let t = n as f32 * 0.01;
            let m = p.at(t, natural);
            if frames.last() != Some(&m.frame) {
                frames.push(m.frame);
                if m.frame == Frame::Flash {
                    fired = Some(t);
                }
            }
        }
        assert_eq!(
            frames,
            [Frame::Idle, Frame::Flash, Frame::Recoil, Frame::Smoke]
        );
        assert!(fired.unwrap() >= WHIP_S + 0.6, "{fired:?}");
        // One zoom from the whip to the contact; locked onto the round, in the middle, once out.
        let locked = LAUNCH_S + 0.05 + LOCK_S;
        for n in 0..=400 {
            let t = WHIP_S + (p.contact_s - WHIP_S) * n as f32 / 400.0 - 1e-4;
            let m = p.at(t, natural);
            assert_eq!((m.ppc, m.picture_px), (p.hold_ppc, p.k_hold), "at {t}");
            if t >= locked {
                let off = m.round.unwrap().0 - m.camera;
                assert!(off.length() < 1.0, "at {t}: {off}");
            }
        }
        // The tank still in frame at the end of the slow beat: the beat is long enough to see
        // the recoil and smoke, and it is not over before it has left the frame.
        let beat = p.at(BEAT_END_S - 1e-3, natural);
        assert!(beat.camera.x - half.x < p.muzzle.x, "{}", beat.camera.x);
        const { assert!(BEAT_END_S - FIRE_AT_S >= 0.75) };
        // The readout counts up to the range, the round reaching the contact on time.
        let mut flown = 0.0;
        for n in 0..=300 {
            let m = p.at(n as f32 * p.contact_s / 300.0, natural);
            assert!(m.flown_m >= flown);
            flown = m.flown_m;
        }
        assert!((flown - p.range_m).abs() < 1.0, "{flown} of {}", p.range_m);
        let last = p.path.pts.last().unwrap();
        let near = p.round(p.contact_s - 1e-4).unwrap();
        assert!(near.0.distance(last.1) < 1.0 && (near.1 - last.2).abs() < 1e-3);
        assert!(p.round(p.contact_s).is_none());
        // At the contact: still, easing in smoothly (no jump, only ever closer) to the zoom where
        // a 4 mm cell is one screen pixel (Solomon), then on to the aiming view.
        let (a, b) = (
            p.at(p.contact_s + 1e-3, natural),
            p.at(p.contact_s + IN_S, natural),
        );
        assert_eq!(a.camera, b.camera);
        assert!((a.ppc / p.hold_ppc - 1.0).abs() < 1e-3, "{}", a.ppc);
        // (The test's window is a Retina one: a point is 2 x 2 pixels.)
        assert_eq!(b.ppc, 2.0);
        let ratio = b.ppc / p.hold_ppc;
        assert!((1.5..2.0).contains(&ratio), "{ratio}x the flight's zoom");
        let mut ppc = p.hold_ppc;
        for n in 0..=60 {
            let m = p.at(p.contact_s + IN_S * n as f32 / 60.0, natural);
            assert!(m.ppc >= ppc - 1e-6 && m.ppc / ppc < 1.05, "a jump at {n}");
            ppc = m.ppc;
        }
        let mut was = p.at(p.contact_s + IN_S, natural).camera.distance(natural.0);
        for n in 1..=20 {
            let m = p.at(p.contact_s + IN_S + BACK_S * n as f32 / 20.0, natural);
            let d = m.camera.distance(natural.0);
            assert!(d <= was + 1e-3);
            was = d;
        }
    }

    /// The speed of the flight is one smooth curve: slow motion as it leaves, one ramp up, held,
    /// one ramp down to slow motion before the contact; never faster and slower again on the way
    /// (the first mock pulsed). At both ends it is the display's own speed for a flying shell, so
    /// playback takes over at the speed it has there. The round crosses the true distance.
    /// (Prints the timings at 500, 1000 and 2000 m.)
    #[test]
    fn one_smooth_speed_curve_across_the_true_distance() {
        for (range, v) in [
            (500.0, 792.0),
            (1000.0, 792.0),
            (2000.0, 792.0),
            (2000.0, 1650.0),
        ] {
            let p = plan_at("sherman76", range, v);
            // The true distance: the muzzle that far before the range, the path as long.
            assert!((p.muzzle.x / (range as f32 * -1000.0) - 1.0).abs() < 0.005);
            assert_eq!(p.muzzle.x, -p.range_m * 1000.0);
            assert!(p.path.len() >= range as f32 && p.path.len() < range as f32 + 5.0);
            let (from, to) = (BEAT_END_S, p.contact_s);
            let speeds: Vec<f32> = (0..=500)
                .map(|n| p.speed(from + (to - from) * n as f32 / 500.0 - 1e-4))
                .collect();
            let top = speeds.iter().cloned().fold(0.0, f32::max);
            let peak = speeds.iter().position(|&s| s == top).unwrap();
            for w in speeds[..=peak].windows(2) {
                assert!(w[1] >= w[0] - 1e-3, "{range} m: slowed on the way up");
            }
            for w in speeds[peak..].windows(2) {
                assert!(w[1] <= w[0] + 1e-3, "{range} m: sped up on the way down");
            }
            let slow = |s: f32, want: f32| (s / want - 1.0).abs() < 0.05;
            assert!(slow(p.speed(from - 0.1), p.slow_from));
            assert!(slow(*speeds.last().unwrap(), p.slow_to), "{range} m");
            assert!(top > 50.0 * p.slow_from, "{range} m: {top}");
            eprintln!(
                "{range} m at {v} m/s: fire to contact {:.2} s (beat {:.2} s, flight {:.2} s), \
                 peak {:.0} m/s on screen ({:.2}x real time), whole {:.2} s",
                p.contact_s - FIRE_AT_S,
                BEAT_END_S - FIRE_AT_S,
                p.contact_s - BEAT_END_S,
                top,
                top / v as f32,
                p.end_s,
            );
        }
    }

    /// At Fine too, one cell is one screen point at the contact (CLAUDE.md): further in than at
    /// Standard, since the flight's zoom frames the same tank with cells half the size.

    /// The contact's zoom on windows from a small laptop's to a 5K screen's, at both cell sizes
    /// (decision 20): always a clean ratio (whole points per cell or whole cells per point), closer
    /// than the flight, about 1.7-2x; printed for the report.
    #[test]
    fn the_contact_zoom_is_clean_at_every_size() {
        let all = PlayerTank::embedded();
        let tank = all.iter().find(|t| t.id == "sherman76").unwrap();
        let p = plan();
        let whole = |x: f32| x >= 1.0 - 1e-3 && (x - x.round()).abs() < 1e-3;
        let mut seen = Vec::new();
        for (w, h, scale) in [
            (1440.0, 900.0, 1.0),
            (1920.0, 1080.0, 1.0),
            (2560.0, 1440.0, 1.0),
            (2880.0, 1800.0, 2.0),
            (3024.0, 1964.0, 2.0),
            (3456.0, 2234.0, 2.0),
            (5120.0, 2880.0, 2.0),
            (6016.0, 3384.0, 2.0),
        ] {
            for cell in [4.0, 2.0] {
                let at = Setting {
                    aim: p.aim,
                    aim_ppc: p.aim_ppc,
                    window: Vec2::new(w, h),
                    cell,
                    scale,
                };
                let q = Plan::new(
                    at,
                    tank,
                    &shot_at(500.0, 792.0),
                    &[(Vec2::ZERO, 0.0)],
                    330.0,
                    false,
                );
                let (c, ratio) = (q.contact_ppc, q.contact_ppc / q.hold_ppc);
                println!(
                    "{w}x{h} @{scale}, {cell} mm: flight {:.3} px/cell, contact {c} px/cell ({:.3} points/cell), {ratio:.2}x",
                    q.hold_ppc,
                    c / scale
                );
                assert!(
                    whole(c / scale) || whole(scale / c),
                    "{w}x{h} {cell} mm: {c}"
                );
                assert!((1.3..2.62).contains(&ratio), "{w}x{h} {cell} mm: {ratio}x");
                seen.push(((w, cell), c / scale, ratio));
            }
        }
        let at = |w: f32, cell: f32| seen.iter().find(|s| s.0 == (w, cell)).unwrap();
        // (The examples of decision 20: one 4 mm cell per point on a typical window, 2 x 2 cells
        // per point at Fine, 2 x 2 points per cell on a very large screen.)
        assert_eq!(at(2880.0, 4.0).1, 1.0);
        assert_eq!(at(2880.0, 2.0).1, 0.5);
        assert_eq!(at(1440.0, 4.0).1, 1.0);
        assert_eq!(at(1440.0, 2.0).1, 0.5);
        for s in &seen {
            assert!((1.6..2.2).contains(&s.2), "{:?}", s);
        }
    }

    /// How far the layers above the horizon move at the top of the flight (Solomon: the ground
    /// may leave the frame at about 2000 m, the far layers must move by their parallax): printed
    /// for the report, in picture pixels, against the window's height.
    #[test]
    fn the_far_layers_at_the_top_of_a_long_flight() {
        let p = plan_at("sherman76", 2000.0, 792.0);
        let top = (p.path.pts.iter()).map(|q| q.1.y).fold(f32::MIN, f32::max);
        // (Picture pixels: at the flight's zoom, a sprite pixel.)
        let rise = (top - p.tank_view.y).max(0.0) / p.px;
        let screen = p.window.y / p.k_hold;
        let floor = GROUND_UP * screen;
        for (name, d) in [
            ("ground", 1.0),
            ("far ridges", 0.06),
            ("hills", 0.14),
            ("skyline", 0.24),
            ("trees", 0.3),
            ("near", 0.4),
        ] {
            eprintln!(
                "2000 m, {rise:.0} px up at the top of {screen:.0}: {name} lowered {:.0} px, its \
                 foot {:.0} px above the bottom of the frame",
                d * rise,
                floor - d * rise,
            );
        }
        assert!(floor - 0.06 * rise > 0.0, "the far ridges leave the frame");
    }

    /// The path is one smooth curve from the muzzle to the shell: no corner anywhere (the old
    /// one climbed, then bent to meet the aim line), starting at the muzzle along the barrel, at
    /// the true distance and the true heights.
    #[test]
    fn the_path_is_one_smooth_curve() {
        let p = plan();
        let pts = &p.path.pts;
        assert_eq!(pts[0].1, p.muzzle);
        assert!(pts[0].2.abs() < 0.12f32.to_radians() + 0.02);
        let mut turn = 0.0f32;
        for w in pts.windows(3) {
            let (a, b) = (w[1].1 - w[0].1, w[2].1 - w[1].1);
            if a.length() < 1e-3 || b.length() < 1e-3 {
                continue;
            }
            turn = turn.max(a.angle_to(b).abs());
        }
        assert!(
            turn < 2f32.to_radians(),
            "a corner of {} degrees",
            turn.to_degrees()
        );
        // Heights: the gun's flight, plus at most the difference taken up along the way.
        let flight = shot_at(500.0, 792.0).flight;
        let mid = flight.len() / 2;
        let drawn = pts[mid].1.y;
        let real = flight[mid].y as f32 * 1000.0;
        assert!((drawn - real).abs() < 800.0, "{drawn} {real}");
        // Every point where it really is along the way.
        let along = pts[mid].1.x - p.muzzle.x;
        assert!(
            (along - flight[mid].x as f32 * 1000.0).abs() < 1.0,
            "{along}"
        );
    }

    /// The barrel is drawn at the shot's elevation in whole pixels: level, it is as drawn; raised,
    /// the muzzle rises by whole pixels and the hull and turret stay where they are.
    #[test]
    fn the_barrel_rises_with_the_elevation() {
        for t in PlayerTank::embedded() {
            let root = t.barrel_root();
            assert!(
                root + 20 < t.muzzle.0,
                "{}: a barrel of {} pixels",
                t.id,
                t.muzzle.0 - root
            );
            for layer in 0..LAYERS {
                assert_eq!(t.tilted(layer, 0.0).unwrap(), t.pixels(layer).unwrap());
            }
            let up = t.tilted(0, 4.0).unwrap();
            let lift = t.lift(4.0);
            assert!(lift >= 3, "{}: {lift}", t.id);
            let (w, x) = (t.size.0, t.muzzle.0 - 1);
            let y = t.muzzle.1 as i32 - lift;
            assert_eq!(up[y as usize * w + x][3], 255, "{}", t.id);
            let idle = t.pixels(0).unwrap();
            for y in 0..t.size.1 {
                for x in 0..root {
                    assert_eq!(up[y * w + x], idle[y * w + x]);
                }
            }
        }
    }

    /// APFSDS sheds its sabot just after the muzzle: two petals come off, fall away and tumble.
    #[test]
    fn a_sabot_peels_off() {
        let mut p = plan();
        assert!(p.petals(LAUNCH_S + 0.2).is_empty());
        p.sabot = true;
        let at = |t: f32| p.petals(t);
        assert!(at(LAUNCH_S + 0.01).is_empty(), "still in the barrel");
        assert_eq!(at(LAUNCH_S + 0.08).len(), 2);
        let (early, late) = (at(LAUNCH_S + 0.1), at(LAUNCH_S + 0.2));
        let apart = |v: &[(Vec2, u32)]| v[0].0.distance(v[1].0);
        assert!(apart(&late) > apart(&early));
        assert_ne!(early[0].1 % 4, late[0].1 % 4);
        assert!(at(p.contact_s).is_empty());
    }

    /// Where it plays: levels by default, the test range too if asked, never on the drawing board.
    #[test]
    fn where_it_plays() {
        use Cinematic::*;
        assert!(wanted(AttackerOnly, Screen::Level, false));
        assert!(!wanted(AttackerOnly, Screen::Range, false));
        assert!(wanted(Everywhere, Screen::Range, false));
        assert!(!wanted(Everywhere, Screen::Range, true));
        assert!(!wanted(Off, Screen::Level, false));
        assert!(!wanted(Everywhere, Screen::Home, false));
    }

    fn frame(w: &mut World, dt: f32) {
        w.resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(dt));
        w.run_system_once(crate::stepping::advance).unwrap();
        w.run_system_once(tick).unwrap();
        if !w.contains_resource::<Feel>() {
            w.init_resource::<Feel>();
        }
        w.run_system_once(crate::stepping::handle_events).unwrap();
        // (The sim runs on a thread of its own.)
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    /// A shot in the test range with it on Everywhere: playback holds at the start of the shot
    /// while it plays, then goes on from just before the hit (never past it), within about 3 s.
    /// Its replay does not play it again.
    #[test]
    fn it_skips_to_just_before_the_hit_and_not_in_replays() {
        use crate::ui::act::{Act, Ctx};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<Cine>();
        w.resource_mut::<Settings>().cinematic = Cinematic::Everywhere;
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        let mut n = 0;
        while !w.resource::<Cine>().holds() {
            frame(&mut w, 1.0 / 120.0);
            n += 1;
            assert!(n < 5000, "it never started");
        }
        let at_start = w.resource::<Player>().live;
        // Drawn: the firing tank at its size, and the bars. (Made in the first frame, placed from
        // the next.)
        w.init_resource::<Assets<Image>>();
        w.init_resource::<Assets<Font>>();
        w.init_resource::<Assets<Mesh>>();
        w.init_resource::<Assets<ColorMaterial>>();
        w.run_system_once(crate::ui::kit::load_fonts).unwrap();
        w.run_system_once(draw).unwrap();
        w.run_system_once(draw).unwrap();
        {
            let c = w.resource::<Cine>();
            let (looks, run) = (c.looks.as_ref().unwrap(), c.run.as_ref().unwrap());
            let (tank, bars) = (looks.tank, looks.bars);
            let t = &c.tanks[run.tank];
            let size = Vec2::new(t.size.0 as f32, t.size.1 as f32) * run.plan.px;
            assert_eq!(run.plan.px, SPRITE_MM);
            let sprite = w.get::<Sprite>(tank).unwrap();
            assert_eq!(sprite.custom_size, Some(size));
            assert_eq!(w.get::<Visibility>(tank), Some(&Visibility::Inherited));
            for b in bars {
                assert_eq!(w.get::<Visibility>(b), Some(&Visibility::Inherited));
            }
        }
        let mut played = 0.0;
        let mut last = None;
        while w.resource::<Cine>().holds() {
            // (Until the sim has got as far as the hit: the hand-over looks for it.)
            while w
                .resource::<Player>()
                .take
                .as_ref()
                .is_some_and(|t| !t.complete)
                && w.resource::<Cine>()
                    .run
                    .as_ref()
                    .is_some_and(|r| played > r.plan.contact_s - 0.1)
            {
                w.resource_mut::<Player>().advance(Tick {
                    dt: 0.0,
                    speed: 0.0,
                    step: false,
                });
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            assert_eq!(
                w.resource::<Player>().live,
                at_start,
                "playback moved while it played"
            );
            assert!(w.resource::<crate::ui::UiState>().cinematic);
            // No flash at the range's edge, and no aim marker, while it plays.
            assert_eq!(w.resource::<Feel>().flash, 0.0);
            assert!(w.resource::<Player>().playing_shot());
            last = w
                .resource::<Cine>()
                .run
                .as_ref()
                .map(|r| (r.plan.path.pts.last().copied(), r.plan.contact_s));
            frame(&mut w, 1.0 / 60.0);
            played += 1.0 / 60.0;
        }
        let (end, end_s) = last.unwrap();
        // Not early (lane 3 saw an early hand-over in the test range), not late.
        assert!(
            played >= end_s - 0.02 && played <= end_s + 0.05,
            "{played} s of {end_s}"
        );
        // No jump: the sim's shell is where the round was drawn last, pointing the same way.
        {
            let p = w.resource::<Player>();
            let b = p.scene.bodies.iter().find(|b| b.primary).unwrap();
            let (at, angle) = (Vec2::new(b.pos.x as f32, b.pos.y as f32), b.angle as f32);
            let end = end.unwrap();
            assert!(
                at.distance(end.1) < 0.01 && (angle - end.2).abs() < 1e-4,
                "{at} {end:?}"
            );
        }
        // Handed over at the contact, it still has the camera while it eases in and moves back to
        // the aiming view, as the impact plays; then the panels come back.
        assert!(w.resource::<Cine>().shows());
        assert!(w.resource::<crate::ui::UiState>().cinematic);
        let p = w.resource::<Player>();
        let take = p.take.as_ref().unwrap();
        let shown = &take.rec.frames[take.rec.frame_at(p.live).0];
        let hit = take
            .rec
            .frames
            .iter()
            .position(|f| f.motion == overmatch_core::recording::Motion::Impact);
        let hit = hit.expect("the shot hits the plate");
        assert!(p.live > at_start, "it did not skip");
        assert!(take.rec.frame_at(p.live).0 <= hit, "past the hit");
        assert!(
            shown.rate < overmatch_core::recording::FLIGHT,
            "not where it slows down"
        );
        // A key then goes on to what it does, and the camera goes on moving back: no cut.
        w.resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyZ);
        w.run_system_once(skip).unwrap();
        assert!(
            w.resource::<ButtonInput<KeyCode>>()
                .just_pressed(KeyCode::KeyZ)
        );
        assert!(w.resource::<Cine>().shows());
        w.resource_mut::<ButtonInput<KeyCode>>().reset_all();
        let mut back = 0.0;
        while w.resource::<Cine>().shows() {
            frame(&mut w, 1.0 / 60.0);
            back += 1.0 / 60.0;
            assert!(back < IN_S + BACK_S + 0.1, "it never gave the camera back");
        }
        assert!(!w.resource::<crate::ui::UiState>().cinematic);
        // Played on to its end and replayed: no cinematic shot.
        while w.resource::<Player>().at_rest().is_none() {
            frame(&mut w, 0.05);
        }
        assert!(w.resource_mut::<Player>().start_replay());
        for _ in 0..30 {
            frame(&mut w, 1.0 / 60.0);
            assert!(!w.resource::<Cine>().holds());
        }
        // A level begun again has a new player, whose runs are numbered from the start again: its
        // first shot plays it all the same.
        let mut player = Player::new(&w.resource::<Range>().data);
        w.resource_scope(|_, range: Mut<Range>| range.rebuild(&mut player));
        w.insert_resource(player);
        for _ in 0..30 {
            frame(&mut w, 1.0 / 60.0);
            assert!(!w.resource::<Cine>().holds(), "the old shot played again");
        }
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        let mut n = 0;
        while !w.resource::<Cine>().holds() {
            frame(&mut w, 1.0 / 120.0);
            n += 1;
            assert!(n < 5000, "the new player's first shot did not play it");
        }
    }

    /// In a level (its default, Attacker only) a shot plays it, from the level's own gun's tank.
    #[test]
    fn it_plays_in_a_level() {
        use crate::ui::act::{Act, Ctx};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<Cine>();
        w.resource_mut::<Settings>().cinematic = Cinematic::AttackerOnly;
        w.run_system_once(|mut ctx: Ctx| {
            let levels = &ctx.attacker.levels.levels;
            let n = levels.iter().position(|l| l.id == "tiger_front").unwrap();
            let a = &mut *ctx.attacker;
            a.open_all();
            a.begin(n, &mut ctx.range, &mut ctx.player);
            assert_eq!(a.screen, Screen::Level);
            let level = &a.levels.levels[n];
            let shells = level.shells(&ctx.range.data);
            let id = shells[0].id.clone();
            ctx.run(Act::Buy(id));
        })
        .unwrap();
        for _ in 0..200 {
            frame(&mut w, 1.0 / 60.0);
        }
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        let mut n = 0;
        while !w.resource::<Cine>().holds() {
            frame(&mut w, 1.0 / 120.0);
            n += 1;
            let p = w.resource::<Player>();
            assert!(
                n < 2000,
                "it never started: shot {:?}, bodies {}",
                p.take.as_ref().map(|t| t.is_shot()),
                p.scene.bodies.len()
            );
        }
        let c = w.resource::<Cine>();
        assert_eq!(c.tanks[c.run.as_ref().unwrap().tank].id, "sherman76");
    }

    /// Any key skips it at once to just before the hit, and nothing else sees that key.
    #[test]
    fn a_key_skips_to_the_hit() {
        use crate::ui::act::{Act, Ctx};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<Cine>();
        w.resource_mut::<Settings>().cinematic = Cinematic::Everywhere;
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        while !w.resource::<Cine>().holds() {
            frame(&mut w, 1.0 / 120.0);
        }
        while w
            .resource::<Player>()
            .take
            .as_ref()
            .is_some_and(|t| !t.complete)
        {
            w.resource_mut::<Player>().advance(Tick {
                dt: 0.0,
                speed: 0.0,
                step: false,
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        // Pressed on the first frame it plays, with the sim not yet as far as the slow-down
        // before the hit (as it can be early on, or on the web: here the rest of the recording is
        // taken away for a while): it waits on the aiming view, and hands over just before the
        // hit once the sim has got that far.
        let rest = {
            let mut p = w.resource_mut::<Player>();
            let live = p.live;
            let t = p.take.as_mut().unwrap();
            // (In the test range the shell comes into the window already slowing down, so that is
            // the frame after the one on screen.)
            let ahead = |f: &overmatch_core::recording::Frame| f.screen_s > live;
            let slow = (t.rec.frames.iter())
                .position(|f| ahead(f) && f.rate < overmatch_core::recording::FLIGHT);
            t.complete = false;
            t.rec.frames.split_off(slow.unwrap())
        };
        let at_start = w.resource::<Player>().live;
        w.resource_mut::<ButtonInput<KeyCode>>()
            .press(KeyCode::KeyF);
        w.run_system_once(skip).unwrap();
        assert!(
            w.resource::<ButtonInput<KeyCode>>()
                .get_just_pressed()
                .next()
                .is_none()
        );
        for _ in 0..10 {
            assert!(w.resource::<Cine>().holds());
            // (Waiting at the contact, on the round.)
            let c = w.resource::<Cine>();
            let plan = &c.run.as_ref().unwrap().plan;
            let wait = plan.at(plan.contact_s, c.natural);
            assert_eq!(c.view(), Some((wait.camera, wait.ppc)));
            frame(&mut w, 1.0 / 60.0);
            // (Not forward; the cut recording can pull it back to its last frame.)
            assert!(
                w.resource::<Player>().live <= at_start,
                "playback moved before the hand-over"
            );
        }
        {
            let mut p = w.resource_mut::<Player>();
            let t = p.take.as_mut().unwrap();
            t.rec.frames.extend(rest);
            t.complete = true;
        }
        frame(&mut w, 1.0 / 60.0);
        assert!(!w.resource::<Cine>().holds());
        let p = w.resource::<Player>();
        let take = p.take.as_ref().unwrap();
        let hit = take
            .rec
            .frames
            .iter()
            .position(|f| f.motion == overmatch_core::recording::Motion::Impact);
        assert!(p.live > at_start);
        assert!(take.rec.frame_at(p.live).0 <= hit.unwrap());
        assert!(
            take.rec.frames[take.rec.frame_at(p.live).0].rate < overmatch_core::recording::FLIGHT
        );
    }
}
