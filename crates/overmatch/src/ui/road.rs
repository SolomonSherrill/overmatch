//! The campaign map (Solomon; canvas board CampaignMap in the Overmatch UI draft): the levels
//! are stops on a road that winds left to right, each gun a larger station where the player's
//! tank is parked under a sign naming the gun, its year and its state; the landscape changes with
//! each gun's era; beaten stops show their stars and the next one is lit; everything past the
//! next locked gun sits under fog. Under the map, a panel about the selected level, the player's
//! gun and PLAY, and a mini-map of the whole road. The map scrolls sideways: drag it, the wheel,
//! Left/Right, the arrows at its sides, or a click on the mini-map.

use super::art::{Art, Icon, image};
use super::kit::{Block, Face, Kit, Spawner, Tone, column, pad, row};
use super::layout::GAP;
use super::{Act, UiState};
use crate::attacker::{Attacker, Screen};
use crate::palette::Rgb;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use bevy::ui::UiGlobalTransform;
use overmatch_core::GameData;
use overmatch_core::attack::Levels;

/// Width of a gun's station and of a level's stop on the road, points.
pub const STATION_W: f32 = 240.0;
pub const STOP_W: f32 = 128.0;
/// Points for each pixel of the map's picture (the canvas board's 4 px blocks).
pub const BLOCK: f32 = 4.0;
/// The road's height above the bottom of the map, points.
const ROAD_UP: f32 = 128.0;
/// The panel under the map.
pub const BOTTOM_H: f32 = 184.0;
/// The mini-map's own padding, and its line's inset from the sides.
const MINI_PAD: f32 = 12.0;
const MINI_IN: f32 = 14.0;
/// How fast the map scrolls with Left/Right held, points a second.
const KEY_PX_S: f32 = 900.0;
/// A stop that is picked is kept this far inside the window's sides.
const KEEP_IN: f32 = 220.0;

/// The mini-map's width in a window this size.
pub fn mini_w(window: Vec2) -> f32 {
    (window.x * 0.33).min(476.0).floor()
}

/// Where the map is: the whole width, above the bottom panel.
pub fn map_rect(window: Vec2) -> Rect {
    Rect::new(
        0.0,
        0.0,
        window.x,
        (window.y - 2.0 * GAP - BOTTOM_H).max(0.0),
    )
}

/// What sits at a place on the road.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Spot {
    /// A gun's station: `GameData::guns`.
    Gun(usize),
    /// A level's stop: `Levels::levels`.
    Level(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub spot: Spot,
    /// Where it starts along the road, and how wide it is, points.
    pub x0: f32,
    pub w: f32,
}

impl Item {
    pub fn cx(&self) -> f32 {
        self.x0 + 0.5 * self.w
    }
}

/// The road from start to end: each gun in the order it unlocks, followed by its levels.
pub fn items(levels: &Levels, data: &GameData) -> Vec<Item> {
    let mut spots = Vec::new();
    for (g, gun) in data.guns.iter().enumerate() {
        spots.push(Spot::Gun(g));
        let of = levels.levels.iter().enumerate();
        spots.extend(
            of.filter(|(_, l)| l.gun == gun.id)
                .map(|(n, _)| Spot::Level(n)),
        );
    }
    // (A level whose gun is not in the list still has its stop, at the end.)
    let lost = levels.levels.iter().enumerate();
    spots.extend(
        lost.filter(|(_, l)| data.gun(&l.gun).is_none())
            .map(|(n, _)| Spot::Level(n)),
    );
    let mut x0 = 0.0;
    spots
        .into_iter()
        .map(|spot| {
            let w = match spot {
                Spot::Gun(_) => STATION_W,
                Spot::Level(_) => STOP_W,
            };
            x0 += w;
            Item {
                spot,
                x0: x0 - w,
                w,
            }
        })
        .collect()
}

/// The length of the whole road, points.
pub fn length(items: &[Item]) -> f32 {
    items.last().map_or(0.0, |i| i.x0 + i.w)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GunState {
    Unlocked,
    /// The gun of the next level to win.
    InUse,
    Locked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StopState {
    Won,
    /// The first level that can be played and is not won yet.
    Next,
    Open,
    /// Its gun is open, but the level cannot be played yet (it says why).
    Closed,
    Locked,
}

/// How far along the road the player is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Progress {
    /// How many guns are open.
    pub open: usize,
    pub guns: Vec<GunState>,
    pub stops: Vec<StopState>,
    pub next: Option<usize>,
}

pub fn progress(a: &Attacker, data: &GameData) -> Progress {
    let levels = &a.levels;
    let won = |id: &str| a.won(id);
    let open = levels.guns_open(data, won);
    let playable = |n: usize| levels.playable(data, n, won);
    let next = (0..levels.levels.len()).find(|&n| playable(n) && !won(&levels.levels[n].id));
    let gun_of = |n: usize| data.guns.iter().position(|g| g.id == levels.levels[n].gun);
    let in_use = next.and_then(gun_of).unwrap_or(open.saturating_sub(1));
    let guns = (0..data.guns.len())
        .map(|g| match g {
            _ if g >= open => GunState::Locked,
            _ if g == in_use => GunState::InUse,
            _ => GunState::Unlocked,
        })
        .collect();
    let stops = (levels.levels.iter().enumerate())
        .map(|(n, l)| match () {
            _ if won(&l.id) => StopState::Won,
            _ if Some(n) == next => StopState::Next,
            _ if playable(n) => StopState::Open,
            _ if gun_of(n).is_some_and(|g| g < open) => StopState::Closed,
            _ => StopState::Locked,
        })
        .collect();
    Progress {
        open,
        guns,
        stops,
        next,
    }
}

/// Where the fog starts along the road: just before the first locked gun.
pub fn fog_x(items: &[Item], p: &Progress) -> Option<f32> {
    let locked = |i: &&Item| matches!(i.spot, Spot::Gun(g) if p.guns[g] == GunState::Locked);
    items.iter().find(locked).map(|i| (i.x0 - 30.0).max(0.0))
}

/// How far the road has come: to the next level to win, or the last one won.
fn done_x(items: &[Item], p: &Progress) -> f32 {
    let stop = |i: &Item, want: StopState| matches!(i.spot, Spot::Level(n) if p.stops[n] == want);
    let next = items.iter().find(|i| stop(i, StopState::Next));
    let last_won = items.iter().rev().find(|i| stop(i, StopState::Won));
    next.or(last_won).map_or(0.0, Item::cx)
}

/// How the road winds, points from its middle line.
fn wind(m: f32) -> f32 {
    14.0 * (m / 170.0).sin() + 6.0 * (m / 61.0).sin()
}

fn snap(v: f32) -> f32 {
    (v / BLOCK).round() * BLOCK
}

/// The road's top at `m` along it, points from the top of a map `map_h` high.
pub fn road_y(m: f32, map_h: f32) -> f32 {
    snap(map_h - ROAD_UP + wind(m))
}

/// The sky, far land and near land of each era: one zone a gun, in order (canvas board
/// CampaignMap): dusk, overcast, night, burning, blue day, desert haze.
const ZONES: [[u32; 10]; 6] = [
    [
        0x2B2A33, 0x3A3439, 0x4C3E3E, 0x5E4842, 0x715244, 0x865E46, 0x9A6A48, 0xA9744B, 0x3A3430,
        0x2A2622,
    ],
    [
        0x262E3A, 0x2E3846, 0x384352, 0x434E5D, 0x4F5A68, 0x5C6773, 0x6A747E, 0x788089, 0x33403A,
        0x262F2A,
    ],
    [
        0x10141F, 0x141A27, 0x19202F, 0x1E2737, 0x242E3F, 0x2A3547, 0x313C4F, 0x384457, 0x1D2430,
        0x161B23,
    ],
    [
        0x2A1E1C, 0x352421, 0x412A25, 0x4D3129, 0x5A382C, 0x673F2F, 0x744632, 0x7F4D35, 0x2E2421,
        0x221A18,
    ],
    [
        0x2C4A6B, 0x335476, 0x3B5E80, 0x44688A, 0x4E7293, 0x5A7C9B, 0x6787A3, 0x7591AA, 0x3A5A3E,
        0x2C4430,
    ],
    [
        0x6A7E94, 0x7489A0, 0x8094AA, 0x8D9FB3, 0x9BAAB9, 0xAAB4BD, 0xB9BEBF, 0xC6C3B8, 0xA08C68,
        0x8A7656,
    ],
];
/// The zone with stars in its sky.
const NIGHT: usize = 2;
const SCENE: u32 = 0x121314;
const ROAD: u32 = 0x141210;
const BRASS: u32 = 0xC9B37E;
const DASH: u32 = 0x5A5E64;
const FOG: u32 = 0x0C0D0E;

fn hex(c: u32) -> [f32; 3] {
    let f = |s: u32| ((c >> s) & 0xFF) as f32 / 255.0;
    [f(16), f(8), f(0)]
}

fn over(under: [f32; 3], c: u32, alpha: f32) -> [f32; 3] {
    let c = hex(c);
    [0, 1, 2].map(|i| under[i] + (c[i] - under[i]) * alpha)
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A small whole-number hash, for where stars go.
fn hash(n: u32) -> u32 {
    let mut x = n.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^ (x >> 12)
}

/// The map's picture, one pixel for each `BLOCK` points: the sky in bands of each era, the far
/// and near land, and the road with its dashes, brass as far as the player has come.
pub fn picture(items: &[Item], p: &Progress, map_h: f32) -> (usize, usize, Vec<u8>) {
    let (w, h) = (
        (length(items) / BLOCK).ceil() as usize,
        (map_h / BLOCK).ceil().max(1.0) as usize,
    );
    let zones: Vec<f32> = (items.iter())
        .filter(|i| matches!(i.spot, Spot::Gun(_)))
        .map(|i| i.x0)
        .collect();
    let zone_at = |m: f32| zones.iter().rposition(|&s| m >= s).unwrap_or(0) % ZONES.len();
    let done = done_x(items, p);
    let base = map_h - ROAD_UP;
    // The sky: eight bands, with a dithered row at each step.
    let band = |y: f32| match y {
        y if y < 112.0 => 0,
        y => (((y - 64.0) / 48.0).floor() as usize).min(7),
    };
    let mut px = Vec::with_capacity(w * h * 4);
    for j in 0..h {
        for i in 0..w {
            let (m, y) = ((i as f32 + 0.5) * BLOCK, j as f32 * BLOCK);
            let zone = zone_at(m);
            let z = &ZONES[zone];
            let mut b = band(y);
            if i % 2 == 0 && band(y + BLOCK) > b {
                b += 1;
            }
            let mut c = hex(z[b]);
            if zone == NIGHT && y < 300.0 && hash(i as u32 * 131 + j as u32).is_multiple_of(97) {
                let glint = 0.35 + (hash(i as u32 + 7) % 6) as f32 * 0.1;
                c = over(c, 0xD8DCE6, glint);
            }
            // The land: far hills, then the near ground the road runs on.
            let hills = 36.0 + 20.0 * (m / 97.0).sin() + 10.0 * (m / 41.0 + 1.0).sin();
            let far = snap(base - 108.0 - hills);
            let ry = road_y(m, map_h);
            let near = snap(ry - 30.0 - 10.0 * (m / 53.0).sin());
            if y >= near {
                c = hex(if y < near + BLOCK { z[8] } else { z[9] });
            } else if y >= far {
                c = hex(z[8]);
            }
            // The road, its dashes brass as far as the player has come.
            if y >= ry - 2.0 * BLOCK && y < ry + 2.0 * BLOCK {
                c = over(c, ROAD, 0.55);
            }
            if y >= ry && y < ry + BLOCK && i % 4 < 2 {
                c = hex(if m <= done { BRASS } else { DASH });
            }
            // A fade at the top, under the title.
            if y < 120.0 {
                c = over(c, SCENE, 1.0 - y / 120.0);
            }
            px.extend(c.map(byte));
            px.push(255);
        }
    }
    (w, h, px)
}

/// The fog: a checker of dark pixels over a dimmer veil (the canvas board's pattern).
pub fn fog(width: f32, map_h: f32) -> (usize, usize, Vec<u8>) {
    let (w, h) = (
        (width / BLOCK).ceil().max(1.0) as usize,
        (map_h / BLOCK).ceil().max(1.0) as usize,
    );
    let c = hex(FOG).map(byte);
    let px = (0..h)
        .flat_map(|j| (0..w).map(move |i| (i + j) % 2 == 0))
        .flat_map(|dark| {
            let alpha = if dark { 1.0 - 0.45 * 0.65 } else { 0.35 };
            [c[0], c[1], c[2], byte(alpha)]
        })
        .collect();
    (w, h, px)
}

/// Paint the map's pictures again where they would look different now.
pub fn paint(
    art: &mut Art,
    images: &mut Assets<Image>,
    a: &Attacker,
    data: &GameData,
    window: Vec2,
) {
    if a.screen != Screen::Levels {
        return;
    }
    let map_h = map_rect(window).height();
    let all = items(&a.levels, data);
    let p = progress(a, data);
    let fog_w = fog_x(&all, &p).map_or(0.0, |x| length(&all) - x);
    let key = format!("{:?}", (map_h, &all, &p, fog_w));
    if art.road_for.as_ref() == Some(&key) {
        return;
    }
    let (w, h, px) = picture(&all, &p, map_h);
    let _ = images.insert(&art.road, image(w, h, px));
    let (w, h, px) = fog(fog_w, map_h);
    let _ = images.insert(&art.fog, image(w, h, px));
    art.road_for = Some(key);
}

/// Where the map has scrolled to, and how it is being moved.
#[derive(Default, Debug)]
pub struct View {
    /// The left edge of the window along the road, points, and where it is heading.
    pub x: f32,
    pub target: f32,
    /// The window's width, as last seen.
    pub width: f32,
    /// The level it last made sure was in sight, and whether the map was on screen.
    seen: Option<usize>,
    shown: bool,
    /// A drag: where the cursor and the map were when it began.
    drag: Option<(f32, f32)>,
}

impl View {
    /// Left or right by most of a window.
    pub fn nudge(&mut self, dir: i8) {
        self.target += dir as f32 * 0.6 * self.width.max(400.0);
    }
}

/// The part of the map that moves.
#[derive(Component)]
pub struct Strip;
/// The window's place on the mini-map, and the mini-map itself.
#[derive(Component)]
pub struct MiniView;
#[derive(Component)]
pub struct MiniSlot;

/// The mini-map's scale: points on it for each point of the road.
fn mini_scale(window: Vec2, total: f32) -> f32 {
    let inner = mini_w(window) - 2.0 * MINI_PAD - 2.0 * MINI_IN;
    inner / total.max(1.0)
}

/// Scroll the map: keys, wheel, drag, the mini-map, and keeping the picked level in sight.
#[allow(clippy::too_many_arguments)]
pub fn scroll(
    a: Res<Attacker>,
    range: Res<crate::state::Range>,
    mut ui: ResMut<UiState>,
    windows: Query<&Window>,
    time: Res<Time>,
    keys: Res<ButtonInput<KeyCode>>,
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    mut strip: Query<&mut Node, With<Strip>>,
    mut mini: Query<&mut Node, (With<MiniView>, Without<Strip>)>,
    slot: Query<(&ComputedNode, &UiGlobalTransform), With<MiniSlot>>,
) {
    let turns: Vec2 = wheel
        .read()
        .map(|e| match e.unit {
            MouseScrollUnit::Line => Vec2::new(e.x, e.y) * 40.0,
            MouseScrollUnit::Pixel => Vec2::new(e.x, e.y),
        })
        .sum();
    let Ok(win) = windows.single() else { return };
    let popup = ui.popup.is_some();
    let view = &mut ui.road;
    if a.screen != Screen::Levels {
        view.shown = false;
        view.drag = None;
        return;
    }
    let window = Vec2::new(win.width(), win.height());
    let all = items(&a.levels, &range.data);
    let total = length(&all);
    let room = (total - window.x).max(0.0);
    view.width = window.x;
    let stop = all
        .iter()
        .find(|i| i.spot == Spot::Level(a.chosen))
        .map(Item::cx);
    // Coming to the map: the picked level in the middle.
    if !view.shown {
        view.shown = true;
        view.seen = Some(a.chosen);
        view.target = stop.map_or(0.0, |cx| cx - 0.5 * window.x);
        view.x = view.target.clamp(0.0, room);
    } else if view.seen != Some(a.chosen) {
        view.seen = Some(a.chosen);
        if let Some(cx) = stop {
            view.target = view.target.clamp(cx - window.x + KEEP_IN, cx - KEEP_IN);
        }
    }
    let dt = time.delta_secs();
    let dir = keys.pressed(KeyCode::ArrowRight) as i8 - keys.pressed(KeyCode::ArrowLeft) as i8;
    view.target += dir as f32 * KEY_PX_S * dt;
    view.target -= turns.x + turns.y;
    // Dragged: the map follows the cursor.
    let cursor = win.cursor_position();
    let on_map = cursor.is_some_and(|c| map_rect(window).contains(c));
    if buttons.just_pressed(MouseButton::Left) && on_map && !popup {
        view.drag = cursor.map(|c| (c.x, view.x));
    }
    if !buttons.pressed(MouseButton::Left) {
        view.drag = None;
    }
    if let (Some((from, x0)), Some(c)) = (view.drag, cursor) {
        view.target = x0 - (c.x - from);
        view.x = view.target;
    }
    // A click on the mini-map: the window goes there.
    if buttons.pressed(MouseButton::Left)
        && view.drag.is_none()
        && let Some(c) = win.physical_cursor_position()
        && let Ok((n, t)) = slot.single()
        && n.contains_point(*t, c)
    {
        let scale = win.scale_factor();
        let left = (t.transform_point2(Vec2::ZERO).x - 0.5 * n.size().x) / scale;
        let along = (c.x / scale - left - MINI_IN) / mini_scale(window, total);
        view.target = along - 0.5 * window.x;
    }
    view.target = view.target.clamp(0.0, room);
    view.x += (view.target - view.x) * (1.0 - (-14.0 * dt).exp());
    if (view.target - view.x).abs() < 0.5 {
        view.x = view.target;
    }
    view.x = view.x.clamp(0.0, room);
    let left = Val::Px(-view.x.round());
    for mut n in &mut strip {
        if n.left != left {
            n.left = left;
        }
    }
    let k = mini_scale(window, total);
    let left = Val::Px((MINI_IN + view.x * k).round());
    for mut n in &mut mini {
        if n.left != left {
            n.left = left;
        }
    }
}

fn at(left: f32, top: f32) -> Node {
    Node {
        position_type: PositionType::Absolute,
        left: Val::Px(left.round()),
        top: Val::Px(top.round()),
        ..default()
    }
}

fn sized(left: f32, top: f32, w: f32, h: f32) -> Node {
    Node {
        width: Val::Px(w.round()),
        height: Val::Px(h.round()),
        ..at(left, top)
    }
}

fn rgb(c: u32) -> Rgb {
    let [r, g, b] = hex(c);
    Rgb(r, g, b)
}

fn filler() -> Node {
    Node {
        flex_grow: 1.0,
        ..default()
    }
}

/// The map: its picture, the stations and the stops, the fog, and the arrows at its sides.
pub fn map(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, (window, x): (Vec2, f32)) {
    let map_h = map_rect(window).height();
    let all = items(&a.levels, data);
    let total = length(&all);
    let prog = progress(a, data);
    let clip = Node {
        width: Val::Px(window.x),
        height: Val::Px(map_h),
        overflow: Overflow::clip(),
        ..default()
    };
    p.spawn((clip, BackgroundColor(rgb(SCENE).color()), Block(k.layer)))
        .with_children(|p| {
            let strip = Node {
                width: Val::Px(total),
                height: Val::Px(map_h),
                ..at(-x, 0.0)
            };
            p.spawn((strip, Strip)).with_children(|p| {
                let h = (map_h / BLOCK).ceil() * BLOCK;
                p.spawn((
                    ImageNode::new(k.art.road.clone()),
                    sized(0.0, 0.0, total, h),
                ));
                for item in &all {
                    match item.spot {
                        Spot::Gun(g) => station(k, p, data, (item, g), (prog.guns[g], map_h)),
                        Spot::Level(n) => {
                            let picked = n == a.chosen;
                            stop(k, p, a, data, (item, n), (prog.stops[n], picked, map_h));
                        }
                    }
                }
                if let Some(fx) = fog_x(&all, &prog) {
                    let w = total - fx;
                    p.spawn((ImageNode::new(k.art.fog.clone()), sized(fx, 0.0, w, h)));
                    let label = Node {
                        width: Val::Px(240.0),
                        align_items: AlignItems::Center,
                        ..column(6.0)
                    };
                    let left = fx + (w.min(window.x) - 240.0) * 0.5;
                    p.spawn(at(left, map_h * 0.42)).with_children(|p| {
                        p.spawn(label).with_children(|p| {
                            p.spawn(k.icon(Icon::Lock, 22.0, k.cols.text_dim));
                            for line in fog_words(a, data, &prog).lines() {
                                p.spawn(k.text(line, Face::Text, 12.0, k.cols.text_dim));
                            }
                        });
                    });
                }
            });
            let y = map_h - ROAD_UP - 36.0;
            p.spawn(at(12.0, y)).with_children(|p| {
                k.icon_button(p, Act::Road(-1), Tone::Normal, Icon::Left, 30.0);
            });
            p.spawn(at(window.x - 42.0, y)).with_children(|p| {
                k.icon_button(p, Act::Road(1), Tone::Normal, Icon::Right, 30.0);
            });
        });
}

/// What clears the fog, in a few words.
fn fog_words(a: &Attacker, data: &GameData, p: &Progress) -> String {
    let Some(gun) = p.open.checked_sub(1).and_then(|g| data.guns.get(g)) else {
        return "Locked".into();
    };
    let left: Vec<&str> = (a.levels.levels.iter())
        .filter(|l| l.gun == gun.id && l.closed.is_none() && !a.won(&l.id))
        .map(|l| super::levels::tank_name(data, l))
        .collect();
    match left[..] {
        [one] => format!("Beat the {one}\nto clear the fog"),
        _ => format!("Win every level with the {}\nto clear the fog", gun.name),
    }
}

fn station(
    k: Kit,
    p: &mut Spawner,
    data: &GameData,
    (item, g): (&Item, usize),
    (state, map_h): (GunState, f32),
) {
    let gun = &data.guns[g];
    let (cx, ry) = (item.cx(), road_y(item.cx(), map_h));
    let locked = state == GunState::Locked;
    // The player's tank, parked on the road (grey while its gun is locked).
    let mut top = ry;
    if let Some(t) = k.art.player(&gun.tank) {
        let (w, h) = (t.size.x * 0.5, t.size.y * 0.5);
        top = ry + BLOCK - t.ground * 0.5;
        let picture = if locked {
            t.grey.clone()
        } else {
            t.idle.clone()
        };
        p.spawn((ImageNode::new(picture), sized(cx - 0.5 * w, top, w, h)));
    }
    // Its sign on a post.
    let sign_y = ry - 150.0;
    let post = sized(cx - 1.0, sign_y + 56.0, 2.0, (top - sign_y - 56.0).max(0.0));
    p.spawn((post, BackgroundColor(k.cols.line.color())));
    let sign = Node {
        width: Val::Px(180.0),
        ..pad(column(3.0), 8.0)
    };
    let dim = |c: Rgb| if locked { k.cols.text_dim } else { c };
    p.spawn(at(cx - 90.0, sign_y)).with_children(|p| {
        p.spawn(k.panel(sign)).with_children(|p| {
            p.spawn(row(6.0)).with_children(|p| {
                p.spawn(k.text(gun.name.clone(), Face::Mono, 13.0, dim(k.cols.brass)));
                p.spawn(filler());
                p.spawn(k.text(format!("{}", gun.year), Face::Mono, 10.0, k.cols.text_dim));
            });
            p.spawn(k.text(gun.tank_name.clone(), Face::Strong, 12.0, dim(k.cols.text)));
            let (word, color) = match state {
                GunState::InUse => ("IN USE", k.cols.brass),
                GunState::Unlocked => ("UNLOCKED", k.cols.text_dim),
                GunState::Locked => ("LOCKED", k.cols.text_dim),
            };
            p.spawn(k.text(word, Face::Text, 10.0, color));
        });
    });
}

fn stop(
    k: Kit,
    p: &mut Spawner,
    a: &Attacker,
    data: &GameData,
    (item, n): (&Item, usize),
    (state, picked, map_h): (StopState, bool, f32),
) {
    let level = &a.levels.levels[n];
    let (cx, ry) = (item.cx(), road_y(item.cx(), map_h));
    let shut = matches!(state, StopState::Locked | StopState::Closed);
    // All of it picks the level: picture, number and name.
    let area = sized(item.x0 + 6.0, ry - 96.0, item.w - 12.0, 150.0);
    p.spawn((area, k.hit(Act::PickLevel(n), None)));
    // The tank, small, above its number.
    let t = data.tanks.iter().position(|t| t.id == level.tank);
    let (pw, ph) = (104.0, 104.0 * 68.0 / 116.0);
    let dim = if shut { 0.45 } else { 1.0 };
    let cut = k.art.cut(t.unwrap_or(0), level.facing);
    p.spawn((
        ImageNode::new(cut).with_color(Color::srgb(dim, dim, dim)),
        sized(cx - 0.5 * pw, ry - 24.0 - ph, pw, ph),
    ));
    let (fill, edge, number) = match state {
        StopState::Won => (k.cols.brass, rgb(0xE3CF9A), k.cols.brass_text),
        StopState::Next => (k.cols.white, rgb(0xFFFFFF), k.cols.brass_text),
        _ => (k.cols.panel, k.cols.line, k.cols.text_dim),
    };
    let box_node = Node {
        border: UiRect::all(Val::Px(2.0)),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..sized(cx - 19.0, ry - 17.0, 38.0, 38.0)
    };
    let ring = match picked {
        true => Outline::new(Val::Px(2.0), Val::Px(2.0), k.cols.white.color()),
        false => Outline::new(Val::Px(2.0), Val::Px(0.0), Color::BLACK),
    };
    p.spawn((
        box_node,
        BackgroundColor(fill.color()),
        BorderColor::all(edge.color()),
        ring,
    ))
    .with_children(|p| {
        p.spawn(k.text(format!("{:02}", n + 1), Face::Mono, 14.0, number));
    });
    let label = Node {
        width: Val::Px(130.0),
        align_items: AlignItems::Center,
        ..column(3.0)
    };
    p.spawn(at(cx - 65.0, ry + 28.0)).with_children(|p| {
        p.spawn(label).with_children(|p| {
            let color = if shut { k.cols.text_dim } else { k.cols.text };
            let name = super::levels::tank_name(data, level);
            p.spawn(k.text(name, Face::Strong, 13.0, color));
            if state == StopState::Won {
                k.stars(p, a.best_of(level).map_or(0, |b| b.stars), 11.0);
            }
        });
    });
}

/// The mini-map of the whole road, beside the panel about the level.
pub fn mini(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, (window, x): (Vec2, f32)) {
    let all = items(&a.levels, data);
    let total = length(&all);
    let prog = progress(a, data);
    let s = mini_scale(window, total);
    let panel = Node {
        width: Val::Px(mini_w(window)),
        height: Val::Percent(100.0),
        flex_shrink: 0.0,
        ..pad(column(8.0), MINI_PAD)
    };
    p.spawn(k.panel(panel)).with_children(|p| {
        p.spawn(row(8.0)).with_children(|p| {
            p.spawn(k.text("The whole road", Face::Strong, 13.0, k.cols.text));
            p.spawn(filler());
            let hint = "Drag the map, or Left/Right";
            p.spawn(k.text(hint, Face::Text, 11.0, k.cols.text_dim));
        });
        let slot = Node {
            flex_grow: 1.0,
            width: Val::Percent(100.0),
            ..default()
        };
        p.spawn(k.slot(slot, k.cols.line))
            .insert(MiniSlot)
            .with_children(|p| {
                let mid = 46.0;
                let line = |p: &mut Spawner, w: f32, c: Rgb| {
                    p.spawn((sized(MINI_IN, mid, w, 2.0), BackgroundColor(c.color())));
                };
                line(p, total * s, k.cols.line);
                line(p, done_x(&all, &prog) * s, k.cols.brass);
                let view = Node {
                    border: UiRect::all(Val::Px(1.0)),
                    ..sized(MINI_IN + x * s, mid - 34.0, window.x * s, 70.0)
                };
                let white = k.cols.white.color().with_alpha(0.5);
                p.spawn((view, BorderColor::all(white), MiniView));
                let black = || Outline::new(Val::Px(1.0), Val::Px(0.0), Color::BLACK);
                for item in &all {
                    let cx = MINI_IN + item.cx() * s;
                    match item.spot {
                        Spot::Gun(g) => {
                            let c = match prog.guns[g] {
                                GunState::Locked => rgb(0x2A2C2F),
                                GunState::InUse => k.cols.brass,
                                GunState::Unlocked => rgb(0x8A7A55),
                            };
                            let mark = sized(cx - 7.0, mid - 6.0, 14.0, 14.0);
                            p.spawn((mark, BackgroundColor(c.color()), black()));
                            let calibre = format!("{:.0}", data.guns[g].caliber_mm);
                            let label = Node {
                                width: Val::Px(40.0),
                                justify_content: JustifyContent::Center,
                                ..at(cx - 20.0, mid + 12.0)
                            };
                            p.spawn(label).with_children(|p| {
                                p.spawn(k.text(calibre, Face::Mono, 10.0, k.cols.text_dim));
                            });
                        }
                        Spot::Level(n) => {
                            let c = match prog.stops[n] {
                                StopState::Won => k.cols.brass,
                                StopState::Next => k.cols.white,
                                StopState::Open => rgb(DASH),
                                _ => rgb(0x2A2C2F),
                            };
                            let mark = sized(cx - 4.0, mid - 3.0, 8.0, 8.0);
                            p.spawn((mark, BackgroundColor(c.color()), black()));
                        }
                    }
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each gun is followed by its own levels, in order, and the road is one piece.
    #[test]
    fn the_road_is_the_guns_in_order_and_their_levels() {
        let data = GameData::embedded();
        let levels = Levels::embedded(&data);
        let all = items(&levels, &data);
        let guns: Vec<usize> = (all.iter())
            .filter_map(|i| match i.spot {
                Spot::Gun(g) => Some(g),
                _ => None,
            })
            .collect();
        assert_eq!(guns, (0..data.guns.len()).collect::<Vec<_>>());
        let mut gun = None;
        for i in &all {
            match i.spot {
                Spot::Gun(g) => gun = Some(g),
                Spot::Level(n) => {
                    let of = data.guns.iter().position(|g| g.id == levels.levels[n].gun);
                    assert_eq!(of, gun, "level {n} is under the wrong gun");
                }
            }
        }
        let stops = all.iter().filter(|i| matches!(i.spot, Spot::Level(_)));
        assert_eq!(stops.count(), levels.levels.len());
        for w in all.windows(2) {
            assert_eq!(w[0].x0 + w[0].w, w[1].x0);
        }
    }

    fn win(a: &mut Attacker, id: &str) {
        a.best.push(crate::attacker::Best {
            level: id.to_string(),
            stars: 1,
            earned: Default::default(),
            tags: None,
            cell_mm: 4.0,
            spent: 0,
            shots: 1,
        });
    }

    /// From the start: a level is next and nothing that can be played is under the fog; winning
    /// every level of a gun opens the next one, in order, until all are open.
    #[test]
    fn progress_follows_the_wins() {
        let data = GameData::embedded();
        let mut a = Attacker::default();
        let p = progress(&a, &data);
        let next = p.next.expect("a level to play from the start");
        assert_eq!(p.stops[next], StopState::Next);
        assert!(p.stops.iter().all(|s| *s != StopState::Won));
        let all = items(&a.levels, &data);
        if let Some(fx) = fog_x(&all, &p) {
            for i in &all {
                if let Spot::Level(n) = i.spot
                    && i.cx() > fx
                {
                    assert_eq!(p.stops[n], StopState::Locked, "level {n} is under the fog");
                }
            }
        }
        let mut open = p.open;
        for _ in 0..data.guns.len() {
            let ids: Vec<String> = (a.levels.levels.iter().enumerate())
                .filter(|(n, l)| a.levels.playable(&data, *n, |id| a.won(id)) && !a.won(&l.id))
                .map(|(_, l)| l.id.clone())
                .collect();
            for id in ids {
                win(&mut a, &id);
            }
            let now = progress(&a, &data).open;
            assert!(now >= open);
            open = now;
        }
        let p = progress(&a, &data);
        let open_levels = a.levels.levels.iter().filter(|l| l.closed.is_none());
        let won = p.stops.iter().filter(|s| **s == StopState::Won);
        assert_eq!(won.count(), open_levels.count());
        assert_eq!(p.open, data.guns.len(), "every gun is open once all is won");
        assert_eq!(fog_x(&all, &p), None);
    }

    /// The map's picture is as long as the road, a pixel for each block, and the road's dashes
    /// are brass up to the next level only.
    #[test]
    fn the_picture_covers_the_road() {
        let data = GameData::embedded();
        let a = Attacker::default();
        let all = items(&a.levels, &data);
        let p = progress(&a, &data);
        let (w, h, px) = picture(&all, &p, 684.0);
        assert_eq!(w, (length(&all) / BLOCK).ceil() as usize);
        assert_eq!(h, 171);
        assert_eq!(px.len(), w * h * 4);
        let brass = hex(BRASS).map(byte);
        let done = done_x(&all, &p);
        assert!(done > 0.0);
        for i in (0..w).filter(|i| i % 4 < 2) {
            let m = (i as f32 + 0.5) * BLOCK;
            let j = (road_y(m, 684.0) / BLOCK) as usize;
            let at = (j * w + i) * 4;
            assert_eq!(px[at..at + 3] == brass, m <= done, "column {i}");
        }
    }
}
