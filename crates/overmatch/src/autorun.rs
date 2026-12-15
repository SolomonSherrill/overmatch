//! Unattended runs for measuring: `OM_AUTORUN=seconds` fires a shot every few seconds,
//! logs frame and sim timings once per second, and quits. `OM_VIEW=2` picks a view,
//! `OM_CELL=2|4|8` the sim resolution.

use crate::state::*;
use bevy::app::AppExit;
use bevy::prelude::*;
use overmatch_core::Resolution;

#[derive(Resource)]
pub struct AutoRun {
    pub until: f64,
    next_fire: f64,
    next_log: f64,
    frames: u32,
    sum_ms: f64,
    max_ms: f64,
    sim_ms: f64,
    max_sim_ms: f64,
    paint_ms: f64,
    max_paint_ms: f64,
    mesh_ms: f64,
    max_mesh_ms: f64,
    budget_hits: u32,
    all: Vec<f64>,
}

pub fn from_env() -> Option<AutoRun> {
    let until: f64 = std::env::var("OM_AUTORUN").ok()?.parse().ok()?;
    Some(AutoRun {
        until,
        next_fire: 1.5,
        next_log: 1.0,
        frames: 0,
        sum_ms: 0.0,
        max_ms: 0.0,
        sim_ms: 0.0,
        max_sim_ms: 0.0,
        paint_ms: 0.0,
        max_paint_ms: 0.0,
        mesh_ms: 0.0,
        max_mesh_ms: 0.0,
        budget_hits: 0,
        all: Vec::new(),
    })
}

pub fn configure(mut range: ResMut<Range>, mut settings: ResMut<Settings>) {
    if let Ok(v) = std::env::var("OM_VIEW") {
        settings.view = match v.as_str() {
            "2" => View::Stress,
            "3" => View::Temperature,
            "4" => View::Armor,
            _ => View::Normal,
        };
    }
    if let Some(c) = std::env::var("OM_CELL")
        .ok()
        .and_then(|c| c.parse::<f32>().ok())
    {
        range.setup.resolution = Resolution { cell_mm: c };
        range.rebuild();
        range.solve_aim();
    }
}

pub fn tick(
    time: Res<Time>,
    auto: Option<ResMut<AutoRun>>,
    mut range: ResMut<Range>,
    clock: Res<Clock>,
    times: Res<DrawTimes>,
    replay: Res<Replay>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(mut a) = auto else { return };
    let t = time.elapsed_secs_f64();
    let ms = time.delta_secs_f64() * 1e3;
    if t > 0.5 {
        a.frames += 1;
        a.sum_ms += ms;
        a.max_ms = a.max_ms.max(ms);
        a.sim_ms += clock.sim_wall_ms;
        a.max_sim_ms = a.max_sim_ms.max(clock.sim_wall_ms);
        a.paint_ms += times.paint_ms;
        a.max_paint_ms = a.max_paint_ms.max(times.paint_ms);
        a.mesh_ms += times.mesh_ms;
        a.max_mesh_ms = a.max_mesh_ms.max(times.mesh_ms);
        a.budget_hits += clock.budget_hit as u32;
        a.all.push(ms);
    }
    if t >= a.next_fire && !replay.active() && replay.pending.is_none() {
        a.next_fire = t + 6.0;
        match range.fire() {
            Ok(()) => info!("autorun: fired {}", range.shell().id),
            Err(e) => info!("autorun: {e}"),
        }
    }
    if t >= a.next_log && a.frames > 0 {
        a.next_log = t + 1.0;
        let sim = replay.sim.as_ref().unwrap_or(&range.sim);
        info!(
            "autorun t={:.1}s frames={} avg={:.2}ms max={:.2}ms sim_avg={:.2}ms sim_max={:.2}ms paint={:.2}/{:.2}ms mesh={:.2}/{:.2}ms budget_hits={} phase={:?} replay={} sim_t={:.3}ms outcome={:?}",
            t,
            a.frames,
            a.sum_ms / a.frames as f64,
            a.max_ms,
            a.sim_ms / a.frames as f64,
            a.max_sim_ms,
            a.paint_ms / a.frames as f64,
            a.max_paint_ms,
            a.mesh_ms / a.frames as f64,
            a.max_mesh_ms,
            a.budget_hits,
            display_phase(sim),
            replay.active(),
            sim.time * 1e3,
            sim.report.outcome
        );
        a.frames = 0;
        a.sum_ms = 0.0;
        a.max_ms = 0.0;
        a.sim_ms = 0.0;
        a.max_sim_ms = 0.0;
        a.paint_ms = 0.0;
        a.max_paint_ms = 0.0;
        a.mesh_ms = 0.0;
        a.max_mesh_ms = 0.0;
        a.budget_hits = 0;
    }
    if t >= a.until {
        let mut v = a.all.clone();
        v.sort_by(|x, y| x.partial_cmp(y).unwrap());
        if !v.is_empty() {
            let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
            info!(
                "autorun summary: {} frames, median {:.2}ms, p95 {:.2}ms, p99 {:.2}ms, max {:.2}ms",
                v.len(),
                p(0.5),
                p(0.95),
                p(0.99),
                v[v.len() - 1]
            );
        }
        exit.write(AppExit::Success);
    }
}
