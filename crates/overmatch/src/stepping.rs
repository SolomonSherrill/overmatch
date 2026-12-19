//! Moves playback on each frame and turns what has just been shown into game feel. All of it
//! is visual: the sim has long run ahead.

use crate::player::{Player, Tick};
use crate::state::*;
use bevy::prelude::*;
use bevy::window::{Monitor, PrimaryMonitor};
use overmatch_core::EventKind;
use overmatch_core::recording::{FLIGHT, Motion, SETTLING};

/// A wait for what was ordered (a shot, an edit) that is long enough to wonder about, s.
const LONG_WAIT_S: f64 = 0.1;

pub fn advance(
    time: Res<Time>,
    mut clock: ResMut<Clock>,
    mut player: ResMut<Player>,
    mut range: ResMut<Range>,
    mut feel: ResMut<Feel>,
    mut frames: ResMut<FrameTimes>,
    settings: Res<Settings>,
    cine: Res<crate::cinematic::Cine>,
    monitor: Query<&Monitor, With<PrimaryMonitor>>,
) {
    let dt = time.delta_secs_f64();
    clock.frame_ms = if clock.frame_ms == 0.0 {
        dt * 1e3
    } else {
        clock.frame_ms * 0.95 + dt * 1e3 * 0.05
    };
    let refresh = monitor
        .single()
        .ok()
        .and_then(|m| m.refresh_rate_millihertz);
    frames.refresh_ms = refresh.map(|mhz| 1e6 / mhz as f64);
    let moving = player
        .frame()
        .is_some_and(|f| !matches!(f.motion, Motion::Idle | Motion::Cooling));
    if moving && !clock.paused {
        frames.add(player.scene.cell_mm, dt * 1e3);
    }
    if let Some(t) = feel.replay_in.as_mut() {
        *t -= dt;
        if *t <= 0.0 {
            feel.replay_in = None;
            start_replay(&mut player, &mut feel);
        }
    }
    // (A long hitch, such as a window drag, does not skip ahead.)
    let dt = dt.min(0.1);
    let step = std::mem::take(&mut clock.step_once);
    // (Held at the start of the shot while the cinematic shot plays.)
    let speed = if clock.paused || cine.holds() {
        0.0
    } else {
        // (A speed picked by hand holds over the one chosen for after a shot.)
        let after = match clock.by_hand {
            true => AfterShot::Full,
            false => settings.after_shot,
        };
        clock.speed.factor() * after_shot(player.frame().map(|f| f.rate), after)
    };
    let replaying = player.replay.is_some();
    player.advance(Tick { dt, speed, step });
    if !replaying && !step && speed > 0.0 {
        let impact = player.frame().is_some_and(|f| f.motion == Motion::Impact);
        frames.add_live(player.scene.cell_mm, impact, dt * 1e3, player.progress);
    }
    if player.seated.is_some() {
        range.follow_crew(&mut player);
    }
    if player.waited_s > LONG_WAIT_S {
        // (Gone as soon as there is something to see.)
        feel.toast = Some(("preparing...".into(), 0.1));
    }
    if replaying && player.replay.is_none() {
        feel.trail.clear();
    }
    if let Some(same) = player.checked.take() {
        if same {
            info!("replay check: full state identical");
            feel.say("re-simulated from seed + inputs: identical, down to the last cell");
        } else {
            error!("replay check: the re-simulated state differs");
            feel.say("WARNING: re-simulating this shot gave a different result");
        }
    }
}

/// How much faster or slower than recorded playback goes at a frame recorded at `rate` (of real
/// time): as chosen once the fired shell is done, as recorded while it is not (up to the speed of
/// free flight), and in between while the recording ramps up. (On a log scale, so that the speed
/// on screen only ever grows along the ramp.)
pub fn after_shot(rate: Option<f64>, after: AfterShot) -> f64 {
    let done = rate.map_or(1.0, |r| {
        ((r / FLIGHT).ln() / (SETTLING / FLIGHT).ln()).clamp(0.0, 1.0)
    });
    after.factor().powf(done)
}

pub fn start_replay(player: &mut Player, feel: &mut Feel) {
    if player.start_replay() {
        feel.trail.clear();
        feel.say("replay: [ ] scrub, Esc skip, T replay again");
    } else if player.has_shot() {
        feel.say("replay is ready once the shot is decided");
    } else {
        feel.say("no shot to replay yet");
    }
}

/// Game feel from the events just shown.
pub fn handle_events(
    player: Res<Player>,
    mut feel: ResMut<Feel>,
    settings: Res<Settings>,
    cine: Option<Res<crate::cinematic::Cine>>,
) {
    let in_replay = player.replay.is_some();
    // (The cinematic shot shows the gun firing itself: no flash at the range's edge then, before
    // the tank has fired, as lane 3 saw.)
    let cinematic = cine.is_some_and(|c| c.holds());
    for e in &player.news {
        match &e.kind {
            EventKind::Fired { .. } => {
                feel.trail.clear();
                feel.flash = if cinematic { 0.0 } else { 1.0 };
                let shell = player.scene.bodies.iter().find(|b| b.primary);
                let way = shell.map_or(Vec2::X, |b| v2(b.vel).normalize_or(Vec2::X));
                feel.muzzle = Some((v2(e.pos), way));
                feel.fired_s = Some(0.0);
            }
            EventKind::Impact { energy_j, .. } => {
                if settings.shake {
                    let strength = (*energy_j as f32).max(1.0).log10() - 3.0;
                    feel.shake = feel.shake.max(strength.max(0.5) * 2.5);
                }
            }
            EventKind::Explosion { kg, .. } => {
                // (A kilogram lights up a metre or so.)
                let size = 500.0 * (*kg as f32).sqrt();
                feel.blasts.push((v2(e.pos), size, 1.0));
                if settings.shake {
                    feel.shake = feel.shake.max(6.0 * (*kg as f32).sqrt().min(1.0));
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
            EventKind::Outcome { .. } if settings.auto_replay && !in_replay => {
                feel.replay_in = Some(1.2);
            }
            _ => {}
        }
    }
}

/// Decay visual feedback and record the tracer trail.
pub fn feel_tick(time: Res<Time>, player: Res<Player>, mut feel: ResMut<Feel>) {
    let dt = time.delta_secs();
    feel.shake *= (-dt * 9.0).exp();
    feel.flash *= (-dt * 12.0).exp();
    feel.blasts
        .iter_mut()
        .for_each(|b| b.2 *= (-dt * 9.0).exp());
    feel.blasts.retain(|b| b.2 > 0.02);
    feel.fired_s = feel.fired_s.map(|s| s + dt).filter(|&s| s < 2.0);
    if let Some((_, t)) = feel.toast.as_mut() {
        *t -= dt as f64;
        if *t <= 0.0 {
            feel.toast = None;
        }
    }
    if let Some(b) = player.scene.bodies.iter().find(|b| b.primary) {
        let p = v2(b.com_world());
        if feel.trail.last().is_none_or(|q| q.distance(p) > 2.0) {
            feel.trail.push(p);
            if feel.trail.len() > 4000 {
                feel.trail.remove(0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overmatch_core::recording::SLOW;

    /// Playback keeps its pace while the shell is under way, takes the chosen speed once the
    /// recording has settled, and goes between them along the ramp.
    #[test]
    fn after_a_shot_playback_takes_the_chosen_speed() {
        for after in AfterShot::ALL {
            assert_eq!(after_shot(Some(SLOW), after), 1.0);
            assert_eq!(after_shot(Some(SETTLING), after), after.factor());
            assert_eq!(after_shot(Some(FLIGHT), after), 1.0);
            let mid = after_shot(Some(0.5 * (SLOW + SETTLING)), after);
            assert!(mid <= 1.0 && mid >= after.factor());
            // Along the ramp the speed on screen only grows.
            let mut last = 0.0;
            for k in 0..=1000 {
                let r = SLOW * (SETTLING / SLOW).powf(k as f64 / 1000.0);
                let shown = r * after_shot(Some(r), after);
                assert!(shown >= last, "{after:?}: slower again at {r}");
                last = shown;
            }
        }
    }
}
