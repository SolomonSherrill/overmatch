//! The mouse on the drawing board.

use super::doc::{Handle, Part};
use super::snap::{Snap, joint};
use super::{Editor, Hold, ORIGIN, Tool};
use crate::overlay::Hover;
use crate::state::*;
use crate::ui::act::Ctx;
use bevy::prelude::*;
use overmatch_core::V2;
use overmatch_core::tank::Outline;

/// How close to a handle or joint the mouse has to be, logical pixels.
const REACH: f32 = 9.0;

impl Editor {
    /// The part under the mouse: not a track or wheel, which come from the running gear.
    pub fn under(&self, hover: &Hover) -> Option<Part> {
        let seat = hover.dummy.map(|d| Part::Seat(d.0));
        let modules = &self.doc.section().modules;
        let made = |p: &Part| matches!(*p, Part::Module(i) if modules.get(i).is_some_and(|m| m.kind.is_gear()));
        seat.or(hover.tank.map(|t| Editor::part(t.1)).filter(|p| !made(p)))
    }
}

/// What the mouse does this frame.
pub struct Press {
    pub down: bool,
    pub held: bool,
    /// No snapping, more than one part.
    pub shift: bool,
}

/// Left button on the board. `mm` is a logical pixel in mm.
pub fn mouse(ctx: &mut Ctx, hover: &Hover, press: Press, mm: f32) {
    let Some(world) = hover.world else { return };
    let at = from_v2(world) - ORIGIN;
    let reach = (REACH * mm) as f64;
    let snap = if press.shift {
        Snap::OFF
    } else {
        ctx.editor.snap
    };
    let corner = |ctx: &Ctx| {
        let joints = ctx.editor.doc.joints();
        (!press.shift).then(|| joint(&joints, at, reach)).flatten()
    };
    let n = ctx.editor.doc.section().crew.len();
    let under = ctx
        .editor
        .under(hover)
        .filter(|p| !matches!(p, Part::Seat(i) if *i >= n));
    if press.down {
        ctx.editor.let_go();
        let tool = ctx.editor.tool.clone();
        let spot = corner(ctx).unwrap_or_else(|| snap.point(at));
        match tool {
            Tool::Select => select(ctx, at, reach, under, press.shift),
            Tool::Brush => {
                if let Some(p) = under {
                    ctx.paint(p);
                }
            }
            Tool::Plate | Tool::Arc | Tool::Module(_) => {
                ctx.editor.hold = Some(Hold::New(spot));
            }
            Tool::Polygon => {
                let closing = ctx.editor.points.first();
                if closing.is_some_and(|f| (*f - at).len() <= reach) {
                    close_polygon(ctx);
                } else {
                    ctx.editor.points.push(spot);
                }
            }
            Tool::Seat(role) => {
                let pose = ctx.range.data.crew.poses.first();
                let pose = pose.map_or(String::new(), |p| p.id.clone());
                ctx.edit(|d| {
                    d.add_seat(&role, &pose, spot);
                    Ok(())
                });
                ctx.editor.tool = Tool::Select;
            }
        }
        return;
    }
    let Some(hold) = ctx.editor.hold.clone() else {
        return;
    };
    if press.held {
        match hold {
            Hold::Pull(h) => {
                let corner = corner(ctx);
                ctx.edit(|d| {
                    d.pull(h, at, corner, &snap);
                    Ok(())
                });
            }
            Hold::Axis => ctx.editor.doc.axis = snap.point(at).x,
            Hold::Move {
                from,
                ref was,
                moved,
            } => {
                if moved || (at - from).len() > 0.5 * reach {
                    let Some(&first) = ctx.editor.doc.picked.first() else {
                        ctx.editor.let_go();
                        return;
                    };
                    if !moved {
                        ctx.editor.hold = Some(Hold::Move {
                            from,
                            was: was.clone(),
                            moved: true,
                        });
                    }
                    ctx.edit(|d| {
                        let facing = d.facing;
                        *d.tank.section_mut(facing) = (**was).clone();
                        let old = d.reference(first);
                        let want = old + at - from;
                        let joints = d.joints();
                        let on = joint(&joints, want, reach).filter(|_| !press.shift);
                        d.shift_picked(on.unwrap_or_else(|| snap.point(want)) - old);
                        Ok(())
                    });
                }
            }
            Hold::New(_) | Hold::Slider => {}
        }
    }
    if !press.held {
        if let Hold::New(from) = hold {
            let to = new_end(&ctx.editor.tool, from, at, corner(ctx), &snap);
            ctx.editor.hold = None;
            finish(ctx, from, to);
        }
        ctx.editor.hold = None;
        ctx.editor.doc.settle();
    }
}

/// Where something new ends that is drawn from `from` to the mouse.
pub fn new_end(tool: &Tool, from: V2, at: V2, corner: Option<V2>, snap: &Snap) -> V2 {
    corner.unwrap_or_else(|| match tool {
        Tool::Plate => snap.end(from, at),
        _ => snap.point(at),
    })
}

/// What a new plate, arc or module drawn from `from` to `to` looks like. (An arc: from its
/// centre to the middle of its outer face.)
pub fn new_outline(tool: &Tool, from: V2, to: V2) -> Option<Outline> {
    const MM: f64 = 30.0;
    let d = to - from;
    if d.len() < 2.0 * super::doc::PIECE_LENGTH.0 {
        return None;
    }
    match tool {
        Tool::Plate => Some(Outline::Plate { from, to, mm: MM }),
        Tool::Arc => {
            let deg = d.angle().to_degrees().round();
            let radius = d.len().round();
            Some(Outline::Arc {
                center: from,
                radius,
                mm: MM.min(radius),
                start_deg: deg - 45.0,
                end_deg: deg + 45.0,
            })
        }
        Tool::Module(_) => {
            let corners = [from, V2::new(to.x, from.y), to, V2::new(from.x, to.y)];
            let flat = d.x.abs() < 10.0 || d.y.abs() < 10.0;
            (!flat).then(|| Outline::Polygon(corners.to_vec()))
        }
        _ => None,
    }
}

fn finish(ctx: &mut Ctx, from: V2, to: V2) {
    let tool = ctx.editor.tool.clone();
    let Some(outline) = new_outline(&tool, from, to) else {
        return;
    };
    let fill = ctx.editor.fill.clone();
    ctx.edit(|d| {
        match tool {
            Tool::Module(kind) => d.add_module(kind, from, to),
            _ => d.add_piece(outline, fill),
        }
        Ok(())
    });
    // (Plates come in rows; anything else is adjusted first.)
    if tool != Tool::Plate {
        ctx.editor.tool = Tool::Select;
    }
}

/// Make a block of the corners clicked so far.
pub fn close_polygon(ctx: &mut Ctx) {
    let points = std::mem::take(&mut ctx.editor.points);
    if points.len() < 3 {
        ctx.feel.say("a block needs three corners at least");
        return;
    }
    let fill = ctx.editor.fill.clone();
    let solid = matches!(fill, overmatch_core::tank::Fill::Solid(_));
    if !solid {
        ctx.feel
            .say("layers need a plate or an arc: this block is plain armor steel");
    }
    let plain = overmatch_core::tank::Fill::Solid("rha".into());
    ctx.edit(|d| {
        d.add_piece(Outline::Polygon(points), if solid { fill } else { plain });
        Ok(())
    });
    ctx.editor.tool = Tool::Select;
}

fn select(ctx: &mut Ctx, at: V2, reach: f64, under: Option<Part>, shift: bool) {
    // A handle first: it can be outside of the part.
    let handles = ctx.editor.doc.handles();
    let near = handles
        .into_iter()
        .map(|(h, p)| (h, (p - at).len()))
        .filter(|h| h.1 <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((h, _)) = near {
        match h {
            Handle::Corner(i) if shift => ctx.edit(|d| {
                d.remove_corner(i);
                Ok(())
            }),
            Handle::Between(i) => {
                ctx.editor.hold = Some(Hold::Pull(Handle::Corner(i + 1)));
                ctx.edit(|d| {
                    d.split(i);
                    Ok(())
                });
            }
            h => ctx.editor.hold = Some(Hold::Pull(h)),
        }
        return;
    }
    if (at.x - ctx.editor.doc.axis).abs() <= reach && at.y < 2.0 * reach && under.is_none() {
        ctx.editor.hold = Some(Hold::Axis);
        return;
    }
    let doc = &mut ctx.editor.doc;
    match under {
        None if !shift => doc.picked.clear(),
        None => {}
        Some(p) if shift => match doc.picked.iter().position(|q| *q == p) {
            Some(k) => drop(doc.picked.remove(k)),
            None => doc.picked.push(p),
        },
        Some(p) if !doc.picked.contains(&p) => doc.picked = vec![p],
        Some(_) => {}
    }
    if let Some(p) = under
        && doc.picked.contains(&p)
    {
        // (What the mouse took leads the way.)
        doc.picked.retain(|q| *q != p);
        doc.picked.insert(0, p);
        let was = Box::new(doc.section().clone());
        ctx.editor.hold = Some(Hold::Move {
            from: at,
            was,
            moved: false,
        });
    }
}
