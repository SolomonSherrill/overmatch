//! How fast the parts of the game that need no GPU are: the sim during a shot and the recording of
//! what it does, at the speed playback shows them, and a prediction. Each test prints its numbers
//! and fails past a limit: this Mac's times (an Apple M4, play profile) with room for other
//! programs, times OVERMATCH_SPEED_SLACK where it is set (CI sets it: its machines are slower).
//!
//! Full tier only, and each test alone on the machine (see .config/nextest.toml): the numbers mean
//! nothing beside other tests. Times are the better of two runs.

use overmatch_core::attack::Levels;
use overmatch_core::predict::{Goal, predict_spread};
use overmatch_core::recording::{Batch, Recorder};
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{
    EventKind, GameData, Gun, RangeSetup, Resolution, SavedSetup, Sim, SimParams, V2,
};
use std::time::Instant;

/// Sim time in a display frame while the shell is in contact (1/1000 of real time), s.
const SLOW_FRAME_S: f64 = 1e-3 / 120.0;
/// ...and once the shot is over, at 1x.
const FRAME_S: f64 = 1.0 / 120.0;

fn slack() -> f64 {
    let slack = std::env::var("OVERMATCH_SPEED_SLACK").ok();
    slack.and_then(|s| s.parse().ok()).unwrap_or(1.0)
}

/// Work in each display frame, ms: stepping the sim, and recording what it did.
#[derive(Default)]
struct Frames {
    sim: Vec<f64>,
    rec: Vec<f64>,
}

/// Mean and 95th percentile, ms.
fn stats(of: &[f64]) -> (f64, f64) {
    let mut f = of.to_vec();
    f.sort_by(f64::total_cmp);
    let mean = f.iter().sum::<f64>() / f.len().max(1) as f64;
    let p95 = f
        .get(f.len() * 95 / 100)
        .or(f.last())
        .copied()
        .unwrap_or(0.0);
    (mean, p95)
}

impl Frames {
    /// Step `sim` a display frame of `frame_s` at a time while `go_on` says so, recording it
    /// as the game does.
    fn play(sim: &mut Sim, frame_s: f64, mut go_on: impl FnMut(&Sim) -> bool) -> Frames {
        let mut rec = Recorder::new(sim, sim.events.len());
        let mut out = Frames::default();
        while go_on(sim) {
            let end = sim.time + frame_s;
            let (mut stepping, mut recording) = (0.0, 0.0);
            while sim.time < end {
                let t = Instant::now();
                sim.step();
                let s = Instant::now();
                let mut batch = Batch::default();
                rec.observe(sim, &mut batch);
                recording += s.elapsed().as_secs_f64() * 1e3;
                stepping += (s - t).as_secs_f64() * 1e3;
            }
            out.sim.push(stepping);
            out.rec.push(recording);
        }
        out
    }

    /// The better of two runs (by mean), so that a busy moment of the machine does not count.
    fn best(mut run: impl FnMut() -> Frames) -> Frames {
        let (a, b) = (run(), run());
        let total = |f: &Frames| f.sim.iter().chain(&f.rec).sum::<f64>();
        if total(&a) <= total(&b) { a } else { b }
    }

    /// Print the numbers and hold them to `most`: the mean and 95th percentile of the whole
    /// frame (stepping and recording), ms.
    fn check(&self, what: &str, most: (f64, f64)) {
        let all: Vec<f64> = self.sim.iter().zip(&self.rec).map(|(a, b)| a + b).collect();
        let ((mean, p95), (sim, _), (rec, _)) = (stats(&all), stats(&self.sim), stats(&self.rec));
        println!(
            "{what}: {} frames, mean {mean:.2} ms (sim {sim:.2}, recording {rec:.2}), p95 {p95:.2} ms",
            all.len()
        );
        let (most_mean, most_p95) = (most.0 * slack(), most.1 * slack());
        assert!(
            mean <= most_mean,
            "{what}: mean {mean:.2} ms, limit {most_mean:.2}"
        );
        assert!(
            p95 <= most_p95,
            "{what}: p95 {p95:.2} ms, limit {most_p95:.2}"
        );
    }
}

fn saved(text: &str, cell_mm: f32) -> SavedSetup {
    let mut setup = SavedSetup::from_ron(text).unwrap();
    setup.range.resolution = Resolution { cell_mm };
    setup
}

fn start(data: &GameData, setup: &SavedSetup) -> Sim {
    let params = match setup.range.dummies.is_empty() && setup.range.tanks.is_empty() {
        true => SimParams::default(),
        false => SimParams::test_range(),
    };
    setup.start(data, params).unwrap()
}

/// From first contact to half a millisecond after the outcome is known, at the slow playback
/// speed of a shell in contact.
fn contact(data: &GameData, setup: &SavedSetup) -> Frames {
    Frames::best(|| {
        let mut sim = start(data, setup);
        while sim.report.first_contact_s.is_none() && sim.report.outcome.is_none() {
            sim.step();
        }
        assert!(
            sim.report.first_contact_s.is_some(),
            "{}: hits nothing",
            setup.name
        );
        Frames::play(&mut sim, SLOW_FRAME_S, |s| {
            s.report.decided_at_s.is_none_or(|t| s.time < t + 5e-4)
        })
    })
}

/// Limits per frame (mean, p95), ms, at Fine and at Standard (the order of the presets).
type Limits = [(f64, f64); 2];

fn sizes(limits: Limits) -> impl Iterator<Item = (f32, (f64, f64))> {
    let all = Resolution::PRESETS.iter().map(|p| p.1).zip(limits);
    all.filter(|(c, _)| overmatch_core::testing::cells().contains(c))
}

/// A shell in contact (Fine, then Standard). Measured on this Mac: about 5.1 / 10.5 ms at Fine and
/// 1.07 / 1.95 ms at Standard. (Limits about half again as much, to stop a slip back; lower them as
/// it gets faster.)
const CONTACT: Limits = [(8.0, 17.0), (1.6, 3.0)];

fn shell_in_contact(file: &str, text: &str, limits: Limits) {
    let data = GameData::embedded();
    for (cell_mm, most) in sizes(limits) {
        let frames = contact(&data, &saved(text, cell_mm));
        frames.check(&format!("{file} at {cell_mm} mm"), most);
    }
}

#[test]
fn a_penetration_in_contact() {
    let text = include_str!("../examples/setups/medium.ron");
    shell_in_contact("medium", text, CONTACT);
}

#[test]
fn a_ricochet_in_contact() {
    let text = include_str!("../examples/setups/steep.ron");
    shell_in_contact("steep", text, CONTACT);
}

#[test]
fn a_glancing_hit_in_contact() {
    let text = include_str!("../examples/setups/glancing.ron");
    shell_in_contact("glancing", text, CONTACT);
}

/// An APHE round through the Sherman's side, from first contact until its burst and what it threw
/// have had 3 ms, at the slow speed.
#[test]
fn an_aphe_burst_inside_a_tank() {
    let data = GameData::embedded();
    let text = include_str!("../examples/setups/sherman_side.ron");
    for (cell_mm, most) in sizes([(8.0, 25.0), (1.9, 5.0)]) {
        let mut setup = saved(text, cell_mm);
        setup.shell = "aphe".into();
        let frames = Frames::best(|| {
            let mut sim = start(&data, &setup);
            while sim.report.first_contact_s.is_none() && sim.report.outcome.is_none() {
                sim.step();
            }
            let burst = |s: &Sim| {
                let mut e = s.events.iter().rev();
                e.find(|e| matches!(e.kind, EventKind::Explosion { .. }))
                    .map(|e| e.time)
            };
            Frames::play(&mut sim, SLOW_FRAME_S, |s| {
                burst(s).is_none_or(|t| s.time < t + 3e-3) && s.time < 0.1
            })
        });
        frames.check(&format!("APHE in the Sherman at {cell_mm} mm"), most);
    }
}

/// The Hartmann's ammunition cooking off: half a second from the moment it goes, at 1x.
#[test]
fn a_cook_off() {
    let data = GameData::embedded();
    // (Since the real-round shapes, the APCR goes through more of the Panzer IV here and leaves the
    // rack and plates in far more pieces: 1326 debris and 16 bodies half a second after the
    // cook-off, against 209 and 6 before, so the same moment is heavier. Measured at Standard: mean
    // 74 ms, p95 96 ms (it was 32 and 35 on the shell before); the limit keeps the same half again
    // as much room. Fine was not remeasured; it is no longer run here.)
    // (Since crushed glass keeps its mass against fragments, the vision blocks hold differently
    // and the rack's burst falls on other frames: the first ten frames take 2.69 s together
    // against 2.80 before and the mean is unchanged at 73 ms, but the third-worst of the 60
    // frames, the p95, went from 115 to 167 ms (it had grown from 96 to 115 on main by then).
    // The p95 limit keeps the same half again as much room over 167; the game's own frames for
    // the cook-off stay at 7.8 ms p95.)
    for (cell_mm, most) in sizes([(330.0, 370.0), (111.0, 250.0)]) {
        let def = data.tank("hartmann").unwrap();
        let section = def.section(Facing::Front);
        let at = V2::new(3000.0, 8.0);
        let rack = section
            .modules
            .iter()
            .find(|m| m.kind == ModuleKind::AmmoRack);
        let (lo, hi) = rack.unwrap().shape.bbox();
        let setup = RangeSetup {
            terrain: Vec::new(),
            resolution: Resolution { cell_mm },
            plates: Vec::new(),
            dummies: section.dummies(Facing::Front, at),
            tanks: vec![TankSpec {
                tank: "hartmann".into(),
                facing: Facing::Front,
                at,
                crew: Vec::new(),
            }],
        };
        // (APCR from 100 m into the lower part of the rack, as the frame benchmark's cook-off.)
        let apcr = data.shell("apcr").unwrap();
        let params = SimParams::test_range();
        let mut gun = Gun {
            range_m: 100.0,
            height_m: 2.0,
            aim_mm: at.y + lo.y + 0.4 * (hi.y - lo.y),
            aim_x_mm: at.x + 0.5 * (lo.x + hi.x),
            elevation_deg: 0.0,
        };
        gun.solve_aim(apcr);
        let shot = gun.fire_command(apcr, params.window_h_mm as f64, cell_mm as f64);
        let shot = shot.expect("the shot misses the window");
        let frames = Frames::best(|| {
            let mut sim = Sim::new(&data, params.clone(), &setup, 1);
            sim.fire(&shot);
            let cooked = |s: &Sim| {
                s.events
                    .iter()
                    .any(|e| matches!(e.kind, EventKind::CookOff { .. }))
            };
            while !cooked(&sim) {
                assert!(sim.time < 10.0, "it never cooks off");
                sim.step();
            }
            let end = sim.time + 0.5;
            Frames::play(&mut sim, FRAME_S, |s| s.time < end)
        });
        frames.check(&format!("cook-off at {cell_mm} mm"), most);
    }
}

/// The prediction of a level's first shot: all its runs, one after the other on one thread (the
/// game shares them out over the cores it can spare), s.
#[test]
fn a_prediction() {
    let data = GameData::embedded();
    let params = SimParams::test_range();
    let Levels { rules, levels } = Levels::embedded(&data);
    // (The Panzer IV's level with the 76 mm AP shot it was measured with, whatever gun and
    // solution levels.ron gives it now.)
    let l = levels
        .iter()
        .find(|l| l.id == "hartmann_front")
        .expect("the Panzer IV's level");
    let shot = overmatch_core::attack::Aimed {
        shell: "ap".into(),
        at: overmatch_core::V2::new(421.0, 1200.0),
        gun_height_m: 2.0,
    };
    let goal = Goal {
        objective: l.objective,
        rules: rules.clone(),
    };
    // (At 4 mm the shot goes through the spare track links hung on the glacis since the tank detail
    // pass, a spaced plate: 8.0 s before, 11.5 to 11.9 s with them, measured alone; the limit keeps
    // the same margin over that, about 1.5 times.)
    for (cell_mm, most) in sizes([(53.0, 0.0), (17.0, 0.0)]) {
        let res = Resolution { cell_mm };
        let s = l.start(&data, res, rules.seed).unwrap();
        let cmd = l.fire_command(&data, &params, res, &shot).unwrap();
        let runs = data.prediction.runs;
        let time = || {
            let t = Instant::now();
            let odds = predict_spread(&s.sim, &cmd, Some(&goal), rules.seed, runs, None);
            (t.elapsed().as_secs_f64(), odds)
        };
        let ((a, odds), (b, _)) = (time(), time());
        let took = a.min(b);
        println!(
            "prediction at {cell_mm} mm: {runs} runs in {took:.1} s ({:.2} s each): {odds:?}",
            took / runs as f64
        );
        let most = most.0 * slack();
        assert!(took <= most, "{cell_mm} mm: {took:.1} s, limit {most:.1}");
    }
}
