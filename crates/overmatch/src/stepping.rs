//! Advancing the displayed sim (live or replay) by display time, within a wall-clock
//! budget. Running out of budget slows the display; it never changes the sim, because
//! the sim's own deterministic rule picks every step size.

use crate::state::*;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use overmatch_core::{EventKind, Sim};

/// Rough memory ceiling for replay keyframes.
const KEYFRAME_BYTES: usize = 160 << 20;

fn sim_bytes(sim: &Sim) -> usize {
    sim.grid.w * sim.grid.h * 56 + sim.debris.len() * 64 + 4096
}

pub fn advance(
    time: Res<Time>,
    mut range: ResMut<Range>,
    mut clock: ResMut<Clock>,
    mut replay: ResMut<Replay>,
    mut feel: ResMut<Feel>,
) {
    let dt = time.delta_secs_f64().min(0.1);
    clock.frame_ms = if clock.frame_ms == 0.0 {
        dt * 1e3
    } else {
        clock.frame_ms * 0.95 + dt * 1e3 * 0.05
    };
    clock.budget_hit = false;
    clock.steps_last_frame = 0;

    if let Some(t) = replay.pending.as_mut() {
        *t -= dt;
        if *t <= 0.0 {
            replay.pending = None;
            start_replay(&range, &mut replay, &mut feel);
        }
    }

    let start = Instant::now();
    let budget = clock.budget_s;
    let in_replay = replay.active();

    // Scrubbing: jump to a keyframe, then step forward.
    if in_replay && let Some(target) = replay.seek {
        let cur = replay.sim.as_ref().map(|s| s.time).unwrap_or(0.0);
        if target < cur - 1e-9 {
            let kf = replay
                .keyframes
                .iter()
                .rev()
                .find(|k| k.time <= target)
                .or(replay.keyframes.first())
                .cloned();
            if let Some(k) = kf {
                replay.sim = Some(k);
                feel.trail.clear();
            }
        }
        let rp = &mut *replay;
        let sim = rp.sim.as_mut().unwrap();
        let mut n = 0u64;
        let mut done = true;
        while sim.time < target {
            sim.step();
            n += 1;
            if n.is_multiple_of(32) && start.elapsed().as_secs_f64() > budget * 4.0 {
                done = false;
                break;
            }
        }
        clock.steps_last_frame += n;
        if done {
            rp.seek = None;
        }
        clock.sim_wall_ms = start.elapsed().as_secs_f64() * 1e3;
        return;
    }

    let sim: &mut Sim = match replay.sim.as_mut() {
        Some(s) => s,
        None => &mut range.sim,
    };

    if clock.paused {
        if clock.step_once {
            clock.step_once = false;
            sim.step();
            clock.steps_last_frame = 1;
        }
        clock.acc = 0.0;
    } else if clock.hitstop > 0.0 {
        clock.hitstop -= dt;
    } else {
        let mut phase = display_phase(sim);
        let target = phase_rate(phase);
        clock.rate = if target <= clock.rate {
            target
        } else {
            (clock.rate * (dt / 0.35).exp()).min(target)
        };
        if phase == DisplayPhase::Idle && !in_replay {
            clock.acc = 0.0;
        } else {
            let slow = if in_replay { 0.25 } else { 1.0 };
            clock.acc = (clock.acc + dt * clock.speed.factor() * slow).min(0.25);
            let mut n = 0u64;
            loop {
                let rate = clock.rate.min(phase_rate(phase)).max(1e-9);
                let need = sim.choose_dt() / rate;
                if need > clock.acc {
                    break;
                }
                clock.acc -= need;
                sim.step();
                n += 1;
                if n.is_multiple_of(16) {
                    phase = display_phase(sim);
                    if phase == DisplayPhase::Idle {
                        break;
                    }
                    if start.elapsed().as_secs_f64() > budget {
                        clock.budget_hit = true;
                        clock.acc = 0.0;
                        break;
                    }
                }
            }
            clock.steps_last_frame = n;
        }
    }
    clock.sim_wall_ms = start.elapsed().as_secs_f64() * 1e3;
}

/// Store replay keyframes for scrubbing (once per frame), end the replay when done.
pub fn replay_bookkeeping(mut replay: ResMut<Replay>, mut feel: ResMut<Feel>) {
    let Some(sim) = replay.sim.as_ref() else {
        return;
    };
    let t = sim.time;
    let last_kf = replay.keyframes.last().map(|k| k.time).unwrap_or(f64::MIN);
    if t >= last_kf + replay.kf_interval && t <= replay.t_end {
        let s = sim.clone();
        let max = (KEYFRAME_BYTES / sim_bytes(&s)).clamp(4, 64);
        replay.keyframes.push(s);
        if replay.keyframes.len() > max {
            // Thin out: keep every other keyframe and double the spacing.
            let kept: Vec<Sim> = replay
                .keyframes
                .drain(..)
                .enumerate()
                .filter(|(i, _)| i % 2 == 0)
                .map(|(_, k)| k)
                .collect();
            replay.keyframes = kept;
            replay.kf_interval *= 2.0;
        }
    }
    if t >= replay.t_end && replay.seek.is_none() {
        replay.sim = None;
        replay.keyframes.clear();
        match replay.verified {
            Some(true) => feel.say("replay re-simulated: identical outcome"),
            Some(false) => feel.say("WARNING: replay diverged from the live shot"),
            None => {}
        }
        info!("replay finished, verified = {:?}", replay.verified);
    }
}

pub fn start_replay(range: &Range, replay: &mut Replay, feel: &mut Feel) {
    let Some(shot) = range.last_shot.as_ref() else {
        return;
    };
    let Some(rep) = replay.live_report.clone() else {
        return;
    };
    let mut sim = shot.start.clone();
    sim.fire(&shot.cmd);
    let t_fire = sim.time;
    let t0 = rep.first_contact_s.unwrap_or(t_fire);
    sim.advance_to((t0 - 120e-6).max(t_fire), 5_000_000);
    replay.t_start = sim.time;
    replay.t_end = rep.decided_at_s.unwrap_or(t0 + 2e-3).max(t0) + 0.4e-3;
    replay.kf_interval = ((replay.t_end - replay.t_start) / 24.0).max(1e-6);
    replay.keyframes = vec![sim.clone()];
    replay.verified = None;
    replay.seek = None;
    replay.focus = range
        .sim
        .events
        .iter()
        .find(|e| matches!(e.kind, EventKind::Impact { .. }) && e.time >= t_fire)
        .map(|e| v2(e.pos));
    replay.sim = Some(sim);
    feel.trail.clear();
    feel.say("replay (0.25x slow motion): [ ] scrub, Esc skip, T replay again");
}

/// Read new sim events: game feel, replay scheduling and verification.
pub fn handle_events(
    mut range: ResMut<Range>,
    mut replay: ResMut<Replay>,
    mut clock: ResMut<Clock>,
    mut feel: ResMut<Feel>,
    settings: Res<Settings>,
    mut replay_seen: Local<usize>,
    mut was_replay: Local<bool>,
) {
    let in_replay = replay.active();
    if in_replay != *was_replay {
        *replay_seen = 0;
        *was_replay = in_replay;
    }
    let events: Vec<_> = if in_replay {
        let s = replay.sim.as_ref().unwrap();
        // Keyframe jumps can rewind the event list.
        if *replay_seen > s.events.len() {
            *replay_seen = s.events.len();
        }
        s.events[*replay_seen..].to_vec()
    } else {
        if range.events_seen > range.sim.events.len() {
            range.events_seen = 0;
        }
        range.sim.events[range.events_seen..].to_vec()
    };
    for e in &events {
        match &e.kind {
            EventKind::Fired { .. } => {
                feel.trail.clear();
                feel.flash = 1.0;
            }
            EventKind::Impact { energy_j, .. } => {
                if settings.hit_stop && !in_replay {
                    clock.hitstop = 0.09;
                }
                if settings.shake {
                    feel.shake = feel
                        .shake
                        .max(((*energy_j as f32).max(1.0).log10() - 3.0).max(0.5) * 2.5);
                }
            }
            EventKind::DebrisGuard { speed, source } => {
                warn!(
                    "debris guard: a particle was leaving at {speed:.0} m/s, thrown by something at {source:.0} m/s"
                );
            }
            EventKind::SpallBurst { cells } | EventKind::PlateFracture { cells } => {
                if settings.shake {
                    feel.shake = feel.shake.max((*cells as f32).sqrt() * 0.3);
                }
            }
            EventKind::Outcome { .. } => {
                if in_replay {
                    let live = replay.live_report.clone();
                    let rep = &replay.sim.as_ref().unwrap().report;
                    replay.verified = live.map(|l| {
                        l.outcome == rep.outcome
                            && l.residual_velocity == rep.residual_velocity
                            && l.path_mm == rep.path_mm
                    });
                } else {
                    replay.live_report = Some(range.sim.report.clone());
                    if settings.auto_replay {
                        replay.pending = Some(1.2);
                    }
                }
            }
            _ => {}
        }
    }
    if in_replay {
        *replay_seen += events.len();
    } else {
        range.events_seen += events.len();
    }
}

/// Decay visual feedback and record the tracer trail.
pub fn feel_tick(time: Res<Time>, range: Res<Range>, replay: Res<Replay>, mut feel: ResMut<Feel>) {
    let dt = time.delta_secs();
    feel.shake *= (-dt * 9.0).exp();
    feel.flash *= (-dt * 12.0).exp();
    if let Some((_, t)) = feel.toast.as_mut() {
        *t -= dt as f64;
        if *t <= 0.0 {
            feel.toast = None;
        }
    }
    let sim = replay.sim.as_ref().unwrap_or(&range.sim);
    if let Some(b) = sim
        .bodies
        .iter()
        .find(|b| b.primary && b.alive && !b.exited)
    {
        let p = v2(b.com_world());
        if feel.trail.last().is_none_or(|q| q.distance(p) > 2.0) {
            feel.trail.push(p);
            if feel.trail.len() > 4000 {
                feel.trail.remove(0);
            }
        }
    }
}
