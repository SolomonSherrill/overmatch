//! Keyboard and mouse. Bindings are placeholders (see the help panel, H).

use crate::overlay::Hover;
use crate::render::CamState;
use crate::state::*;
use crate::stepping::start_replay;
use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::prelude::*;
use overmatch_core::Resolution;

/// Sim wall time per 120 fps frame while an impact plays at 1x: the average and the
/// slowest tenth of the frames, for the most expensive setup of the benchmark suite
/// (`cargo run --release -p overmatch_core --example profile 2 4 8`, on an M4).
const EST_FRAME_MS: [(f32, f32); 3] = [(5.1, 12.0), (0.7, 1.7), (0.13, 0.3)];

pub fn resolution_note(res: Resolution) -> String {
    let i = Resolution::PRESETS
        .iter()
        .position(|p| p.1 == res.cell_mm)
        .unwrap_or(1);
    let (name, cell) = Resolution::PRESETS[i];
    let (est, peak) = EST_FRAME_MS[i];
    let warn = if peak as f64 > SIM_BUDGET_S * 1e3 {
        "  (the heaviest moments miss the 120 fps budget and play slower than 1x; results unchanged)"
    } else {
        ""
    };
    format!("{name} {cell} mm cells, about {est:.1} ms of sim per frame during impacts{warn}")
}

pub fn hover(
    windows: Query<&Window>,
    cam_q: Single<(&Camera, &GlobalTransform)>,
    range: Res<Range>,
    mut hover: ResMut<Hover>,
) {
    let Ok(win) = windows.single() else { return };
    let (camera, gt) = *cam_q;
    hover.screen = win.cursor_position();
    hover.world = hover
        .screen
        .and_then(|c| camera.viewport_to_world_2d(gt, c).ok());
    hover.plate = hover.world.and_then(|w| range.plate_at(from_v2(w)));
}

#[derive(Default)]
pub struct DragState {
    plate: Option<(usize, Vec2)>,
    pan: Option<(Vec2, Vec2)>,
    moved: bool,
}

fn scrub_bar(win: &Window) -> Rect {
    let (w, h) = (win.width(), win.height());
    Rect::new(w * 0.2, h - 30.0, w * 0.8, h - 14.0)
}

pub fn scrub_bar_rect(win: &Window) -> Rect {
    scrub_bar(win)
}

#[allow(clippy::too_many_arguments)]
pub fn mouse(
    windows: Query<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut wheel: MessageReader<MouseWheel>,
    hover: Res<Hover>,
    mut range: ResMut<Range>,
    mut replay: ResMut<Replay>,
    mut cam: ResMut<CamState>,
    mut feel: ResMut<Feel>,
    mut drag: Local<DragState>,
    mut wheel_acc: Local<f32>,
) {
    let Ok(win) = windows.single() else { return };
    let (Some(world), Some(screen)) = (hover.world, hover.screen) else {
        wheel.clear();
        return;
    };
    let cell = range.cell_mm() as f32;
    let default_center = Vec2::new(
        (range.params.window_w_mm - 340.0) * 0.5,
        range.params.window_h_mm * 0.5 - 30.0,
    );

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
        let old = cam.ppc.max(1);
        let new = (old as i32 + step).clamp(1, 40) as u32;
        if new != old {
            let center = cam.center.unwrap_or(default_center);
            cam.center = Some(world - (world - center) * (old as f32 / new as f32));
            cam.user_ppc = if new == cam.fit_ppc && step < 0 {
                None
            } else {
                Some(new)
            };
            if cam.user_ppc.is_none() {
                cam.center = None;
            }
        }
    }

    // Pan with the middle button.
    if buttons.just_pressed(MouseButton::Middle) {
        drag.pan = Some((screen, cam.center.unwrap_or(default_center)));
    }
    if let Some((s0, c0)) = drag.pan {
        if buttons.pressed(MouseButton::Middle) {
            let mm_per_logical = cell / cam.ppc as f32 * cam.scale_factor;
            let d = (screen - s0) * mm_per_logical;
            cam.center = Some(c0 + Vec2::new(-d.x, d.y));
            if cam.user_ppc.is_none() {
                cam.user_ppc = Some(cam.ppc);
            }
        } else {
            drag.pan = None;
        }
    }

    // Left: scrub bar, else select / drag plates.
    if buttons.just_pressed(MouseButton::Left) {
        let bar = scrub_bar(win);
        if replay.active() && bar.contains(screen) {
            drag.plate = None;
        } else {
            range.selected = hover.plate;
            drag.plate = hover
                .plate
                .map(|i| (i, world - v2(range.setup.plates[i].center)));
            drag.moved = false;
        }
    }
    if buttons.pressed(MouseButton::Left) {
        let bar = scrub_bar(win);
        if replay.active() && bar.contains(screen) && drag.plate.is_none() {
            let f = ((screen.x - bar.min.x) / bar.width()).clamp(0.0, 1.0) as f64;
            replay.seek = Some(replay.t_start + f * (replay.t_end - replay.t_start));
        } else if let Some((i, off)) = drag.plate
            && i < range.setup.plates.len()
        {
            let c = world - off;
            let w = range.params.window_w_mm;
            let h = range.params.window_h_mm;
            range.setup.plates[i].center = from_v2(Vec2::new(
                c.x.clamp(20.0, w - 20.0),
                c.y.clamp(20.0, h - 20.0),
            ));
            drag.moved = true;
        }
    }
    if buttons.just_released(MouseButton::Left)
        && let Some((i, _)) = drag.plate.take()
        && drag.moved
    {
        // Only the dragged plate is re-rasterized; the others keep their damage.
        replay.sim = None;
        range.edit_plate(i);
    }

    // Right: aim through the cursor.
    if buttons.just_pressed(MouseButton::Right) {
        range.gun.aim_x_mm = world.x.max(0.0) as f64;
        range.gun.aim_mm = world.y as f64;
        range.solve_aim();
        if range.entry().is_none() {
            feel.say("cannot reach that point from this gun position");
        }
    }
    let _ = keys;
}

#[allow(clippy::too_many_arguments)]
pub fn keyboard(
    keys: Res<ButtonInput<KeyCode>>,
    hover: Res<Hover>,
    mut range: ResMut<Range>,
    mut settings: ResMut<Settings>,
    mut clock: ResMut<Clock>,
    mut replay: ResMut<Replay>,
    mut feel: ResMut<Feel>,
    mut cam: ResMut<CamState>,
    mut pal: ResMut<crate::palette::Palettes>,
) {
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let jp = |k: KeyCode| keys.just_pressed(k);

    for (k, v) in [
        (KeyCode::Digit1, View::Normal),
        (KeyCode::Digit2, View::Stress),
        (KeyCode::Digit3, View::Temperature),
        (KeyCode::Digit4, View::Armor),
    ] {
        if jp(k) {
            settings.view = v;
        }
    }
    // Palette (visual only).
    if jp(KeyCode::KeyP) {
        pal.cycle(shift);
        feel.say(format!("palette: {}", pal.cur().name));
    }
    // Time.
    if jp(KeyCode::Space) {
        clock.paused = !clock.paused;
    }
    if jp(KeyCode::Period) {
        clock.paused = true;
        clock.step_once = true;
    }
    if jp(KeyCode::KeyZ) {
        clock.speed = Speed::X1;
    }
    if jp(KeyCode::KeyX) {
        clock.speed = Speed::Quarter;
    }
    if jp(KeyCode::KeyC) {
        clock.speed = Speed::Twentieth;
    }
    // Replay.
    if jp(KeyCode::Escape) && replay.active() {
        replay.sim = None;
        replay.keyframes.clear();
    }
    // Manual replay of the last shot, any time once it has been decided (with or
    // without automatic replay); scrub with [ ] or the bar.
    if jp(KeyCode::KeyT) {
        replay.pending = None;
        if range.last_shot.is_none() {
            feel.say("no shot to replay yet");
        } else if replay.live_report.is_none() {
            feel.say("replay is ready once the shot is decided");
        } else {
            start_replay(&range, &mut replay, &mut feel);
        }
    }
    if replay.active() {
        let span = (replay.t_end - replay.t_start) / 40.0;
        let now = replay.sim.as_ref().map(|s| s.time).unwrap_or(0.0);
        if jp(KeyCode::BracketLeft) {
            replay.seek = Some((now - span).max(replay.t_start));
        }
        if jp(KeyCode::BracketRight) {
            replay.seek = Some((now + span).min(replay.t_end));
        }
    }
    // Fire.
    if jp(KeyCode::KeyF) {
        replay.sim = None;
        replay.pending = None;
        replay.live_report = None;
        if let Err(e) = range.fire() {
            feel.say(e);
        }
    }
    // Gun.
    let mut aim = false;
    if jp(KeyCode::Tab) {
        let n = range.data.shells.len();
        range.shell_idx = if shift {
            (range.shell_idx + n - 1) % n
        } else {
            (range.shell_idx + 1) % n
        };
        aim = true;
    }
    if jp(KeyCode::ArrowUp) || jp(KeyCode::ArrowDown) {
        let d = if shift { 50.0 } else { 5.0 };
        range.gun.aim_mm += if jp(KeyCode::ArrowUp) { d } else { -d };
        aim = true;
    }
    if jp(KeyCode::ArrowLeft) || jp(KeyCode::ArrowRight) {
        let d = if shift { 250.0 } else { 50.0 };
        range.gun.range_m =
            (range.gun.range_m + if jp(KeyCode::ArrowRight) { d } else { -d }).clamp(10.0, 4000.0);
        aim = true;
    }
    if jp(KeyCode::PageUp) || jp(KeyCode::PageDown) {
        range.gun.height_m =
            (range.gun.height_m + if jp(KeyCode::PageUp) { 0.1 } else { -0.1 }).clamp(0.3, 4.0);
        aim = true;
    }
    if aim {
        range.solve_aim();
    }
    // Plates. Editing one plate re-rasterizes only that plate (the others keep their
    // damage); R repairs everything.
    let mut edited = false;
    let mut repair = false;
    if let Some(i) = range.selected.filter(|&i| i < range.setup.plates.len()) {
        let fine = if shift { 0.2 } else { 1.0 };
        let p = &mut range.setup.plates[i];
        if jp(KeyCode::KeyQ) {
            p.angle_deg = (p.angle_deg - 5.0 * fine).clamp(-85.0, 85.0);
            edited = true;
        }
        if jp(KeyCode::KeyE) {
            p.angle_deg = (p.angle_deg + 5.0 * fine).clamp(-85.0, 85.0);
            edited = true;
        }
        if jp(KeyCode::KeyW) {
            p.thickness_mm = (p.thickness_mm + 5.0 * fine).clamp(2.0, 400.0);
            edited = true;
        }
        if jp(KeyCode::KeyS) {
            p.thickness_mm = (p.thickness_mm - 5.0 * fine).clamp(2.0, 400.0);
            edited = true;
        }
        if jp(KeyCode::KeyD) {
            p.height_mm = (p.height_mm + 50.0 * fine).clamp(30.0, 880.0);
            edited = true;
        }
        if jp(KeyCode::KeyA) {
            p.height_mm = (p.height_mm - 50.0 * fine).clamp(30.0, 880.0);
            edited = true;
        }
        if jp(KeyCode::KeyM) {
            let ids: Vec<String> = range
                .data
                .armor_materials()
                .map(|(_, m)| m.id.clone())
                .collect();
            let p = &mut range.setup.plates[i];
            let cur = ids.iter().position(|m| *m == p.material).unwrap_or(0);
            let n = ids.len();
            p.material = ids[if shift {
                (cur + n - 1) % n
            } else {
                (cur + 1) % n
            }]
            .clone();
            edited = true;
        }
        if edited {
            replay.sim = None;
            range.edit_plate(i);
        }
        if jp(KeyCode::Delete) || jp(KeyCode::Backspace) {
            replay.sim = None;
            range.remove_plate(i);
            range.selected = None;
        }
    }
    if jp(KeyCode::KeyN)
        && let Some(w) = hover.world
    {
        replay.sim = None;
        range.add_plate(from_v2(w));
    }
    if jp(KeyCode::KeyR) {
        repair = true;
        feel.say("plates repaired");
    }
    if repair {
        replay.sim = None;
        range.rebuild();
    }
    if jp(KeyCode::KeyG) {
        range.persist_damage = !range.persist_damage;
        feel.say(if range.persist_damage {
            "damage persists between shots"
        } else {
            "plates reset before each shot"
        });
    }
    // Resolution (a sim input: re-rasterizes the setup).
    if jp(KeyCode::KeyV) {
        let i = Resolution::PRESETS
            .iter()
            .position(|p| p.1 == range.setup.resolution.cell_mm)
            .unwrap_or(1);
        let n = Resolution::PRESETS.len();
        let next = if shift { (i + n - 1) % n } else { (i + 1) % n };
        range.setup.resolution = Resolution::preset(next);
        replay.sim = None;
        range.last_shot = None;
        range.rebuild();
        range.solve_aim();
        cam.user_ppc = None;
        cam.center = None;
        feel.say(format!(
            "sim resolution: {}",
            resolution_note(range.setup.resolution)
        ));
    }
    // Display.
    if jp(KeyCode::KeyB) {
        settings.pixel_size = match settings.pixel_size {
            PixelSize::Auto => PixelSize::Fixed(1),
            PixelSize::Fixed(4) => PixelSize::Auto,
            PixelSize::Fixed(n) => PixelSize::Fixed(n + 1),
        };
    }
    if jp(KeyCode::Home) {
        cam.user_ppc = None;
        cam.center = None;
    }
    let toggles: [(KeyCode, fn(&mut Settings) -> &mut bool, &str); 9] = [
        (
            KeyCode::KeyK,
            |s| &mut s.snap_chunks,
            "snap moving chunks to the grid",
        ),
        (
            KeyCode::KeyL,
            |s| &mut s.label_all,
            "label all plates (effective armor view)",
        ),
        (KeyCode::KeyO, |s| &mut s.debug_overlay, "debug overlay"),
        (KeyCode::F3, |s| &mut s.perf_overlay, "performance overlay"),
        (KeyCode::KeyH, |s| &mut s.help, "help"),
        (KeyCode::F5, |s| &mut s.hit_stop, "hit-stop"),
        (KeyCode::F6, |s| &mut s.shake, "screen shake"),
        (KeyCode::F7, |s| &mut s.follow, "follow-shell camera"),
        (KeyCode::F8, |s| &mut s.auto_replay, "automatic replay"),
    ];
    for (k, f, name) in toggles {
        if jp(k) {
            let v = f(&mut settings);
            *v = !*v;
            let on = *v;
            if k != KeyCode::KeyH {
                feel.say(format!("{name}: {}", if on { "on" } else { "off" }));
            }
        }
    }
}
