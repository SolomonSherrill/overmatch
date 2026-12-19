//! Screen-resolution line overlays: the marker where the shell comes in, the aim line,
//! selection, tracer trail, labels and the developer debug overlay.
//!
//! Gizmos always draw over everything else. So whatever can meet a shell or chunk (aim line,
//! plate outlines, tracer) is drawn in a layer of its own under the bodies instead; gizmos
//! are for the text and the debug overlay.

use crate::canvas::Canvas;
use crate::palette::Rgb;
use crate::player::Player;
use crate::render::{CamState, LineMesh, Shapes, effective};
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::plane::PAGE;
use overmatch_core::tank::{Origin, shifted};
use overmatch_core::{BodyKind, Shape};

pub fn outline(lines: &mut Shapes, shape: &Shape, color: Color, width: f32) {
    let pts: Vec<Vec2> = shape.outline().into_iter().map(v2).collect();
    for (k, &p) in pts.iter().enumerate() {
        let next = pts[(k + 1) % pts.len()];
        lines.line((p, color), (next, color), width);
    }
}

/// The edge marker (`edge`): a chevron where the shot comes in, going `way`, and the range post
/// under it, in whole blocks of the screen's pixel grid. `colour` is the chevron's.
fn edge_marker(
    lines: &mut Shapes,
    cam: &CamState,
    cell: f32,
    (at, way): (Vec2, Vec2),
    range_m: f64,
    colour: Rgb,
    cols: &crate::palette::SceneCols,
) {
    use crate::edge::Bit;
    let (origin, size) = crate::aim::grid(cam, cell);
    let entry = ((at - origin) / size).floor().as_ivec2();
    let ground = (-origin.y / size).floor() as i32;
    for (b, bit) in crate::edge::layout(entry, way, ground, &crate::edge::label(range_m)) {
        let (rgb, alpha) = match bit {
            Bit::Shadow => (Rgb(0.0, 0.0, 0.0), 0.45),
            Bit::Chevron => (colour, 1.0),
            Bit::Post => (cols.post, 1.0),
            Bit::Face => (cols.sign, 1.0),
            Bit::Frame | Bit::Figure => (cols.sign_ink, 1.0),
        };
        let col = Color::srgba(rgb.0, rgb.1, rgb.2, alpha)
            .to_linear()
            .to_f32_array();
        let lo = origin + b.as_vec2() * size;
        let corners = [
            lo,
            lo + Vec2::X * size,
            lo + Vec2::splat(size),
            lo + Vec2::Y * size,
        ];
        lines.quad(corners, [col; 4]);
    }
}

/// Muzzle flash at the marker: a few hot blocks thrown forward. `strength` falls from 1.
fn flash(lines: &mut Shapes, at: Vec2, way: Vec2, px: f32, strength: f32) {
    let side = way.perp();
    let size = 6.0 * px;
    for (n, (along, across, heat)) in [
        (0.0, 0.0, 6.0),
        (1.0, 0.0, 5.0),
        (2.0, 0.0, 3.5),
        (3.0, 0.0, 2.0),
        (1.0, 1.0, 2.5),
        (1.0, -1.0, 2.5),
        (2.0, 1.0, 1.4),
        (2.0, -1.0, 1.4),
        (4.0, 0.0, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        // (The outer ones go first.)
        if strength < n as f32 * 0.08 {
            continue;
        }
        let c = at + (way * along + side * across) * size * 2.0;
        let h = heat * strength;
        let color = [h, 0.55 * h, 0.2 * h, 1.0];
        let r = Vec2::splat(size);
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        lines.quad(corners.map(|(x, y)| c + r * Vec2::new(x, y)), [color; 4]);
    }
}

/// Flash of an explosion: hot blocks all round, the outer ones gone first. `cell` in mm.
fn blast_flash(lines: &mut Shapes, at: Vec2, size: f32, strength: f32, cell: f32) {
    const BLOCKS: i32 = 5;
    let side = ((size / BLOCKS as f32 / cell).round().max(1.0)) * cell;
    for y in -BLOCKS..=BLOCKS {
        for x in -BLOCKS..=BLOCKS {
            let out = Vec2::new(x as f32, y as f32).length() / BLOCKS as f32;
            let h = 6.0 * (strength - out * 0.9);
            if h <= 0.05 {
                continue;
            }
            // (Its edge fades into what is behind it.)
            let color = [h, 0.6 * h, 0.25 * h, h.min(1.0)];
            let c = at + Vec2::new(x as f32, y as f32) * side;
            let r = 0.5 * side;
            let corners = [(-r, -r), (r, -r), (r, r), (-r, r)];
            lines.quad(corners.map(|(x, y)| c + Vec2::new(x, y)), [color; 4]);
        }
    }
}

#[derive(Resource, Default)]
pub struct Hover {
    pub world: Option<Vec2>,
    pub screen: Option<Vec2>,
    pub plate: Option<usize>,
    /// Dummy, and which of its parts.
    pub dummy: Option<(usize, usize)>,
    /// Tank, and which of its parts.
    pub tank: Option<(usize, Origin)>,
    /// Piece of terrain.
    pub terrain: Option<usize>,
}

pub fn draw(
    pal: Res<crate::palette::Palettes>,
    mut gizmos: Gizmos,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    cam: Res<CamState>,
    canvas: Res<Canvas>,
    hover: Res<Hover>,
    editor: Res<crate::editor::Editor>,
    attacker: Res<crate::attacker::Attacker>,
    line_mesh: Res<LineMesh>,
    (prediction, aim_marker, cine): (
        Res<crate::predict::Prediction>,
        Res<crate::aim::AimMarker>,
        Option<Res<crate::cinematic::Cine>>,
    ),
    damage: Res<crate::damage::Damage>,
    mut outlines: ResMut<crate::damage::Outlines>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let mut lines = Shapes::default();
    let scene = &player.scene;
    let cols = &pal.file.scene;
    let faded = |c: Rgb, a: f32| Color::srgba(c.0, c.1, c.2, a);
    let cell = range.cell_mm() as f32;
    let px = cell / cam.ppc * cam.scale_factor; // mm per logical pixel
    let width = 2.0 * cell / cam.ppc; // two screen pixels, as the gizmos have
    let text = |g: &mut Gizmos, at: Vec2, s: &str, size_px: f32, color: Color| {
        g.text_2d(
            Isometry2d::from_translation(at),
            s,
            size_px * px,
            Vec2::ZERO,
            color,
        );
    };

    // Where the shell comes in, and from there its line to the aim point.
    let white = pal.file.ui.white;
    match range.entry() {
        _ if editor.is_open() => {
            crate::editor::draw::draw(&mut lines, &editor, &range, &hover, &pal, px, width);
        }
        // (Nobody aims from the menus; the cinematic shot shows the gun itself.)
        _ if attacker.in_menus() || cine.as_ref().is_some_and(|c| c.shows()) => {}
        Some((entry, vel)) => {
            let at = v2(entry);
            let way = v2(vel).normalize_or(Vec2::X);
            let ui = &pal.file.ui;
            // (No marker while a shot plays: see aim::update.)
            let playing = player.playing_shot();
            let missed = !playing && aim_marker.contact.is_some_and(|c| !c.met.is_target());
            let edge = if missed { ui.miss } else { white };
            let range_m = range.gun.range_m;
            edge_marker(&mut lines, &cam, cell, (at, way), range_m, edge, cols);
            // The aim marker: to the first thing the shot meets, and on to the aim point.
            let aim = Vec2::new(range.gun.aim_x_mm as f32, range.gun.aim_mm as f32);
            // (The ring is white in a view that paints with a green like it.)
            let green_view = pal.file.ramps.of(settings.view);
            let sight = match green_view
                .iter()
                .any(|&c| crate::aim::greenish(c, ui.sight))
            {
                true => white,
                false => ui.sight,
            };
            let colours = [white, sight, ui.miss];
            let tag = (!playing).then(|| {
                crate::aim::draw(
                    &mut lines,
                    &cam,
                    cell,
                    &aim_marker,
                    aim,
                    &range.setup.terrain,
                    colours,
                )
            });
            if let Some((hit, words)) = tag.flatten() {
                // Its tag, up and to the left of where it meets something, as on the board.
                let size = 12.0;
                let half = Vec2::new(
                    0.5 * 0.6 * size * words.chars().count() as f32 + 8.0,
                    0.5 * size + 4.0,
                ) * px;
                let centre = hit + Vec2::new(-120.0, 58.0) * px + Vec2::new(half.x, -half.y);
                let rect = |lines: &mut Shapes, h: Vec2, c: Rgb| {
                    let col = c.color().to_linear().to_f32_array();
                    let (lo, hi) = (centre - h, centre + h);
                    let corners = [lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)];
                    lines.quad(corners, [col; 4]);
                };
                rect(&mut lines, half + Vec2::splat(px), Rgb(0.0, 0.0, 0.0));
                rect(&mut lines, half, ui.miss_line);
                rect(&mut lines, half - Vec2::splat(px), ui.miss_tag);
                text(&mut gizmos, centre, &words, size, ui.miss.color());
            }
        }
        None => text(
            &mut gizmos,
            cam.at,
            "the shot passes the range by",
            14.0,
            cols.warning.color(),
        ),
    }
    if let Some((at, way)) = feel.muzzle.filter(|_| feel.flash > 0.02) {
        flash(&mut lines, at, way, px, feel.flash);
    }
    for &(at, size, strength) in &feel.blasts {
        blast_flash(&mut lines, at, size, strength, cell);
    }

    // Plates: selection and hover outlines.
    for (i, p) in range.setup.plates.iter().enumerate() {
        if Some(Pick::Plate(i)) == range.selected {
            outline(&mut lines, &p.shape(), pal.file.ui.brass.color(), width);
        } else if Some(i) == hover.plate {
            outline(&mut lines, &p.shape(), faded(cols.hover, 0.45), width);
        }
    }

    // Terrain: selection and hover outlines.
    for (t, piece) in range.setup.terrain.iter().enumerate() {
        let color = if Some(Pick::Terrain(t)) == range.selected {
            pal.file.ui.brass.color()
        } else if Some(t) == hover.terrain {
            faded(cols.hover, 0.45)
        } else {
            continue;
        };
        for shape in piece.outlines() {
            outline(&mut lines, &shape, color, width);
        }
    }

    // Tanks: what is inside, always; the armor when selected or under the mouse.
    for (t, spec) in range.setup.tanks.iter().enumerate() {
        // (On the drawing board the editor does that.)
        let Some(section) = range.section(t).filter(|_| !editor.is_open()) else {
            continue;
        };
        let chosen = Some(Pick::Tank(t)) == range.selected;
        let under = hover.tank.filter(|h| h.0 == t).map(|h| h.1);
        // (The Damage view has outlines of its own.) From the cells as they are now: a piece
        // that has moved or come off takes its outline along.
        let plain = settings.view != View::Damage;
        let parts = scene.module_parts(t).iter().enumerate();
        for (n, part) in parts.filter(|_| plain) {
            let lit = under == Some(Origin::Module(part.index));
            let color = faded(cols.label, if lit { 0.9 } else { 0.5 });
            outlines.draw(&mut lines, scene, (t, n), color, width);
        }
        for (i, p) in section.armor.iter().enumerate() {
            let color = if chosen {
                pal.file.ui.brass.color()
            } else if under == Some(Origin::Armor(i)) {
                faded(cols.hover, 0.45)
            } else {
                continue;
            };
            let shape = shifted(&p.outline.shape(), spec.at);
            outline(&mut lines, &shape, color, width);
        }
    }

    if settings.view == View::Damage && !editor.is_open() {
        let mut label = |at: Vec2, s: &str, color: Color| {
            text(&mut gizmos, at + Vec2::Y * 12.0 * px, s, 12.0, color);
        };
        crate::damage::draw(
            &damage,
            &mut outlines,
            &mut lines,
            &mut label,
            &range,
            &player,
            &pal,
            width,
        );
    }
    crate::dolls::outlines(&mut lines, &range, &player, &hover, &pal, width);

    // Tracer trail (HDR head so it blooms slightly).
    if feel.trail.len() > 1 {
        let n = feel.trail.len();
        let at = |k: usize| {
            let a = k as f32 / n as f32;
            let color = Color::linear_rgba(1.6 * a, 0.9 * a, 0.3 * a, a * 0.9);
            (feel.trail[k], color)
        };
        for k in 1..n {
            lines.line(at(k - 1), at(k), width);
        }
    }
    lines.show(&mut meshes, &line_mesh.0);

    // Effective-armor labels.
    if settings.view == View::Armor && settings.label_all {
        let eff = effective(&range).plates;
        let odds = prediction.line();
        let aimed = odds.as_ref().and_then(|_| range.first_in_the_way());
        for (i, p) in range.setup.plates.iter().enumerate() {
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
            let mut s = format!(
                "{name} {:.0} mm @ {:.0} deg = {:.0} mm",
                p.thickness_mm, ang, eff[i]
            );
            if let Some(odds) = odds.as_ref().filter(|_| aimed == Some(Target::Plate(i))) {
                s += &format!(", this shot: {odds}");
            }
            text(
                &mut gizmos,
                v2(p.center) + Vec2::new(0.0, (p.height_mm * 0.5) as f32 + 18.0 * px),
                &s,
                12.0,
                cols.label.color(),
            );
        }
    }

    if settings.view == View::Armor && settings.label_all {
        let dir = range.shot_dir();
        for (t, spec) in range.setup.tanks.iter().enumerate() {
            for p in range.section(t).iter().flat_map(|s| &s.armor) {
                let s = format!("{:.0}", p.effective_mm(&range.data, dir));
                let at = v2(p.middle() + spec.at);
                text(&mut gizmos, at, &s, 12.0, cols.label.color());
            }
        }
    }

    if settings.debug_overlay {
        // Surface normals.
        let step = (8.0 / cell).ceil().max(1.0) as usize;
        for c in canvas.chunks_in_view(scene) {
            for k in c * PAGE..(c + 1) * PAGE {
                let (i, j) = scene.ij(k);
                if i % step != 0 || j % step != 0 {
                    continue;
                }
                if let Some((nx, ny)) = scene.look(k).normal() {
                    let c = Vec2::new(i as f32 + 0.5, j as f32 + 0.5) * cell;
                    gizmos.line_2d(
                        c,
                        c + Vec2::new(nx, ny) * cell * 2.5,
                        faded(cols.debug_normal, 0.6),
                    );
                }
            }
        }
        for b in &scene.bodies {
            let com = v2(b.com_world());
            gizmos.arrow_2d(com, com + v2(b.vel) * 0.12, cols.debug_velocity.color());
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
                gizmos.rect_2d(Isometry2d::new(centre, rot), size, cols.debug_box.color());
            }
        }
    }
}
