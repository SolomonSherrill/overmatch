//! Lines over the drawing board: what is picked and its handles, what is being drawn, the
//! mirror line and the line of sight at the mouse.

use super::doc::{Handle, Part};
use super::mouse::{new_end, new_outline};
use super::snap::joint;
use super::{Editor, Hold, ORIGIN, Tool};
use crate::overlay::{Hover, outline};
use crate::palette::Palettes;
use crate::render::Shapes;
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::tank::shifted;
use overmatch_core::{Shape, V2};

fn dashed(lines: &mut Shapes, a: Vec2, b: Vec2, color: Color, width: f32, px: f32) {
    let (way, long) = ((b - a).normalize_or_zero(), a.distance(b));
    let dash = 8.0 * px;
    let mut t = 0.0;
    while t < long {
        let end = (t + dash).min(long);
        lines.line((a + way * t, color), (a + way * end, color), width);
        t += 2.0 * dash;
    }
}

fn square(lines: &mut Shapes, at: Vec2, half: f32, color: Color) {
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let c = color.to_linear().to_f32_array();
    lines.quad(corners.map(|(x, y)| at + half * Vec2::new(x, y)), [c; 4]);
}

/// `px` is a logical pixel in mm, `width` that of a line.
pub fn draw(
    lines: &mut Shapes,
    editor: &Editor,
    range: &Range,
    hover: &Hover,
    pal: &Palettes,
    px: f32,
    width: f32,
) {
    let cols = &pal.file.scene;
    let ui = &pal.file.ui;
    let faded = |c: crate::palette::Rgb, a: f32| Color::srgba(c.0, c.1, c.2, a);
    let (brass, white) = (ui.brass.color(), ui.white.color());
    let doc = &editor.doc;
    let s = doc.section();
    let place = |p: V2| v2(p + ORIGIN);
    let show = |lines: &mut Shapes, shape: &Shape, color: Color| {
        outline(lines, &shifted(shape, ORIGIN), color, width);
    };
    let shape_of = |p: Part| match p {
        Part::Armor(i) => Some(s.armor.get(i)?.outline.shape()),
        Part::Module(i) => Some(s.modules.get(i)?.shape.clone()),
        Part::Seat(_) => None,
    };
    let top = range.params.window_h_mm;

    // The ground, and the line mirrors go by.
    let axis = place(V2::new(doc.axis, 0.0));
    let faint = faded(ui.white, 0.25);
    dashed(lines, axis, Vec2::new(axis.x, top), faint, width, px);
    square(
        lines,
        axis + Vec2::Y * 8.0 * px,
        5.0 * px,
        faded(ui.white, 0.6),
    );

    for shape in s.modules.iter().flat_map(|m| m.shapes()) {
        show(lines, &shape, faded(cols.label, 0.5));
    }
    let under = Editor::under(hover);
    if let Some(shape) = under.and_then(shape_of) {
        show(lines, &shape, faded(cols.hover, 0.6));
    }
    for shape in doc.picked.iter().filter_map(|&p| shape_of(p)) {
        show(lines, &shape, brass);
    }
    for &p in &doc.picked {
        if let Part::Seat(_) = p {
            let at = place(doc.reference(p));
            let w = 250.0;
            lines.line(
                (at - Vec2::X * w, brass),
                (at + Vec2::X * w, brass),
                2.0 * width,
            );
        }
    }

    // Copies an array would make.
    if let Some(a) = &editor.array
        && let Some(step) = doc.array_step(a)
    {
        for n in 1..a.count {
            for shape in doc.picked.iter().filter_map(|&p| shape_of(p)) {
                let copy = shifted(&shape, step * n as f64);
                show(lines, &copy, faded(ui.brass, 0.6));
            }
        }
    }

    for (h, p) in doc.handles() {
        let between = matches!(h, Handle::Between(_));
        let (half, color) = if between {
            (3.0, faded(ui.white, 0.6))
        } else {
            (5.0, white)
        };
        square(lines, place(p), (half + 1.5) * px, Color::BLACK);
        square(lines, place(p), half * px, color);
    }

    let Some(world) = hover.world else { return };
    let at = from_v2(world) - ORIGIN;
    let reach = (9.0 * px) as f64;
    let corner = joint(&doc.joints(), at, reach);
    let drawing = matches!(
        editor.tool,
        Tool::Plate | Tool::Polygon | Tool::Arc | Tool::Module(_) | Tool::Seat(_)
    );
    // Where something new starts or ends.
    if drawing {
        let spot = corner.unwrap_or_else(|| editor.snap.point(at));
        let half = if corner.is_some() { 5.0 } else { 3.0 };
        square(lines, place(spot), half * px, brass);
    }
    if let Some(Hold::New(from)) = editor.hold {
        let to = new_end(&editor.tool, from, at, corner, &editor.snap);
        if let Some(o) = new_outline(&editor.tool, from, to) {
            show(lines, &o.shape(), brass);
        }
        lines.line((place(from), brass), (place(to), brass), width);
    }
    if !editor.points.is_empty() {
        let next = corner.unwrap_or_else(|| editor.snap.point(at));
        let all: Vec<Vec2> = editor
            .points
            .iter()
            .chain([&next])
            .map(|&p| place(p))
            .collect();
        for pair in all.windows(2) {
            lines.line((pair[0], brass), (pair[1], brass), width);
        }
        for &p in &all {
            square(lines, p, 4.0 * px, brass);
        }
    }

    // The line of sight whose sum the readout shows.
    if !drawing && editor.hold.is_none() {
        let y = world.y;
        let end = Vec2::new(range.params.window_w_mm, y);
        dashed(
            lines,
            Vec2::new(0.0, y),
            end,
            faded(ui.white, 0.3),
            width,
            px,
        );
    }
}
