//! Text panels: status, help, shot report, hover info, performance, toasts, scrub bar.
//! Layout is a placeholder.

use crate::input::{resolution_note, scrub_bar_rect};
use crate::overlay::Hover;
use crate::render::{Canvas, displayed};
use crate::palette::TextRole;
use crate::state::*;
use bevy::prelude::*;
use bevy::text::FontSize;
use overmatch_core::outcome::InteractionKind;
use overmatch_core::{AIR, Sim};

#[derive(Component)]
pub struct StatusText;
#[derive(Component)]
pub struct HelpText;
#[derive(Component)]
pub struct ReportText;
#[derive(Component)]
pub struct HoverText;
#[derive(Component)]
pub struct PerfText;
#[derive(Component)]
pub struct ToastText;
#[derive(Component)]
pub struct ScrubBar;
#[derive(Component)]
pub struct ScrubFill;

const HELP: &str = "\
VIEW   1 normal  2 stress  3 temperature  4 effective armor (L labels)
TIME   Space pause  . step  Z 1x  X 0.25x  C 0.05x
FIRE   F fire  Tab shell  Up/Down aim  Left/Right range  PgUp/PgDn gun height
       right-click: aim through cursor
PLATE  click select / drag move  Q/E rotate  W/S thickness  A/D length
       M material  N new at cursor  Del delete  R repair  G persist damage
REPLAY T replay last shot  [ ] scrub (or drag the bar)  Esc skip
CAMERA wheel zoom  middle-drag pan  Home reset  F7 follow shell
OTHER  V sim resolution  B display pixel size  K snap chunks  O debug  P palette
       F3 perf  F5 hit-stop  F6 shake  F8 auto replay  H hide help";

fn label(
    commands: &mut Commands,
    marker: impl Component,
    node: Node,
    size: f32,
    color: Color,
    role: Option<TextRole>,
) {
    let mut e = commands.spawn((
        Text::new(""),
        TextFont {
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        node,
        marker,
    ));
    if let Some(r) = role {
        e.insert(r);
    }
}

pub fn setup(mut commands: Commands) {
    let fg = Color::srgb(0.78, 0.84, 0.88);
    label(
        &mut commands,
        StatusText,
        Node {
            position_type: PositionType::Absolute,
            top: px(8),
            left: px(10),
            ..default()
        },
        13.0,
        fg,
        Some(TextRole::Main),
    );
    label(
        &mut commands,
        HelpText,
        Node {
            position_type: PositionType::Absolute,
            top: px(8),
            right: px(10),
            ..default()
        },
        12.0,
        Color::srgb(0.6, 0.66, 0.7),
        Some(TextRole::Dim),
    );
    label(
        &mut commands,
        ReportText,
        Node {
            position_type: PositionType::Absolute,
            bottom: px(40),
            left: px(10),
            ..default()
        },
        13.0,
        fg,
        Some(TextRole::Main),
    );
    label(
        &mut commands,
        PerfText,
        Node {
            position_type: PositionType::Absolute,
            top: px(100),
            left: px(10),
            ..default()
        },
        12.0,
        Color::srgb(0.55, 0.8, 0.6),
        None,
    );
    label(
        &mut commands,
        HoverText,
        Node {
            position_type: PositionType::Absolute,
            ..default()
        },
        12.0,
        Color::srgb(0.95, 0.95, 0.85),
        None,
    );
    label(
        &mut commands,
        ToastText,
        Node {
            position_type: PositionType::Absolute,
            top: px(8),
            left: percent(38),
            ..default()
        },
        14.0,
        Color::srgb(1.0, 0.85, 0.5),
        Some(TextRole::Accent),
    );
    commands
        .spawn((
            Node {
                position_type: PositionType::Absolute,
                bottom: px(14),
                left: percent(20),
                width: percent(60),
                height: px(16),
                ..default()
            },
            BackgroundColor(Color::srgba(0.2, 0.24, 0.28, 0.8)),
            Visibility::Hidden,
            ScrubBar,
        ))
        .with_child((
            Node {
                width: percent(0),
                height: percent(100),
                ..default()
            },
            BackgroundColor(Color::srgb(0.9, 0.6, 0.25)),
            ScrubFill,
        ));
}

fn plate_name(range: &Range, sim: &Sim, owner: u16) -> String {
    match sim.plates.get((owner as usize).wrapping_sub(1)) {
        Some(p) => {
            let m = range
                .data
                .material_id(&p.material)
                .map(|m| range.data.mat(m).name.clone())
                .unwrap_or_default();
            format!(
                "plate {owner} ({m} {:.0} mm @ {:.0} deg)",
                p.thickness_mm, p.angle_deg
            )
        }
        None => format!("plate {owner}"),
    }
}

fn report(range: &Range, replay: &Replay) -> String {
    let sim = displayed(range, replay);
    let r = &sim.report;
    let Some(outcome) = r.outcome else {
        return if sim.bodies.iter().any(|b| b.primary && b.alive && !b.exited) {
            "shot in flight...".into()
        } else {
            String::new()
        };
    };
    let mut s = format!(
        "{}SHOT REPORT: {}\n",
        if replay.active() { "[REPLAY] " } else { "" },
        outcome.label().to_uppercase()
    );
    s += &format!(
        "impact {:.0} m/s, residual {:.0} m/s, {:.0} mm through armor\n",
        r.impact_velocity, r.residual_velocity, r.path_mm
    );
    for it in &r.interactions {
        let what = match it.kind {
            InteractionKind::Perforated => "perforated",
            InteractionKind::Ricochet => "ricochet off",
            InteractionKind::Embedded => "stopped in",
        };
        s += &format!(
            "  {what} {}: {:.0} -> {:.0} m/s (lost {:.0})\n",
            plate_name(range, sim, it.owner),
            it.entry_speed,
            it.exit_speed,
            (it.entry_speed - it.exit_speed).max(0.0)
        );
    }
    s += &format!(
        "penetrator {:.0}% intact{}  |  debris {} ({} left the slice)  |  peak stress {:.0} MPa",
        r.penetrator_mass_frac * 100.0,
        if r.shattered { " (shattered)" } else { "" },
        r.debris_spawned,
        r.debris_left_slice,
        r.peak_stress_mpa
    );
    match replay.verified {
        Some(true) => s += "\nreplay re-simulated from seed + inputs: identical",
        Some(false) => s += "\nWARNING: replay diverged",
        None => {}
    }
    s
}

#[allow(clippy::too_many_arguments)]
pub fn update(
    range: Res<Range>,
    replay: Res<Replay>,
    settings: Res<Settings>,
    clock: Res<Clock>,
    feel: Res<Feel>,
    hover: Res<Hover>,
    canvas: Res<Canvas>,
    windows: Query<&Window>,
    mut texts: ParamSet<(
        Single<&mut Text, With<StatusText>>,
        Single<&mut Text, With<HelpText>>,
        Single<&mut Text, With<ReportText>>,
        Single<&mut Text, With<PerfText>>,
        Single<(&mut Text, &mut Node), With<HoverText>>,
        Single<&mut Text, With<ToastText>>,
    )>,
    mut bar: Single<&mut Visibility, With<ScrubBar>>,
    mut fill: Single<&mut Node, (With<ScrubFill>, Without<HoverText>)>,
) {
    let sim = displayed(&range, &replay);
    let s = range.shell();
    let f = range.flight();
    let mut st = format!(
        "{}  {} ({:.1} mm, {:.1} kg, {:.0} m/s muzzle)  [Tab]\n",
        s.short, s.name, s.caliber_mm, s.mass_kg, s.muzzle_velocity
    );
    st += &format!(
        "gun {:.0} m away, {:.2} m high, elevation {:.3} deg -> arrives {:.0} m/s at {:.2} deg\n",
        range.gun.range_m,
        range.gun.height_m,
        range.gun.elevation_deg,
        f.velocity.len(),
        f.velocity.y.atan2(f.velocity.x).to_degrees()
    );
    match range
        .selected
        .and_then(|i| range.setup.plates.get(i).map(|p| (i, p)))
    {
        Some((i, p)) => {
            let m = range
                .data
                .material_id(&p.material)
                .map(|m| range.data.mat(m).name.clone())
                .unwrap_or_default();
            st += &format!(
                "plate {} of {}: {m}, {:.0} mm thick, {:.0} mm long, {:.0} deg",
                i + 1,
                range.setup.plates.len(),
                p.thickness_mm,
                p.height_mm,
                p.angle_deg
            );
        }
        None => st += &format!("{} plates (click one to select)", range.setup.plates.len()),
    }
    st += &format!(
        "   damage {}\n",
        if range.persist_damage {
            "persists"
        } else {
            "resets each shot"
        }
    );
    let pixels = match settings.pixel_size {
        PixelSize::Auto => format!("auto ({}x)", canvas.block),
        PixelSize::Fixed(n) => format!("{n}x"),
    };
    // What the speed setting means: sim time per display second in each phase.
    let k = clock.speed.factor();
    st += &format!(
        "view {}   speed {}{} = {} of sim per s in impacts, {} settling, {} idle   now {}/s   display pixels {pixels}\nsim {}",
        settings.view.label(),
        clock.speed.label(),
        if clock.paused { " PAUSED" } else { "" },
        sim_time(RATE_IMPACT * k),
        sim_time(RATE_SETTLING * k),
        if (RATE_IDLE * k - 1.0).abs() < 1e-9 {
            "real time".to_string()
        } else {
            sim_time(RATE_IDLE * k)
        },
        if clock.paused {
            "0 s".to_string()
        } else {
            sim_time(clock.rate * k)
        },
        resolution_note(range.setup.resolution)
    );
    texts.p0().0 = st;
    texts.p1().0 = if settings.help {
        HELP.into()
    } else {
        "H: help".into()
    };
    texts.p2().0 = report(&range, &replay);
    texts.p3().0 = if settings.perf_overlay {
        format!(
            "frame {:.2} ms ({:.0} fps)   sim {:.2} ms, {} steps this frame{}\nsim time {:.4} ms   phase {:?}   display rate {:.4} sim-s per s",
            clock.frame_ms,
            1000.0 / clock.frame_ms.max(0.01),
            clock.sim_wall_ms,
            clock.steps_last_frame,
            if clock.budget_hit {
                "   BUDGET HIT: display slowed"
            } else {
                ""
            },
            sim.time * 1e3,
            display_phase(sim),
            clock.rate * clock.speed.factor()
        )
    } else {
        String::new()
    };
    // Hover info.
    let mut ht = String::new();
    if let Some(w) = hover.world {
        let g = &sim.grid;
        if let Some((i, j)) = g.cell_at(w.x as f64, w.y as f64) {
            let k = g.idx(i, j);
            if settings.view == View::Armor {
                if let Some(p) = sim
                    .plates
                    .get((g.owner[k] as usize).wrapping_sub(1))
                    .or(hover.plate.and_then(|i| range.setup.plates.get(i)))
                {
                    let dir = range.shot_dir();
                    let cosv = p.front_normal().dot(dir).abs().clamp(0.0, 1.0);
                    let m = range
                        .data
                        .material_id(&p.material)
                        .map(|m| range.data.mat(m).name.clone())
                        .unwrap_or_default();
                    let origin = from_v2(w) - dir * 1000.0;
                    let los =
                        g.los_thickness(origin, dir, 2000.0, Some(g.owner[k]).filter(|&o| o > 0));
                    ht = format!(
                        "{m}\nnominal {:.0} mm\nangle vs shot {:.1} deg\neffective {:.0} mm (t / cos)\nalong this line now {:.0} mm",
                        p.thickness_mm,
                        cosv.acos().to_degrees(),
                        p.thickness_mm / cosv.max(0.03),
                        los
                    );
                }
            } else if g.mat[k] != AIR {
                let m = range.data.mat(g.mat[k]);
                ht = format!(
                    "{}\nintegrity {:.0}%\n{:.0} C\nstress {:.0} MPa",
                    m.name,
                    g.integ[k] * 100.0,
                    g.temp[k] - 273.15,
                    g.p[k]
                );
            }
        }
    }
    {
        let mut h = texts.p4();
        let (t, n) = &mut *h;
        t.0 = ht;
        if let Some(s) = hover.screen {
            n.left = px(s.x + 16.0);
            n.top = px(s.y + 12.0);
        }
    }
    texts.p5().0 = feel
        .toast
        .as_ref()
        .map(|(s, _)| s.clone())
        .unwrap_or_default();
    **bar = if replay.active() {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    if let Some(r) = replay.sim.as_ref() {
        let f = ((r.time - replay.t_start) / (replay.t_end - replay.t_start).max(1e-12))
            .clamp(0.0, 1.0);
        fill.width = percent((f * 100.0) as f32);
    }
    let _ = windows.single().map(scrub_bar_rect);
}

/// A span of sim time, in the unit that reads best (s, ms or µs).
fn sim_time(s: f64) -> String {
    let trim = |v: f64| {
        let t = format!("{v:.2}");
        t.trim_end_matches('0').trim_end_matches('.').to_string()
    };
    if s >= 0.1 {
        format!("{} s", trim(s))
    } else if s >= 1e-4 {
        format!("{} ms", trim(s * 1e3))
    } else {
        format!("{} µs", trim(s * 1e6))
    }
}
