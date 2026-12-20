//! Moves playback on each frame and turns what has just been shown into game feel. All of it
//! is visual: the sim has long run ahead.

use crate::player::{Player, Tick};
use crate::state::*;
use bevy::prelude::*;
use bevy::window::{Monitor, PrimaryMonitor};
use overmatch_core::EventKind;
use overmatch_core::recording::{FLIGHT, Motion, Recording, SETTLING};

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
    // (Normal speed is for the shot as it plays on: a replay, or scrubbing back, plays at its
    // own pace again, and Z after the hit there turns it on anew.)
    if clock.normal {
        let (replay, at) = clock.normal_seen;
        if replay != player.replay.is_some() || player.at() < at - 1e-9 {
            clock.normal = false;
        }
    }
    // (Held at the start of the shot while the cinematic shot plays.)
    let speed = if clock.paused || cine.holds() {
        0.0
    } else {
        // (A speed picked by hand holds over the one chosen for after a shot.)
        let after = match clock.by_hand {
            true => AfterShot::Full,
            false => settings.after_shot,
        };
        let normal = match clock.normal {
            true => player
                .shown()
                .and_then(|t| normal_speed(&t.rec, player.at(), dt)),
            false => None,
        };
        normal.unwrap_or_else(|| {
            clock.speed.factor() * after_shot(player.frame().map(|f| f.rate), after)
        })
    };
    let replaying = player.replay.is_some();
    player.advance(Tick { dt, speed, step });
    // (Normal speed lasts until the next shot, or its replay, begins.)
    if player
        .news
        .iter()
        .any(|e| matches!(e.kind, EventKind::Fired { .. }))
    {
        clock.normal = false;
    }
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

/// Sim time at display time `s` of `rec` (between its frames, as they are shown).
pub fn sim_at(rec: &Recording, s: f64) -> f64 {
    let (f, part) = rec.frame_at(s);
    let Some(a) = rec.frames.get(f) else {
        return 0.0;
    };
    let b = rec.frames.get(f + 1).unwrap_or(a);
    a.time + (b.time - a.time) * part
}

/// The playback speed (display time per second, as `Tick::speed`) that moves `rec` on from
/// display time `at` by `dt` of sim time: 1x of real time, whatever pace it was recorded at.
/// Past what is recorded yet, at the last frame's pace.
pub fn normal_speed(rec: &Recording, at: f64, dt: f64) -> Option<f64> {
    if dt <= 0.0 {
        return None;
    }
    let frames = &rec.frames;
    let want = sim_at(rec, at) + dt;
    let n = frames.partition_point(|f| f.time <= want);
    let to = match (n.checked_sub(1).map(|i| &frames[i]), frames.get(n)) {
        (Some(a), Some(b)) => {
            let part = (want - a.time) / (b.time - a.time).max(1e-12);
            a.screen_s + (b.screen_s - a.screen_s) * part
        }
        (Some(last), None) => last.screen_s + (want - last.time) / last.rate.max(1e-9),
        _ => return None,
    };
    Some(((to - at) / dt).max(0.0))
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
    use bevy::ecs::system::RunSystemOnce;
    use overmatch_core::recording::SLOW;

    fn frame(w: &mut World, dt: f32) {
        w.resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(dt));
        w.run_system_once(advance).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    fn sim_now(w: &World) -> f64 {
        let p = w.resource::<Player>();
        sim_at(&p.shown().unwrap().rec, p.at())
    }

    /// Normal speed (Solomon): once the shot has hit, 1x plays it on at 1x of real time at once
    /// (not before the hit), until the next shot begins.
    #[test]
    fn after_the_hit_1x_is_normal_speed() {
        use crate::ui::act::{Act, Ctx};
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<crate::cinematic::Cine>();
        let fire = |w: &mut World| {
            w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
                .unwrap();
        };
        let one_x = |w: &mut World| {
            w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Speed(Speed::X1)))
                .unwrap();
        };
        fire(&mut w);
        // (All of it recorded first, so playback never waits for the sim here.)
        let mut n = 0;
        while !w
            .resource::<Player>()
            .take
            .as_ref()
            .is_some_and(|t| t.is_shot() && t.complete)
        {
            frame(&mut w, 0.0);
            n += 1;
            assert!(n < 20000, "never recorded");
        }
        frame(&mut w, 1.0 / 60.0);
        one_x(&mut w);
        assert!(!w.resource::<Clock>().normal, "normal speed before the hit");
        let mut n = 0;
        while !w.resource::<Player>().past_hit() {
            frame(&mut w, 1.0 / 60.0);
            n += 1;
            assert!(n < 5000, "it never hit");
        }
        // Slow at the hit, by itself.
        let before = sim_now(&w);
        frame(&mut w, 1.0 / 60.0);
        assert!(sim_now(&w) - before < 0.1 / 60.0);
        one_x(&mut w);
        assert!(w.resource::<Clock>().normal);
        let mut checked = 0;
        for _ in 0..30 {
            let before = sim_now(&w);
            frame(&mut w, 1.0 / 60.0);
            let moved = sim_now(&w) - before;
            if w.resource::<Player>().at_rest().is_some() {
                break;
            }
            checked += 1;
            assert!(
                (moved * 60.0 - 1.0).abs() < 0.01,
                "{} x real time",
                moved * 60.0
            );
        }
        assert!(checked >= 10, "{checked}");
        // Its replay plays at its own pace (the impact slowly), and so does scrubbing back.
        while w.resource::<Player>().at_rest().is_none() {
            frame(&mut w, 1.0 / 60.0);
        }
        assert!(w.resource::<Clock>().normal);
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Replay))
            .unwrap();
        frame(&mut w, 1.0 / 60.0);
        assert!(
            !w.resource::<Clock>().normal,
            "normal speed went on into the replay"
        );
        let mut n = 0;
        while !w.resource::<Player>().past_hit() {
            frame(&mut w, 1.0 / 60.0);
            n += 1;
            assert!(n < 5000, "the replay never hit");
        }
        let before = sim_now(&w);
        frame(&mut w, 1.0 / 60.0);
        assert!(
            sim_now(&w) - before < 0.1 / 60.0,
            "the replay's impact was not slow"
        );
        one_x(&mut w);
        assert!(w.resource::<Clock>().normal, "Z after the hit in a replay");
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Scrub(-0.5)))
            .unwrap();
        frame(&mut w, 1.0 / 60.0);
        assert!(
            !w.resource::<Clock>().normal,
            "normal speed went on after scrubbing back"
        );
        // The next shot plays at its own pace again.
        fire(&mut w);
        let mut n = 0;
        while w.resource::<Clock>().normal {
            frame(&mut w, 1.0 / 60.0);
            n += 1;
            assert!(n < 5000, "still at normal speed");
        }
    }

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
