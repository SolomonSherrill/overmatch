//! Keyboard, and the mouse on the range itself (on panels it is `ui::mouse`'s).

use crate::attacker::Screen;
use crate::editor::{Press, Tool, close_polygon};
use crate::overlay::Hover;
use crate::render::{whole_scale, zoomed};
use crate::state::*;
use crate::ui::Popup;
use crate::ui::act::{Act, Ctx, Dim, Field, Flag, Page};
use bevy::input::ButtonState;
use bevy::input::gestures::PinchGesture;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::input::touch::TouchPhase;
use bevy::prelude::*;
use overmatch_core::Resolution;

pub fn hover(
    windows: Query<&Window>,
    cam_q: Single<(&Camera, &GlobalTransform)>,
    range: Res<Range>,
    player: Res<crate::player::Player>,
    mut hover: ResMut<Hover>,
) {
    let Ok(win) = windows.single() else { return };
    let (camera, gt) = *cam_q;
    hover.screen = win.cursor_position();
    hover.world = hover
        .screen
        .and_then(|c| camera.viewport_to_world_2d(gt, c).ok());
    let at = hover.world.map(from_v2);
    hover.dummy = at.and_then(|p| crate::dolls::at(&range, &player, p));
    // (A dummy is in front of the plates.)
    let free = at.filter(|_| hover.dummy.is_none());
    hover.plate = free.and_then(|p| range.plate_at(p));
    let free = free.filter(|_| hover.plate.is_none());
    hover.tank = free.and_then(|p| range.tank_at(p));
    let free = free.filter(|_| hover.tank.is_none());
    hover.terrain = free.and_then(|p| range.terrain_at(p));
}

/// What the mouse holds on the range.
#[derive(Default)]
pub struct DragState {
    /// What, and where on it.
    held: Option<(Pick, Vec2)>,
    /// Panning: where the mouse was last.
    pan: Option<Vec2>,
    from: Vec2,
    moved: bool,
    /// Laying the gun on the tank in a level.
    aiming: bool,
}

/// Scrolling and pinching, from one frame to the next.
#[derive(Default)]
pub struct Scroll {
    /// Turns of the wheel not used up yet.
    wheel: f32,
    /// Two fingers are on the trackpad (or the picture glides on after them).
    fingers: bool,
    /// Pixels per cell the fingers have pinched to, before rounding.
    pinch: f32,
}

impl Scroll {
    /// What a scroll event is: a way to pan, physical pixels right and down, or else turns of a
    /// wheel. Both a trackpad and a smooth wheel scroll in pixels, but only fingers start and
    /// end.
    fn read(&mut self, ev: &MouseWheel) -> (Vec2, f32) {
        if ev.unit == MouseScrollUnit::Line {
            return (Vec2::ZERO, ev.y);
        }
        self.fingers |= ev.phase == TouchPhase::Started;
        let fingers = self.fingers;
        if matches!(ev.phase, TouchPhase::Ended | TouchPhase::Canceled) {
            self.fingers = false;
        }
        if fingers {
            (Vec2::new(ev.x, ev.y), 0.0)
        } else {
            (Vec2::ZERO, ev.y / 40.0)
        }
    }
}

pub fn mouse(
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    mut pinch: MessageReader<PinchGesture>,
    keys: Res<ButtonInput<KeyCode>>,
    hover: Res<Hover>,
    mut ctx: Ctx,
    mut drag: Local<DragState>,
    mut scroll: Local<Scroll>,
    cine: Res<crate::cinematic::Cine>,
) {
    let (mut pan, mut turns) = (Vec2::ZERO, 0.0);
    for ev in wheel.read() {
        let (p, t) = scroll.read(ev);
        (pan, turns) = (pan + p, turns + t);
    }
    let pinched: f32 = pinch.read().map(|p| 1.0 + p.0).product();
    // (The cinematic shot has the camera: scrolling and pinching then go nowhere.)
    if cine.holds() {
        return;
    }
    let left = buttons.pressed(MouseButton::Left);
    if !left
        && let Some((held, _)) = drag.held.take()
        && drag.moved
    {
        // Only what was dragged is set up anew; the others keep their damage. (And a dummy.)
        let ctx = &mut ctx;
        match held {
            Pick::Plate(i) => ctx.range.edit_plate(i, &mut ctx.player),
            Pick::Dummy(k) => ctx.range.move_dummy(k, &mut ctx.player),
            Pick::Tank(t) => ctx.range.edit_tank(t, &mut ctx.player),
            Pick::Terrain(t) => ctx.range.edit_terrain(t, &mut ctx.player),
        }
    }
    let (Some(world), Some(screen)) = (hover.world, hover.screen) else {
        // (The buttons may be let go out there.)
        if !buttons.pressed(MouseButton::Middle) {
            drag.pan = None;
        }
        if !left && ctx.editor.hold.is_some() {
            ctx.editor.let_go();
        }
        return;
    };
    let over = ctx.ui.over;
    let cell = ctx.range.cell_mm() as f32;

    // Zoom: integer pixels per cell, about the cursor.
    if !over {
        scroll.wheel += turns;
        let steps = scroll.wheel.trunc();
        scroll.wheel -= steps;
        if steps != 0.0 {
            let ppc = zoomed(ctx.cam.ppc, steps as i32);
            ctx.cam.zoom_to(ppc, world, cell);
        }
        if pinched != 1.0 {
            if scroll.pinch <= 0.0 || whole_scale(scroll.pinch) != ctx.cam.ppc {
                scroll.pinch = ctx.cam.ppc;
            }
            scroll.pinch = (scroll.pinch * pinched).clamp(0.1, 40.0);
            ctx.cam.zoom_to(scroll.pinch, world, cell);
        }
        // Pan with two fingers...
        ctx.cam.pan(pan, cell);
    }
    // ...or with the middle button.
    if buttons.just_pressed(MouseButton::Middle) && !over {
        drag.pan = Some(screen);
    }
    if let Some(last) = drag.pan {
        let px = (screen - last) * ctx.cam.scale_factor;
        ctx.cam.pan(px, cell);
        drag.pan = buttons.pressed(MouseButton::Middle).then_some(screen);
    }

    if ctx.editor.is_open() {
        let press = Press {
            down: buttons.just_pressed(MouseButton::Left) && !over,
            held: left,
            shift: keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]),
        };
        let px = cell / ctx.cam.ppc * ctx.cam.scale_factor;
        crate::editor::mouse(&mut ctx, &hover, press, px);
        return;
    }

    // In a level: aim, by a click or by dragging. There is nothing to select.
    if ctx.attacker.screen == Screen::Level {
        drag.aiming = left && (drag.aiming || buttons.just_pressed(MouseButton::Left) && !over);
        if drag.aiming || buttons.just_pressed(MouseButton::Right) && !over {
            ctx.aim_at(world);
        }
        return;
    }

    // Left: select and drag plates, dummies and tanks.
    if buttons.just_pressed(MouseButton::Left) && !over {
        let plate = hover.plate.map(Pick::Plate);
        // (A replay of an earlier shot can show dummies that are gone.)
        let n = ctx.range.setup.dummies.len();
        let dummy = hover.dummy.filter(|d| d.0 < n).map(|d| Pick::Dummy(d.0));
        let tank = hover.tank.map(|t| Pick::Tank(t.0));
        let ground = hover.terrain.map(Pick::Terrain);
        ctx.range.selected = dummy.or(plate).or(tank).or(ground);
        drag.held = ctx.range.selected.map(|p| {
            let at = match p {
                Pick::Plate(i) => v2(ctx.range.setup.plates[i].center),
                Pick::Dummy(k) => v2(ctx.grip(k)),
                Pick::Tank(t) => v2(ctx.range.middle(t)),
                Pick::Terrain(t) => {
                    let piece = ctx.range.setup.terrain.get(t);
                    let (lo, hi) = piece.and_then(|p| p.bounds()).unwrap_or_default();
                    v2((lo + hi) * 0.5)
                }
            };
            (p, world - at)
        });
        drag.moved = false;
        drag.from = world;
    }
    if buttons.pressed(MouseButton::Left)
        && let Some((Pick::Dummy(k), off)) = drag.held
        && k < ctx.range.setup.dummies.len()
    {
        let at = from_v2(world - off);
        drag.moved |= (world - drag.from).length() > 3.0;
        if drag.moved {
            ctx.range.setup.dummies[k].at = ctx.range.footing(at, 60.0);
        }
    }
    if buttons.pressed(MouseButton::Left)
        && let Some((Pick::Plate(i), off)) = drag.held
        && i < ctx.range.setup.plates.len()
    {
        let c = world - off;
        let max = Vec2::new(ctx.range.params.window_w_mm, ctx.range.params.window_h_mm) - 20.0;
        let c = from_v2(c.clamp(Vec2::splat(20.0), max));
        // (A click selects; it does not nudge.)
        drag.moved |= (c - ctx.range.setup.plates[i].center).len() > 3.0;
        if drag.moved {
            ctx.range.setup.plates[i].center = c;
        }
    }
    if buttons.pressed(MouseButton::Left)
        && let Some((Pick::Tank(t), off)) = drag.held
        && t < ctx.range.setup.tanks.len()
    {
        drag.moved |= (world - drag.from).length() > 10.0;
        if drag.moved
            && let Some(section) = ctx.range.section(t)
        {
            let to = ctx.range.parking(section, from_v2(world - off), 60.0);
            if to != ctx.range.setup.tanks[t].at {
                ctx.range.shift_tank(t, to);
            }
        }
    }
    if buttons.pressed(MouseButton::Left)
        && let Some((Pick::Terrain(t), off)) = drag.held
        && t < ctx.range.setup.terrain.len()
    {
        drag.moved |= (world - drag.from).length() > 10.0;
        let piece = &ctx.range.setup.terrain[t];
        if drag.moved
            && let Some((lo, hi)) = piece.bounds()
        {
            // (Its foot stays on the floor if it stood there.)
            let mut to = from_v2(world - off) - (lo + hi) * 0.5;
            if lo.y.abs() < 1e-6 {
                to.y = 0.0;
            }
            if to.len() > 1e-6 {
                ctx.range.setup.terrain[t] = piece.shifted(to);
            }
        }
    }
    // Right: aim through the cursor.
    if buttons.just_pressed(MouseButton::Right) && !over {
        ctx.aim_at(world);
    }
}

/// Typing in the search box or a name. Returns true if the keys are taken.
fn typing(ctx: &mut Ctx, input: &mut MessageReader<KeyboardInput>) -> bool {
    let Some(field) = ctx.ui.typing else {
        input.clear();
        return false;
    };
    if field == Field::TankName {
        for e in input.read().filter(|e| e.state == ButtonState::Pressed) {
            match &e.logical_key {
                Key::Character(c) => ctx.rename(|n| {
                    if n.chars().count() < 20 {
                        n.push_str(c);
                    }
                }),
                Key::Space => ctx.rename(|n| n.push(' ')),
                Key::Backspace => ctx.rename(|n| {
                    n.pop();
                }),
                Key::Enter | Key::Tab | Key::Escape => {
                    ctx.ui.typing = None;
                    ctx.editor.let_go();
                }
                _ => {}
            }
        }
        return true;
    }
    for e in input.read().filter(|e| e.state == ButtonState::Pressed) {
        match &e.logical_key {
            Key::Character(c) if ctx.ui.search.len() < 16 => ctx.ui.search.push_str(c),
            Key::Space => ctx.ui.search.push(' '),
            Key::Backspace => {
                ctx.ui.search.pop();
            }
            Key::Escape => {
                ctx.ui.search.clear();
                ctx.ui.typing = None;
            }
            Key::Enter | Key::Tab => ctx.ui.typing = None,
            _ => {}
        }
    }
    true
}

fn command(keys: &ButtonInput<KeyCode>) -> bool {
    use KeyCode as K;
    keys.any_pressed([K::SuperLeft, K::SuperRight, K::ControlLeft, K::ControlRight])
}

/// Keys in the editor. (Those for the picture are the same as on the range.)
fn editor_keys(ctx: &mut Ctx, keys: &ButtonInput<KeyCode>, shift: bool) {
    use KeyCode as K;
    if command(keys) {
        for (key, act) in [
            (K::KeyZ, if shift { Act::Redo } else { Act::Undo }),
            (K::KeyY, Act::Redo),
            (K::KeyS, Act::SaveTank),
            (K::KeyD, Act::Duplicate),
        ] {
            if keys.just_pressed(key) {
                ctx.run(act);
            }
        }
        return;
    }
    let fine = if shift { 0.2 } else { 1.0 };
    let table = [
        (K::Digit1, Act::View(View::Normal)),
        (K::Digit2, Act::View(View::Stress)),
        (K::Digit3, Act::View(View::Temperature)),
        (K::Digit4, Act::View(View::Armor)),
        (K::Digit5, Act::View(View::Damage)),
        (K::KeyV, Act::Tool(Tool::Select)),
        (K::KeyB, Act::Tool(Tool::Brush)),
        (K::KeyP, Act::Tool(Tool::Plate)),
        (K::KeyO, Act::Tool(Tool::Polygon)),
        (K::KeyC, Act::Tool(Tool::Arc)),
        (K::KeyM, Act::Mirror),
        (K::KeyD, Act::Duplicate),
        (K::KeyA, Act::Array),
        (K::KeyQ, Act::Change(Dim::Angle, -5.0 * fine)),
        (K::KeyE, Act::Change(Dim::Angle, 5.0 * fine)),
        (K::KeyW, Act::Change(Dim::Thickness, 5.0 * fine)),
        (K::KeyS, Act::Change(Dim::Thickness, -5.0 * fine)),
        (K::KeyG, Act::SnapGrid),
        (K::KeyU, if shift { Act::Redo } else { Act::Undo }),
        (K::Delete, Act::Delete),
        (K::Backspace, Act::Delete),
        (K::Home, Act::Home),
        (K::KeyH, Act::HideUi),
    ];
    for (key, act) in table {
        if keys.just_pressed(key) {
            ctx.run(act);
        }
    }
    if keys.just_pressed(K::Enter) && ctx.editor.tool == Tool::Polygon {
        close_polygon(ctx);
    }
    if keys.just_pressed(K::Escape) {
        if ctx.ui.popup.is_some() {
            ctx.run(Act::Close);
        } else {
            ctx.editor.drop_tool();
        }
    }
    for f in [Flag::Labels, Flag::Perf] {
        if keys.just_pressed(f.about().2) {
            ctx.run(Act::Flag(f));
        }
    }
}

/// What each key does (Shift: the other way, or in finer steps). V, N, Esc and the on/off keys
/// are read on their own (see `keyboard`).
fn table(shift: bool) -> [(KeyCode, Act); 34] {
    let way = if shift { -1 } else { 1 };
    let fine = if shift { 0.2 } else { 1.0 };
    let aim = if shift { 50.0 } else { 5.0 };
    let far = if shift { 250.0 } else { 50.0 };
    use KeyCode as K;
    [
        (K::Digit1, Act::View(View::Normal)),
        (K::Digit2, Act::View(View::Stress)),
        (K::Digit3, Act::View(View::Temperature)),
        (K::Digit4, Act::View(View::Armor)),
        (K::Digit5, Act::View(View::Damage)),
        (K::KeyP, Act::Palette(shift)),
        (K::Space, Act::Pause),
        (K::Period, Act::Step),
        (K::KeyZ, Act::Speed(Speed::X1)),
        (K::KeyX, Act::Speed(Speed::Quarter)),
        (K::KeyC, Act::Speed(Speed::Twentieth)),
        (K::KeyT, Act::Replay),
        (K::BracketLeft, Act::Scrub(-1.0 / 40.0)),
        (K::BracketRight, Act::Scrub(1.0 / 40.0)),
        (K::KeyF, Act::Fire),
        (K::Tab, Act::NextShell(way)),
        (K::ArrowUp, Act::Aim(aim)),
        (K::ArrowDown, Act::Aim(-aim)),
        (K::ArrowRight, Act::Range(far)),
        (K::ArrowLeft, Act::Range(-far)),
        (K::KeyQ, Act::Change(Dim::Angle, -5.0 * fine)),
        (K::KeyE, Act::Change(Dim::Angle, 5.0 * fine)),
        (K::KeyW, Act::Change(Dim::Thickness, 5.0 * fine)),
        (K::KeyS, Act::Change(Dim::Thickness, -5.0 * fine)),
        (K::KeyD, Act::Change(Dim::Length, 50.0 * fine)),
        (K::KeyA, Act::Change(Dim::Length, -50.0 * fine)),
        (K::KeyM, Act::NextMaterial(way)),
        (K::Delete, Act::Delete),
        (K::Backspace, Act::Delete),
        (K::KeyR, Act::RepairAll),
        (K::KeyG, Act::Persist),
        (K::KeyB, Act::Pixels),
        (K::Home, Act::Home),
        (K::KeyH, Act::HideUi),
    ]
}

/// Every key the game listens to outside the editor.
#[cfg(test)]
pub fn bindings() -> Vec<KeyCode> {
    let mut all: Vec<KeyCode> = table(false).iter().map(|k| k.0).collect();
    use KeyCode as K;
    all.extend([
        K::KeyV,
        K::KeyN,
        K::Escape,
        K::Enter,
        K::Slash,
        K::F1,
        K::F12,
    ]);
    all.extend([K::Equal, K::Minus, K::NumpadAdd, K::NumpadSubtract]);
    all.extend(Flag::ALL.map(|f| f.about().2));
    all
}

/// How long "Start again? R again or Enter" waits for the second key, s.
pub const RESTART_ASK_S: f32 = 3.0;
/// How fast W/A/S/D pan the camera in a level, physical pixels per second.
const PAN_PX_S: f32 = 900.0;

/// Keys that mean something else in a level: W/A/S/D pan the camera (`keyboard`), R starts the
/// level again, B opens the shop. (In the test range they are plate keys, repair all and display
/// pixels.)
fn level_key(key: KeyCode) -> bool {
    use KeyCode as K;
    matches!(
        key,
        K::KeyW | K::KeyA | K::KeyS | K::KeyD | K::KeyR | K::KeyB
    )
}

#[allow(clippy::too_many_arguments)]
pub fn keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut text: MessageReader<KeyboardInput>,
    buttons: Res<ButtonInput<MouseButton>>,
    hover: Res<Hover>,
    time: Option<Res<Time<Real>>>,
    cine: Option<Res<crate::cinematic::Cine>>,
    mut commands: Commands,
    mut ctx: Ctx,
) {
    let dt = time.map_or(0.0, |t| t.delta_secs());
    ctx.hold_pause();
    ctx.ui.restart_ask = (ctx.ui.restart_ask - dt).max(0.0);
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    // (Cmd+S and the like also work while a name is typed.)
    if ctx.editor.is_open() && command(&keys) {
        text.clear();
        return editor_keys(&mut ctx, &keys, shift);
    }
    if typing(&mut ctx, &mut text) {
        return;
    }
    if keys.just_pressed(KeyCode::F12) {
        screenshot(&mut commands, &mut ctx);
    }
    if ctx.editor.is_open() {
        return editor_keys(&mut ctx, &keys, shift);
    }
    let table = table(shift);
    use KeyCode as K;
    let left = MouseButton::Left;
    let dragging = buttons.pressed(left) || buttons.just_released(left);
    // (With the settings open, the number keys turn its pages.)
    let paging = ctx.ui.popup == Some(Popup::Settings);
    let level = ctx.attacker.screen == Screen::Level;
    let ended = level
        && ctx
            .attacker
            .play
            .as_ref()
            .is_some_and(|p| p.ending.is_some());
    let ended = ended && ctx.player.replay.is_none();
    // (On the home screen the Right arrow skips to the next clip of the reel.)
    let home = ctx.attacker.screen == Screen::Home;
    for (key, act) in table {
        if !keys.just_pressed(key) || (level && level_key(key)) || (home && key == K::ArrowRight) {
            continue;
        }
        if paging && let Act::View(v) = act {
            let n = View::ALL.iter().position(|&w| w == v).unwrap_or(0);
            if let Some(&page) = Page::ALL.get(n) {
                ctx.run(Act::Page(page));
            }
            continue;
        }
        // (What the mouse holds cannot be removed: it would go on with the next one.)
        if !(dragging && act == Act::Delete) {
            ctx.run(act);
        }
    }
    let held = cine.is_some_and(|c| c.holds());
    if level {
        level_keys(&mut ctx, &keys, ended);
        // W/A/S/D move the view, as long as they are held. (`CamState::pan` drags the picture:
        // right and down on the screen.)
        let way = [
            (K::KeyD, -Vec2::X),
            (K::KeyA, Vec2::X),
            (K::KeyS, -Vec2::Y),
            (K::KeyW, Vec2::Y),
        ];
        let pan: Vec2 = way
            .iter()
            .filter(|(k, _)| keys.pressed(*k))
            .map(|(_, v)| *v)
            .sum();
        if pan != Vec2::ZERO && !held && ctx.ui.popup.is_none() && !ended {
            let cell = ctx.range.cell_mm() as f32;
            ctx.cam.pan(pan * PAN_PX_S * dt, cell);
        }
    }
    if keys.just_pressed(K::Escape) {
        let open = ctx.ui.popup.is_some();
        let screen = ctx.attacker.screen;
        let act = match () {
            _ if open => Some(Act::Close),
            _ if ended => Some(Act::Go(Screen::Levels)),
            _ if ctx.player.replay.is_some() => Some(Act::StopReplay),
            _ if screen == Screen::Levels => Some(Act::Go(Screen::Home)),
            _ if screen == Screen::Home => None,
            _ => Some(Act::Open(Popup::Menu)),
        };
        if let Some(a) = act {
            ctx.run(a);
        }
    }
    if keys.any_just_pressed([K::Slash, K::F1]) {
        ctx.run(Act::Open(Popup::Help));
    }
    if !held {
        let zoom = [
            (K::Equal, 1),
            (K::NumpadAdd, 1),
            (K::Minus, -1),
            (K::NumpadSubtract, -1),
        ];
        for (k, steps) in zoom {
            if keys.just_pressed(k) {
                ctx.run(Act::Zoom(steps));
            }
        }
    }
    if keys.just_pressed(K::ArrowRight) && home {
        ctx.run(Act::NextClip);
    } else if keys.just_pressed(K::KeyN)
        && !home
        && let Some(at) = hover.world
    {
        ctx.run(Act::NewPlate(at));
    }
    if keys.just_pressed(K::KeyV) {
        let n = Resolution::PRESETS.len();
        // (In the menus, the player's own size: the reel behind them is always Standard.)
        let now = match ctx.attacker.in_menus() {
            true => ctx.attacker.cells.cell_mm,
            false => ctx.range.setup.resolution.cell_mm,
        };
        let i = Resolution::PRESETS.iter().position(|p| p.1 == now);
        let next = (i.unwrap_or(1) + if shift { n - 1 } else { 1 }) % n;
        ctx.run(Act::Resolution(next));
    }
    for f in Flag::ALL {
        if keys.just_pressed(f.about().2) {
            ctx.run(Act::Flag(f));
        }
    }
}

/// R, Enter and B in a level. On its end screen: Enter for the next level (Retry after a fail),
/// R to retry. While it is played: R asks "Start again? R again or Enter" without stopping
/// anything, and B opens the shop.
fn level_keys(ctx: &mut Ctx, keys: &ButtonInput<KeyCode>, ended: bool) {
    use KeyCode as K;
    if ended {
        let won = ctx
            .attacker
            .play
            .as_ref()
            .and_then(|p| p.ending)
            .is_some_and(|e| e.won);
        let next = ctx.attacker.next_level(&ctx.range.data).filter(|_| won);
        if keys.just_pressed(K::Enter) {
            ctx.run(next.map_or(Act::Retry, Act::Play));
        } else if keys.just_pressed(K::KeyR) {
            ctx.run(Act::Retry);
        }
        return;
    }
    if keys.just_pressed(K::KeyB) {
        ctx.run(Act::Open(Popup::Shells));
    }
    let again = keys.just_pressed(K::KeyR) || keys.just_pressed(K::Enter);
    if again && ctx.ui.restart_ask > 0.0 {
        ctx.ui.restart_ask = 0.0;
        ctx.run(Act::Retry);
    } else if keys.just_pressed(K::KeyR) && ctx.ui.popup.is_none() {
        ctx.ui.restart_ask = RESTART_ASK_S;
    }
}

/// F12: the window as it is, saved as a picture (visual only).
fn screenshot(commands: &mut Commands, ctx: &mut Ctx) {
    use bevy::render::view::screenshot::{Screenshot, save_to_disk};
    // (A browser has no clock this way; its downloads number themselves.)
    #[cfg(not(target_arch = "wasm32"))]
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    #[cfg(target_arch = "wasm32")]
    let stamp = 0;
    let name = format!("overmatch-{stamp}.png");
    // (Where the Mac keeps screenshots; a browser downloads it.)
    let path = match std::env::var("HOME") {
        Ok(home) if cfg!(not(target_arch = "wasm32")) => format!("{home}/Desktop/{name}"),
        _ => name,
    };
    commands
        .spawn(Screenshot::primary_window())
        .observe(save_to_disk(path.clone()));
    ctx.feel.say(format!("screenshot saved: {path}"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::attacker::Screen;
    use crate::ui::act::Ctx;
    use bevy::ecs::system::RunSystemOnce;

    fn world() -> World {
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Messages<KeyboardInput>>();
        w.init_resource::<Time<Real>>();
        w
    }

    /// Press `key` (and nothing else) for one frame `dt` long; `held` stay down.
    fn press(w: &mut World, key: Option<KeyCode>, held: &[KeyCode], dt: f32) {
        w.resource_mut::<Time<Real>>()
            .update_with_duration(std::time::Duration::from_secs_f32(dt));
        let mut keys = w.resource_mut::<ButtonInput<KeyCode>>();
        keys.reset_all();
        keys.release_all();
        for &k in held {
            keys.press(k);
            keys.clear_just_pressed(k);
        }
        if let Some(k) = key {
            keys.press(k);
        }
        w.run_system_once(keyboard).unwrap();
    }

    fn act(w: &mut World, a: Act) {
        w.run_system_once(move |mut ctx: Ctx| ctx.run(a.clone()))
            .unwrap();
    }

    fn popup(w: &World) -> Option<Popup> {
        w.resource::<crate::ui::UiState>().popup
    }

    /// Esc opens the pause menu and pauses playback; Esc again closes it and playback goes on as
    /// it was. Its Restart and Quit ask first.
    #[test]
    fn esc_pauses_and_the_menu_asks_first() {
        let mut w = world();
        press(&mut w, Some(KeyCode::Escape), &[], 0.0);
        assert_eq!(popup(&w), Some(Popup::Menu));
        assert!(w.resource::<Clock>().paused);
        press(&mut w, Some(KeyCode::Escape), &[], 0.0);
        assert_eq!(popup(&w), None);
        assert!(!w.resource::<Clock>().paused);
        // Paused by hand before: still paused after.
        act(&mut w, Act::Pause);
        press(&mut w, Some(KeyCode::Escape), &[], 0.0);
        press(&mut w, Some(KeyCode::Escape), &[], 0.0);
        assert!(w.resource::<Clock>().paused);
        act(&mut w, Act::Pause);
        // In a level: Restart asks, and only then starts again.
        let n = w
            .resource::<crate::attacker::Attacker>()
            .levels
            .levels
            .iter()
            .position(|l| l.closed.is_none())
            .unwrap();
        act(&mut w, Act::Play(n));
        act(&mut w, Act::Open(Popup::Menu));
        act(&mut w, Act::Ask(Some(crate::ui::Ask::Restart)));
        assert_eq!(
            w.resource::<crate::ui::UiState>().asking,
            Some(crate::ui::Ask::Restart)
        );
        assert_eq!(popup(&w), Some(Popup::Menu));
        act(&mut w, Act::Ask(None));
        assert_eq!(w.resource::<crate::ui::UiState>().asking, None);
        act(&mut w, Act::Close);
        assert!(!w.resource::<Clock>().paused);
    }

    /// In a level: R asks, R again (or Enter) starts it over, and the question goes by itself;
    /// B opens the shop; W/A/S/D pan the camera. In the test range they keep their old meanings.
    #[test]
    fn level_keys_do_what_the_table_says() {
        let mut w = world();
        // The test range: W is thickness, B the display pixels.
        let thick = |w: &World| w.resource::<Range>().setup.plates[0].thickness_mm;
        let was = thick(&w);
        press(&mut w, Some(KeyCode::KeyW), &[], 0.0);
        assert!(thick(&w) > was);
        let pixels = w.resource::<Settings>().pixel_size;
        press(&mut w, Some(KeyCode::KeyB), &[], 0.0);
        assert_ne!(w.resource::<Settings>().pixel_size, pixels);
        let n = w
            .resource::<crate::attacker::Attacker>()
            .levels
            .levels
            .iter()
            .position(|l| l.closed.is_none())
            .unwrap();
        act(&mut w, Act::Play(n));
        // (A round of the level's own gun.)
        let shell = {
            let gun = &w.resource::<crate::attacker::Attacker>().levels.levels[n].gun;
            let data = &w.resource::<Range>().data;
            data.guns.iter().find(|g| &g.id == gun).unwrap().rounds[0].clone()
        };
        let budget = |w: &World| {
            w.resource::<crate::attacker::Attacker>()
                .play
                .as_ref()
                .unwrap()
                .attempt
                .spent
        };
        act(&mut w, Act::Buy(shell));
        assert!(budget(&w) > 0);
        // R once asks; the question goes after a while; R twice starts over (nothing bought).
        press(&mut w, Some(KeyCode::KeyR), &[], 0.0);
        assert!(budget(&w) > 0);
        assert!(w.resource::<crate::ui::UiState>().restart_ask > 0.0);
        press(&mut w, None, &[], RESTART_ASK_S + 0.1);
        press(&mut w, Some(KeyCode::KeyR), &[], 0.0);
        assert!(budget(&w) > 0, "asked again, not started over");
        press(&mut w, Some(KeyCode::Enter), &[], 0.1);
        assert_eq!(budget(&w), 0);
        assert_eq!(
            w.resource::<crate::attacker::Attacker>().screen,
            Screen::Level
        );
        // B: the shop.
        press(&mut w, Some(KeyCode::KeyB), &[], 0.0);
        assert_eq!(popup(&w), Some(Popup::Shells));
        act(&mut w, Act::Close);
        // W/A/S/D: the camera, not the plates.
        let at = w.resource::<crate::render::CamState>().at;
        press(&mut w, None, &[KeyCode::KeyD, KeyCode::KeyW], 0.1);
        let now = w.resource::<crate::render::CamState>().at;
        assert!(now.x > at.x && now.y > at.y, "{at} {now}");
        // + and - zoom.
        let ppc = w.resource::<crate::render::CamState>().ppc;
        press(&mut w, Some(KeyCode::Equal), &[], 0.0);
        assert!(w.resource::<crate::render::CamState>().ppc > ppc);
        // F1 (or ?): every key.
        press(&mut w, Some(KeyCode::F1), &[], 0.0);
        assert_eq!(popup(&w), Some(Popup::Help));
    }

    /// On the end screen: Enter for the next level after a win (Retry after a fail), R retries,
    /// Esc goes to level select.
    #[test]
    fn end_screen_keys() {
        use crate::attacker::Ending;
        let mut w = world();
        let levels = &w.resource::<crate::attacker::Attacker>().levels.levels;
        let open: Vec<usize> = (0..levels.len())
            .filter(|&i| levels[i].closed.is_none())
            .collect();
        // (Every level won before, so that every gun is open and a win has a next level.)
        let ids: Vec<String> = open.iter().map(|&i| levels[i].id.clone()).collect();
        let mut a = w.resource_mut::<crate::attacker::Attacker>();
        for level in ids {
            a.best.push(crate::attacker::Best {
                level,
                stars: 1,
                earned: Default::default(),
                tags: None,
                cell_mm: 4.0,
                spent: 0,
                shots: 1,
            });
        }
        let end = |w: &mut World, won: bool| {
            let mut a = w.resource_mut::<crate::attacker::Attacker>();
            let p = a.play.as_mut().unwrap();
            p.ending = Some(Ending {
                won,
                stars: Default::default(),
            });
        };
        let now = |w: &World| {
            let a = w.resource::<crate::attacker::Attacker>();
            (
                a.screen,
                a.play.as_ref().map(|p| (p.level, p.ending.is_some())),
            )
        };
        act(&mut w, Act::Play(open[0]));
        end(&mut w, true);
        press(&mut w, Some(KeyCode::Enter), &[], 0.0);
        assert_eq!(now(&w), (Screen::Level, Some((open[1], false))));
        end(&mut w, false);
        press(&mut w, Some(KeyCode::Enter), &[], 0.0);
        assert_eq!(now(&w), (Screen::Level, Some((open[1], false))));
        end(&mut w, true);
        press(&mut w, Some(KeyCode::KeyR), &[], 0.0);
        assert_eq!(now(&w), (Screen::Level, Some((open[1], false))));
        end(&mut w, true);
        press(&mut w, Some(KeyCode::Escape), &[], 0.0);
        assert_eq!(now(&w).0, Screen::Levels);
    }

    /// Two fingers pan, also while the picture glides on after them; a wheel zooms, whether it
    /// clicks or scrolls smoothly.
    #[test]
    fn fingers_pan_and_wheels_zoom() {
        let mut s = Scroll::default();
        let mut read = |unit, phase| {
            s.read(&MouseWheel {
                unit,
                x: 3.0,
                y: 40.0,
                window: Entity::PLACEHOLDER,
                phase,
            })
        };
        use MouseScrollUnit::*;
        use TouchPhase::*;
        let (pan, zoom) = ((Vec2::new(3.0, 40.0), 0.0), (Vec2::ZERO, 1.0));
        assert_eq!(read(Line, Moved), (Vec2::ZERO, 40.0));
        assert_eq!(read(Pixel, Moved), zoom);
        for phase in [Started, Moved, Moved, Ended, Started, Moved, Ended] {
            assert_eq!(read(Pixel, phase), pan);
        }
        assert_eq!(read(Pixel, Moved), zoom);
    }
}
