//! What is in each panel. Each function fills a panel's root from the current state; the
//! parent module decides when.

use super::act::{Act, Dim, Field, Flag, Setting};
use super::art::{Icon, TANK_PICTURE};
use super::kit::*;
use super::layout::*;
use super::{Ask, Popup, Tab, UiState};
use crate::attacker::Screen;
use crate::palette::{Marks, Rgb};
use crate::player::Player;
use crate::predict::{ENOUGH, Prediction};
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::crew::{BodyPart, PARTS, PartKind, Side};
use overmatch_core::dummy::{Condition, CrewResult, Look};
use overmatch_core::modules::{ModuleCard, ModuleCondition};
use overmatch_core::outcome::{Interaction, InteractionKind, Outcome};
use overmatch_core::range::{ANGLE_DEG, LENGTH_MM, THICKNESS_MM};
use overmatch_core::tank::{Group, Origin, owner};
use overmatch_core::{Cut, Facing, TankDef, V2, ratings};

pub fn scale(dim: Dim) -> Scale {
    let ((min, max), step) = match dim {
        Dim::Thickness => (THICKNESS_MM, 5.0),
        Dim::Angle => (ANGLE_DEG, 1.0),
        Dim::Length => (LENGTH_MM, 10.0),
        _ => return super::editpanels::scale(dim),
    };
    Scale { min, max, step }
}

fn fill() -> Node {
    Node {
        width: percent(100.0),
        height: percent(100.0),
        ..default()
    }
}

fn spacer() -> Node {
    Node {
        flex_grow: 1.0,
        ..default()
    }
}

pub fn title(k: Kit, p: &mut Spawner, editing: bool) {
    p.spawn(k.panel(pad(Node { ..fill_row(10.0) }, 5.0)))
        .with_children(|p| {
            k.icon_button(p, Act::Open(Popup::Menu), Tone::Normal, Icon::Menu, 27.0);
            p.spawn(k.text("OVERMATCH", Face::Logo, 19.0, k.cols.text));
            p.spawn(row(3.0)).with_children(|p| {
                for (on, name) in [(false, "TEST RANGE"), (true, "EDITOR")] {
                    let tone = if on == editing {
                        Tone::Brass
                    } else {
                        Tone::Normal
                    };
                    let node = Node {
                        height: px(26.0),
                        padding: UiRect::horizontal(px(7.0)),
                        ..default()
                    };
                    k.button(p, Act::Editor(on), tone, node, |p, c| {
                        p.spawn(k.text(name, Face::Strong, 11.0, c));
                    });
                }
            });
        });
}

pub fn fill_row(gap: f32) -> Node {
    Node {
        align_items: AlignItems::Center,
        column_gap: px(gap),
        ..fill()
    }
}

pub fn tabs(k: Kit, p: &mut Spawner, view: View) {
    p.spawn(k.panel(pad(fill_row(4.0), 5.0)))
        .with_children(|p| {
            let node = || Node {
                flex_grow: 1.0,
                flex_basis: px(0.0),
                ..default()
            };
            for (i, v) in View::ALL.into_iter().enumerate() {
                let tone = if v == view { Tone::Brass } else { Tone::Normal };
                k.text_button(
                    p,
                    Act::View(v),
                    tone,
                    &format!("{} {}", i + 1, v.label()),
                    node(),
                );
            }
        });
}

pub fn buttons(k: Kit, p: &mut Spawner, open: Option<Popup>) {
    p.spawn(k.panel(pad(
        Node {
            justify_content: JustifyContent::SpaceBetween,
            ..fill_row(4.0)
        },
        5.0,
    )))
    .with_children(|p| {
        let tone = |on: bool| if on { Tone::White } else { Tone::Normal };
        k.icon_button(p, Act::HideUi, Tone::Normal, Icon::Hide, 27.0);
        let help = open == Some(Popup::Help);
        k.icon_button(p, Act::Open(Popup::Help), tone(help), Icon::Help, 27.0);
        let set = open == Some(Popup::Settings);
        k.icon_button(
            p,
            Act::Open(Popup::Settings),
            tone(set),
            Icon::Settings,
            27.0,
        );
    });
}

/// The material the ratings card is about: under the mouse, else picked, else of the
/// selected plate.
pub fn card_material(range: &Range, ui: &UiState) -> String {
    let hovered = match &ui.hot {
        Some(Act::Part(id)) => Some(id.clone()),
        _ => None,
    };
    let selected = || Some(range.setup.plates[range.plate()?].material.clone());
    hovered
        .or_else(|| ui.part.clone())
        .or_else(selected)
        .unwrap_or_else(|| "rha".into())
}

pub fn parts(k: Kit, p: &mut Spawner, range: &Range, ui: &UiState) {
    p.spawn(k.panel(pad(Node { ..column_of(8.0) }, 10.0)))
        .with_children(|p| {
            p.spawn(row(4.0)).with_children(|p| {
                for (tab, icon) in [
                    (Tab::Armor, Icon::Armor),
                    (Tab::Crew, Icon::Crew),
                    (Tab::Tanks, Icon::Tank),
                    (Tab::Terrain, Icon::Terrain),
                    (Tab::Setups, Icon::Setups),
                ] {
                    let tone = if tab == ui.tab {
                        Tone::Brass
                    } else {
                        Tone::Normal
                    };
                    let node = Node {
                        flex_grow: 1.0,
                        height: px(30.0),
                        ..default()
                    };
                    k.button(p, Act::Tab(tab), tone, node, |p, c| {
                        p.spawn(k.icon(icon, 18.0, c));
                    });
                }
            });
            match ui.tab {
                Tab::Armor => armor_tab(k, p, range, ui),
                Tab::Crew => {
                    p.spawn(row(6.0)).with_children(|p| {
                        slot(k, p, k.cols.line)
                            .insert(k.hit(Act::DummyPart, Some(k.cols.slot)))
                            .with_children(|p| {
                                p.spawn(k.icon(Icon::Crew, 42.0, k.cols.fine));
                                p.spawn(k.text("DUMMY", Face::Mono, 10.0, k.cols.text));
                            });
                    });
                    p.spawn(k.rule());
                    p.spawn(k.text("Crew dummy", Face::Strong, 14.0, k.cols.text));
                    let text = "Life-size. Drag it onto the range. It holds its pose until something hits it.";
                    p.spawn(k.para(text, 12.0, k.cols.text_dim));
                }
                Tab::Tanks => tanks_tab(k, p, range, ui),
                Tab::Terrain => terrain_tab(k, p, range, ui),
                Tab::Setups => {
                    let wide = || Node {
                        width: percent(100.0),
                        justify_content: JustifyContent::FlexStart,
                        ..default()
                    };
                    k.text_button(p, Act::SaveSetup, Tone::Normal, "Save this setup", wide());
                    p.spawn(k.rule());
                    let skip = ui.setups.len().saturating_sub(11);
                    for (i, s) in ui.setups.iter().enumerate().skip(skip) {
                        k.text_button(p, Act::LoadSetup(i), Tone::Normal, &s.name, wide());
                    }
                }
            }
        });
}

/// Full width, as high as what is in it.
pub fn column_of(gap: f32) -> Node {
    Node {
        width: percent(100.0),
        ..column(gap)
    }
}

pub fn slot<'a>(k: Kit, p: &'a mut Spawner, ring: crate::palette::Rgb) -> EntityCommands<'a> {
    p.spawn(k.slot(
        Node {
            width: px(67.0),
            height: px(64.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::SpaceEvenly,
            ..default()
        },
        ring,
    ))
}

pub fn armor_tab(k: Kit, p: &mut Spawner, range: &Range, ui: &UiState) {
    let typing = ui.typing == Some(Field::Search);
    let ring = if typing { k.cols.white } else { k.cols.line };
    p.spawn(k.slot(
        Node {
            height: px(28.0),
            padding: UiRect::horizontal(px(7.0)),
            flex_shrink: 0.0,
            ..row(7.0)
        },
        ring,
    ))
    .insert(k.hit(Act::Type(Field::Search), None))
    .with_children(|p| {
        p.spawn(k.icon(Icon::Search, 14.0, k.cols.text_dim));
        let (text, color) = match (ui.search.as_str(), typing) {
            ("", false) => ("Search".to_string(), k.cols.text_dim),
            (s, true) => (format!("{s}_"), k.cols.text),
            (s, false) => (s.to_string(), k.cols.text),
        };
        p.spawn(k.text(text, Face::Text, 13.0, color));
    });
    p.spawn(Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(6.0),
        row_gap: px(6.0),
        ..default()
    })
    .with_children(|p| {
        let wanted = ui.search.to_lowercase();
        let found = |m: &overmatch_core::MaterialDef| {
            m.name.to_lowercase().contains(&wanted) || m.short.to_lowercase().contains(&wanted)
        };
        for (id, m) in range.data.armor_materials().filter(|(_, m)| found(m)) {
            let picked = ui.part.as_deref() == Some(&*m.id);
            let ring = if picked { k.cols.white } else { k.cols.line };
            slot(k, p, ring)
                .insert(k.hit(Act::Part(m.id.clone()), Some(k.cols.slot)))
                .with_children(|p| {
                    p.spawn((
                        ImageNode::new(k.art.swatch(id)),
                        Node {
                            width: px(42.0),
                            height: px(42.0),
                            ..default()
                        },
                    ));
                    p.spawn(k.text(m.short.clone(), Face::Mono, 10.0, k.cols.text));
                });
        }
    });
    let id = card_material(range, ui);
    let Some(m) = range.data.material_id(&id).map(|m| range.data.mat(m)) else {
        return;
    };
    p.spawn(k.rule());
    p.spawn(k.text(m.name.clone(), Face::Strong, 14.0, k.cols.text));
    p.spawn(k.para(m.description.clone(), 12.0, k.cols.text_dim));
    p.spawn(column(5.0))
        .with_children(|p| k.ratings(p, &ratings::material(m)));
}

/// What the Terrain tab offers: a block of each kind of ground, a berm and sandbags.
pub fn grounds(range: &Range) -> Vec<Ground> {
    let data = &range.data;
    let blocks = data.materials.iter().filter(|m| {
        m.category == overmatch_core::data::MaterialCategory::Terrain
            && !overmatch_core::terrain::PART_ONLY.contains(&m.id.as_str())
    });
    let blocks = blocks.map(|m| Ground::Block(m.id.clone()));
    blocks.chain([Ground::Berm, Ground::Sandbags]).collect()
}

fn terrain_tab(k: Kit, p: &mut Spawner, range: &Range, ui: &UiState) {
    let data = &range.data;
    let all = grounds(range);
    p.spawn(Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(6.0),
        row_gap: px(6.0),
        ..default()
    })
    .with_children(|p| {
        for g in &all {
            let picked = ui.ground.as_ref() == Some(g);
            let ring = if picked { k.cols.white } else { k.cols.line };
            let id = data.material_id(g.material()).unwrap_or_default();
            let code = match g {
                Ground::Block(_) => data.mat(id).short.clone(),
                Ground::Berm => "BERM".into(),
                Ground::Sandbags => "BAGS".into(),
            };
            slot(k, p, ring)
                .insert(k.hit(Act::GroundPart(g.clone()), Some(k.cols.slot)))
                .with_children(|p| {
                    p.spawn((
                        ImageNode::new(k.art.swatch(id)),
                        Node {
                            width: px(42.0),
                            height: px(42.0),
                            ..default()
                        },
                    ));
                    p.spawn(k.text(code, Face::Mono, 10.0, k.cols.text));
                });
        }
    });
    let hovered = match &ui.hot {
        Some(Act::GroundPart(g)) => Some(g.clone()),
        _ => None,
    };
    let Some(g) = hovered
        .or_else(|| ui.ground.clone())
        .or(all.first().cloned())
    else {
        return;
    };
    let Some(m) = data.material_id(g.material()).map(|m| data.mat(m)) else {
        return;
    };
    p.spawn(k.rule());
    p.spawn(k.text(g.name(data), Face::Strong, 14.0, k.cols.text));
    p.spawn(k.para(g.description(data), 12.0, k.cols.text_dim));
    p.spawn(column(5.0))
        .with_children(|p| k.ratings(p, &ratings::material(m)));
}

/// The tank the card in the Tanks tab is about: under the mouse, else picked.
pub fn card_tank<'a>(range: &'a Range, ui: &UiState) -> Option<&'a TankDef> {
    let hovered = match &ui.hot {
        Some(Act::TankPart(id)) => range.data.tank(id),
        _ => None,
    };
    let picked = || range.data.tank(ui.tank.as_deref()?);
    let selected = || range.data.tank(&range.setup.tanks[range.tank()?].tank);
    hovered
        .or_else(picked)
        .or_else(selected)
        .or(range.data.tanks.first())
}

fn tanks_tab(k: Kit, p: &mut Spawner, range: &Range, ui: &UiState) {
    p.spawn(Node {
        flex_wrap: FlexWrap::Wrap,
        column_gap: px(6.0),
        row_gap: px(6.0),
        ..default()
    })
    .with_children(|p| {
        // (The newest of the player's own, if they do not all fit.)
        let skip = range.data.tanks.len().saturating_sub(12);
        let stock = range.stock_tanks;
        let shown = range.data.tanks.iter().enumerate();
        for (i, t) in shown.filter(|(i, _)| *i < stock || *i >= stock.max(skip + stock)) {
            let picked = ui.tank.as_deref() == Some(&*t.id);
            let ring = if picked { k.cols.white } else { k.cols.line };
            slot(k, p, ring)
                .insert(k.hit(Act::TankPart(t.id.clone()), Some(k.cols.slot)))
                .with_children(|p| {
                    let (w, h) = TANK_PICTURE;
                    p.spawn((
                        ImageNode::new(k.art.tank(i)),
                        Node {
                            width: px(w as f32),
                            height: px(h as f32),
                            ..default()
                        },
                    ));
                    p.spawn(k.text(t.short.clone(), Face::Mono, 10.0, k.cols.text));
                });
        }
    });
    let Some(t) = card_tank(range, ui) else {
        return;
    };
    p.spawn(k.rule());
    p.spawn(k.text(t.name.clone(), Face::Strong, 14.0, k.cols.text));
    p.spawn(k.para(t.description.clone(), 12.0, k.cols.text_dim));
    p.spawn(column(3.0)).with_children(|p| {
        let (lo, hi) = t.front.hull_bounds().unwrap_or_default();
        let size = hi - lo;
        let size = format!("{:.1} x {:.1} m", size.x * 1e-3, size.y * 1e-3);
        pair(k, p, "Size, no gun or tracks", size);
        for group in Group::ALL {
            let pieces = t.front.armor.iter().filter(|a| a.group == group);
            // What a level shot from the front meets: the pieces that face it.
            let facing = pieces.filter(|a| a.normal().is_some_and(|n| n.x < -0.3));
            let thick = facing.filter_map(|a| a.outline.mm());
            let most = thick.fold(0.0, f64::max);
            if most > 0.0 {
                let name = format!("{}, thickest front", group.label());
                pair(k, p, &name, format!("{most:.0} mm"));
            }
        }
    });
}

pub fn material_name(range: &Range, id: &str) -> String {
    let m = range.data.material_id(id);
    m.map_or_else(|| id.to_string(), |m| range.data.mat(m).name.clone())
}

/// A slider with its name and value.
pub fn slider(
    k: Kit,
    p: &mut Spawner,
    (dim, scale): (Dim, Scale),
    name: &str,
    value: f64,
    unit: &str,
) {
    p.spawn(column(4.0)).with_children(|p| {
        p.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            ..default()
        })
        .with_children(|p| {
            p.spawn(k.text(name, Face::Text, 13.0, k.cols.text_dim));
            let n = (value * 10.0).round() / 10.0;
            p.spawn(k.text(format!("{n}{unit}"), Face::Mono, 13.0, k.cols.text));
        });
        p.spawn(k.slot(
            Node {
                height: px(16.0),
                padding: UiRect::all(px(3.0)),
                column_gap: px(2.0),
                ..default()
            },
            k.cols.line,
        ))
        .insert(k.hit(Act::Slider(dim), None))
        .with_children(|p| {
            let on = scale.filled(value);
            for i in 0..STEPS {
                let c = if i < on { k.cols.white } else { k.cols.button };
                p.spawn((
                    Node {
                        flex_grow: 1.0,
                        ..default()
                    },
                    BackgroundColor(c.color()),
                ));
            }
        });
    });
}

/// What the shown shot did last to something whose cells have an owner number that `is` it.
fn hit_on(player: &Player, is: impl Fn(u16) -> bool) -> Option<&Interaction> {
    player.shown().filter(|t| t.is_shot())?;
    let hits = &player.report()?.interactions;
    hits.iter().rfind(|h| is(h.owner))
}

fn in_words(kind: InteractionKind) -> &'static str {
    match kind {
        InteractionKind::Perforated => "Perforated",
        InteractionKind::Ricochet => "Ricochet",
        InteractionKind::Embedded => "Stopped",
    }
}

/// What the shown shot did to plate `i`: in words, and speeds on both sides.
pub fn last_hit(player: &Player, i: usize) -> Option<(&'static str, f64, f64)> {
    let hit = hit_on(player, |o| owner::plate(o) == Some(i))?;
    Some((in_words(hit.kind), hit.entry_speed, hit.exit_speed))
}

/// What the shown shot did to tank `t`, and to which part: if it got in, the last of the armor it
/// went through (not what it glanced off in there), else what it hit last.
pub fn tank_hit(
    range: &Range,
    player: &Player,
    t: usize,
) -> Option<(String, &'static str, f64, f64)> {
    let on_tank = |o| owner::tank(o).is_some_and(|(n, _)| n == t);
    let last = hit_on(player, on_tank)?;
    let report = player.report()?;
    let solids = range.section(t)?.solids(&range.data);
    let through_armor = |h: &&Interaction| {
        let part = owner::tank(h.owner).and_then(|(_, n)| solids.get(n));
        on_tank(h.owner)
            && h.kind == InteractionKind::Perforated
            && part.is_some_and(|s| matches!(s.from, Origin::Armor(_)))
    };
    let mut hits = report.interactions.iter();
    let got_in = report.outcome == Some(Outcome::Penetrated);
    let hit = hits.rfind(through_armor).filter(|_| got_in).unwrap_or(last);
    let (_, n) = owner::tank(hit.owner)?;
    let part = super::debug::part_name(range, t, n);
    Some((part, in_words(hit.kind), hit.entry_speed, hit.exit_speed))
}

/// The inspector for tank `t`, with its crew: who, and how they are.
pub fn tank(
    k: Kit,
    p: &mut Spawner,
    range: &Range,
    player: &Player,
    t: usize,
    crew: &[(String, &'static str)],
) {
    let spec = &range.setup.tanks[t];
    let (Some(def), Some(section)) = (range.data.tank(&spec.tank), range.section(t)) else {
        return;
    };
    p.spawn(k.panel(pad(column_of(9.0), 10.0)))
        .with_children(|p| {
            header(k, p, format!("TANK {}", t + 1));
            p.spawn(k.text(def.name.clone(), Face::Strong, 14.0, k.cols.text));
            p.spawn(row(4.0)).with_children(|p| {
                for (f, name) in [(Facing::Front, "Shoot front"), (Facing::Side, "Shoot side")] {
                    let on = spec.facing == f;
                    let tone = if on { Tone::White } else { Tone::Normal };
                    let wide = Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        ..default()
                    };
                    k.text_button(p, Act::Face(f), tone, name, wide);
                }
            });
            p.spawn(k.rule());
            let dir = range.shot_dir();
            let from = range.entry().map_or(V2::ZERO, |e| e.0) - spec.at;
            let met = section.armor_met(&range.data, from, dir);
            p.spawn(column(3.0)).with_children(|p| {
                let label = "Armor on the aim line, front to back";
                p.spawn(k.text(label, Face::Text, 12.0, k.cols.text_dim));
                let all: f64 = met.iter().map(|m| m.1).sum();
                p.spawn(k.text(format!("{all:.0} mm"), Face::Mono, 32.0, k.cols.text));
                for &(i, mm) in met.iter().take(5) {
                    pair(k, p, &section.armor[i].name, format!("{mm:.0} mm"));
                }
                if met.len() > 5 {
                    pair(k, p, "and more", format!("{}", met.len() - 5));
                }
            });
            p.spawn(k.rule());
            p.spawn(column(3.0))
                .with_children(|p| match tank_hit(range, player, t) {
                    None => pair(k, p, "Last hit", "none".into()),
                    Some((part, what, entry, exit)) => {
                        pair(k, p, "Last hit", part);
                        pair(k, p, what, format!("{entry:.0} > {exit:.0} m/s"));
                    }
                });
            if !crew.is_empty() {
                p.spawn(k.rule());
                p.spawn(column(3.0)).with_children(|p| {
                    for (role, state) in crew {
                        pair(k, p, role, state.to_string());
                    }
                });
            }
        });
}

pub fn inspector(k: Kit, p: &mut Spawner, range: &Range, player: &Player, i: usize, menu: bool) {
    let plate = &range.setup.plates[i];
    let pair = |p: &mut Spawner, name: &str, value: String| pair(k, p, name, value);
    p.spawn(k.panel(pad(column_of(10.0), 10.0)))
        .with_children(|p| {
            header(k, p, format!("PLATE {}", i + 1));
            let mat = range.data.material_id(&plate.material).unwrap_or_default();
            let node = Node {
                height: px(34.0),
                padding: UiRect::horizontal(px(7.0)),
                column_gap: px(8.0),
                justify_content: JustifyContent::FlexStart,
                flex_shrink: 0.0,
                ..default()
            };
            k.button(p, Act::Open(Popup::Material), Tone::Normal, node, |p, c| {
                p.spawn((
                    ImageNode::new(k.art.swatch(mat)),
                    Node {
                        width: px(20.0),
                        height: px(20.0),
                        ..default()
                    },
                ));
                let name = material_name(range, &plate.material);
                p.spawn(k.text(name, Face::Strong, 13.0, c));
                p.spawn(spacer());
                p.spawn(k.icon(Icon::Down, 12.0, k.cols.text_dim));
            });
            slider(
                k,
                p,
                (Dim::Thickness, scale(Dim::Thickness)),
                "Thickness",
                plate.thickness_mm,
                " mm",
            );
            slider(
                k,
                p,
                (Dim::Angle, scale(Dim::Angle)),
                "Angle",
                plate.angle_deg,
                "°",
            );
            slider(
                k,
                p,
                (Dim::Length, scale(Dim::Length)),
                "Length",
                plate.height_mm,
                " mm",
            );
            p.spawn(k.rule());
            p.spawn(column(0.0)).with_children(|p| {
                let eff = plate.effective_mm(range.shot_dir());
                let label = "Effective thickness at this aim";
                p.spawn(k.text(label, Face::Text, 12.0, k.cols.text_dim));
                p.spawn(k.text(format!("{eff:.0} mm"), Face::Mono, 32.0, k.cols.text));
            });
            p.spawn(k.rule());
            p.spawn(column(4.0))
                .with_children(|p| match last_hit(player, i) {
                    None => pair(p, "Last hit", "none".into()),
                    Some((what, entry, exit)) => {
                        let spall = player.report().map_or(0, |r| r.debris_spawned);
                        pair(p, "Last hit", what.into());
                        pair(p, "Entry speed", format!("{entry:.0} m/s"));
                        pair(p, "Exit speed", format!("{exit:.0} m/s"));
                        pair(p, "Fragments (whole shot)", spall.to_string());
                    }
                });
            if menu {
                let k = Kit { layer: 2, ..k };
                p.spawn(k.panel(Node {
                    position_type: PositionType::Absolute,
                    top: px(80.0),
                    left: px(10.0),
                    right: px(10.0),
                    ..pad(column(3.0), 5.0)
                }))
                .insert(ZIndex(5))
                .with_children(|p| {
                    for (id, m) in range.data.armor_materials() {
                        let on = m.id == plate.material;
                        let tone = if on { Tone::Brass } else { Tone::Normal };
                        let node = Node {
                            height: px(28.0),
                            padding: UiRect::horizontal(px(6.0)),
                            column_gap: px(8.0),
                            justify_content: JustifyContent::FlexStart,
                            ..default()
                        };
                        k.button(p, Act::Material(m.id.clone()), tone, node, |p, c| {
                            p.spawn((
                                ImageNode::new(k.art.swatch(id)),
                                Node {
                                    width: px(16.0),
                                    height: px(16.0),
                                    ..default()
                                },
                            ));
                            p.spawn(k.text(m.name.clone(), Face::Text, 13.0, c));
                        });
                    }
                });
            }
        });
}

/// One line: a name on the left, its value on the right.
pub fn pair(k: Kit, p: &mut Spawner, name: &str, value: String) {
    p.spawn(Node {
        justify_content: JustifyContent::SpaceBetween,
        ..default()
    })
    .with_children(|p| {
        p.spawn(k.text(name, Face::Text, 13.0, k.cols.text_dim));
        p.spawn(k.text(value, Face::Mono, 13.0, k.cols.text));
    });
}

/// The panel's name with a button to close it.
pub fn header(k: Kit, p: &mut Spawner, name: String) {
    p.spawn(Node {
        justify_content: JustifyContent::SpaceBetween,
        align_items: AlignItems::Center,
        ..default()
    })
    .with_children(|p| {
        p.spawn(k.text(name, Face::Strong, 15.0, k.cols.text));
        k.icon_button(p, Act::Deselect, Tone::Normal, Icon::Close, 24.0);
    });
}

const BODY: Vec2 = Vec2::new(86.0, 146.0);

/// Sizes of the pictures that show a condition: the parts in the order of `PartKind`, and the key.
pub const PATCHES: [(usize, usize); 7] = [
    (36, 52),
    (20, 22),
    (12, 28),
    (10, 30),
    (16, 32),
    (13, 32),
    (10, 10),
];
const KEY: (usize, usize) = PATCHES[6];

/// The dummy as its cut shows it, each part by its condition: from the front, or with the one arm
/// and the one leg that there are from the side.
fn body(k: Kit, p: &mut Spawner, look: &Look) {
    p.spawn(Node {
        width: px(BODY.x),
        height: px(BODY.y),
        flex_shrink: 0.0,
        ..default()
    })
    .with_children(|p| {
        let from_the_side = look.spec.cut == Cut::SideOn;
        for (part, condition) in BodyPart::ALL.into_iter().zip(look.conditions) {
            let Some(condition) = condition else { continue };
            // Left edge of the one on the right half, and top.
            let (x, y) = match part.kind {
                PartKind::Head => (33.0, 0.0),
                PartKind::Torso => (25.0, 24.0),
                PartKind::UpperArm => (63.0, 26.0),
                PartKind::LowerArm => (65.0, 56.0),
                PartKind::UpperLeg if from_the_side => (35.0, 78.0),
                PartKind::LowerLeg if from_the_side => (36.0, 112.0),
                PartKind::UpperLeg => (44.0, 78.0),
                PartKind::LowerLeg => (45.0, 112.0),
            };
            let size = PATCHES[part.kind as usize];
            // (It faces us: its right is on our left.)
            let x = if part.side == Side::Right {
                BODY.x - x - size.0 as f32
            } else {
                x
            };
            let node = Node {
                position_type: PositionType::Absolute,
                left: px(x),
                top: px(y),
                ..default()
            };
            mark(k, p, node, size, condition);
        }
    });
}

/// A patch that shows a condition.
fn mark(k: Kit, p: &mut Spawner, node: Node, size: (usize, usize), condition: Condition) {
    p.spawn((
        ImageNode::new(k.art.patch(size, condition)),
        Node {
            width: px(size.0 as f32),
            height: px(size.1 as f32),
            flex_shrink: 0.0,
            ..node
        },
    ));
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

/// What the shown shot did to dummy `i`.
pub fn crew_hit(player: &Player, i: usize) -> Option<&CrewResult> {
    player.shown().filter(|t| t.is_shot())?;
    let mut crew = player.report()?.crew.iter();
    crew.find(|r| r.dummy as usize == i + 1)
}

pub fn dummy(
    k: Kit,
    p: &mut Spawner,
    range: &Range,
    player: &Player,
    (i, look): (usize, &Look),
    menu: bool,
) {
    let crew = &range.data.crew;
    let role = |id: &str| crew.role(id).map_or(id, |r| &*r.name).to_string();
    p.spawn(k.panel(pad(column_of(10.0), 10.0)))
        .with_children(|p| {
            header(k, p, format!("DUMMY {}", i + 1));
            let node = Node {
                height: px(34.0),
                padding: UiRect::horizontal(px(7.0)),
                column_gap: px(8.0),
                justify_content: JustifyContent::FlexStart,
                flex_shrink: 0.0,
                ..default()
            };
            k.button(p, Act::Open(Popup::Role), Tone::Normal, node, |p, c| {
                p.spawn(k.icon(Icon::Crew, 18.0, c));
                p.spawn(k.text(role(&look.spec.role), Face::Strong, 13.0, c));
                p.spawn(spacer());
                p.spawn(k.icon(Icon::Down, 12.0, k.cols.text_dim));
            });
            let needs = crew.role(&look.spec.role).map_or("", |r| &r.description);
            p.spawn(k.para(needs, 12.0, k.cols.text_dim));
            p.spawn(row(4.0)).with_children(|p| {
                for pose in &crew.poses {
                    let on = pose.id == look.spec.pose;
                    let tone = if on { Tone::White } else { Tone::Normal };
                    let node = Node {
                        flex_grow: 1.0,
                        flex_basis: px(0.0),
                        ..default()
                    };
                    k.text_button(p, Act::Pose(pose.id.clone()), tone, &pose.name, node);
                }
            });
            // (The crew of a tank is cut the way the tank is.)
            if !range.setup.tanks.iter().any(|t| t.crew.contains(&i)) {
                let on = look.spec.cut == Cut::FrontOn;
                let tone = if on { Tone::White } else { Tone::Normal };
                k.text_button(p, Act::FrontOn(!on), tone, "Front-on", Node::default());
            }
            p.spawn(k.rule());
            p.spawn(Node {
                align_items: AlignItems::FlexStart,
                ..row(14.0)
            })
            .with_children(|p| {
                body(k, p, look);
                p.spawn(column(7.0)).with_children(|p| {
                    let state = capital(look.state.label());
                    p.spawn(k.text("State", Face::Text, 12.0, k.cols.text_dim));
                    p.spawn(k.text(state, Face::Strong, 17.0, k.cols.text));
                    for c in [
                        Condition::Fine,
                        Condition::Wounded,
                        Condition::Broken,
                        Condition::Severed,
                    ] {
                        p.spawn(row(7.0)).with_children(|p| {
                            let n = look.conditions.iter().filter(|&&x| x == Some(c)).count();
                            debug_assert!(n <= PARTS);
                            mark(k, p, Node::default(), KEY, c);
                            let text = format!("{n} {}", c.label());
                            p.spawn(k.text(text, Face::Text, 12.0, k.cols.text_dim));
                        });
                    }
                });
            });
            p.spawn(k.rule());
            p.spawn(column(4.0))
                .with_children(|p| match crew_hit(player, i) {
                    None => pair(k, p, "Last shot", "not hit".into()),
                    Some(r) => {
                        pair(k, p, "Hits, last shot", r.hits.to_string());
                        let kj = format!("{:.1} kJ", r.energy_j * 1e-3);
                        pair(k, p, "Energy taken", kj);
                    }
                });
            if menu {
                let k = Kit { layer: 2, ..k };
                p.spawn(k.panel(Node {
                    position_type: PositionType::Absolute,
                    top: px(80.0),
                    left: px(10.0),
                    right: px(10.0),
                    ..pad(column(3.0), 5.0)
                }))
                .insert(ZIndex(5))
                .with_children(|p| {
                    for r in &crew.roles {
                        let on = r.id == look.spec.role;
                        let tone = if on { Tone::Brass } else { Tone::Normal };
                        let wide = Node {
                            justify_content: JustifyContent::FlexStart,
                            ..default()
                        };
                        k.text_button(p, Act::Role(r.id.clone()), tone, &r.name, wide);
                    }
                });
            }
        });
}

/// Size of the action bar over a plate and over a dummy.
pub const ACTIONS: Vec2 = Vec2::new(372.0, 38.0);
pub const DUMMY_ACTIONS: Vec2 = Vec2::new(300.0, 38.0);
pub const TANK_ACTIONS: Vec2 = Vec2::new(300.0, 38.0);
pub const TERRAIN_ACTIONS: Vec2 = Vec2::new(300.0, 38.0);

pub fn actions(k: Kit, p: &mut Spawner, range: &Range, pick: Pick) {
    let label = match pick {
        Pick::Plate(i) => {
            let plate = &range.setup.plates[i];
            let m = range.data.material_id(&plate.material);
            format!(
                "{} · {:.0} mm · {:.0}°",
                m.map_or("?", |m| &range.data.mat(m).short),
                plate.thickness_mm,
                plate.angle_deg
            )
        }
        Pick::Dummy(i) => {
            let (crew, d) = (&range.data.crew, &range.setup.dummies[i]);
            let role = crew.role(&d.role).map_or("?", |r| &r.name);
            let pose = crew.pose(&d.pose).map_or("?", |p| &p.name);
            format!("{role} · {}", pose.to_lowercase())
        }
        Pick::Tank(t) => {
            let spec = &range.setup.tanks[t];
            let name = range.data.tank(&spec.tank).map_or("?", |d| &d.name);
            let side = match spec.facing {
                Facing::Front => "front on",
                Facing::Side => "side on",
            };
            format!("{name} · {side}")
        }
        Pick::Terrain(t) => match range.setup.terrain.get(t) {
            Some(overmatch_core::Terrain::Berm { material, .. }) => {
                let m = range.data.material_id(material);
                m.map_or("?".into(), |m| range.data.mat(m).name.clone())
            }
            Some(overmatch_core::Terrain::Sandbags { across, high, .. }) => {
                format!("Sandbags · {across} wide · {high} high")
            }
            Some(overmatch_core::Terrain::Hedgerow { .. }) => "Hedgerow bank".into(),
            None => String::new(),
        },
    };
    let turn = [
        (Act::Nudge(Dim::Angle), Icon::Rotate),
        (Act::Nudge(Dim::Thickness), Icon::Thickness),
    ];
    let all = [
        (Act::Repair, Icon::Repair),
        (Act::Duplicate, Icon::Duplicate),
    ];
    let plate = matches!(pick, Pick::Plate(_));
    p.spawn(k.panel(pad(fill_row(5.0), 4.0)))
        .insert(Outline::new(px(1.0), px(0.0), k.cols.brass.color()))
        .with_children(|p| {
            let node = Node {
                height: percent(100.0),
                padding: UiRect::horizontal(px(9.0)),
                flex_grow: 1.0,
                align_items: AlignItems::Center,
                ..default()
            };
            p.spawn(node).with_children(|p| {
                p.spawn(k.text(label, Face::Strong, 13.0, k.cols.text));
            });
            for (act, icon) in turn.into_iter().filter(|_| plate).chain(all) {
                k.icon_button(p, act, Tone::Normal, icon, 28.0);
            }
            let node = Node {
                width: px(28.0),
                height: px(28.0),
                flex_shrink: 0.0,
                ..default()
            };
            k.button(p, Act::Delete, Tone::Normal, node, |p, _| {
                p.spawn(k.icon(Icon::Delete, 18.0, k.cols.danger));
            });
        });
}

/// The time controls, with a line below them if there is something to say.
pub fn time(
    k: Kit,
    p: &mut Spawner,
    clock: &Clock,
    (replaying, has_shot): (bool, bool),
    hint: Option<String>,
) {
    let node = Node {
        width: percent(100.0),
        height: percent(100.0),
        ..pad(column(5.0), 6.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        let buttons = Node {
            width: percent(100.0),
            ..row(5.0)
        };
        p.spawn(buttons).with_children(|p| {
            let paused = if clock.paused {
                Tone::White
            } else {
                Tone::Normal
            };
            let icon = if clock.paused {
                Icon::Play
            } else {
                Icon::Pause
            };
            k.icon_button(p, Act::Pause, paused, icon, 29.0);
            k.icon_button(p, Act::Step, Tone::Normal, Icon::Step, 29.0);
            for s in Speed::ALL {
                let on = clock.speed == s;
                let tone = if on { Tone::White } else { Tone::Normal };
                let node = Node {
                    height: px(29.0),
                    width: px(58.0),
                    ..default()
                };
                k.button(p, Act::Speed(s), tone, node, |p, c| {
                    p.spawn(k.text(s.label(), Face::Mono, 13.0, c));
                });
            }
            let tone = match (replaying, has_shot) {
                (true, _) => Tone::White,
                (_, true) => Tone::Normal,
                _ => Tone::Off,
            };
            let node = Node {
                height: px(29.0),
                flex_grow: 1.0,
                column_gap: px(7.0),
                ..default()
            };
            k.button(p, Act::Replay, tone, node, |p, c| {
                p.spawn(k.icon(Icon::Replay, 14.0, c));
                p.spawn(k.text("Replay last shot (T)", Face::Strong, 13.0, c));
            });
        });
        if let Some(hint) = hint {
            p.spawn(k.text(hint, Face::Text, 12.0, k.cols.text_dim));
        }
    });
}

/// Moves with the playback, without building the panel again.
#[derive(Component)]
pub enum Moving {
    Fill,
    Head,
    Label,
    Clock,
}

pub fn timeline(k: Kit, p: &mut Spawner, marks: &[(f32, &'static str)]) {
    let place = |at: f32, wide: f32, high: f32, up: f32| Node {
        position_type: PositionType::Absolute,
        left: percent(at * 100.0),
        width: px(wide),
        height: px(high),
        top: px(up),
        margin: UiRect::left(px(-wide * 0.5)),
        ..default()
    };
    p.spawn(k.panel(pad(column_of(4.0), 7.0)))
        .with_children(|p| {
            p.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|p| {
                p.spawn(k.text("", Face::Strong, 12.0, k.cols.text))
                    .insert(Moving::Label);
                p.spawn(k.text("", Face::Mono, 12.0, k.cols.text_dim))
                    .insert(Moving::Clock);
            });
            p.spawn(k.slot(
                Node {
                    height: px(12.0),
                    ..default()
                },
                k.cols.line,
            ))
            .insert(k.hit(Act::Timeline, None))
            .with_children(|p| {
                p.spawn((
                    Node {
                        height: percent(100.0),
                        width: px(0.0),
                        ..default()
                    },
                    BackgroundColor(k.cols.white.color()),
                    Moving::Fill,
                ));
                for &(at, _) in marks {
                    p.spawn((
                        place(at, 2.0, 14.0, -2.0),
                        BackgroundColor(k.cols.text_dim.color()),
                    ));
                }
                p.spawn((
                    place(0.0, 4.0, 16.0, -3.0),
                    BackgroundColor(k.cols.white.color()),
                    Outline::new(px(1.0), px(0.0), k.cols.outline.color()),
                    Moving::Head,
                ));
            });
        });
}

pub fn badge(k: Kit, p: &mut Spawner, code: &str) {
    p.spawn(k.slot(
        Node {
            height: px(20.0),
            padding: UiRect::horizontal(px(6.0)),
            align_items: AlignItems::Center,
            ..default()
        },
        k.cols.line,
    ))
    .with_children(|p| {
        p.spawn(k.text(code, Face::Mono, 12.0, k.cols.text));
    });
}

/// The firing panel. In a level there are only so many `rounds` of the shell, and the range is
/// what it is.
pub fn gun(k: Kit, p: &mut Spawner, range: &Range, picking: bool, rounds: Option<u32>) {
    let shell = range.shell();
    // (As wide as its place: a long shell name pushed FIRE off the screen.)
    let panel = Node {
        min_width: px(0.0),
        ..pad(fill_row(10.0), 10.0)
    };
    p.spawn(k.panel(panel)).with_children(|p| {
        let (w, h) = super::guncard::SIZE;
        p.spawn(k.slot(
            Node {
                flex_shrink: 0.0,
                ..default()
            },
            k.cols.line,
        ))
        .with_children(|p| {
            p.spawn((
                ImageNode::new(k.art.gun_card.clone()),
                Node {
                    width: px(2.0 * w as f32),
                    height: px(2.0 * h as f32),
                    ..default()
                },
            ));
        });
        p.spawn(Node {
            flex_grow: 1.0,
            min_width: px(0.0),
            height: percent(100.0),
            justify_content: JustifyContent::SpaceBetween,
            ..column(8.0)
        })
        .with_children(|p| {
            let tone = if picking { Tone::White } else { Tone::Normal };
            let node = Node {
                height: px(34.0),
                min_width: px(0.0),
                padding: UiRect::horizontal(px(7.0)),
                column_gap: px(8.0),
                justify_content: JustifyContent::FlexStart,
                ..default()
            };
            k.button(p, Act::Open(Popup::Shells), tone, node, |p, c| {
                badge(k, p, &shell.short);
                // (A long name is cut, not the rounds left or the arrow.)
                p.spawn(Node {
                    min_width: px(0.0),
                    overflow: Overflow::clip(),
                    ..default()
                })
                .with_children(|p| {
                    p.spawn(k.text(shell.name.clone(), Face::Strong, 13.0, c));
                });
                p.spawn(spacer());
                if let Some(n) = rounds {
                    p.spawn(k.text(format!("{n} left"), Face::Mono, 12.0, c));
                }
                p.spawn(k.icon(Icon::Down, 12.0, c));
            });
            p.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                ..default()
            })
            .with_children(|p| {
                let gun = &range.gun;
                let speed = format!("{:.0} m/s", shell.muzzle_velocity);
                value(k, p, "Muzzle", speed, None);
                let far = format!("{:.0} m", gun.range_m);
                if rounds.is_some() {
                    value(k, p, "Range", format!("{far} (fixed)"), None);
                } else {
                    let acts = (Act::Range(-50.0), Act::Range(50.0));
                    value(k, p, "Range", far, Some(acts));
                }
                // (The arrival angle: how steeply the shell comes down where it enters.)
                let drop = range.entry().map_or("-".to_string(), |(_, v)| {
                    format!("{:.1}°", (-v.y).atan2(v.x.abs()).to_degrees())
                });
                value(k, p, "Drop", drop, None);
            });
        });
        let node = Node {
            width: px(84.0),
            flex_shrink: 0.0,
            height: percent(100.0),
            flex_direction: FlexDirection::Column,
            ..default()
        };
        let tone = if rounds == Some(0) {
            Tone::NoFire
        } else {
            Tone::Fire
        };
        k.button(p, Act::Fire, tone, node, |p, c| {
            p.spawn(k.text("FIRE", Face::Strong, 24.0, c));
            p.spawn(k.text("F", Face::Mono, 11.0, c));
        });
    });
}

/// What would come of firing now, and whether that would win (if there is anything to win).
pub fn odds(k: Kit, p: &mut Spawner, now: &Prediction, goal: Option<&str>) {
    let o = now.odds;
    let enough = now.done || o.runs() >= ENOUGH;
    let note = match (now.possible, now.done, o.missed) {
        (false, ..) => "no shot".to_string(),
        (_, false, _) => "Calculating...".into(),
        (_, _, 0) => format!("{} runs", o.runs()),
        (_, _, missed) => format!("{} runs, {missed} miss", o.runs()),
    };
    p.spawn(k.panel(pad(column_of(7.0), 10.0)))
        .with_children(|p| {
            p.spawn(Node {
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                ..default()
            })
            .with_children(|p| {
                p.spawn(k.text("If you fire now", Face::Strong, 13.0, k.cols.text));
                p.spawn(k.text(note, Face::Mono, 10.0, k.cols.text_dim));
            });
            let bars = [
                ("Penetrates", o.penetrated, k.cols.white),
                ("Ricochets", o.ricochet, k.cols.white),
                ("Stopped", o.stopped, k.cols.white),
            ];
            let goal = goal.map(|name| (name, o.won, k.cols.brass));
            for (name, n, fill) in bars.into_iter().chain(goal) {
                chance(k, p, name, enough.then(|| o.share(n)), fill);
            }
        });
}

/// In a level with the prediction off, in the card's place: whether the no-prediction star is in
/// play, and a way to turn the prediction on.
pub fn prediction_off(k: Kit, p: &mut Spawner, unseen: bool) {
    let node = Node {
        align_items: AlignItems::Center,
        ..pad(row(8.0), 8.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        let (icon, color) = match unseen {
            true => (Icon::Star, k.cols.brass),
            false => (Icon::NoStar, k.cols.text_dim),
        };
        p.spawn(k.icon(icon, 14.0, color));
        let line = match unseen {
            true => "Prediction off · no-prediction star in play",
            false => "Prediction off",
        };
        p.spawn(k.text(line, Face::Text, 12.0, k.cols.text));
        p.spawn(Node {
            flex_grow: 1.0,
            ..default()
        });
        let on = Act::Set(Setting::Flag(Flag::Hardcore, false));
        let node = Node {
            height: px(24.0),
            padding: UiRect::horizontal(px(8.0)),
            ..default()
        };
        k.text_button(p, on, Tone::Normal, "Turn on", node);
    });
}

/// Width of the question before the prediction is turned on mid-level.
pub const CONFIRM_W: f32 = 400.0;

/// Turn the prediction on mid-level? It loses the no-prediction star for this attempt.
pub fn confirm_prediction(k: Kit, p: &mut Spawner) {
    let node = Node {
        width: px(CONFIRM_W),
        ..pad(column(10.0), 16.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        let head = "Turn the prediction on?";
        p.spawn(k.text(head, Face::Strong, 16.0, k.cols.text));
        let why = "You'll lose the no-prediction star for this attempt. The other two stars are \
                   still open.";
        p.spawn(k.para(why, 13.0, k.cols.text_dim));
        p.spawn(Node {
            justify_content: JustifyContent::FlexEnd,
            ..fill_row(8.0)
        })
        .with_children(|p| {
            let node = || Node {
                height: px(32.0),
                padding: UiRect::horizontal(px(12.0)),
                ..default()
            };
            k.text_button(p, Act::Close, Tone::Brass, "Keep it off", node());
            k.text_button(p, Act::PredictionOn, Tone::Normal, "Turn on", node());
        });
    });
}

/// The line of the Damage view, and what its colours mean.
pub fn summary(k: Kit, p: &mut Spawner, line: &str, marks: &Marks) {
    let node = Node {
        align_items: AlignItems::Center,
        ..pad(column_of(5.0), 8.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        p.spawn(k.para(line, 14.0, k.cols.text));
        p.spawn(row(14.0)).with_children(|p| {
            for (color, name) in [
                (marks.whole, "intact"),
                (marks.hurt, "damaged"),
                (marks.out, "out of action"),
                (marks.track, "fragments"),
            ] {
                p.spawn(row(5.0)).with_children(|p| {
                    let square = Node {
                        width: px(8.0),
                        height: px(8.0),
                        ..default()
                    };
                    p.spawn((square, BackgroundColor(color.color())));
                    p.spawn(k.text(name, Face::Text, 11.0, k.cols.text_dim));
                });
            }
        });
    });
}

/// A chance (0 to 1, if it is known) as a bar with its percentage.
fn chance(k: Kit, p: &mut Spawner, name: &str, share: Option<f64>, fill: Rgb) {
    p.spawn(row(8.0)).with_children(|p| {
        p.spawn(Node {
            width: px(72.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|p| {
            p.spawn(k.text(name, Face::Text, 12.0, k.cols.text_dim));
        });
        let bar = Node {
            flex_grow: 1.0,
            height: px(10.0),
            ..default()
        };
        p.spawn(k.slot(bar, k.cols.line)).with_children(|p| {
            p.spawn((
                Node {
                    width: percent(100.0 * share.unwrap_or(0.0) as f32),
                    height: percent(100.0),
                    ..default()
                },
                BackgroundColor(fill.color()),
            ));
        });
        p.spawn(Node {
            width: px(34.0),
            flex_shrink: 0.0,
            justify_content: JustifyContent::FlexEnd,
            ..default()
        })
        .with_children(|p| {
            let s = share.map_or("-".to_string(), |s| format!("{:.0}%", 100.0 * s));
            p.spawn(k.text(s, Face::Mono, 12.0, k.cols.text));
        });
    });
}

fn value(k: Kit, p: &mut Spawner, name: &str, v: String, acts: Option<(Act, Act)>) {
    p.spawn(column(2.0)).with_children(|p| {
        p.spawn(k.text(name, Face::Text, 11.0, k.cols.text_dim));
        p.spawn(row(4.0)).with_children(|p| {
            let step = |p: &mut Spawner, act: Act, s: &str| {
                let node = Node {
                    width: px(17.0),
                    height: px(18.0),
                    ..default()
                };
                k.button(p, act, Tone::Normal, node, |p, c| {
                    p.spawn(k.text(s, Face::Mono, 12.0, c));
                });
            };
            let (less, more) = acts.unzip();
            if let Some(a) = less {
                step(p, a, "-");
            }
            p.spawn(k.text(v, Face::Mono, 13.0, k.cols.text));
            if let Some(a) = more {
                step(p, a, "+");
            }
        });
    });
}

pub fn picker(k: Kit, p: &mut Spawner, range: &Range, grid: PickerGrid) {
    let node = Node {
        flex_wrap: FlexWrap::Wrap,
        width: percent(100.0),
        ..pad(Node::default(), 6.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        for (i, s) in range.data.shells.iter().enumerate() {
            let on = i == range.shell_idx;
            let ring = if on { k.cols.white } else { k.cols.line };
            p.spawn(k.slot(
                Node {
                    margin: UiRect::axes(px(2.0), px(3.0)),
                    flex_shrink: 0.0,
                    width: px(grid.wide - 4.0 - 12.0 / grid.cols as f32),
                    ..pad(row(10.0), 6.0)
                },
                ring,
            ))
            .insert(k.hit(Act::Shell(i), Some(k.cols.slot)))
            .with_children(|p| {
                let long = 96.0;
                let high = (long * s.caliber_mm / s.length_mm) as f32;
                p.spawn((
                    ImageNode::new(k.art.shell(i)),
                    Node {
                        width: px(long as f32),
                        height: px(high),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
                p.spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: px(0.0),
                    ..column(4.0)
                })
                .with_children(|p| {
                    p.spawn(row(7.0)).with_children(|p| {
                        badge(k, p, &s.short);
                        p.spawn(k.text(
                            format!("{:.0} m/s", s.muzzle_velocity),
                            Face::Mono,
                            12.0,
                            k.cols.text_dim,
                        ));
                    });
                    // (Wraps where the card is narrow.)
                    p.spawn((
                        Text::new(s.name.clone()),
                        k.font(Face::Strong, 13.0),
                        TextColor(k.cols.text.color()),
                    ));
                    if !grid.short {
                        p.spawn(k.para(s.description.clone(), 11.0, k.cols.text_dim));
                        k.ratings(p, &ratings::shell(&range.data, s));
                    }
                });
            });
        }
    });
}

/// Width of the pause menu.
pub const MENU_W: f32 = 280.0;

/// The pause menu (Esc, or the menu button): PAUSED, the level and how the attempt stands
/// (`about`: its name and a summary; none in the test range), then what can be done. Restart and
/// Quit ask first (`asking`).
pub fn menu(k: Kit, p: &mut Spawner, about: Option<(String, String)>, asking: Option<Ask>) {
    let node = Node {
        width: px(MENU_W),
        ..pad(column(6.0), 12.0)
    };
    let in_level = about.is_some();
    p.spawn(k.panel(node)).with_children(|p| {
        p.spawn(k.text("PAUSED", Face::Logo, 22.0, k.cols.text));
        match &about {
            Some((name, summary)) => {
                p.spawn(k.text(name.clone(), Face::Strong, 13.0, k.cols.text));
                p.spawn(k.para(summary.clone(), 12.0, k.cols.text_dim));
            }
            None => {
                p.spawn(k.text("Test range", Face::Strong, 13.0, k.cols.text));
            }
        }
        p.spawn(k.rule());
        let wide = || Node {
            width: percent(100.0),
            height: px(32.0),
            justify_content: JustifyContent::FlexStart,
            padding: UiRect::horizontal(px(10.0)),
            ..default()
        };
        if let Some(ask) = asking {
            let (question, yes, act) = match (ask, in_level) {
                (Ask::Restart, _) => (
                    "Start the level again? What you bought goes back.",
                    "Start again",
                    Act::Retry,
                ),
                (Ask::Quit, true) => (
                    "Leave the level? This attempt is lost.",
                    "Quit to home",
                    Act::Go(Screen::Home),
                ),
                (Ask::Quit, false) => ("Quit the game?", "Quit", Act::Quit),
            };
            p.spawn(k.para(question, 13.0, k.cols.text));
            k.text_button(p, act, Tone::Brass, yes, wide());
            k.text_button(p, Act::Ask(None), Tone::Normal, "Cancel", wide());
            return;
        }
        let mut items = vec![(Act::Close, "Resume")];
        match in_level {
            true => items.extend([
                (Act::Ask(Some(Ask::Restart)), "Restart level (R)"),
                (Act::Open(Popup::Help), "Keys (? or F1)"),
                (Act::Open(Popup::Settings), "Settings"),
                (Act::Go(Screen::Levels), "Campaign map"),
                (Act::Ask(Some(Ask::Quit)), "Quit to home"),
            ]),
            false => items.extend([
                (Act::RepairAll, "Repair and reset all (R)"),
                (Act::Home, "Reset the camera (Home)"),
                (Act::Open(Popup::Help), "Keys (? or F1)"),
                (Act::Open(Popup::Settings), "Settings"),
                (Act::Go(Screen::Home), "Main menu"),
                (Act::Ask(Some(Ask::Quit)), "Quit game"),
            ]),
        }
        for (act, name) in items {
            let tone = if act == Act::Close {
                Tone::Brass
            } else {
                Tone::Normal
            };
            k.text_button(p, act, tone, name, wide());
        }
    });
}

/// The help window in the editor.
const EDITOR_HELP: [(&str, &str); 7] = [
    (
        "Tools",
        "V select   B brush   P plate   O polygon (Enter or the first corner closes it)   C arc   Esc put the tool down",
    ),
    (
        "Select",
        "click, Shift-click for several   drag moves   pull the white squares: ends, corners, inner face   the outer face stays where it is",
    ),
    (
        "Change",
        "Q/E angle   W/S thickness   M mirror   D duplicate   A array   Del delete   U undo   Shift+U redo (or Cmd+Z)",
    ),
    (
        "Snapping",
        "G grid   5° button for angles   corners join by themselves   hold Shift for none",
    ),
    (
        "Mirror",
        "copies go to the other side of the dashed line; drag it by its square on the ground",
    ),
    (
        "Tank",
        "Front and Side are two cuts through it: for shots at its front and at its side   Cmd+S save   saved tanks are in the Tanks tab of the test range",
    ),
    (
        "View",
        "1-5 views   L label the armor (Armor view)   wheel or pinch zoom   middle-drag or two fingers pan   Home whole tank   H hide the panels",
    ),
];

/// Width of the key overlay.
pub const KEYS_W: f32 = 1000.0;

/// The help window: in the editor its tools; elsewhere the key overlay (? or F1), every key of
/// the one key table by group, those that only work elsewhere dimmed and tagged where.
pub fn help(k: Kit, p: &mut Spawner, editing: bool, in_level: bool) {
    if !editing {
        return keys_overlay(k, p, in_level);
    }
    let lines: Vec<(&str, String)> = EDITOR_HELP.map(|(n, l)| (n, l.to_string())).into();
    p.spawn(k.panel(Node {
        width: px(560.0),
        ..pad(column(8.0), 12.0)
    }))
    .with_children(|p| {
        p.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|p| {
            p.spawn(k.text("HELP", Face::Strong, 15.0, k.cols.text));
            k.icon_button(p, Act::Close, Tone::Normal, Icon::Close, 24.0);
        });
        for (name, keys) in lines {
            p.spawn(k.rule());
            p.spawn(Node {
                column_gap: px(12.0),
                ..default()
            })
            .with_children(|p| {
                p.spawn(Node {
                    width: px(64.0),
                    flex_shrink: 0.0,
                    ..default()
                })
                .with_children(|p| {
                    p.spawn(k.text(name, Face::Strong, 13.0, k.cols.text));
                });
                p.spawn(k.para(keys, 13.0, k.cols.text_dim));
            });
        }
    });
}

fn keys_overlay(k: Kit, p: &mut Spawner, in_level: bool) {
    let groups = super::keys::overlay(in_level);
    // Three columns, the groups in order, about as long as each other.
    let total: usize = groups.iter().map(|g| g.1.len() + 2).sum();
    let mut columns: Vec<Vec<usize>> = vec![Vec::new()];
    let mut filled = 0;
    for (n, g) in groups.iter().enumerate() {
        let len = g.1.len() + 2;
        if filled > 0 && filled + len / 2 > total.div_ceil(3) && columns.len() < 3 {
            columns.push(Vec::new());
            filled = 0;
        }
        columns.last_mut().expect("one at least").push(n);
        filled += len;
    }
    p.spawn(k.panel(Node {
        width: px(KEYS_W),
        ..pad(column(8.0), 12.0)
    }))
    .with_children(|p| {
        p.spawn(Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|p| {
            let here = if in_level {
                "in levels"
            } else {
                "in the test range"
            };
            p.spawn(k.text("KEYS", Face::Strong, 15.0, k.cols.text));
            let note = format!(
                "Dimmed keys work elsewhere, not {here}.   {}",
                super::keys::SHIFT
            );
            p.spawn(k.text(note, Face::Text, 12.0, k.cols.text_dim));
            k.icon_button(p, Act::Close, Tone::Normal, Icon::Close, 24.0);
        });
        p.spawn(k.rule());
        p.spawn(Node {
            column_gap: px(16.0),
            ..default()
        })
        .with_children(|p| {
            for col in columns {
                p.spawn(Node {
                    width: px((KEYS_W - 24.0 - 32.0) / 3.0),
                    flex_shrink: 0.0,
                    ..column(3.0)
                })
                .with_children(|p| {
                    for n in col {
                        let (name, lines) = &groups[n];
                        p.spawn(k.text(*name, Face::Strong, 13.0, k.cols.brass));
                        for l in lines {
                            let d = k.cols.text_dim;
                            let dim = Rgb(d.0 * 0.6, d.1 * 0.6, d.2 * 0.6);
                            let (key_c, what_c) = match l.elsewhere {
                                None => (k.cols.text, k.cols.text_dim),
                                Some(_) => (dim, dim),
                            };
                            p.spawn(Node {
                                column_gap: px(8.0),
                                ..default()
                            })
                            .with_children(|p| {
                                p.spawn(Node {
                                    width: px(96.0),
                                    flex_shrink: 0.0,
                                    ..default()
                                })
                                .with_children(|p| {
                                    p.spawn(k.para(l.keys, 12.0, key_c));
                                });
                                let what = match l.elsewhere {
                                    Some(w) => format!("{} · {w}", l.what),
                                    None => l.what.to_string(),
                                };
                                p.spawn(k.para(what, 12.0, what_c));
                            });
                        }
                    }
                });
            }
        });
    });
}

/// A box of plain text: toasts, what is under the mouse, the overlays.
/// What a module is, how it is and what that means, with what else there is to say about the place
/// under the mouse below it.
pub fn module_card(k: Kit, p: &mut Spawner, card: &ModuleCard, more: &str) {
    let tint = match card.condition {
        ModuleCondition::Intact => k.cols.fine,
        ModuleCondition::Damaged => k.cols.wounded,
        ModuleCondition::Destroyed => k.cols.broken,
    };
    let node = Node {
        width: px(MODULE_CARD_W),
        ..pad(column(5.0), 9.0)
    };
    p.spawn(k.raised(node, k.cols.panel.color()))
        .with_children(|p| {
            p.spawn(row(7.0)).with_children(|p| {
                p.spawn((
                    Node {
                        width: px(9.0),
                        height: px(9.0),
                        ..default()
                    },
                    BackgroundColor(tint.color()),
                ));
                p.spawn(k.text(card.name, Face::Strong, 14.0, k.cols.text));
                p.spawn(k.text(card.condition.label(), Face::Text, 13.0, k.cols.text_dim));
            });
            p.spawn(k.slot(
                Node {
                    height: px(8.0),
                    width: percent(100.0),
                    ..default()
                },
                k.cols.line,
            ))
            .with_children(|p| {
                p.spawn((
                    Node {
                        width: percent(100.0 * card.lost as f32),
                        height: percent(100.0),
                        ..default()
                    },
                    BackgroundColor(k.cols.white.color()),
                ));
            });
            p.spawn(k.text(
                format!("{}% destroyed", whole_percent(card.lost)),
                Face::Mono,
                11.0,
                k.cols.text,
            ));
            p.spawn(k.para(card.meaning.clone(), 12.0, k.cols.text));
            if !more.is_empty() {
                p.spawn(k.rule());
                p.spawn(k.text(more, Face::Mono, 11.0, k.cols.text_dim));
            }
        });
}

/// A share in percent. Only nothing at all is 0, and only all of it 100.
pub fn whole_percent(share: f64) -> u32 {
    let p = (share * 100.0).round() as u32;
    match share {
        s if s <= 0.0 => 0,
        s if s >= 1.0 => 100,
        _ => p.clamp(1, 99),
    }
}

pub const MODULE_CARD_W: f32 = 250.0;

pub fn note(k: Kit, p: &mut Spawner, text: String, face: Face) {
    let mut node = pad(Node::default(), 7.0);
    node.padding.left = px(10.0);
    node.padding.right = px(10.0);
    let size = if face == Face::Mono { 11.0 } else { 13.0 };
    p.spawn((
        node,
        BackgroundColor(k.cols.panel.color().with_alpha(0.92)),
        Outline::new(px(1.0), px(0.0), k.cols.outline.color()),
    ))
    .with_children(|p| {
        p.spawn(k.text(text, face, size, k.cols.text));
    });
}
