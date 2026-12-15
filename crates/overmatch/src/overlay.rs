//! Screen-resolution line overlays: trajectory, tank, selection, tracer trail, labels
//! and the developer debug overlay.

use crate::render::{CamState, displayed, plate_eff};
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::{BodyKind, Shape};

fn outline(gizmos: &mut Gizmos, shape: &Shape, color: Color) {
    let pts: Vec<Vec2> = shape.outline().into_iter().map(v2).collect();
    if pts.len() > 1 {
        let mut closed = pts.clone();
        closed.push(pts[0]);
        gizmos.linestrip_2d(closed, color);
    }
}

#[derive(Resource, Default)]
pub struct Hover {
    pub world: Option<Vec2>,
    pub screen: Option<Vec2>,
    pub plate: Option<usize>,
}

pub fn draw(
    pal: Res<crate::palette::Palettes>,
    mut gizmos: Gizmos,
    range: Res<Range>,
    replay: Res<Replay>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    cam: Res<CamState>,
    hover: Res<Hover>,
) {
    let sim = displayed(&range, &replay);
    let cell = range.cell_mm() as f32;
    let px = cell / cam.ppc as f32 * cam.scale_factor; // mm per logical pixel
    let text = |g: &mut Gizmos, at: Vec2, s: &str, size_px: f32, color: Color| {
        g.text_2d(
            Isometry2d::from_translation(at),
            s,
            size_px * px,
            Vec2::ZERO,
            color,
        );
    };

    // Tank at the left edge (stylised; range is not to scale).
    let tank = Vec2::new(-220.0, 0.0);
    let hull = [
        tank + Vec2::new(-110.0, 8.0),
        tank + Vec2::new(120.0, 8.0),
        tank + Vec2::new(140.0, 60.0),
        tank + Vec2::new(-120.0, 60.0),
        tank + Vec2::new(-110.0, 8.0),
    ];
    let grey = Color::srgb(0.45, 0.5, 0.52);
    gizmos.linestrip_2d(hull, grey);
    let turret = [
        tank + Vec2::new(-60.0, 60.0),
        tank + Vec2::new(60.0, 60.0),
        tank + Vec2::new(45.0, 100.0),
        tank + Vec2::new(-50.0, 100.0),
        tank + Vec2::new(-60.0, 60.0),
    ];
    gizmos.linestrip_2d(turret, grey);
    let el = (range.gun.elevation_deg as f32).to_radians();
    let pivot = tank + Vec2::new(40.0, 82.0);
    let muzzle = pivot + Vec2::new(el.cos(), el.sin()) * 140.0;
    gizmos.line_2d(pivot, muzzle, grey);
    for k in 0..5 {
        gizmos.circle_2d(
            Isometry2d::from_translation(tank + Vec2::new(-80.0 + k as f32 * 45.0, 20.0)),
            14.0,
            Color::srgb(0.3, 0.33, 0.35),
        );
    }
    text(
        &mut gizmos,
        tank + Vec2::new(0.0, 140.0),
        &format!("{:.0} m", range.gun.range_m),
        13.0,
        Color::srgb(0.7, 0.75, 0.8),
    );

    // Trajectory across the window.
    match range.entry() {
        Some((entry, vel)) => {
            let d = vel * (1.0 / vel.len());
            let e = v2(entry);
            gizmos.line_2d(muzzle, e, Color::srgba(0.6, 0.6, 0.5, 0.25));
            let g = &sim.grid;
            let mut t = 0.0f64;
            let mut end = e;
            while t < 2400.0 {
                let p = entry + d * t;
                match g.cell_at(p.x, p.y) {
                    Some((i, j)) if g.mat[g.idx(i, j)] == overmatch_core::AIR => end = v2(p),
                    Some(_) => break,
                    None => {
                        if p.x > 10.0 {
                            break;
                        }
                    }
                }
                t += cell as f64 * 0.5;
            }
            let tr = pal.cur().trajectory;
            gizmos.line_2d(e, end, Color::srgba(tr.0, tr.1, tr.2, 0.55));
            let aim = Vec2::new(range.gun.aim_x_mm as f32, range.gun.aim_mm as f32);
            gizmos.cross_2d(
                Isometry2d::from_translation(aim),
                8.0 * px,
                Color::srgba(tr.0, tr.1, tr.2, 0.8),
            );
        }
        None => text(
            &mut gizmos,
            Vec2::new(200.0, 860.0),
            "trajectory misses the window",
            14.0,
            Color::srgb(1.0, 0.4, 0.3),
        ),
    }

    // Plates: selection and hover outlines.
    for (i, p) in range.setup.plates.iter().enumerate() {
        if Some(i) == range.selected {
            outline(&mut gizmos, &p.shape(), Color::srgb(0.3, 0.9, 1.0));
        } else if Some(i) == hover.plate {
            outline(&mut gizmos, &p.shape(), Color::srgba(0.6, 0.8, 0.9, 0.45));
        }
    }

    // Tracer trail (HDR head so it blooms slightly).
    if feel.trail.len() > 1 {
        let n = feel.trail.len();
        let pts = feel.trail.iter().enumerate().map(|(k, p)| {
            let a = k as f32 / n as f32;
            (*p, Color::linear_rgba(1.6 * a, 0.9 * a, 0.3 * a, a * 0.9))
        });
        gizmos.linestrip_gradient_2d(pts);
    }

    // Effective-armor labels.
    if settings.view == View::Armor && settings.label_all {
        let eff = plate_eff(sim, range.shot_dir());
        for (i, p) in sim.plates.iter().enumerate() {
            let name = range
                .data
                .material_id(&p.material)
                .map(|m| range.data.mat(m).short.clone())
                .unwrap_or_default();
            let ang = p
                .front_normal()
                .dot(range.shot_dir())
                .abs()
                .clamp(0.0, 1.0)
                .acos()
                .to_degrees();
            let s = format!(
                "{name} {:.0} mm @ {:.0} deg = {:.0} mm",
                p.thickness_mm, ang, eff[i]
            );
            text(
                &mut gizmos,
                v2(p.center) + Vec2::new(0.0, (p.height_mm * 0.5) as f32 + 18.0 * px),
                &s,
                12.0,
                Color::WHITE,
            );
        }
    }

    if settings.debug_overlay {
        let g = &sim.grid;
        // Surface normals.
        let step = (8.0 / cell).ceil().max(1.0) as usize;
        for j in (0..g.h).step_by(step) {
            for i in (0..g.w).step_by(step) {
                let k = g.idx(i, j);
                if g.mat[k] != overmatch_core::AIR && (g.nx[k] != 0.0 || g.ny[k] != 0.0) {
                    let c = v2(g.center_mm(i, j));
                    gizmos.line_2d(
                        c,
                        c + Vec2::new(g.nx[k], g.ny[k]) * cell * 2.5,
                        Color::srgba(0.4, 1.0, 0.5, 0.6),
                    );
                }
            }
        }
        for b in sim.bodies.iter().filter(|b| b.alive && !b.exited) {
            let com = v2(b.com_world());
            gizmos.arrow_2d(com, com + v2(b.vel) * 0.12, Color::srgb(1.0, 0.3, 0.9));
            if b.kind == BodyKind::Chunk || !b.primary {
                let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
                for c in b.cells.iter().filter(|c| c.alive) {
                    lo = lo.min(Vec2::new(c.a as f32, c.b as f32));
                    hi = hi.max(Vec2::new(c.a as f32, c.b as f32));
                }
                let mid = (lo + hi) * 0.5;
                let size = hi - lo + Vec2::splat(cell);
                let rot = Rot2::radians(b.angle as f32);
                let centre = v2(b.pos) + rot * mid;
                gizmos.rect_2d(
                    Isometry2d::new(centre, rot),
                    size,
                    Color::srgb(1.0, 0.8, 0.2),
                );
            }
        }
    }
}
