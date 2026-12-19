//! The cinematic shot (Solomon; CLAUDE.md, Phase 4, and the canvas boards Cine1 to Cine6 and
//! CinePlay). When a shot is fired the camera whips to the firing tank, which fires (flash,
//! recoil, smoke, a small shake), then follows the shell in one pan across the backdrop, the gap
//! drawn shortened, until the target's cutaway has slid in and the view is the one the player
//! aimed from. Playback of the shot is held at its start meanwhile, and goes on from just before
//! the hit, where it slows down by itself. The panels are hidden, thin bars close the top and
//! bottom, and any key or click skips to the hit. Visual only: the sim runs ahead underneath and
//! nothing here reaches it; replays never play it.

use crate::aim::AimMarker;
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
use serde::Deserialize;

pub const EMBEDDED: &str = include_str!("../../../assets/data/player_tanks.ron");

/// The sequence, s of real time (placeholders): the whip pan to the firing tank, the moment it
/// fires, its flash and recoil, the shell leaving and its flight to the range. All of it within
/// about 3 s (Solomon).
pub const WHIP_S: f32 = 0.3;
const FIRE_AT_S: f32 = 0.45;
const FLASH_S: f32 = 0.12;
const RECOIL_S: f32 = 0.3;
const LAUNCH_S: f32 = FIRE_AT_S + 0.05;
const FLY_S: f32 = 1.75;
pub const END_S: f32 = LAUNCH_S + FLY_S;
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
/// The gap from the firing tank to the range, drawn shortened to so many screen widths.
const GAP_SCREENS: f32 = 1.5;
/// Where the muzzle is across the screen while the camera is on the tank (0 left, 1 right): near
/// the right edge, for as much of the tank to show as fits (it is wider than the screen).
const MUZZLE_ACROSS: f32 = 0.9;
/// Each letterbox bar, as a share of the window's height.
const BAR: f32 = 0.07;
/// In front of the backdrop and its ground, behind the range's cells; the shell over everything.
const TANK_Z: f32 = -0.8;
const SHELL_Z: f32 = 6.0;
/// The shell's tracer: a hot core and a dimmer tail behind it, in sprite pixels.
const CORE_PX: f32 = 3.0;
const TAIL_PX: f32 = 6.0;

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

/// Where everything is for one cinematic shot, mm in the world, fixed when it starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The middle of the view the player aimed from, and of the one on the firing tank.
    pub aim: Vec2,
    pub tank_view: Vec2,
    /// The top left corner of the firing tank's picture, and its muzzle.
    pub corner: Vec2,
    pub muzzle: Vec2,
    /// Where the shell comes into the range, and where its nose first touches something (as far
    /// as the aim marker's first contact knows; the entry if nothing).
    pub entry: Vec2,
    pub nose: Vec2,
    /// A sprite pixel (as big as a backdrop pixel on the screen), mm.
    pub px: f32,
}

/// What is shown at one moment of it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Moment {
    /// The middle of the view, mm.
    pub camera: Vec2,
    pub frame: Frame,
    /// The smoke's offset (sprite pixels, back and up) and opacity, while there is any.
    pub smoke: Option<(Vec2, f32)>,
    /// The shell's nose, mm, while it is on its way to the range.
    pub shell: Option<Vec2>,
    pub done: bool,
}

fn smooth(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Plan {
    /// For a shot that enters the range at `entry` and first touches something at `nose`, aimed
    /// from a view whose middle is `aim`; sprite pixels of `px` mm, a screen `screen_w` mm wide.
    pub fn new(
        aim: Vec2,
        entry: Vec2,
        nose: Option<Vec2>,
        tank: &PlayerTank,
        px: f32,
        screen_w: f32,
    ) -> Plan {
        let snap = |v: f32| (v / px).round() * px;
        // (The camera stays on the aiming view's pixel grid, so it moves in whole pixels and
        // comes back to that view exactly.)
        let from_aim = |v: Vec2| aim + ((v - aim) / px).round() * px;
        let muzzle_x = snap(entry.x - GAP_SCREENS * screen_w);
        let corner = Vec2::new(
            muzzle_x - tank.muzzle.0 as f32 * px,
            tank.ground as f32 * px,
        );
        // (The top edge of the muzzle's row of pixels: the tracer is drawn down from there.)
        let muzzle = Vec2::new(muzzle_x, (tank.ground as f32 - tank.muzzle.1 as f32) * px);
        // (The whole backdrop on the screen: its horizon on the ground the tank stands on.)
        let middle = (0.5 * backdrop::H as f32 - (backdrop::H - backdrop::HORIZON) as f32) * px;
        let tank_view = from_aim(Vec2::new(
            muzzle_x - (MUZZLE_ACROSS - 0.5) * screen_w,
            middle,
        ));
        Plan {
            aim,
            tank_view,
            corner,
            muzzle,
            entry,
            nose: nose.unwrap_or(entry),
            px,
        }
    }

    /// What is shown `t` s into it.
    pub fn at(&self, t: f32) -> Moment {
        let lerp = |a: Vec2, b: Vec2, s: f32| a + (b - a) * s;
        let px = self.px;
        let snap = |v: Vec2| self.aim + ((v - self.aim) / px).round() * px;
        let done = t >= END_S;
        let flown = smooth((t - LAUNCH_S) / FLY_S);
        let camera = if done {
            self.aim
        } else if t < WHIP_S {
            snap(lerp(self.aim, self.tank_view, smooth(t / WHIP_S)))
        } else if t < LAUNCH_S {
            self.tank_view
        } else {
            snap(lerp(self.tank_view, self.aim, flown))
        };
        let fired = t - FIRE_AT_S;
        let shake = match fired {
            f if (0.0..SHAKE_S).contains(&f) => {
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
        let shell = (t >= LAUNCH_S && !done).then(|| {
            // (Along the shortened gap to the range, then the real path in it, at one speed.)
            let (gap, inside) = (
                self.entry.distance(self.muzzle),
                self.nose.distance(self.entry),
            );
            let along = flown * (gap + inside);
            let at = match along < gap {
                true => lerp(self.muzzle, self.entry, along / gap.max(1e-3)),
                false => lerp(self.entry, self.nose, (along - gap) / inside.max(1e-3)),
            };
            self.muzzle + ((at - self.muzzle) / px).round() * px
        });
        Moment {
            camera: camera + shake,
            frame,
            smoke: smoke.filter(|s| s.1 > 0.0),
            shell,
            done,
        }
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
    /// The zoom it is seen at (the player's, when they fired).
    ppc: f32,
}

/// What is on the screen for it, made the first time it is needed.
struct Looks {
    images: Vec<[Handle<Image>; LAYERS]>,
    tank: Entity,
    smoke: Entity,
    core: Entity,
    tail: Entity,
    bars: [Entity; 2],
}

#[derive(Resource)]
pub struct Cine {
    pub tanks: Vec<PlayerTank>,
    run: Option<Run>,
    looks: Option<Looks>,
}

impl Default for Cine {
    fn default() -> Self {
        Cine {
            tanks: PlayerTank::embedded(),
            run: None,
            looks: None,
        }
    }
}

impl Cine {
    /// It is playing: playback of the shot is held, the panels are hidden.
    pub fn holds(&self) -> bool {
        self.run.is_some()
    }

    /// Where the camera looks and at which zoom, while it plays.
    pub fn view(&self) -> Option<(Vec2, f32)> {
        let r = self.run.as_ref()?;
        Some((r.plan.at(r.t).camera, r.ppc))
    }

    fn begin(
        &self,
        range: &Range,
        attacker: &Attacker,
        cam: &CamState,
        aim: &AimMarker,
    ) -> Option<Run> {
        let (entry, _) = range.entry()?;
        let nose = aim
            .contact
            .as_ref()
            .map(|c| Vec2::new(c.nose.x as f32, c.nose.y as f32));
        let gun_mm = match (attacker.screen, attacker.level()) {
            (Screen::Level, Some((_, level))) => level.caliber_mm(&range.data),
            _ => {
                let shell = range.shell();
                shell.gun_mm.unwrap_or(shell.caliber_mm)
            }
        };
        let tank = PlayerTank::for_gun(&self.tanks, gun_mm)?;
        let ppc = cam.ppc.max(1e-6);
        let mm_px = range.cell_mm() as f32 / ppc;
        let (pw, ph) = (cam.window.x.max(1.0), cam.window.y.max(1.0));
        let k = (pw / backdrop::W as f32)
            .ceil()
            .max((ph / backdrop::H as f32).ceil())
            .max(1.0);
        let entry = Vec2::new(entry.x as f32, entry.y as f32);
        let plan = Plan::new(
            cam.at,
            entry,
            nose,
            &self.tanks[tank],
            k * mm_px,
            pw * mm_px,
        );
        Some(Run {
            t: 0.0,
            plan,
            tank,
            ppc,
        })
    }

    /// Once its pictures are over (or skipped), hand over to playback just before the hit: as soon
    /// as the sim has got that far (it may not have yet, early on or on the web), or once the shot
    /// is all recorded without slowing down for anything.
    fn hand_over(&mut self, player: &mut Player) {
        let Some(r) = &self.run else { return };
        let gone = player.replay.is_some() || !player.take.as_ref().is_some_and(|t| t.is_shot());
        if gone
            || (r.t >= END_S
                && (player.skip_flight() || player.take.as_ref().is_some_and(|t| t.complete)))
        {
            self.run = None;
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
    if !cine.holds() {
        return;
    }
    let pressed =
        keys.get_just_pressed().next().is_some() || mouse.get_just_pressed().next().is_some();
    if pressed && let Some(r) = &mut cine.run {
        r.t = r.t.max(END_S);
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
    aim: Res<AimMarker>,
    mut player: ResMut<Player>,
    mut cine: ResMut<Cine>,
    mut ui: ResMut<crate::ui::UiState>,
) {
    let c = &mut *cine;
    let fired =
        (player.news.iter()).any(|e| matches!(e.kind, overmatch_core::EventKind::Fired { .. }));
    let start = fired && player.replay.is_none() && c.run.is_none();
    if start && wanted(settings.cinematic, attacker.screen, editor.is_open()) {
        c.run = c.begin(&range, &attacker, &cam, &aim);
    }
    if let Some(r) = &mut c.run {
        r.t = (r.t + time.delta_secs()).min(END_S);
        c.hand_over(&mut player);
    }
    let on = c.holds();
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

/// Show the firing tank, its smoke, the shell and the letterbox bars while it plays.
#[allow(clippy::type_complexity)]
pub fn draw(
    mut commands: Commands,
    mut cine: ResMut<Cine>,
    fonts: Option<Res<crate::ui::kit::Fonts>>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<(&mut Sprite, &mut Transform, &mut Visibility), Without<Node>>,
    mut nodes: Query<&mut Visibility, With<Node>>,
) {
    if cine.looks.is_none() {
        if !cine.holds() {
            return;
        }
        let Some(fonts) = fonts else { return };
        let mut made = Vec::new();
        for t in &cine.tanks {
            let (w, h) = t.size;
            let layer = |n: usize| {
                images.add(image(
                    w,
                    h,
                    &t.pixels(n).unwrap_or_else(|_| vec![[0; 4]; w * h]),
                ))
            };
            made.push(std::array::from_fn(layer));
        }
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
        // (A tracer: bright enough to bloom, as hot things do.)
        let (core, tail) = (
            sprite(Color::srgb(1.6, 1.25, 0.7)),
            sprite(Color::srgb(0.9, 0.55, 0.25)),
        );
        let bar = |top: bool| Node {
            position_type: PositionType::Absolute,
            left: Val::Px(0.0),
            width: Val::Percent(100.0),
            height: Val::Percent(100.0 * BAR),
            top: if top { Val::Px(0.0) } else { Val::Auto },
            bottom: if top { Val::Auto } else { Val::Px(0.0) },
            justify_content: JustifyContent::FlexEnd,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(Val::Px(18.0)),
            ..default()
        };
        let mut bars = [Entity::PLACEHOLDER; 2];
        for (n, top) in [true, false].into_iter().enumerate() {
            let mut e = commands.spawn((
                bar(top),
                BackgroundColor(Color::BLACK),
                GlobalZIndex(1000),
                Visibility::Hidden,
            ));
            if !top {
                e.with_children(|p| {
                    p.spawn((
                        Text::new("Any key skips to the hit"),
                        TextFont {
                            font: fonts.text.clone().into(),
                            font_size: bevy::text::FontSize::Px(13.0),
                            ..default()
                        },
                        TextColor(Color::srgb_u8(0xA0, 0xA4, 0xAA)),
                    ));
                });
            }
            bars[n] = e.id();
        }
        cine.looks = Some(Looks {
            images: made,
            tank,
            smoke,
            core,
            tail,
            bars,
        });
        // (Placed from the next frame on, once they are there.)
        return;
    }
    let c = &*cine;
    let Some(looks) = &c.looks else { return };
    let moment = c.run.as_ref().map(|r| (r.plan, r.plan.at(r.t), r.tank));
    let mut show = |e: Entity, place: Option<(Handle<Image>, Vec2, Vec2, f32)>| {
        let Ok((mut s, mut tf, mut vis)) = sprites.get_mut(e) else {
            return;
        };
        match place {
            Some((image, at, size, alpha)) => {
                if image != Handle::default() && s.image != image {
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
    let none = Handle::default;
    match moment {
        Some((plan, m, t)) => {
            let tank = &c.tanks[t];
            let size = Vec2::new(tank.size.0 as f32, tank.size.1 as f32) * plan.px;
            let layer = m.frame as usize;
            show(
                looks.tank,
                Some((looks.images[t][layer].clone(), plan.corner, size, 1.0)),
            );
            let smoke = m.smoke.map(|(off, a)| {
                (
                    looks.images[t][4].clone(),
                    plan.corner + off * plan.px,
                    size,
                    a,
                )
            });
            show(looks.smoke, smoke);
            let px = plan.px;
            show(
                looks.core,
                m.shell.map(|p| {
                    (
                        none(),
                        p + Vec2::new(-CORE_PX * px, 0.0),
                        Vec2::new(CORE_PX, 1.0) * px,
                        1.0,
                    )
                }),
            );
            let tail = Vec2::new(-(CORE_PX + TAIL_PX) * px, 0.0);
            show(
                looks.tail,
                m.shell
                    .map(|p| (none(), p + tail, Vec2::new(TAIL_PX, 1.0) * px, 0.8)),
            );
        }
        None => {
            for e in [looks.tank, looks.smoke, looks.core, looks.tail] {
                show(e, None);
            }
        }
    }
    for (e, z) in [
        (looks.tank, TANK_Z),
        (looks.smoke, TANK_Z + 0.01),
        (looks.core, SHELL_Z + 0.01),
        (looks.tail, SHELL_Z),
    ] {
        if let Ok((_, mut tf, _)) = sprites.get_mut(e) {
            tf.translation.z = z;
        }
    }
    let shown = if c.holds() {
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
        let all = PlayerTank::embedded();
        let nose = Some(Vec2::new(1503.0, 1131.0));
        Plan::new(
            Vec2::new(3405.0, 903.0),
            Vec2::new(0.0, 1210.0),
            nose,
            &all[0],
            12.0,
            2880.0,
        )
    }

    /// The whole of it fits in about 3 s; it begins and ends on the view the player aimed from;
    /// the camera is on the tank after the whip pan, and the shell flies from its muzzle through
    /// where it comes into the range to where it first touches something. Everything moves in
    /// whole pixels.
    #[test]
    fn it_ends_on_the_aiming_view_within_three_seconds() {
        let p = plan();
        const { assert!(END_S <= 3.0) };
        assert!((p.at(0.0).camera - p.aim).abs().max_element() <= p.px);
        assert_eq!(
            p.at(END_S),
            Moment {
                camera: p.aim,
                frame: Frame::Smoke,
                smoke: None,
                shell: None,
                done: true
            }
        );
        assert_eq!(p.at(WHIP_S + 0.01).camera, p.tank_view);
        assert_eq!(p.at(LAUNCH_S).shell, Some(p.muzzle));
        let last = p.at(END_S - 1e-4).shell.unwrap();
        assert!(
            (last - p.nose).abs().max_element() <= p.px,
            "{last} {}",
            p.nose
        );
        let gap = p.entry.distance(p.muzzle);
        let half = (0..1000)
            .map(|n| p.at(LAUNCH_S + n as f32 * 0.002))
            .find_map(|m| m.shell.filter(|s| s.x >= p.entry.x));
        assert!(
            half.is_some_and(|s| (s - p.entry).length() <= 2.0 * p.px + gap * 0.01),
            "{half:?}"
        );
        // The muzzle is on the screen while the camera is on the tank; the gap is shortened.
        assert!((p.muzzle.x - p.tank_view.x).abs() < 0.5 * 2880.0);
        assert!(p.entry.x - p.muzzle.x < 2.0 * 2880.0);
        let whole = |v: Vec2| {
            let v = v / p.px;
            (v - v.round()).abs().max_element() < 1e-2
        };
        let mut frames = Vec::new();
        for n in 0..300 {
            let m = p.at(n as f32 * 0.01);
            assert!(whole(m.camera - p.aim), "{m:?}");
            if let Some(s) = m.shell {
                assert!(whole(s - p.corner), "{s}");
            }
            if frames.last() != Some(&m.frame) {
                frames.push(m.frame);
            }
        }
        assert_eq!(
            frames,
            [Frame::Idle, Frame::Flash, Frame::Recoil, Frame::Smoke]
        );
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
        w.run_system_once(crate::ui::kit::load_fonts).unwrap();
        w.run_system_once(draw).unwrap();
        w.run_system_once(draw).unwrap();
        {
            let c = w.resource::<Cine>();
            let (looks, run) = (c.looks.as_ref().unwrap(), c.run.as_ref().unwrap());
            let (tank, bars) = (looks.tank, looks.bars);
            let t = &c.tanks[run.tank];
            let size = Vec2::new(t.size.0 as f32, t.size.1 as f32) * run.plan.px;
            let sprite = w.get::<Sprite>(tank).unwrap();
            assert_eq!(sprite.custom_size, Some(size));
            assert_eq!(w.get::<Visibility>(tank), Some(&Visibility::Inherited));
            for b in bars {
                assert_eq!(w.get::<Visibility>(b), Some(&Visibility::Inherited));
            }
        }
        let mut played = 0.0;
        while w.resource::<Cine>().holds() {
            // (Until the sim has got as far as the hit: the hand-over looks for it.)
            while w
                .resource::<Player>()
                .take
                .as_ref()
                .is_some_and(|t| !t.complete)
                && played > END_S - 0.1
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
            frame(&mut w, 1.0 / 60.0);
            played += 1.0 / 60.0;
        }
        assert!(played <= END_S + 0.05, "{played} s");
        assert!(!w.resource::<crate::ui::UiState>().cinematic);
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
            assert_eq!(
                w.resource::<Cine>().view().map(|v| v.0),
                Some(w.resource::<CamState>().at)
            );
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
