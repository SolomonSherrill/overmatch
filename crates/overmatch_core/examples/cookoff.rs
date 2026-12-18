//! A shot into the ammo rack of a tank, and what comes of it: prints what burns and goes off, what
//! it does to the tank and its crew, and what it costs per display frame.
//! usage: cookoff [tank] [front|side] [cell_mm] [seconds] [shell]
//! With NOFIRE=1 nothing burns or goes off: what the same shot costs without.
use overmatch_core::probe::{Part, Probe};
use overmatch_core::recording::{Batch, Recording, Run};
use overmatch_core::session::Session;
use overmatch_core::setup::DirectShot;
use overmatch_core::tank::{Facing, ModuleKind, TankSpec};
use overmatch_core::{EventKind, GameData, RangeSetup, Resolution, SimParams, V2};
use std::time::Instant;

/// Sim time in a display frame while things settle: 1/120 s at a fifth of real speed.
const FRAME_S: f64 = 0.2 / 120.0;
/// ...and while the shell is under way, at a thousandth.
const SLOW_FRAME_S: f64 = 1e-3 / 120.0;

struct Laps {
    last: Instant,
    s: [f64; Part::ALL.len()],
}

impl Probe for Laps {
    fn lap(&mut self, part: Part) {
        let now = Instant::now();
        self.s[part as usize] += (now - self.last).as_secs_f64();
        self.last = now;
    }
}

/// The shot as the game runs it: recorded, and shown at the speed it plays at. What has to fit in
/// the time of a display frame is what it costs to simulate that much of it.
fn play(session: Session, most_s: f64) {
    let mut rec = Recording::new(&session.sim);
    let mut run = Run::new(session, 0);
    // Milliseconds of work in each display frame, before and after the outcome is known.
    let mut frames: [Vec<f64>; 2] = Default::default();
    let mut shown = 0.0;
    let (mut spent, mut decided_at) = (0.0, f64::MAX);
    while !run.done() && run.session.sim.time < most_s {
        let mut batch = Batch::default();
        let start = Instant::now();
        run.advance(20, &mut batch);
        spent += start.elapsed().as_secs_f64() * 1e3;
        rec.extend(batch);
        let now = rec.frames.last().map_or(0.0, |f| f.screen_s * 120.0);
        if now <= shown {
            continue;
        }
        if run.session.sim.report.decided_at_s.is_some() {
            decided_at = decided_at.min(shown);
        }
        // (Spread evenly over the display frames it took.)
        let each = spent / (now - shown);
        while shown < now {
            let f = (shown.floor() + 1.0).min(now);
            let of = &mut frames[(shown >= decided_at) as usize];
            match of.last_mut() {
                Some(ms) if shown.fract() > 0.0 => *ms += each * (f - shown),
                _ => of.push(each * (f - shown)),
            }
            shown = f;
        }
        spent = 0.0;
    }
    for (what, f) in ["until decided", "after that"].iter().zip(&mut frames) {
        let n = f.len().max(1) as f64;
        let mean = f.iter().sum::<f64>() / n;
        let over = f.iter().filter(|ms| **ms > 6.5).count() as f64 / n;
        f.sort_by(f64::total_cmp);
        let q = |x: f64| f.get((f.len() as f64 * x) as usize).copied().unwrap_or(0.0);
        println!(
            "played, {what}: {} frames, mean {mean:.2} ms, median {:.2}, p95 {:.2}, max {:.2}, {:.0}% over 6.5",
            f.len(),
            q(0.5),
            q(0.95),
            q(1.0 - 1e-9),
            over * 100.0
        );
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |n: usize, or: &str| args.get(n).cloned().unwrap_or(or.into());
    let (tank, side, cell) = (arg(0, "hartmann"), arg(1, "front"), arg(2, "4"));
    let cell_mm: f32 = cell.parse().expect("cell size in mm");
    let facing = if side == "side" {
        Facing::Side
    } else {
        Facing::Front
    };
    let mut data = GameData::embedded();
    if std::env::var("NOFIRE").is_ok() {
        for m in &mut data.materials {
            (m.burns, m.detonates) = (None, None);
        }
    }
    let data = data;
    let def = data.tank(&tank).expect("no such tank");
    let section = def.section(facing);
    let at = V2::new(3000.0, 8.0);
    let rack = section.modules.iter();
    let mut rack = rack.filter(|m| m.kind == ModuleKind::AmmoRack);
    let (lo, hi) = rack.next().expect("it has no rack").shape.bbox();
    let setup = RangeSetup {
        terrain: Vec::new(),
        resolution: Resolution { cell_mm },
        plates: Vec::new(),
        dummies: section.dummies(facing, at),
        tanks: vec![TankSpec {
            tank: tank.clone(),
            facing,
            at,
            crew: Vec::new(),
        }],
    };
    let most_s: f64 = arg(3, "6").parse().expect("seconds");
    // (Straight at the rack from close by and very fast, so that it gets there.)
    let shot = DirectShot {
        velocity: 1500.0,
        direction_deg: 0.0,
        yaw_deg: 0.0,
        aim: (lo + hi) * 0.5 + at,
    };
    let mut cmd = shot.fire_command(&arg(4, "ap"));
    cmd.pos_mm.x = 400.0;
    let session = || {
        let mut s = Session::new(&data, SimParams::test_range(), &setup, 1);
        s.fire(&cmd);
        s
    };
    play(session(), most_s);
    let mut s = session();
    let sim = &mut s.sim;
    let (mut seen, mut frames, mut slow) = (0, Vec::new(), Vec::new());
    let mut worst_step = (0.0f64, 0.0);
    let mut laps = Laps {
        last: Instant::now(),
        s: [0.0; Part::ALL.len()],
    };
    let (mut fine, mut waves, mut contact, mut chunks) = (0, 0, 0, 0);
    let decided = |sim: &overmatch_core::Sim| sim.report.decided_at_s;
    while sim.time < most_s
        && (decided(sim).is_none() || sim.phase() != overmatch_core::SimPhase::Idle)
    {
        let under_way = decided(sim).is_none();
        let end = sim.time + if under_way { SLOW_FRAME_S } else { FRAME_S };
        let start = Instant::now();
        while sim.time < end {
            let one = Instant::now();
            laps.last = one;
            let dt = sim.step_probed(&mut laps);
            if !under_way && dt <= sim.dt_fine * 1.001 {
                fine += 1;
                waves += sim.any_mech_active() as usize;
                let mut b = sim.bodies.iter();
                contact += b.any(|b| b.alive && b.in_contact && !b.asleep && !b.exited) as usize;
                chunks += sim.grid.chunk_active.count();
            }
            let ms = one.elapsed().as_secs_f64() * 1e3;
            if ms > worst_step.0 {
                worst_step = (ms, sim.time);
            }
        }
        if under_way {
            laps.s = [0.0; Part::ALL.len()];
        }
        let ms = start.elapsed().as_secs_f64() * 1e3;
        if under_way { &mut slow } else { &mut frames }.push(ms);
        for e in &sim.events[seen..] {
            match &e.kind {
                EventKind::CookOff { .. }
                | EventKind::Ignited { .. }
                | EventKind::Explosion { .. }
                | EventKind::CrewState { .. }
                | EventKind::Outcome { .. } => {
                    println!("{:8.2} ms  {:?}", e.time * 1e3, e.kind)
                }
                _ => {}
            }
        }
        seen = sim.events.len();
    }
    println!("ends at {:.2} s in {:?}", sim.time, sim.phase());
    let state = sim.tank_state(0);
    for m in &state.modules {
        println!(
            "{:14}{:>10}{:6.0}%",
            m.kind.label(),
            m.condition.label(),
            m.lost * 100.0
        );
    }
    let crew: Vec<&str> = sim.crew.dummies.iter().map(|d| d.state.label()).collect();
    println!("crew: {crew:?}; cooked off: {}", sim.cooked_off(0));
    println!(
        "{} bodies, {} particles",
        sim.bodies.len(),
        sim.debris.len()
    );
    for (what, f) in [("shell under way", &mut slow), ("settling", &mut frames)] {
        let mean = f.iter().sum::<f64>() / f.len().max(1) as f64;
        f.sort_by(f64::total_cmp);
        let q = |x: f64| f.get((f.len() as f64 * x) as usize).copied().unwrap_or(0.0);
        println!(
            "{what}: {} frames, mean {mean:.2} ms, p95 {:.2}, max {:.2}",
            f.len(),
            q(0.95),
            f.last().copied().unwrap_or(0.0)
        );
    }
    println!(
        "settling: {fine} fine steps ({waves} with waves in {chunks} chunks, {contact} with a body in contact), {} steps in all",
        sim.steps
    );
    for p in Part::ALL {
        println!("{:>10}: {:8.3} s", format!("{p:?}"), laps.s[p as usize]);
    }
    println!(
        "slowest step {:.2} ms at {:.2} ms",
        worst_step.0,
        worst_step.1 * 1e3
    );
    println!("state {:016x}", sim.state_hash());
}
