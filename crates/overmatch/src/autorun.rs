//! Unattended runs for measuring: `OM_AUTORUN=seconds` fires a shot every few seconds,
//! logs frame and sim timings once per second, and quits. `OM_VIEW=2` picks a view,
//! `OM_CELL=2|4` the sim resolution, `OM_GORE=full` the gore setting, `OM_SETUP=file.ron` a saved setup (plates and
//! shell), `OM_UI=1` goes through the panels and logs what does not fit, `OM_SIZE=1120x680`
//! sets the window size, `OM_PREDICT=1` moves the aim every second so that there is always a
//! prediction to work on.

use crate::player::Player;
use crate::state::*;
use bevy::app::AppExit;
use bevy::prelude::*;
use overmatch_core::Resolution;

#[derive(Resource, Default)]
pub struct AutoRun {
    pub until: f64,
    next_fire: f64,
    next_log: f64,
    /// When to move the aim next; never if it is to stay.
    next_aim: Option<f64>,
    predicted: u32,
    shots: u32,
    second: Second,
    /// Frame times while something moves, ms; and the slowest second of them.
    moving: Vec<f64>,
    slowest_s: f64,
    /// Over all shots: smallest lead, most memory.
    least_lead_s: f64,
    most_bytes: usize,
}

#[derive(Default)]
struct Second {
    frames: u32,
    sum_ms: f64,
    max_ms: f64,
    paint_ms: f64,
    max_paint_ms: f64,
    mesh_ms: f64,
    sent: usize,
}

/// Is this an unattended run? Its window opens below the others and without the focus.
pub fn wanted() -> bool {
    std::env::var_os("OM_AUTORUN").is_some() || crate::bench_wanted()
}

/// Size of the window in points.
pub fn window_size() -> (u32, u32) {
    let wanted = std::env::var("OM_SIZE").ok();
    let parse = |s: String| {
        let (w, h) = s.split_once('x')?;
        Some((w.parse().ok()?, h.parse().ok()?))
    };
    wanted.and_then(parse).unwrap_or((1440, 860))
}

impl AutoRun {
    /// One that only keeps the player's settings and progress out of it (for `bench`).
    #[cfg(feature = "native")]
    pub fn quiet() -> AutoRun {
        AutoRun {
            until: f64::INFINITY,
            next_fire: f64::INFINITY,
            next_log: f64::INFINITY,
            least_lead_s: f64::MAX,
            ..default()
        }
    }
}

pub fn from_env() -> Option<AutoRun> {
    let secs: f64 = std::env::var("OM_AUTORUN").ok()?.parse().ok()?;
    Some(AutoRun {
        until: secs,
        next_fire: 1.0,
        next_log: 1.5,
        next_aim: std::env::var_os("OM_PREDICT").map(|_| 1.2),
        least_lead_s: f64::MAX,
        ..default()
    })
}

pub fn configure(
    mut commands: Commands,
    auto: Option<Res<AutoRun>>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut settings: ResMut<Settings>,
) {
    if auto.is_some() {
        if std::env::var("OM_UI").is_ok() {
            commands.init_resource::<crate::ui::LayoutCheck>();
        }
        match std::env::var("OM_VIEW").as_deref() {
            Ok("2") => settings.view = View::Stress,
            Ok("3") => settings.view = View::Temperature,
            Ok("4") => settings.view = View::Armor,
            Ok("5") => settings.view = View::Damage,
            _ => {}
        }
        let gore = std::env::var("OM_GORE").unwrap_or_default();
        let named = |g: &Gore| g.label().eq_ignore_ascii_case(&gore);
        settings.gore = Gore::ALL.into_iter().find(named).unwrap_or_default();
        #[cfg(feature = "native")]
        if let Ok(path) = std::env::var("OM_SETUP") {
            match std::fs::read_to_string(&path)
                .map_err(|e| e.to_string())
                .and_then(|t| overmatch_core::SavedSetup::from_ron(&t))
            {
                Ok(s) => {
                    let (s, note) = s.opened();
                    if let Some(note) = note {
                        warn!("{path}: {note}");
                    }
                    range.setup = s.range;
                    match s.fire {
                        overmatch_core::setup::Fire::Gun(gun) => range.gun = gun,
                        overmatch_core::setup::Fire::Direct(d) => {
                            (range.gun.aim_x_mm, range.gun.aim_mm) = (d.aim.x, d.aim.y);
                        }
                    }
                    let shell = range.data.shells.iter().position(|d| d.id == s.shell);
                    range.shell_idx = shell.unwrap_or(0);
                }
                Err(e) => error!("{path}: {e}"),
            }
        }
        let cell = std::env::var("OM_CELL").ok().and_then(|s| s.parse().ok());
        if let Some(cell_mm) = cell {
            range.setup.resolution = Resolution { cell_mm };
        }
        range.solve_aim();
    }
    range.rebuild(&mut player);
}

pub fn tick(
    time: Res<Time>,
    auto: Option<ResMut<AutoRun>>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    times: Res<DrawTimes>,
    prediction: Res<crate::predict::Prediction>,
    window: Query<&Window>,
    mut exit: MessageWriter<AppExit>,
) {
    use overmatch_core::recording::Motion;
    let Some(mut a) = auto else { return };
    let t = time.elapsed_secs_f64();
    let ms = time.delta_secs_f64() * 1e3;
    let s = &mut a.second;
    s.frames += 1;
    s.sum_ms += ms;
    s.max_ms = s.max_ms.max(ms);
    s.paint_ms += times.paint_ms;
    s.max_paint_ms = s.max_paint_ms.max(times.paint_ms);
    s.mesh_ms += times.mesh_ms;
    s.sent += times.sent;
    let motion = player.scene.motion.unwrap_or(Motion::Idle);
    let moving = !matches!(motion, Motion::Idle | Motion::Cooling);
    if moving && a.shots > 0 {
        a.moving.push(ms);
        // The last second's worth of frames in which something moved.
        let (mut sum, mut n) = (0.0, 0);
        for m in a.moving.iter().rev() {
            sum += m;
            n += 1;
            if sum >= 1000.0 {
                a.slowest_s = a.slowest_s.max(sum / n as f64);
                break;
            }
        }
    }
    if let Some(s) = player.lead.least_s {
        a.least_lead_s = a.least_lead_s.min(s);
    }
    let bytes = player.take.as_ref().map_or(0, |t| t.rec.bytes);
    a.most_bytes = a.most_bytes.max(bytes);
    if a.next_aim.is_some_and(|at| t >= at) {
        a.next_aim = Some(t + 1.0);
        a.predicted += prediction.odds.runs();
        let up = if (t as u64).is_multiple_of(2) {
            1.0
        } else {
            -1.0
        };
        range.gun.aim_mm += up * (1.0 + t);
        range.solve_aim();
    }
    if t >= a.next_fire && player.replay.is_none() {
        a.next_fire = t + 8.0;
        a.shots += 1;
        match range.fire(&mut player, 0.0) {
            Ok(()) => info!("autorun: fired {}", range.shell().id),
            Err(e) => info!("autorun: {e}"),
        }
    }
    if t >= a.next_log && a.second.frames > 0 {
        a.next_log = t + 1.0;
        let s = std::mem::take(&mut a.second);
        let n = s.frames as f64;
        let lead = player.lead;
        info!(
            "autorun focus={} t={t:.1}s fps={:.0} max={:.2}ms paint={:.2}/{:.2}ms mesh={:.2}ms gpu={:.0}kB/frame ahead={:.2}s least_lead={:.0}ms stalls={} rec={:.0}MB {motion:?} sim_t={:.3}ms outcome={:?}",
            window.single().is_ok_and(|w| w.focused),
            1000.0 * n / s.sum_ms,
            s.max_ms,
            s.paint_ms / n,
            s.max_paint_ms,
            s.mesh_ms / n,
            s.sent as f64 / n / 1024.0,
            player.ahead_s(),
            lead.least_s.unwrap_or(0.0) * 1e3,
            lead.stalls,
            bytes as f64 / 1e6,
            player.scene.time * 1e3,
            player.report().and_then(|r| r.outcome),
        );
    }
    if t >= a.until {
        let mut v = a.moving.clone();
        v.sort_by(f64::total_cmp);
        if !v.is_empty() {
            let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
            info!(
                "autorun summary: {} shots, {} runs of predictions, {} frames with something moving: median {:.2}ms, p95 {:.2}ms, p99 {:.2}ms, max {:.2}ms, slowest second {:.1} fps; least lead {:.0}ms, stalls {} ({:.0}ms), recording up to {:.0}MB",
                a.shots,
                a.predicted,
                v.len(),
                p(0.5),
                p(0.95),
                p(0.99),
                v[v.len() - 1],
                1000.0 / a.slowest_s.max(1e-9),
                a.least_lead_s * 1e3,
                player.total_stalls + player.lead.stalls,
                (player.total_stalled_s + player.lead.stalled_s) * 1e3,
                a.most_bytes as f64 / 1e6,
            );
        }
        exit.write(AppExit::Success);
    }
}
