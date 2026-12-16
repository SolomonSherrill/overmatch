//! The armor editor's panels: parts, inspector, tool bar and readout.

use super::UiState;
use super::act::{Act, Dim, Field};
use super::art::Icon;
use super::kit::*;
use super::layout::*;
use super::panels::{armor_tab, column_of, fill_row, header, material_name, pair, slider, slot};
use super::{Root, debug::fill_name};
use crate::editor::doc::{COUNT, GAP, PIECE_LENGTH, PIECE_MM, Part, RADIUS};
use crate::editor::{EditTab, Editor, ORIGIN, Tool};
use crate::overlay::Hover;
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::tank::{Fill, Group, ModuleKind, Outline};
use overmatch_core::{Facing, V2};

pub fn scale(dim: Dim) -> Scale {
    let ((min, max), step) = match dim {
        // (Longer and thicker than this by its handles.)
        Dim::Thickness => ((PIECE_MM.0, 400.0), 1.0),
        Dim::Angle => ((-180.0, 180.0), 1.0),
        Dim::Length => ((PIECE_LENGTH.0, 6000.0), 10.0),
        Dim::Radius => ((RADIUS.0, 2000.0), 10.0),
        Dim::Start | Dim::End => ((-360.0, 360.0), 5.0),
        Dim::Count => (COUNT, 1.0),
        Dim::Gap => (GAP, 5.0),
    };
    Scale { min, max, step }
}

/// The name of the place (see `editor_places`) of a panel that is the editor's own.
pub fn place_of(r: Root) -> Option<&'static str> {
    Some(match r {
        Root::Parts => "parts",
        Root::Inspector => "inspector",
        Root::Tools => "tools",
        Root::Readout => "readout",
        _ => return None,
    })
}

/// Height of the mouse over the ground, if it is on the board.
fn level(hover: &Hover, ui: &UiState) -> Option<f64> {
    let w = hover.world.filter(|w| !ui.over && w.y > 0.0)?;
    Some((from_v2(w) - ORIGIN).y.round())
}

/// What a panel's contents depend on; none if it is not to be seen.
pub fn key(r: Root, e: &Editor, range: &Range, hover: &Hover, ui: &UiState) -> Option<String> {
    let doc = &e.doc;
    Some(match r {
        Root::Parts => {
            let card = super::panels::card_material(range, ui);
            let recipe = card_recipe(e, ui);
            let tanks = range.data.tanks.iter().map(|t| &t.name);
            let tanks: Vec<_> = tanks.collect();
            let tank = (&doc.tank.name, &doc.tank.id, doc.unsaved(), tanks, e.page);
            let shown = (&ui.search, ui.typing, card, recipe);
            format!("{:?}", (e.tab, &e.tool, &e.fill, shown, tank))
        }
        Root::Inspector => {
            if e.array.is_none() && doc.picked.is_empty() {
                return None;
            }
            format!("{:?}", (e.array, &doc.picked, doc.facing, doc.version))
        }
        Root::Tools => {
            let steps = (doc.can_undo(), doc.can_redo());
            let on = (!doc.picked.is_empty(), e.array.is_some());
            format!("{:?}", (&e.tool, steps, on, e.snap, doc.facing))
        }
        Root::Readout => format!("{:?}", (level(hover, ui), doc.version, e.mass_kg)),
        _ => return None,
    })
}

pub fn fill(
    r: Root,
    k: Kit,
    p: &mut Spawner,
    e: &Editor,
    range: &Range,
    hover: &Hover,
    ui: &UiState,
) {
    match r {
        Root::Parts => parts(k, p, e, range, ui),
        Root::Inspector if e.array.is_some() => array(k, p, e),
        Root::Inspector => inspector(k, p, e, range),
        Root::Tools => tools(k, p, e),
        Root::Readout => readout(k, p, e, range, level(hover, ui)),
        _ => {}
    }
}

fn wide() -> Node {
    Node {
        width: percent(100.0),
        justify_content: JustifyContent::FlexStart,
        ..default()
    }
}

/// A share of a row's width.
fn share() -> Node {
    Node {
        flex_grow: 1.0,
        flex_basis: px(0.0),
        ..default()
    }
}

/// The recipe the card in the Layers tab is about.
fn card_recipe(e: &Editor, ui: &UiState) -> Option<String> {
    match (&ui.hot, &e.fill) {
        (Some(Act::Recipe(id)), _) | (_, Fill::Recipe(id)) => Some(id.clone()),
        _ => None,
    }
}

fn parts(k: Kit, p: &mut Spawner, e: &Editor, range: &Range, ui: &UiState) {
    p.spawn(k.panel(pad(Node { ..column_of(8.0) }, 10.0)))
        .with_children(|p| {
            p.spawn(row(4.0)).with_children(|p| {
                for (tab, icon) in [
                    (EditTab::Materials, Icon::Armor),
                    (EditTab::Layers, Icon::Array),
                    (EditTab::Modules, Icon::Settings),
                    (EditTab::Crew, Icon::Crew),
                    (EditTab::Tanks, Icon::Tank),
                ] {
                    let on = tab == e.tab;
                    let tone = if on { Tone::Brass } else { Tone::Normal };
                    let node = Node {
                        height: px(30.0),
                        ..share()
                    };
                    k.button(p, Act::EditTab(tab), tone, node, |p, c| {
                        p.spawn(k.icon(icon, 18.0, c));
                    });
                }
            });
            match e.tab {
                EditTab::Materials => armor_tab(k, p, range, ui),
                EditTab::Layers => layers(k, p, e, range, ui),
                EditTab::Modules => {
                    for kind in ModuleKind::ALL {
                        let on = e.tool == Tool::Module(kind);
                        let tone = if on { Tone::Brass } else { Tone::Normal };
                        k.text_button(p, Act::Tool(Tool::Module(kind)), tone, kind.label(), wide());
                    }
                    p.spawn(k.rule());
                    let text = "Pick one and draw its box from corner to corner. Pull its corners for another shape; paint it to change what it is made of.";
                    p.spawn(k.para(text, 12.0, k.cols.text_dim));
                }
                EditTab::Crew => {
                    for role in &range.data.crew.roles {
                        let tool = Tool::Seat(role.id.clone());
                        let on = e.tool == tool;
                        let tone = if on { Tone::Brass } else { Tone::Normal };
                        k.text_button(p, Act::Tool(tool), tone, &role.name, wide());
                    }
                    p.spawn(k.rule());
                    let text = "Pick a role and click where the feet or the seat go. Pose and role can be changed later.";
                    p.spawn(k.para(text, 12.0, k.cols.text_dim));
                }
                EditTab::Tanks => tanks(k, p, e, range, ui),
            }
        });
}

fn layers(k: Kit, p: &mut Spawner, e: &Editor, range: &Range, ui: &UiState) {
    p.spawn(Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(6.0),
        row_gap: px(6.0),
        ..default()
    })
    .with_children(|p| {
        for (i, r) in range.data.recipes.iter().enumerate() {
            let picked = e.fill == Fill::Recipe(r.id.clone());
            let ring = if picked { k.cols.white } else { k.cols.line };
            slot(k, p, ring)
                .insert(k.hit(Act::Recipe(r.id.clone()), Some(k.cols.slot)))
                .with_children(|p| {
                    p.spawn((
                        ImageNode::new(k.art.recipe(i)),
                        Node {
                            width: px(42.0),
                            height: px(42.0),
                            ..default()
                        },
                    ));
                    p.spawn(k.text(r.short.clone(), Face::Mono, 10.0, k.cols.text));
                });
        }
    });
    p.spawn(k.rule());
    let card = card_recipe(e, ui);
    let Some(r) = card.and_then(|id| range.data.recipe(&id)) else {
        let text =
            "Stacks of layers for plates and arcs. They fill whatever thickness the piece has.";
        p.spawn(k.para(text, 12.0, k.cols.text_dim));
        return;
    };
    p.spawn(k.text(r.name.clone(), Face::Strong, 14.0, k.cols.text));
    p.spawn(k.para(r.description.clone(), 12.0, k.cols.text_dim));
    p.spawn(column(2.0)).with_children(|p| {
        for l in &r.layers {
            let share = 100.0 * l.mm / r.total_mm().max(1e-9);
            pair(
                k,
                p,
                &layer_name(range, &l.material),
                format!("{share:.0} %"),
            );
        }
    });
}

fn layer_name(range: &Range, material: &Option<String>) -> String {
    let of = |id: &String| {
        let m = range.data.material_id(id);
        m.map_or(id.clone(), |m| range.data.mat(m).short.clone())
    };
    material.as_ref().map_or("gap".into(), of)
}

fn tanks(k: Kit, p: &mut Spawner, e: &Editor, range: &Range, ui: &UiState) {
    let typing = ui.typing == Some(Field::TankName);
    let ring = if typing { k.cols.white } else { k.cols.line };
    let name = &e.doc.tank.name;
    p.spawn(k.slot(
        Node {
            height: px(28.0),
            padding: UiRect::horizontal(px(7.0)),
            flex_shrink: 0.0,
            ..row(7.0)
        },
        ring,
    ))
    .insert(k.hit(Act::Type(Field::TankName), None))
    .with_children(|p| {
        let text = if typing {
            format!("{name}_")
        } else {
            name.clone()
        };
        p.spawn(k.text(text, Face::Text, 13.0, k.cols.text));
    });
    p.spawn(row(4.0)).with_children(|p| {
        let save = if e.doc.unsaved() { "Save *" } else { "Save" };
        k.text_button(p, Act::SaveTank, Tone::Normal, save, share());
        k.text_button(p, Act::NewTank, Tone::Normal, "New", share());
        let own = range.is_own(&e.doc.tank.id);
        let tone = if own { Tone::Normal } else { Tone::Off };
        k.text_button(p, Act::DeleteTank, tone, "Delete", share());
    });
    p.spawn(k.rule());
    p.spawn(k.text("Open", Face::Strong, 13.0, k.cols.text));
    let all = range.data.tanks.iter();
    let all = all.filter(|t| t.id != crate::editor::ON_BOARD);
    // (A page at a time if they do not all fit, the newest first.)
    let n = all.clone().count();
    let (per_page, pages) = match n {
        ..=11 => (n, 1),
        _ => (10, n.div_ceil(10)),
    };
    let end = n - e.page % pages * per_page;
    let from = end.saturating_sub(per_page);
    for t in all.take(end).skip(from) {
        let on = t.id == e.doc.tank.id;
        let tone = if on { Tone::Brass } else { Tone::Normal };
        k.text_button(p, Act::OpenTank(t.id.clone()), tone, &t.name, wide());
    }
    if pages > 1 {
        let text = format!("More ({} of {pages})", e.page % pages + 1);
        k.text_button(p, Act::MoreTanks, Tone::Normal, &text, wide());
    }
}

fn dim(k: Kit, p: &mut Spawner, e: &Editor, d: Dim, name: &str, unit: &str) {
    let value = match &e.array {
        Some(a) if d == Dim::Count => Some(a.count as f64),
        Some(a) if d == Dim::Gap => Some(a.gap),
        _ => {
            let piece = e.doc.piece();
            piece.and_then(|p| crate::editor::outline_value(&p.outline, d))
        }
    };
    if let Some(v) = value {
        slider(k, p, (d, scale(d)), name, v, unit);
    }
}

fn array(k: Kit, p: &mut Spawner, e: &Editor) {
    let Some(a) = &e.array else { return };
    p.spawn(k.panel(pad(column_of(10.0), 10.0)))
        .with_children(|p| {
            header(k, p, "ARRAY".into());
            p.spawn(row(4.0)).with_children(|p| {
                for (behind, name) in [(false, "Along"), (true, "Behind")] {
                    let on = a.behind == behind;
                    let tone = if on { Tone::White } else { Tone::Normal };
                    k.text_button(p, Act::ArrayWay(behind), tone, name, share());
                }
            });
            dim(k, p, e, Dim::Count, "Pieces in all", "");
            dim(k, p, e, Dim::Gap, "Gap", " mm");
            let text = format!("Make {} more", a.count - 1);
            let node = Node {
                width: percent(100.0),
                ..default()
            };
            k.text_button(p, Act::MakeArray, Tone::Brass, &text, node);
        });
}

fn inspector(k: Kit, p: &mut Spawner, e: &Editor, range: &Range) {
    let doc = &e.doc;
    let section = doc.section();
    let name = match doc.one() {
        None => format!("{} PARTS", doc.picked.len()),
        Some(Part::Armor(i)) => section.armor[i].name.to_uppercase(),
        Some(Part::Module(_)) => "MODULE".into(),
        Some(Part::Seat(_)) => "CREW SEAT".into(),
    };
    // Mass for every metre across, as if nothing overlapped.
    let mass = |shapes: &mut dyn Iterator<Item = (f64, overmatch_core::MatId)>| -> f64 {
        shapes
            .map(|(mm2, m)| mm2 * 1e-6 * range.data.mat(m).density as f64)
            .sum()
    };
    p.spawn(k.panel(pad(column_of(10.0), 10.0)))
        .with_children(|p| {
            header(k, p, name);
            match doc.one() {
                None => {
                    let text = "Drag to move them all. Mirror, duplicate, array and delete work on all of them. Shift-click adds or removes one.";
                    p.spawn(k.para(text, 12.0, k.cols.text_dim));
                }
                Some(Part::Armor(i)) => {
                    let piece = &section.armor[i];
                    p.spawn(k.para(fill_name(range, &piece.fill), 13.0, k.cols.text));
                    p.spawn(row(4.0)).with_children(|p| {
                        for g in Group::ALL {
                            let on = piece.group == g;
                            let tone = if on { Tone::White } else { Tone::Normal };
                            k.text_button(p, Act::Group(g), tone, g.label(), Node::default());
                        }
                    });
                    dim(k, p, e, Dim::Thickness, "Thickness", " mm");
                    dim(k, p, e, Dim::Angle, "Angle", "°");
                    dim(k, p, e, Dim::Length, "Length", " mm");
                    dim(k, p, e, Dim::Radius, "Outer radius", " mm");
                    dim(k, p, e, Dim::Start, "From", "°");
                    dim(k, p, e, Dim::End, "To", "°");
                    if let Outline::Polygon(points) = &piece.outline {
                        let text = format!("{} corners. Pull them, or the points between to make new ones. Shift-click removes one.", points.len());
                        p.spawn(k.para(text, 12.0, k.cols.text_dim));
                    }
                    p.spawn(k.rule());
                    p.spawn(column(0.0)).with_children(|p| {
                        let mm = piece.effective_mm(&range.data, V2::new(1.0, 0.0));
                        let label = "Line of sight, level shot";
                        p.spawn(k.text(label, Face::Text, 12.0, k.cols.text_dim));
                        p.spawn(k.text(format!("{mm:.0} mm"), Face::Mono, 32.0, k.cols.text));
                    });
                    let solids = section.solids(&range.data);
                    let own = solids
                        .iter()
                        .filter(|s| s.from == overmatch_core::tank::Origin::Armor(i));
                    let kg = mass(&mut own.map(|s| (s.shape.area(), s.material)));
                    pair(k, p, "Weight per metre", format!("{kg:.0} kg"));
                }
                Some(Part::Module(i)) => {
                    let m = &section.modules[i];
                    for kind in ModuleKind::ALL {
                        let on = m.kind == kind;
                        let tone = if on { Tone::White } else { Tone::Normal };
                        k.text_button(p, Act::ModuleKind(kind), tone, kind.label(), wide());
                    }
                    p.spawn(k.rule());
                    pair(k, p, "Made of", material_name(range, &m.material));
                    if let Some(id) = range.data.material_id(&m.material) {
                        let kg = mass(&mut [(m.shape.area(), id)].into_iter());
                        pair(k, p, "Weight per metre", format!("{kg:.0} kg"));
                    }
                }
                Some(Part::Seat(i)) => {
                    let s = &section.crew[i];
                    for r in &range.data.crew.roles {
                        let on = s.role == r.id;
                        let tone = if on { Tone::White } else { Tone::Normal };
                        k.text_button(p, Act::Role(r.id.clone()), tone, &r.name, wide());
                    }
                    p.spawn(k.rule());
                    for pose in &range.data.crew.poses {
                        let on = s.pose == pose.id;
                        let tone = if on { Tone::White } else { Tone::Normal };
                        k.text_button(p, Act::Pose(pose.id.clone()), tone, &pose.name, wide());
                    }
                }
            }
        });
}

fn tools(k: Kit, p: &mut Spawner, e: &Editor) {
    let doc = &e.doc;
    p.spawn(k.panel(pad(fill_row(4.0), 6.0)))
        .with_children(|p| {
            for (tool, icon) in [
                (Tool::Select, Icon::Pointer),
                (Tool::Brush, Icon::Brush),
                (Tool::Plate, Icon::Plate),
                (Tool::Polygon, Icon::Polygon),
                (Tool::Arc, Icon::Arc),
            ] {
                let on = e.tool == tool;
                let tone = if on { Tone::Brass } else { Tone::Normal };
                k.icon_button(p, Act::Tool(tool), tone, icon, 29.0);
            }
            let gap = || Node {
                width: px(6.0),
                flex_shrink: 0.0,
                ..default()
            };
            p.spawn(gap());
            let can = |on: bool| if on { Tone::Normal } else { Tone::Off };
            let picked = can(!doc.picked.is_empty());
            k.icon_button(p, Act::Mirror, picked, Icon::Mirror, 29.0);
            k.icon_button(p, Act::Duplicate, picked, Icon::Duplicate, 29.0);
            let array = if e.array.is_some() {
                Tone::White
            } else {
                picked
            };
            k.icon_button(p, Act::Array, array, Icon::Array, 29.0);
            k.icon_button(p, Act::Delete, picked, Icon::Delete, 29.0);
            p.spawn(gap());
            k.icon_button(p, Act::Undo, can(doc.can_undo()), Icon::Undo, 29.0);
            k.icon_button(p, Act::Redo, can(doc.can_redo()), Icon::Redo, 29.0);
            p.spawn(gap());
            let node = |w: f32| Node {
                height: px(29.0),
                width: px(w),
                column_gap: px(5.0),
                flex_shrink: 0.0,
                ..default()
            };
            let tone = |on: bool| if on { Tone::White } else { Tone::Normal };
            let grid = e.snap.grid;
            k.button(p, Act::SnapGrid, tone(grid > 0.0), node(72.0), |p, c| {
                p.spawn(k.icon(Icon::Grid, 14.0, c));
                let text = if grid > 0.0 {
                    format!("{grid:.0} mm")
                } else {
                    "off".into()
                };
                p.spawn(k.text(text, Face::Mono, 12.0, c));
            });
            let angle = e.snap.angle > 0.0;
            k.button(p, Act::SnapAngle, tone(angle), node(38.0), |p, c| {
                p.spawn(k.text("5°", Face::Mono, 12.0, c));
            });
            p.spawn(gap());
            for (f, name) in [(Facing::Front, "Front"), (Facing::Side, "Side")] {
                let on = doc.facing == f;
                k.button(p, Act::Cut(f), tone(on), node(50.0), |p, c| {
                    p.spawn(k.text(name, Face::Strong, 13.0, c));
                });
            }
        });
}

fn readout(k: Kit, p: &mut Spawner, e: &Editor, range: &Range, y: Option<f64>) {
    p.spawn(k.panel(pad(column_of(4.0), 10.0)))
        .with_children(|p| {
            let tons = format!("{:.2} t", e.mass_kg * 1e-3);
            pair(k, p, "Weight per metre of width", tons);
            p.spawn(k.rule());
            let Some(y) = y else {
                let text = "Point at the tank for the armor a level shot meets there.";
                p.spawn(k.para(text, 12.0, k.cols.text_dim));
                return;
            };
            let met = e.line_of_sight(range, y);
            let all: f64 = met.iter().map(|m| m.1).sum();
            let name = format!("Level shot at {:.2} m", y * 1e-3);
            pair(k, p, &name, format!("{all:.0} mm"));
            let armor = &e.doc.section().armor;
            for &(i, mm) in met.iter().take(4) {
                pair(k, p, &armor[i].name, format!("{mm:.0} mm"));
            }
            if met.len() > 4 {
                pair(k, p, "and more", (met.len() - 4).to_string());
            }
        });
}
