//! Text for the overlays: the debug text (O), performance (F3), and what is under the mouse.

use crate::canvas::Canvas;
use crate::overlay::Hover;
use crate::player::Player;
use crate::predict::Prediction;
use crate::state::*;
use overmatch_core::V2;
use overmatch_core::outcome::InteractionKind;
use overmatch_core::recording::{Motion, SETTLING, SLOW, heat_kelvin, stress_mpa};
use overmatch_core::tank::{Fill, Origin, owner};

/// Solid `n` of tank `t`: the piece of armor or module it belongs to.
pub fn part_name(range: &Range, t: usize, n: usize) -> String {
    let from = range
        .section(t)
        .and_then(|s| Some(s.solids(&range.data).get(n)?.from));
    from.map_or("a part that is gone".into(), |f| origin_name(range, t, f))
}

fn origin_name(range: &Range, t: usize, part: Origin) -> String {
    let name = range.section(t).and_then(|s| match part {
        Origin::Armor(i) => Some(s.armor.get(i)?.name.clone()),
        Origin::Module(i) => Some(s.modules.get(i)?.kind.label().to_string()),
    });
    name.unwrap_or_default()
}

/// What to say in the Armor view about the part of tank `t` under the mouse.
fn part_text(range: &Range, t: usize, part: Origin) -> String {
    let name = origin_name(range, t, part);
    let Origin::Armor(i) = part else {
        return name;
    };
    let Some(p) = range.section(t).and_then(|s| s.armor.get(i)) else {
        return name;
    };
    let dir = range.shot_dir();
    let mut s = format!("{name}\n{}", fill_name(range, &p.fill));
    if let (Some(mm), Some(n)) = (p.outline.mm(), p.normal()) {
        let deg = n.dot(dir).abs().clamp(0.0, 1.0).acos().to_degrees();
        s += &format!("\nnominal {mm:.0} mm\nangle vs shot {deg:.1} deg");
    }
    s + &format!("\neffective {:.0} mm", p.effective_mm(&range.data, dir))
}

pub fn fill_name(range: &Range, fill: &Fill) -> String {
    match fill {
        Fill::Solid(id) => super::panels::material_name(range, id),
        Fill::Recipe(id) => {
            let r = range.data.recipe(id);
            r.map_or_else(|| id.clone(), |r| r.name.clone())
        }
    }
}

fn plate_name(range: &Range, number: u16) -> String {
    if let Some((t, n)) = owner::tank(number) {
        return part_name(range, t, n);
    }
    match owner::plate(number).and_then(|i| range.setup.plates.get(i)) {
        Some(p) => {
            let m = range
                .data
                .material_id(&p.material)
                .map(|m| range.data.mat(m).name.clone())
                .unwrap_or_default();
            format!(
                "plate {number} ({m} {:.0} mm @ {:.0} deg)",
                p.thickness_mm, p.angle_deg
            )
        }
        None => format!("plate {number}"),
    }
}

fn report(range: &Range, player: &Player) -> String {
    let (Some(r), Some(take)) = (player.report(), player.shown()) else {
        return String::new();
    };
    let Some(outcome) = r.outcome else {
        return if player.scene.bodies.iter().any(|b| b.primary) {
            "shot in flight...".into()
        } else {
            String::new()
        };
    };
    let mut s = format!(
        "{}SHOT REPORT: {}\n",
        if player.replay.is_some() {
            "[REPLAY] "
        } else {
            ""
        },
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
            plate_name(range, it.owner),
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
    for c in &r.crew {
        let crew = &range.data.crew;
        let spec = range.setup.dummies.get(c.dummy as usize - 1);
        let role = spec
            .and_then(|d| crew.role(&d.role))
            .map_or("?", |r| &r.name);
        s += &format!(
            "\n  dummy {} ({role}) {}: {} hits, {:.1} kJ",
            c.dummy,
            c.state.label(),
            c.hits,
            c.energy_j * 1e-3
        );
        let parts = c
            .parts
            .iter()
            .filter_map(|(p, c)| Some(format!("{} {}", crew.part_name(spec?, *p), c.label())));
        let parts: Vec<String> = parts.collect();
        if !parts.is_empty() {
            s += &format!("\n    {}", parts.join(", "));
        }
    }
    match take.verified {
        Some(true) => s += "\nreplay re-simulated from seed + inputs: identical (full state)",
        Some(false) => s += "\nWARNING: replay diverged",
        None => {}
    }
    s
}

pub fn perf(clock: &Clock, times: &DrawTimes, player: &Player, canvas: &Canvas) -> String {
    let mb = player
        .take
        .as_ref()
        .map_or(0.0, |t| t.rec.bytes as f64 / 1e6);
    let lead = &player.lead;
    format!(
        "frame {:.2} ms ({:.0} fps)   paint {:.2} ms   bodies {:.2} ms   {:.0} kB to the GPU\nsim {} {:.2} s ahead of the display   recording {mb:.0} MB\nleast lead during the impact {}   waited for the sim {}x, {:.0} ms\nsim time {:.4} ms   {:?}   picture {:.0} MB, texture {:.0} MB",
        clock.frame_ms,
        1000.0 / clock.frame_ms.max(0.01),
        times.paint_ms,
        times.mesh_ms,
        times.sent as f64 / 1024.0,
        if player.computing() {
            "running,"
        } else {
            "done,"
        },
        player.ahead_s(),
        lead.least_s
            .map_or("-".into(), |s| format!("{:.0} ms", s * 1e3)),
        lead.stalls,
        lead.stalled_s * 1e3,
        player.scene.time * 1e3,
        player.scene.motion.unwrap_or(Motion::Idle),
        canvas.bytes() as f64 / 1e6,
        canvas.texture_bytes() as f64 / 1e6,
    )
}

/// Everything about the setup, the clock and the last shot, as text.
pub fn status(
    range: &Range,
    player: &Player,
    settings: &Settings,
    clock: &Clock,
    frames: &FrameTimes,
    canvas: &Canvas,
) -> String {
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
    match range.plate().map(|i| (i, &range.setup.plates[i])) {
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
    // What the speed setting means: sim time per display second.
    let k = clock.speed.factor();
    st += &format!(
        "view {}   speed {}{} = {} of sim per s while the shell flies, {} after it   now {}/s   display pixels {pixels}\nsim {}",
        settings.view.label(),
        clock.speed.label(),
        if clock.paused { " PAUSED" } else { "" },
        sim_time(SLOW * k),
        sim_time(SETTLING * k),
        if clock.paused {
            "0 s".to_string()
        } else {
            sim_time(player.frame().map_or(SETTLING, |f| f.rate) * k)
        },
        frames.note(range.setup.resolution)
    );
    let report = report(range, player);
    if report.is_empty() {
        st
    } else {
        format!("{st}\n\n{report}")
    }
}

/// What is added about the armor that a shot fired now would hit.
fn odds_line(prediction: &Prediction) -> String {
    let odds = prediction.line();
    odds.map_or(String::new(), |o| format!("\nif you fire now: {o}"))
}

/// What is under the mouse on the range.
pub fn under_mouse(
    range: &Range,
    player: &Player,
    settings: &Settings,
    hover: &Hover,
    prediction: &Prediction,
) -> String {
    let scene = &player.scene;
    let figures = crate::dolls::figures(range, player);
    if let Some((k, i)) = hover.dummy
        && let Some(f) = figures.get(k)
    {
        let crew = &range.data.crew;
        let part = overmatch_core::BodyPart::ALL[i];
        let role = crew.role(&f.look.spec.role).map_or("?", |r| &r.name);
        return format!(
            "dummy {}: {role}, {}\n{}: {}",
            k + 1,
            f.look.state.label(),
            crew.part_name(&f.look.spec, part),
            f.look.conditions[i].map_or("?", |c| c.label())
        );
    }
    let mut ht = String::new();
    if let Some(w) = hover.world
        && let Some(k) = scene.cell_at(w.x, w.y).filter(|_| scene.w > 0)
    {
        let c = scene.look(k);
        if settings.view == View::Armor {
            let plates = &range.setup.plates;
            if let Some((t, part)) = hover.tank {
                ht = part_text(range, t, part);
                let armor = match part {
                    Origin::Armor(i) => range.section(t).and_then(|s| s.armor.get(i)),
                    Origin::Module(_) => None,
                };
                let at = range.setup.tanks[t].at;
                if armor.is_some_and(|p| range.is_aimed_at(&p.outline.shape(), at)) {
                    ht += &odds_line(prediction);
                }
            } else if let Some(p) = owner::plate(c.owner)
                .and_then(|i| plates.get(i))
                .or(hover.plate.and_then(|i| plates.get(i)))
            {
                let dir = range.shot_dir();
                let cosv = p.front_normal().dot(dir).abs().clamp(0.0, 1.0);
                let m = range
                    .data
                    .material_id(&p.material)
                    .map(|m| range.data.mat(m).name.clone())
                    .unwrap_or_default();
                let origin = from_v2(w) - dir * 1000.0;
                let owner = Some(c.owner).filter(|&o| o > 0);
                let los = scene.los_thickness(origin, dir, 2000.0, owner);
                ht = format!(
                    "{m}\nnominal {:.0} mm\nangle vs shot {:.1} deg\neffective {:.0} mm (t / cos)\nalong this line now {:.0} mm",
                    p.thickness_mm,
                    cosv.acos().to_degrees(),
                    p.effective_mm(dir),
                    los
                );
                if range.is_aimed_at(&p.shape(), V2::ZERO) {
                    ht += &odds_line(prediction);
                }
            }
        } else if !scene.is_air(k) {
            ht = format!(
                "{}\nintegrity {:.0}%\n{:.0} C\nstress {:.0} MPa",
                range.data.mat(c.mat).name,
                c.sound() * 100.0,
                heat_kelvin(scene.heat(k)) - 273.15,
                stress_mpa(scene.stress(k))
            );
        }
    }
    ht
}

/// A span of sim time, in the unit that reads best (s, ms or µs).
pub fn sim_time(s: f64) -> String {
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
