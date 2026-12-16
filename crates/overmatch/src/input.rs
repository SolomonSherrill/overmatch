//! Keyboard, and the mouse on the range itself (on panels it is `ui::mouse`'s).

use crate::overlay::Hover;
use crate::state::*;
use crate::ui::act::{Act, Ctx, Dim, Flag};
use bevy::input::ButtonState;
use bevy::input::keyboard::{Key, KeyboardInput};
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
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
}

/// What the mouse holds on the range.
#[derive(Default)]
pub struct DragState {
    /// What, and where on it.
    held: Option<(Pick, Vec2)>,
    pan: Option<(Vec2, Vec2)>,
    from: Vec2,
    moved: bool,
}

pub fn mouse(
    buttons: Res<ButtonInput<MouseButton>>,
    mut wheel: MessageReader<MouseWheel>,
    hover: Res<Hover>,
    mut ctx: Ctx,
    mut drag: Local<DragState>,
    mut wheel_acc: Local<f32>,
) {
    let (Some(world), Some(screen)) = (hover.world, hover.screen) else {
        wheel.clear();
        return;
    };
    let over = ctx.ui.over;
    if over {
        wheel.clear();
    }
    let cell = ctx.range.cell_mm() as f32;
    let default_center = ctx.cam.home;

    // Zoom: integer pixels per cell, about the cursor.
    for ev in wheel.read() {
        *wheel_acc += match ev.unit {
            MouseScrollUnit::Line => ev.y,
            MouseScrollUnit::Pixel => ev.y / 40.0,
        };
    }
    while wheel_acc.abs() >= 1.0 {
        let step = wheel_acc.signum() as i32;
        *wheel_acc -= step as f32;
        let old = ctx.cam.ppc.max(1);
        let new = (old as i32 + step).clamp(1, 40) as u32;
        if new != old {
            let center = ctx.cam.center.unwrap_or(default_center);
            ctx.cam.center = Some(world - (world - center) * (old as f32 / new as f32));
            ctx.cam.user_ppc = if new == ctx.cam.fit_ppc && step < 0 {
                None
            } else {
                Some(new)
            };
            if ctx.cam.user_ppc.is_none() {
                ctx.cam.center = None;
            }
        }
    }

    // Pan with the middle button.
    if buttons.just_pressed(MouseButton::Middle) {
        drag.pan = Some((screen, ctx.cam.center.unwrap_or(default_center)));
    }
    if let Some((s0, c0)) = drag.pan {
        if buttons.pressed(MouseButton::Middle) {
            let mm_per_logical = cell / ctx.cam.ppc as f32 * ctx.cam.scale_factor;
            let d = (screen - s0) * mm_per_logical;
            ctx.cam.center = Some(c0 + Vec2::new(-d.x, d.y));
            if ctx.cam.user_ppc.is_none() {
                ctx.cam.user_ppc = Some(ctx.cam.ppc);
            }
        } else {
            drag.pan = None;
        }
    }

    // Left: select and drag plates and dummies.
    if buttons.just_pressed(MouseButton::Left) && !over {
        let plate = hover.plate.map(Pick::Plate);
        // (A replay of an earlier shot can show dummies that are gone.)
        let n = ctx.range.setup.dummies.len();
        let dummy = hover.dummy.filter(|d| d.0 < n).map(|d| Pick::Dummy(d.0));
        ctx.range.selected = dummy.or(plate);
        drag.held = ctx.range.selected.map(|p| {
            let at = match p {
                Pick::Plate(i) => v2(ctx.range.setup.plates[i].center),
                Pick::Dummy(k) => v2(ctx.grip(k, from_v2(world))),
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
    if buttons.just_released(MouseButton::Left)
        && let Some((held, _)) = drag.held.take()
        && drag.moved
    {
        // Only what was dragged is set up anew; the others keep their damage.
        let ctx = &mut ctx;
        match held {
            Pick::Plate(i) => ctx.range.edit_plate(i, &mut ctx.player),
            Pick::Dummy(k) => ctx.range.edit_dummy(k, &mut ctx.player),
        }
    }

    // Right: aim through the cursor.
    if buttons.just_pressed(MouseButton::Right) && !over {
        ctx.aim_at(world);
    }
}

/// Typing in the search box. Returns true if the keys are taken.
fn typing(ctx: &mut Ctx, input: &mut MessageReader<KeyboardInput>) -> bool {
    if !ctx.ui.typing {
        input.clear();
        return false;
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
                ctx.ui.typing = false;
            }
            Key::Enter | Key::Tab => ctx.ui.typing = false,
            _ => {}
        }
    }
    true
}

pub fn keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    mut text: MessageReader<KeyboardInput>,
    hover: Res<Hover>,
    mut ctx: Ctx,
) {
    if typing(&mut ctx, &mut text) {
        return;
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let way = if shift { -1 } else { 1 };
    let fine = if shift { 0.2 } else { 1.0 };
    let aim = if shift { 50.0 } else { 5.0 };
    let far = if shift { 250.0 } else { 50.0 };
    use KeyCode as K;
    let table = [
        (K::Digit1, Act::View(View::Normal)),
        (K::Digit2, Act::View(View::Stress)),
        (K::Digit3, Act::View(View::Temperature)),
        (K::Digit4, Act::View(View::Armor)),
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
        (K::PageUp, Act::Height(0.1)),
        (K::PageDown, Act::Height(-0.1)),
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
    ];
    for (key, act) in table {
        if keys.just_pressed(key) {
            ctx.run(act);
        }
    }
    if keys.just_pressed(K::Escape) {
        let open = ctx.ui.popup.is_some();
        ctx.run(if open { Act::Close } else { Act::StopReplay });
    }
    if keys.just_pressed(K::KeyN)
        && let Some(at) = hover.world
    {
        ctx.run(Act::NewPlate(at));
    }
    if keys.just_pressed(K::KeyV) {
        let n = Resolution::PRESETS.len();
        let now = ctx.range.setup.resolution.cell_mm;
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
