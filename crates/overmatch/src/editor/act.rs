//! What the buttons and keys do while the editor is open.

use super::doc::{
    Array, COUNT, Doc, GAP, PIECE_LENGTH, PIECE_MM, Part, RADIUS, blank, plate_angle, short,
    stretch_plate, turn_plate,
};
use super::snap::{ANGLE, GRIDS};
use super::{Editor, Leaving, Tool};
use crate::ui::act::{Act, Ctx, Dim};
use overmatch_core::tank::{Fill, Outline};

impl Ctx<'_> {
    /// Change the tank on the board. What would not be a tank any more is not done.
    pub fn edit(&mut self, f: impl FnOnce(&mut Doc) -> Result<(), String>) {
        let held = self.editor.hold.is_some();
        self.edit_on(held, f);
    }

    /// The same; with `held` the change goes on until `Doc::settle`.
    fn edit_on(&mut self, held: bool, f: impl FnOnce(&mut Doc) -> Result<(), String>) {
        let doc = &mut self.editor.doc;
        let done = doc
            .change(f)
            .and_then(|()| doc.tank.validate(&self.range.data));
        match done {
            Err(e) => {
                doc.give_up();
                self.editor.hold = None;
                self.feel.say(e);
            }
            Ok(()) if !held => doc.settle(),
            Ok(()) => {}
        }
    }

    /// A size of what is picked on the board, or of the array being set up.
    pub fn board_value(&self, dim: Dim) -> Option<f64> {
        let a = self.editor.array;
        match dim {
            Dim::Count => return Some(a?.count as f64),
            Dim::Gap => return Some(a?.gap),
            _ => {}
        }
        outline_value(&self.editor.doc.piece()?.outline, dim)
    }

    pub fn set_on_board(&mut self, dim: Dim, v: f64) {
        if let Some(a) = &mut self.editor.array {
            match dim {
                Dim::Count => a.count = v.clamp(COUNT.0, COUNT.1).round() as usize,
                Dim::Gap => a.gap = v.clamp(GAP.0, GAP.1),
                _ => {}
            }
            return;
        }
        if self.board_value(dim).is_none_or(|now| now == v) {
            return;
        }
        self.edit(|doc| {
            if let Some(p) = doc.piece_mut() {
                set_outline(&mut p.outline, dim, v);
            }
            Ok(())
        });
    }

    /// Leaving the tank on the board for something else: is that all right? If there are
    /// unsaved changes it takes asking twice.
    fn may_leave(&mut self, for_what: Leaving) -> bool {
        let ask = self.editor.doc.unsaved() || matches!(for_what, Leaving::Delete(_));
        if !ask || self.editor.warned.as_ref() == Some(&for_what) {
            self.editor.warned = None;
            return true;
        }
        self.feel.say(match &for_what {
            Leaving::Delete(_) => "once more to delete this tank for good",
            _ => "there are unsaved changes: once more to drop them",
        });
        self.editor.warned = Some(for_what);
        false
    }

    fn put_on_board(&mut self, tank: overmatch_core::TankDef) {
        self.editor.drop_tool();
        let version = self.editor.doc.version + 1;
        self.editor.doc = Doc::new(tank);
        self.editor.doc.version = version;
        self.cam.automatic();
    }

    /// Do something in the editor. False: it means the same there as on the range.
    pub fn run_in_editor(&mut self, act: &Act) -> bool {
        let leaving = matches!(act, Act::NewTank | Act::OpenTank(_) | Act::DeleteTank);
        if !leaving {
            self.editor.warned = None;
        }
        self.editor.let_go();
        match act {
            // The same everywhere.
            Act::HideUi
            | Act::Open(_)
            | Act::Close
            | Act::View(_)
            | Act::Type(_)
            | Act::Resolution(_)
            | Act::Pixels
            | Act::Palette(_)
            | Act::Home
            | Act::Flag(_)
            | Act::Gore(_)
            | Act::Editor(_)
            | Act::Go(_)
            | Act::Quit => return false,
            Act::EditTab(t) => self.editor.tab = *t,
            Act::Tool(t) => {
                self.editor.drop_tool();
                self.editor.tool = t.clone();
            }
            Act::Part(id) => {
                self.ui.part = Some(id.clone());
                self.take_brush(Fill::Solid(id.clone()));
            }
            Act::Recipe(id) => self.take_brush(Fill::Recipe(id.clone())),
            Act::Cut(f) => {
                self.editor.drop_tool();
                self.editor.doc.show(*f);
            }
            Act::SnapGrid => {
                let snap = &mut self.editor.snap;
                let now = GRIDS.iter().position(|&g| g == snap.grid).unwrap_or(0);
                snap.grid = GRIDS[(now + 1) % GRIDS.len()];
            }
            Act::SnapAngle => {
                let snap = &mut self.editor.snap;
                snap.angle = if snap.angle > 0.0 { 0.0 } else { ANGLE };
            }
            Act::Undo => {
                self.editor.drop_tool();
                self.editor.doc.undo();
            }
            Act::Redo => {
                self.editor.drop_tool();
                self.editor.doc.redo();
            }
            Act::Deselect => {
                self.editor.array = None;
                self.editor.doc.picked.clear();
            }
            Act::Mirror | Act::Duplicate | Act::Array | Act::Delete
                if self.editor.doc.picked.is_empty() =>
            {
                self.feel.say("pick something first");
            }
            Act::Mirror => self.edit(|d| {
                d.mirror();
                Ok(())
            }),
            Act::Duplicate => self.edit(|d| {
                d.duplicate();
                Ok(())
            }),
            Act::Delete => self.edit(|d| {
                d.remove_picked();
                Ok(())
            }),
            Act::Array => {
                self.editor.array = match self.editor.array {
                    Some(_) => None,
                    None => Some(Array::default()),
                };
            }
            Act::ArrayWay(behind) => {
                if let Some(a) = &mut self.editor.array {
                    a.behind = *behind;
                }
            }
            Act::MakeArray => {
                if let Some(a) = self.editor.array.take() {
                    self.edit(|d| {
                        d.array(&a);
                        Ok(())
                    });
                }
            }
            Act::Group(g) => self.edit(|d| {
                d.piece_mut().into_iter().for_each(|p| p.group = *g);
                Ok(())
            }),
            Act::ModuleKind(kind) => self.edit(|d| {
                d.module_mut().into_iter().for_each(|m| m.kind = *kind);
                Ok(())
            }),
            Act::Role(id) => self.edit(|d| {
                d.seat_mut().into_iter().for_each(|s| s.role = id.clone());
                Ok(())
            }),
            Act::Pose(id) => self.edit(|d| {
                d.seat_mut().into_iter().for_each(|s| s.pose = id.clone());
                Ok(())
            }),
            Act::Change(dim, by) => {
                if let Some(v) = self.board_value(*dim) {
                    self.set_on_board(*dim, v + by);
                }
            }
            Act::SaveTank => {
                let editor = &mut *self.editor;
                let saved = editor.save(&mut self.range);
                let name = &editor.doc.tank.name;
                self.feel.say(match saved {
                    Ok(()) => format!("saved \"{name}\": it is in the Tanks tab of the range"),
                    Err(e) => format!("cannot save \"{name}\": {e}"),
                });
            }
            Act::MoreTanks => self.editor.page += 1,
            Act::NewTank => {
                if self.may_leave(Leaving::New) {
                    let name = Editor::free_name(&self.range);
                    self.put_on_board(blank(String::new(), name));
                }
            }
            Act::OpenTank(id) => {
                if let Some(t) = self.range.data.tank(id).cloned()
                    && self.may_leave(Leaving::Open(id.clone()))
                {
                    let own = self.range.is_own(id);
                    self.put_on_board(t);
                    if !own {
                        // (Those that come with the game stay as they are.)
                        let tank = &mut self.editor.doc.tank;
                        tank.name = format!("{} copy", tank.name);
                        tank.short = short(&tank.name);
                        self.editor.doc.saved();
                    }
                }
            }
            Act::DeleteTank => {
                let id = self.editor.doc.tank.id.clone();
                if !self.range.is_own(&id) {
                    self.feel.say("only tanks you have saved can be deleted");
                } else if self.may_leave(Leaving::Delete(id.clone())) {
                    if let Err(e) = self.editor.delete(&id, &mut self.range) {
                        self.feel.say(format!("cannot delete it for good: {e}"));
                    }
                    let name = Editor::free_name(&self.range);
                    self.put_on_board(blank(String::new(), name));
                }
            }
            // Nothing to fire at, replay or place here.
            _ => {}
        }
        true
    }

    fn take_brush(&mut self, fill: Fill) {
        self.editor.fill = fill;
        // (A tool that draws draws with it; otherwise it is for painting.)
        let draws = matches!(self.editor.tool, Tool::Plate | Tool::Polygon | Tool::Arc);
        if !draws {
            self.editor.drop_tool();
            self.editor.tool = Tool::Brush;
        }
    }

    /// Paint a part with the brush.
    pub fn paint(&mut self, part: Part) {
        let fill = self.editor.fill.clone();
        self.edit(|d| d.paint(part, &fill));
    }

    /// The name of the tank on the board, as it is typed: one change until the typing ends.
    pub fn rename(&mut self, f: impl FnOnce(&mut String)) {
        self.edit_on(true, |d| {
            f(&mut d.tank.name);
            d.tank.short = short(&d.tank.name);
            Ok(())
        });
    }
}

pub fn outline_value(o: &Outline, dim: Dim) -> Option<f64> {
    match (o, dim) {
        (Outline::Plate { mm, .. } | Outline::Arc { mm, .. }, Dim::Thickness) => Some(*mm),
        (Outline::Plate { from, to, .. }, Dim::Angle) => Some(plate_angle(*from, *to)),
        (Outline::Plate { from, to, .. }, Dim::Length) => Some((*to - *from).len()),
        (Outline::Arc { radius, .. }, Dim::Radius) => Some(*radius),
        (Outline::Arc { start_deg, .. }, Dim::Start) => Some(*start_deg),
        (Outline::Arc { end_deg, .. }, Dim::End) => Some(*end_deg),
        _ => None,
    }
}

/// The outer face stays where it is: thickness grows inward, a plate turns about the middle of
/// its face and gets longer at both ends.
fn set_outline(o: &mut Outline, dim: Dim, v: f64) {
    match (o, dim) {
        (Outline::Plate { mm, .. }, Dim::Thickness) => *mm = v.clamp(PIECE_MM.0, PIECE_MM.1),
        (Outline::Arc { mm, radius, .. }, Dim::Thickness) => {
            *mm = v.clamp(PIECE_MM.0, PIECE_MM.1).min(*radius);
        }
        (Outline::Plate { from, to, .. }, Dim::Angle) => turn_plate(from, to, v),
        (Outline::Plate { from, to, .. }, Dim::Length) => {
            stretch_plate(from, to, v.clamp(PIECE_LENGTH.0, PIECE_LENGTH.1));
        }
        (Outline::Arc { radius, mm, .. }, Dim::Radius) => {
            *radius = v.clamp(RADIUS.0, RADIUS.1);
            *mm = mm.min(*radius);
        }
        (
            Outline::Arc {
                start_deg, end_deg, ..
            },
            Dim::Start,
        ) => *start_deg = v.clamp(*end_deg - 360.0, *end_deg - 1.0),
        (
            Outline::Arc {
                start_deg, end_deg, ..
            },
            Dim::End,
        ) => *end_deg = v.clamp(*start_deg + 1.0, *start_deg + 360.0),
        _ => {}
    }
}
