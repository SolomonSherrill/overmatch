//! Frame-time benchmarks: fixed, scripted moments run in the real game and timed frame by frame.
//!
//! `cargo frames all` runs every moment at both cell sizes and prints a table; `cargo frames
//! cookoff` runs one moment at both, `cargo frames cookoff fine` at one. (`cargo frames` is the
//! game in the `play` profile with `bench` and these words as its arguments; see
//! .cargo/config.toml.) Each run is a process of its own with a window below the others, without
//! the focus and without vsync, so that a frame takes as long as its work and no longer. Every
//! frame of the moment counts: the average and the 95th percentile are what the table shows, in
//! ms. Native only: it starts processes and leaves when it is done.
//!
//! The moments, in the order of the performance brief: a shell in contact (penetrating, stopped,
//! ricocheting, glancing), a level at rest while aiming (the aim marker and the prediction at
//! work), a whole AP penetration from firing to the end of playback, an APHE burst inside a tank,
//! a cook-off, the cinematic shot, panning and zooming over a level's backdrop, the Stress and
//! Damage views, and a busy test range (a dozen plates and a crew of four).

use crate::cinematic::Cine;
use crate::state::*;
use crate::ui::act::{Act, Ctx};
use bevy::prelude::*;
use overmatch_core::recording::Motion;
use overmatch_core::setup::Fire;
use overmatch_core::{EventKind, Resolution, SavedSetup};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What one moment is: its name on the command line, and what it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    /// AP just getting through 80 mm of RHA at 30 degrees.
    Penetrate,
    /// AP stopped in 150 mm of RHA.
    Stop,
    /// AP against 80 mm at 60 degrees: a long sliding contact.
    Ricochet,
    /// AP glancing off 60 mm at 75 degrees.
    Glance,
    /// A level at rest, the aim moving twice a second.
    Aiming,
    /// APHE through a Sherman's side, bursting inside.
    Aphe,
    /// APCR from 100 m into a Panzer IV's ammo rack, at night.
    CookOff,
    /// The cinematic shot of a level.
    Cinematic,
    /// The camera moving over a level and its backdrop.
    Pan,
    /// AP into a Panzer IV's nose, in the Stress view.
    Stress,
    /// ... and in the Damage view.
    Damage,
    /// The busy range: twelve plates and four dummies, one shot through some of them.
    Busy,
}

impl Moment {
    pub const ALL: [Moment; 12] = [
        Moment::Penetrate,
        Moment::Stop,
        Moment::Ricochet,
        Moment::Glance,
        Moment::Aiming,
        Moment::Aphe,
        Moment::CookOff,
        Moment::Cinematic,
        Moment::Pan,
        Moment::Stress,
        Moment::Damage,
        Moment::Busy,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Moment::Penetrate => "penetrate",
            Moment::Stop => "stop",
            Moment::Ricochet => "ricochet",
            Moment::Glance => "glance",
            Moment::Aiming => "aiming",
            Moment::Aphe => "aphe",
            Moment::CookOff => "cookoff",
            Moment::Cinematic => "cinematic",
            Moment::Pan => "pan",
            Moment::Stress => "stress",
            Moment::Damage => "damage",
            Moment::Busy => "busy",
        }
    }

    fn named(s: &str) -> Option<Moment> {
        Moment::ALL.into_iter().find(|m| m.name() == s)
    }

    /// The saved setup it starts from, if it is one.
    fn setup(self) -> Option<(&'static str, Option<&'static str>)> {
        macro_rules! setup {
            ($f:literal) => {
                include_str!(concat!("../../overmatch_core/examples/setups/", $f, ".ron"))
            };
        }
        Some(match self {
            Moment::Penetrate => (setup!("medium"), None),
            Moment::Stop => (setup!("thick"), None),
            Moment::Ricochet => (setup!("steep"), None),
            Moment::Glance => (setup!("glancing"), None),
            Moment::Aphe => (setup!("sherman_side"), Some("aphe")),
            Moment::Stress | Moment::Damage => (setup!("hartmann_front"), None),
            Moment::Busy => (setup!("busy"), None),
            _ => return None,
        })
    }

    /// The parts of it that are timed on their own, besides the whole of it.
    fn parts(self) -> &'static [Part] {
        match self {
            Moment::Penetrate | Moment::Stop | Moment::Ricochet | Moment::Glance => {
                &[Part::Contact, Part::Shot]
            }
            Moment::Aphe | Moment::Stress | Moment::Damage => &[Part::Shot, Part::Contact],
            Moment::CookOff => &[Part::Fire, Part::Shot],
            Moment::Cinematic => &[Part::Cine],
            Moment::Busy => &[Part::Shot, Part::Rest],
            Moment::Aiming | Moment::Pan => &[Part::All],
        }
    }
}

/// Which frames of a moment a figure is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// All of them.
    All,
    /// Firing to the end of playback.
    Shot,
    /// Frames showing contact (the recording's Impact motion).
    Contact,
    /// Frames with something burning.
    Fire,
    /// While the cinematic shot plays.
    Cine,
    /// Before firing.
    Rest,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Part::All => "all",
            Part::Shot => "shot",
            Part::Contact => "contact",
            Part::Fire => "fire",
            Part::Cine => "cinematic",
            Part::Rest => "at rest",
        }
    }
}

/// One frame: how long it took (the time to the next), how much of that the main thread's update
/// took, and what was on screen.
#[derive(Clone, Copy, Default)]
struct Sample {
    /// From this frame to the next (at most as fast as the display goes).
    ms: f64,
    /// The work of the frame: the main thread's or the render thread's, whichever took longer.
    work_ms: f64,
    main_ms: f64,
    render_ms: f64,
    paint_ms: f64,
    fired: bool,
    contact: bool,
    burning: bool,
    cine: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// Set the range up.
    Start,
    /// Waiting for the world to be ready, and then for the first frames (shaders and the first
    /// upload) to pass.
    Warm {
        since: Option<f64>,
    },
    /// Being timed, since `t` (real seconds).
    Timed {
        t: f64,
    },
    Done,
}

/// A moment being run (one cell size).
#[derive(Resource)]
pub struct Bench {
    moment: Moment,
    cell_mm: f32,
    stage: Stage,
    frames: Vec<Sample>,
    /// What the frame now being drawn shows; its time is known at the start of the next.
    pending: Option<Sample>,
    frame_start: Option<Instant>,
    /// When the frame before began: frames begin at most at the display's 120 Hz, whether or
    /// not the window is held to it (a hidden or covered window is, a visible one is not), so
    /// that each frame always shows the same span of time.
    paced: Option<Instant>,
    fired_at: Option<f64>,
    /// Since when the shot has looked over.
    over_since: Option<f64>,
    /// Something has moved on screen since the shot (the cinematic moment: the cinematic shot
    /// has started).
    seen_moving: bool,
    next_aim: f64,
    aim_up: bool,
    explosions: usize,
    stalls_before: u32,
    /// Aiming: how long the level's first prediction took, from the moment it could start, s.
    predict_s: Option<f64>,
}

/// Longest a moment is timed for, s (real time).
const MOST_S: f64 = 30.0;
/// Time the warm-up takes once the world is ready, s.
const WARM_S: f64 = 1.5;
/// The longest the aiming moment waits for its first prediction, s.
const PREDICT_MOST_S: f64 = 180.0;
/// Timed while aiming, while panning, and at rest before a shot, s.
const AIMING_S: f64 = 10.0;
const PAN_S: f64 = 8.0;
const REST_S: f64 = 2.0;
/// The shot is over once nothing has moved on screen for this long, s.
const STILL_S: f64 = 0.5;
/// The cinematic moment gives up if the cinematic shot has not started this long after firing, s.
const CINE_START_MOST_S: f64 = 5.0;

/// The cell sizes, by the names on the command line.
fn cells(arg: Option<&str>) -> Option<Vec<f32>> {
    let all = Resolution::PRESETS.iter();
    match arg {
        None | Some("both") => Some(all.map(|p| p.1).collect()),
        Some(s) => {
            let named = all
                .clone()
                .find(|p| p.0.eq_ignore_ascii_case(s))
                .map(|p| p.1);
            named
                .or_else(|| s.parse().ok().filter(|mm| all.clone().any(|p| p.1 == *mm)))
                .map(|mm| vec![mm])
        }
    }
}

fn args() -> Vec<String> {
    std::env::args().skip(1).collect()
}

/// Is this a timed run of one moment? Its window opens below the others and without the focus.
pub fn wanted() -> bool {
    let a = args();
    a.first().is_some_and(|a| a == "bench") && a.len() == 4 && a[3] == "--one"
}

/// The moment this process times, if it is one.
pub fn from_args() -> Option<Bench> {
    if !wanted() {
        return None;
    }
    let a = args();
    let moment = Moment::named(&a[1])?;
    let cell_mm = a[2].parse().ok()?;
    Some(Bench {
        moment,
        cell_mm,
        stage: Stage::Start,
        frames: Vec::new(),
        pending: None,
        frame_start: None,
        paced: None,
        fired_at: None,
        over_since: None,
        seen_moving: false,
        next_aim: 0.0,
        aim_up: true,
        explosions: 0,
        stalls_before: 0,
        predict_s: None,
    })
}

/// `bench <moment|all> [fine|standard|both]`: run each moment at each cell size in a process of
/// its own, and print the table. True if that is what was asked for (and done).
pub fn run_all() -> bool {
    let a = args();
    if a.first().is_none_or(|a| a != "bench") || wanted() {
        return false;
    }
    let usage = "usage: bench <moment|all> [fine|standard|both]; moments: ";
    let names: Vec<&str> = Moment::ALL.iter().map(|m| m.name()).collect();
    let moments: Vec<Moment> = match a.get(1).map(String::as_str) {
        None | Some("all") => Moment::ALL.to_vec(),
        Some(s) => match Moment::named(s) {
            Some(m) => vec![m],
            None => {
                eprintln!("{usage}{}", names.join(", "));
                std::process::exit(2);
            }
        },
    };
    let Some(cells) = cells(a.get(2).map(String::as_str)) else {
        eprintln!("{usage}{}", names.join(", "));
        std::process::exit(2);
    };
    let exe = std::env::current_exe().expect("where the game is");
    let mut rows = Vec::new();
    for m in &moments {
        for &cell in &cells {
            eprintln!("bench: {} at {cell} mm...", m.name());
            let out = std::process::Command::new(&exe)
                .args(["bench", m.name(), &cell.to_string(), "--one"])
                .output();
            match out {
                Ok(o) if o.status.success() => {
                    let text = String::from_utf8_lossy(&o.stdout);
                    for line in text.lines().filter_map(|l| l.strip_prefix("bench-result ")) {
                        eprintln!("  {line}");
                        rows.push(line.to_string());
                    }
                }
                Ok(o) => {
                    let err = String::from_utf8_lossy(&o.stderr);
                    let tail: Vec<&str> = err.lines().rev().take(15).collect();
                    eprintln!("bench: {} at {cell} mm failed ({}):", m.name(), o.status);
                    for l in tail.into_iter().rev() {
                        eprintln!("  {l}");
                    }
                    rows.push(format!("{} {cell} failed", m.name()));
                }
                Err(e) => {
                    eprintln!("bench: cannot start the game: {e}");
                    std::process::exit(1);
                }
            }
        }
    }
    println!();
    println!(
        "{:<10} {:>4} {:<10} {:>6} {:>8} {:>8} {:>8} {:>9} {:>9}  note",
        "moment",
        "mm",
        "frames of",
        "frames",
        "avg ms",
        "p95 ms",
        "max ms",
        "shown avg",
        "shown p95"
    );
    println!(
        "(ms of work per frame: the main thread's or the render thread's, whichever is longer; \"shown\" is the time between frames on screen, which vsync holds at one refresh or more)"
    );
    for r in rows {
        println!("{r}");
    }
    true
}

/// Time the render thread spends on a frame, less the wait for the window's next picture.
#[derive(Default)]
struct Rendered {
    start: Option<Instant>,
    wait_from: Option<Instant>,
    wait: Duration,
    last_ms: f64,
}

#[derive(Resource, Clone, Default)]
struct RenderClock(Arc<Mutex<Rendered>>);

impl RenderClock {
    fn with(&self, f: impl FnOnce(&mut Rendered)) {
        f(&mut self.0.lock().expect("the render clock"));
    }
}

/// Time this moment in `app`.
pub fn add(app: &mut App, bench: Bench) {
    use bevy::render::view::window::prepare_windows;
    use bevy::render::{Render, RenderApp, RenderSystems};
    let clock = RenderClock::default();
    app.insert_resource(crate::autorun::AutoRun::quiet())
        .insert_resource(bench)
        .insert_resource(clock.clone())
        .add_systems(First, begin)
        .add_systems(Last, end_main)
        .add_systems(Update, tick.after(crate::prefs::keep));
    if let Some(render) = app.get_sub_app_mut(RenderApp) {
        render.insert_resource(clock).add_systems(
            Render,
            (
                (|c: Res<RenderClock>| {
                    c.with(|r| (r.start, r.wait) = (Some(Instant::now()), Duration::ZERO))
                })
                .in_set(RenderSystems::ExtractCommands),
                (|c: Res<RenderClock>| c.with(|r| r.wait_from = Some(Instant::now())))
                    .in_set(RenderSystems::PrepareViews)
                    .before(prepare_windows),
                (|c: Res<RenderClock>| {
                    c.with(|r| {
                        if let Some(f) = r.wait_from.take() {
                            r.wait += f.elapsed();
                        }
                    })
                })
                .in_set(RenderSystems::PrepareViews)
                .after(prepare_windows),
                (|c: Res<RenderClock>| {
                    c.with(|r| {
                        if let Some(s) = r.start.take() {
                            r.last_ms = s.elapsed().saturating_sub(r.wait).as_secs_f64() * 1e3;
                        }
                    })
                })
                .in_set(RenderSystems::PostCleanup),
            ),
        );
    }
}

/// Mark the start of a frame's work on the main thread...
fn begin(bench: Option<ResMut<Bench>>) {
    if let Some(mut b) = bench {
        if let Some(last) = b.paced {
            let next = last + std::time::Duration::from_secs_f64(1.0 / 120.0);
            // (Sleep for most of it; the last bit is too short for the system's sleep.)
            let left = next.saturating_duration_since(Instant::now());
            if left > std::time::Duration::from_millis(1) {
                std::thread::sleep(left - std::time::Duration::from_millis(1));
            }
            while Instant::now() < next {
                std::hint::spin_loop();
            }
        }
        let now = Instant::now();
        b.paced = Some(now);
        b.frame_start = Some(now);
    }
}

/// ... and its end. (What the render thread does with it comes after.)
fn end_main(bench: Option<ResMut<Bench>>, clock: Res<RenderClock>) {
    let Some(mut b) = bench else { return };
    let main_ms = b
        .frame_start
        .map_or(0.0, |s| s.elapsed().as_secs_f64() * 1e3);
    let mut render_ms = 0.0;
    clock.with(|r| render_ms = r.last_ms);
    if let Some(s) = &mut b.pending {
        s.main_ms = main_ms;
        // (The render thread's last frame: the one before this, which it works on meanwhile.)
        s.render_ms = render_ms;
        s.work_ms = main_ms.max(render_ms);
    }
}

/// Move the moment on: set it up, warm up, run its script, and time each frame.
pub fn tick(
    mut ctx: Ctx,
    bench: Option<ResMut<Bench>>,
    real: Res<Time<Real>>,
    cine: Res<Cine>,
    draw: Res<DrawTimes>,
    prediction: Res<crate::predict::Prediction>,
) {
    let Some(mut b) = bench else { return };
    let b = &mut *b;
    let t = real.elapsed_secs_f64();
    // The frame before this one is over: it took the time since.
    if let Some(mut s) = b.pending.take() {
        s.ms = real.delta_secs_f64() * 1e3;
        b.frames.push(s);
    }
    match b.stage {
        Stage::Start => {
            start(b, &mut ctx);
            b.stage = Stage::Warm { since: None };
        }
        Stage::Warm { since } => match since {
            None if ctx.player.ready() => b.stage = Stage::Warm { since: Some(t) },
            // (Aiming: the first prediction is timed too, the aim held still until it is done.)
            Some(s) if b.moment == Moment::Aiming && b.predict_s.is_none() => {
                if prediction.done || t - s >= PREDICT_MOST_S {
                    b.predict_s = Some(t - s);
                    b.stage = Stage::Warm { since: Some(t) };
                }
            }
            Some(s) if t - s >= WARM_S => {
                b.stage = Stage::Timed { t };
                b.next_aim = t;
                b.stalls_before = ctx.player.total_stalls + ctx.player.lead.stalls;
                if !matches!(b.moment, Moment::Aiming | Moment::Pan | Moment::Busy) {
                    fire(b, &mut ctx, t);
                }
            }
            _ => {}
        },
        Stage::Timed { t: t0 } => {
            script(b, &mut ctx, t, t0, &cine);
            if t - t0 >= MOST_S {
                b.stage = Stage::Done;
            }
        }
        Stage::Done => {}
    }
    if let Stage::Timed { .. } = b.stage {
        let shown = ctx.player.frame().map(|f| f.motion);
        for e in &ctx.player.news {
            if matches!(
                e.kind,
                EventKind::Explosion { .. } | EventKind::CookOff { .. }
            ) {
                b.explosions += 1;
            }
        }
        b.pending = Some(Sample {
            ms: 0.0,
            work_ms: 0.0,
            main_ms: 0.0,
            render_ms: 0.0,
            paint_ms: draw.paint_ms,
            fired: b.fired_at.is_some(),
            contact: shown == Some(Motion::Impact),
            burning: ctx.player.scene.burning,
            cine: cine.holds(),
        });
    }
    if b.stage == Stage::Done {
        report(b, &ctx);
        ctx.run(Act::Quit);
        // (Nothing more is timed.)
        b.stage = Stage::Done;
        b.pending = None;
    }
}

/// Set the range (or the level) up for the moment.
fn start(b: &mut Bench, ctx: &mut Ctx) {
    let res = Resolution { cell_mm: b.cell_mm };
    ctx.settings.cell_mm = b.cell_mm;
    if let Some((text, shell)) = b.moment.setup() {
        let s = SavedSetup::from_ron(text).expect("a benchmark setup");
        let (s, _) = s.opened();
        let r = &mut *ctx.range;
        r.setup = s.range;
        r.setup.resolution = res;
        r.seed = s.seed;
        match s.fire {
            Fire::Gun(gun) => r.gun = gun,
            Fire::Direct(d) => (r.gun.aim_x_mm, r.gun.aim_mm) = (d.aim.x, d.aim.y),
        }
        let id = shell.unwrap_or(&s.shell);
        r.shell_idx = r
            .data
            .shells
            .iter()
            .position(|d| d.id == id)
            .expect("the shell");
        r.selected = None;
        r.solve_aim();
        r.rebuild(&mut ctx.player);
        ctx.settings.view = match b.moment {
            Moment::Stress => View::Stress,
            Moment::Damage => View::Damage,
            _ => View::Normal,
        };
        return;
    }
    match b.moment {
        Moment::CookOff => {
            // As in canvas::tests::drawing_a_cook_off: the Panzer IV alone, at night.
            let r = &mut *ctx.range;
            r.setup.resolution = res;
            r.setup.plates.clear();
            r.selected = None;
            ctx.settings.backdrop = Some("night".into());
            ctx.place_tank("hartmann", Vec2::new(6000.0, 1000.0));
            let r = &mut *ctx.range;
            let s = r.section(0).expect("the tank").clone();
            let at = r.setup.tanks[0].at;
            let rack = (s.modules.iter())
                .find(|m| m.kind == overmatch_core::tank::ModuleKind::AmmoRack)
                .expect("an ammo rack");
            let (lo, hi) = rack.shape.bbox();
            r.shell_idx = r.data.shells.iter().position(|s| s.id == "apcr").unwrap();
            r.gun.range_m = 100.0;
            r.gun.aim_x_mm = at.x + 0.5 * (lo.x + hi.x);
            r.gun.aim_mm = at.y + lo.y + 0.4 * (hi.y - lo.y);
            r.solve_aim();
        }
        Moment::Aiming | Moment::Cinematic | Moment::Pan => {
            ctx.range.setup.resolution = res;
            let levels = &ctx.attacker.levels.levels;
            let n = levels
                .iter()
                .position(|l| l.id == "tiger_front")
                .expect("the level");
            let a = &mut *ctx.attacker;
            // (Its gun opens only once the levels before it are won: on a fresh save it would
            // stay in the test range, and the cinematic shot never played here.)
            a.open_all();
            a.begin(n, &mut ctx.range, &mut ctx.player);
            assert_eq!(
                a.screen,
                crate::attacker::Screen::Level,
                "the level did not open"
            );
            ctx.cam.automatic();
            let level = &a.levels.levels[n];
            let shells = level.shells(&ctx.range.data);
            let price =
                |s: &&&overmatch_core::ShellDef| overmatch_core::attack::price(&ctx.range.data, s);
            let cheapest = shells
                .iter()
                .min_by_key(price)
                .expect("a shell for the gun");
            let id = cheapest.id.clone();
            ctx.run(Act::Buy(id));
        }
        _ => unreachable!(),
    }
}

fn fire(b: &mut Bench, ctx: &mut Ctx, t: f64) {
    b.fired_at = Some(t);
    ctx.run(Act::Fire);
}

/// What happens while the moment is timed, and when it ends.
fn script(b: &mut Bench, ctx: &mut Ctx, t: f64, t0: f64, cine: &Cine) {
    let dt = t - t0;
    match b.moment {
        Moment::Aiming => {
            if t >= b.next_aim {
                b.next_aim = t + 0.5;
                b.aim_up = !b.aim_up;
                ctx.run(Act::Aim(if b.aim_up { 40.0 } else { -40.0 }));
            }
            if dt >= AIMING_S {
                b.stage = Stage::Done;
            }
        }
        Moment::Pan => {
            // Across and back at about a screen a second, zooming in and out on the way.
            let cell = ctx.range.cell_mm() as f32;
            let px = ctx.cam.window.x * (1.0 / 120.0);
            let way = if dt < PAN_S * 0.5 { -1.0 } else { 1.0 };
            ctx.cam.pan(Vec2::new(way * px, 0.0), cell);
            let step = (dt / (PAN_S / 8.0)) as i32;
            let want = crate::render::zoomed(
                ctx.cam.fit_ppc,
                [0, 1, 2, 1, 0, -1, 0, 1][step.clamp(0, 7) as usize],
            );
            if want != ctx.cam.ppc {
                let about = ctx.cam.at;
                ctx.cam.zoom_to(want, about, cell);
            }
            if dt >= PAN_S {
                b.stage = Stage::Done;
            }
        }
        Moment::Busy if b.fired_at.is_none() => {
            if dt >= REST_S {
                fire(b, ctx, t);
            }
        }
        // Over once the cinematic shot has played and let go of the camera. (Not a fixed time
        // after firing: its first frame can be late, and the moment then recorded nothing.)
        Moment::Cinematic => {
            b.seen_moving |= cine.holds();
            let waited = b.fired_at.is_some_and(|f| t - f > CINE_START_MOST_S);
            if !cine.holds() && (b.seen_moving || waited) {
                b.stage = Stage::Done;
            }
        }
        _ => {
            // Over once nothing has moved on screen for a while and the sim is done.
            let motion = ctx.player.frame().map(|f| f.motion);
            let still = matches!(motion, Some(Motion::Idle | Motion::Cooling) | None);
            if !still {
                b.seen_moving = true;
            }
            if b.seen_moving && still && !ctx.player.computing() {
                let since = *b.over_since.get_or_insert(t);
                if t - since >= STILL_S {
                    b.stage = Stage::Done;
                }
            } else {
                b.over_since = None;
            }
        }
    }
}

fn report(b: &Bench, ctx: &Ctx) {
    let stalls = ctx.player.total_stalls + ctx.player.lead.stalls - b.stalls_before;
    let mut note = format!("stalls {stalls}");
    if let Some(s) = b.predict_s {
        note += &format!(", prediction {s:.1} s");
    }
    if b.moment == Moment::Aphe || b.moment == Moment::CookOff {
        note += &format!(", blasts and cook-offs {}", b.explosions);
    }
    if let Some(o) = ctx.player.report().and_then(|r| r.outcome) {
        note += &format!(", {o:?}");
    }
    let timed: Vec<&Sample> = b.frames.iter().collect();
    let total = timed.iter().map(|s| s.ms).sum::<f64>() / 1e3;
    if total >= MOST_S {
        note += ", cut at 30 s";
    }
    for &part in b.moment.parts() {
        let of: Vec<&Sample> = timed
            .iter()
            .copied()
            .filter(|s| match part {
                Part::All => true,
                Part::Shot => s.fired,
                Part::Contact => s.contact,
                Part::Fire => s.burning,
                Part::Cine => s.cine,
                Part::Rest => !s.fired,
            })
            .collect();
        let stat = |f: fn(&Sample) -> f64| {
            let mut v: Vec<f64> = of.iter().map(|s| f(s)).collect();
            v.sort_by(f64::total_cmp);
            let avg = v.iter().sum::<f64>() / v.len().max(1) as f64;
            let at = |q: f64| {
                v.get(((v.len().max(1) - 1) as f64 * q).round() as usize)
                    .copied()
                    .unwrap_or(0.0)
            };
            (avg, at(0.95), at(1.0))
        };
        let (avg, p95, _) = stat(|s| s.ms);
        let (wavg, wp95, wmax) = stat(|s| s.work_ms);
        let (_, mp95, _) = stat(|s| s.main_ms);
        let (_, rp95, _) = stat(|s| s.render_ms);
        let (pavg, _, _) = stat(|s| s.paint_ms);
        println!(
            "bench-result {:<10} {:>4} {:<10} {:>6} {wavg:>8.2} {wp95:>8.2} {wmax:>8.2} {avg:>9.2} {p95:>9.2}  main p95 {mp95:.2}, render p95 {rp95:.2}, paint {pavg:.2}, {note}",
            b.moment.name(),
            b.cell_mm,
            part.name(),
            of.len(),
        );
    }
}
