//! The panels of attacker mode: main menu, list of levels, objective, shop, and how it ended.

use super::Popup;
use super::act::{Act, Flag, Setting};
use super::art::{CUT_PICTURE, Icon};
use super::kit::*;
use super::layout::*;
use super::panels::{badge, fill_row};
use crate::attacker::{Attacker, Ending, Play, Screen, cell_label};
use crate::state::Range;
use bevy::prelude::*;
use overmatch_core::attack::{Level, Objective, Progress, Rules, Stars, Way, price};
use overmatch_core::data::GunDef;
use overmatch_core::penetration::{self, Measured};
use overmatch_core::{Facing, GameData};

fn side(facing: Facing) -> &'static str {
    match facing {
        Facing::Front => "Front",
        Facing::Side => "Side",
    }
}

pub fn tank_name<'a>(data: &'a GameData, level: &Level) -> &'a str {
    data.tank(&level.tank).map_or("?", |t| &t.name)
}

/// "Level 2 · Panzer IV"
pub fn heading(data: &GameData, n: usize, level: &Level) -> String {
    format!("Level {} · {}", n + 1, tank_name(data, level))
}

/// "one round", "3 rounds"
fn count(n: u32, what: &str) -> String {
    match n {
        1 => format!("one {what}"),
        n => format!("{n} {what}s"),
    }
}

fn share(v: f64) -> String {
    format!("{:.0}%", v * 100.0)
}

fn filler() -> Node {
    Node {
        flex_grow: 1.0,
        ..default()
    }
}

/// The picture of a level's tank, `scale` points for each of its pixels.
fn picture(k: Kit, p: &mut Spawner, data: &GameData, level: &Level, scale: f32) {
    let n = data.tanks.iter().position(|t| t.id == level.tank);
    let dim = if level.closed.is_some() { 0.35 } else { 1.0 };
    let (w, h) = CUT_PICTURE;
    p.spawn((
        ImageNode::new(k.art.cut(n.unwrap_or(0), level.facing))
            .with_color(Color::srgb(dim, dim, dim)),
        Node {
            width: px(w as f32 * scale),
            height: px(h as f32 * scale),
            flex_shrink: 0.0,
            ..default()
        },
    ));
}

/// A name on the left and what it is on the right.
fn fact(k: Kit, p: &mut Spawner, name: &str, value: impl Into<String>) {
    p.spawn(fill_row(8.0)).with_children(|p| {
        p.spawn(k.text(name, Face::Text, 13.0, k.cols.text_dim));
        p.spawn(filler());
        p.spawn(k.text(value, Face::Mono, 13.0, k.cols.text));
    });
}

/// What wins the level, in plain words.
pub fn objective_text(data: &GameData, level: &Level, rules: &Rules) -> String {
    match level.objective {
        Objective::AmmoHunt => format!(
            "Cook off an ammo rack, or destroy {} of one.",
            share(rules.ammo_lost)
        ),
        Objective::Knockout => {
            let crew = data.tank(&level.tank);
            let crew = crew.map_or(0, |t| t.section(level.facing).crew.len());
            let needed = (crew as f64 * rules.crew_share).ceil();
            format!(
                "Cook off the ammunition, or put {needed} of its {crew} crew down, or break both gun and engine."
            )
        }
    }
}

/// The main menu.
pub fn home(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData) {
    p.spawn(k.text("OVERMATCH", Face::Logo, 46.0, k.cols.text));
    let line = "Every armor pixel is the simulation.";
    p.spawn(k.text(line, Face::Text, 15.0, k.cols.text_dim));
    let gap = Node {
        height: px(20.0),
        ..default()
    };
    p.spawn(gap);
    let (stars, all) = a.stars();
    let wide = || Node {
        width: percent(100.0),
        height: px(42.0),
        padding: UiRect::horizontal(px(14.0)),
        justify_content: JustifyContent::FlexStart,
        ..default()
    };
    k.button(p, Act::Go(Screen::Levels), Tone::Brass, wide(), |p, c| {
        p.spawn(k.text("Campaign", Face::Strong, 17.0, c));
        p.spawn(filler());
        p.spawn(row(5.0)).with_children(|p| {
            p.spawn(k.text(format!("{stars} / {all}"), Face::Mono, 14.0, c));
            p.spawn(k.icon(Icon::Star, 14.0, c));
        });
    });
    for (act, name) in [
        (Act::Go(Screen::Range), "Test range"),
        (Act::Open(Popup::Settings), "Settings"),
        (Act::Quit, "Quit"),
    ] {
        k.button(p, act, Tone::Normal, wide(), |p, c| {
            p.spawn(k.text(name, Face::Strong, 17.0, c));
        });
    }
    let Some((n, level)) = a.last_level().map(|n| (n, &a.levels.levels[n])) else {
        return;
    };
    let node = Node {
        margin: UiRect::top(px(14.0)),
        width: percent(100.0),
        ..pad(row(12.0), 10.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        p.spawn(k.slot(pad(Node::default(), 3.0), k.cols.line))
            .with_children(|p| picture(k, p, data, level, 1.0));
        p.spawn(Node {
            flex_grow: 1.0,
            ..column(4.0)
        })
        .with_children(|p| {
            p.spawn(k.text("CONTINUE", Face::Strong, 11.0, k.cols.text_dim));
            let name = heading(data, n, level);
            p.spawn(k.text(name, Face::Strong, 14.0, k.cols.text));
            let about = format!("{} · budget {}", side(level.facing), level.budget);
            p.spawn(k.text(about, Face::Text, 12.0, k.cols.text_dim));
            k.text_button(p, Act::Play(n), Tone::Brass, "Play", Node::default());
        });
    });
}

/// What the reel behind the main menu shows, and the way to the next clip.
pub fn caption(k: Kit, p: &mut Spawner, what: &str, yours: bool) {
    let node = Node {
        width: percent(100.0),
        height: percent(100.0),
        align_items: AlignItems::Center,
        ..pad(row(10.0), 8.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        p.spawn(Node {
            flex_grow: 1.0,
            min_width: px(0.0),
            ..column(2.0)
        })
        .with_children(|p| {
            if yours {
                p.spawn(k.text("FROM YOUR GAMES", Face::Strong, 10.0, k.cols.brass));
            }
            p.spawn(k.text(what, Face::Text, 12.0, k.cols.text));
        });
        let node = Node {
            height: px(30.0),
            padding: UiRect::horizontal(px(10.0)),
            flex_shrink: 0.0,
            ..default()
        };
        k.button(p, Act::NextClip, Tone::Normal, node, |p, c| {
            p.spawn(k.text("Next  Right", Face::Strong, 12.0, c));
        });
    });
}

/// Over the list of levels.
pub fn levels_title(k: Kit, p: &mut Spawner) {
    p.spawn(k.panel(pad(fill_row(10.0), 5.0)))
        .with_children(|p| {
            k.icon_button(p, Act::Go(Screen::Home), Tone::Normal, Icon::Back, 27.0);
            p.spawn(k.text("OVERMATCH", Face::Logo, 19.0, k.cols.text));
            let what = "CAMPAIGN · UNITED STATES";
            p.spawn(k.text(what, Face::Strong, 13.0, k.cols.text_dim));
        });
}

pub fn level_title(k: Kit, p: &mut Spawner, name: &str) {
    p.spawn(k.panel(pad(fill_row(10.0), 5.0)))
        .with_children(|p| {
            k.icon_button(p, Act::Open(Popup::Menu), Tone::Normal, Icon::Menu, 27.0);
            p.spawn(k.text("OVERMATCH", Face::Logo, 19.0, k.cols.text));
            p.spawn(k.text(name, Face::Strong, 13.0, k.cols.text));
        });
}

/// All stars earned, and the settings.
pub fn total(k: Kit, p: &mut Spawner, (stars, all): (u32, u32), settings_open: bool) {
    p.spawn(k.panel(pad(fill_row(6.0), 5.0)))
        .with_children(|p| {
            p.spawn(Node {
                width: px(4.0),
                ..default()
            });
            p.spawn(k.text(format!("{stars} / {all}"), Face::Mono, 14.0, k.cols.text));
            p.spawn(k.icon(Icon::Star, 14.0, k.cols.brass));
            p.spawn(filler());
            let tone = if settings_open {
                Tone::White
            } else {
                Tone::Normal
            };
            let act = Act::Open(Popup::Settings);
            k.icon_button(p, act, tone, Icon::Settings, 27.0);
        });
}

/// The panel under the campaign map: the level that is picked, the gun it is fought with, and
/// PLAY.
pub fn detail(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, window: Vec2) {
    let Some(level) = a.levels.levels.get(a.chosen) else {
        return;
    };
    let (best, rules) = (a.best_of(level), &a.levels.rules);
    let playable = a.playable(data, a.chosen);
    let node = Node {
        flex_grow: 1.0,
        min_width: px(0.0),
        height: percent(100.0),
        ..pad(row(14.0), 12.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        // The tank, where there is room for it.
        if window.x >= 1280.0 {
            let frame = Node {
                width: px(196.0),
                height: percent(100.0),
                flex_shrink: 0.0,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            };
            p.spawn(k.slot(frame, k.cols.line))
                .with_children(|p| picture(k, p, data, level, 1.5));
        }
        let about = Node {
            flex_grow: 1.0,
            flex_basis: px(0.0),
            min_width: px(0.0),
            ..column(5.0)
        };
        p.spawn(about).with_children(|p| {
            let scene = level.backdrop.as_deref().and_then(|id| {
                let all = crate::backdrop::scenes().iter();
                all.clone()
                    .find(|s| s.id == id)
                    .map(|s| s.name.to_uppercase())
            });
            let mut line = vec![format!("LEVEL {}", a.chosen + 1)];
            line.extend(scene);
            line.push(side(level.facing).to_uppercase());
            line.push(format!("{:.0} M", level.range_m));
            p.spawn(k.text(line.join(" · "), Face::Strong, 11.0, k.cols.text_dim));
            p.spawn(k.text(tank_name(data, level), Face::Strong, 22.0, k.cols.text));
            let what = match &level.closed {
                Some(why) => why.clone(),
                None if !playable => locked_why(a, data, level),
                None => objective_text(data, level, rules),
            };
            p.spawn(k.para(what, 12.0, k.cols.text_dim));
            if level.closed.is_some() {
                return;
            }
            p.spawn(row(14.0)).with_children(|p| {
                for (name, value) in [("Budget", level.budget), ("Par", level.par)] {
                    p.spawn(row(5.0)).with_children(|p| {
                        p.spawn(k.text(name, Face::Text, 12.0, k.cols.text_dim));
                        p.spawn(k.text(format!("{value}"), Face::Mono, 12.0, k.cols.text));
                    });
                }
            });
            // The three stars, each with what earns it (and the cell size, if another).
            let earned = best.map_or(Stars::default(), |b| b.earned);
            let tags = best.and_then(|b| b.tags).unwrap_or([None; 3]);
            p.spawn(Node {
                flex_wrap: FlexWrap::Wrap,
                ..row(12.0)
            })
            .with_children(|p| {
                for ((done, rule), tag) in [
                    (earned.par, "Under par".to_string()),
                    (earned.no_prediction, "No prediction".to_string()),
                    (earned.bonus, level.bonus.label(data, rules)),
                ]
                .into_iter()
                .zip(tags)
                {
                    let (icon, color) = match done {
                        true => (Icon::Star, k.cols.brass),
                        false => (Icon::NoStar, k.cols.text_dim),
                    };
                    let rule = match tag.filter(|_| done) {
                        Some(c) => format!("{rule} · {c} mm"),
                        None => rule,
                    };
                    p.spawn(row(4.0)).with_children(|p| {
                        p.spawn(k.icon(icon, 12.0, color));
                        let text = if done { k.cols.text } else { k.cols.text_dim };
                        p.spawn(k.text(rule, Face::Text, 12.0, text));
                    });
                }
            });
        });
        gun_slot(k, p, data, level.player_gun(data));
        let tone = if playable { Tone::Brass } else { Tone::Off };
        let node = Node {
            width: px(116.0),
            height: px(54.0),
            flex_shrink: 0.0,
            align_self: AlignSelf::Center,
            ..default()
        };
        k.button(p, Act::Play(a.chosen), tone, node, |p, c| {
            p.spawn(k.text("PLAY", Face::Strong, 20.0, c));
        });
    });
}

/// Why a level cannot be played yet: the guns open in order.
fn locked_why(a: &Attacker, data: &GameData, level: &Level) -> String {
    let g = data.guns.iter().position(|g| g.id == level.gun);
    let before = g
        .and_then(|g| g.checked_sub(1))
        .and_then(|g| data.guns.get(g));
    match before {
        Some(gun) => format!(
            "Locked: win every level with the {} first. {}",
            gun.name,
            objective_text(data, level, &a.levels.rules)
        ),
        None => "Locked.".into(),
    }
}

/// The player's tank standing still, `scale` points for each of its sprite pixels.
pub fn sprite(k: Kit, p: &mut Spawner, tank: &str, scale: f32) {
    if let Some(t) = k.art.player(tank) {
        p.spawn((
            ImageNode::new(t.idle.clone()),
            Node {
                width: px(t.size.x * scale),
                height: px(t.size.y * scale),
                flex_shrink: 0.0,
                ..default()
            },
        ));
    }
}

/// The rounds a gun fires, by their codes.
fn rounds(k: Kit, p: &mut Spawner, data: &GameData, gun: &GunDef) {
    let shells: Vec<_> = gun.rounds.iter().filter_map(|id| data.shell(id)).collect();
    if shells.is_empty() {
        p.spawn(k.text("No rounds yet", Face::Text, 11.0, k.cols.text_dim));
    }
    for s in shells {
        badge(k, p, &s.short);
    }
}

/// The gun a level is fought with.
fn gun_slot(k: Kit, p: &mut Spawner, data: &GameData, gun: Option<&GunDef>) {
    let Some(gun) = gun else { return };
    let node = Node {
        width: px(224.0),
        height: percent(100.0),
        flex_shrink: 0.0,
        ..pad(column(5.0), 8.0)
    };
    p.spawn(k.slot(node, k.cols.line)).with_children(|p| {
        p.spawn(k.text("YOUR GUN", Face::Strong, 10.0, k.cols.text_dim));
        p.spawn(Node {
            width: percent(100.0),
            height: px(56.0),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::FlexEnd,
            ..default()
        })
        .with_children(|p| sprite(k, p, &gun.tank, 0.5));
        p.spawn(row(6.0)).with_children(|p| {
            p.spawn(k.text(gun.name.clone(), Face::Mono, 13.0, k.cols.brass));
            p.spawn(k.text(gun.tank_name.clone(), Face::Text, 12.0, k.cols.text_dim));
        });
        p.spawn(row(4.0)).with_children(|p| rounds(k, p, data, gun));
    });
}

/// The gun this win opened, if it opened one: the first of those it opened that has a level to
/// play.
fn opened(a: &Attacker, data: &GameData, play: &Play) -> Option<usize> {
    let new = play.guns_before..a.guns_open(data);
    let levels = &a.levels.levels;
    let used = |g: usize| {
        (0..levels.len()).any(|n| levels[n].gun == data.guns[g].id && a.playable(data, n))
    };
    new.clone().find(|&g| used(g)).or(new.clone().next())
}

/// Head-on penetration of a gun's best round at the muzzle, mm of steel: the sim's own figure
/// (overmatch_core::penetration), not a formula.
fn best_mm(gun: &GunDef, measured: &[Measured]) -> Option<f64> {
    let mm = |id: &String| measured.iter().find(|m| &m.shell == id).map(|m| m.mm);
    gun.rounds.iter().filter_map(mm).reduce(f64::max)
}

/// On the win screen: the gun the win opened (canvas board UnlockGun).
fn unlocked(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, (level, g): (&Level, usize)) {
    let gun = &data.guns[g];
    let measured = penetration::embedded();
    p.spawn(Node {
        width: percent(100.0),
        align_items: AlignItems::Center,
        ..row(10.0)
    })
    .with_children(|p| {
        let line = || {
            (
                Node {
                    flex_grow: 1.0,
                    height: px(1.0),
                    ..default()
                },
                BackgroundColor(k.cols.brass.color().with_alpha(0.6)),
            )
        };
        p.spawn(line());
        p.spawn(k.text("NEW GUN UNLOCKED", Face::Strong, 12.0, k.cols.brass));
        p.spawn(line());
    });
    let node = Node {
        width: percent(100.0),
        ..pad(column(10.0), 12.0)
    };
    p.spawn(k.slot(node, k.cols.brass)).with_children(|p| {
        p.spawn(Node {
            width: percent(100.0),
            justify_content: JustifyContent::Center,
            ..default()
        })
        .with_children(|p| sprite(k, p, &gun.tank, 0.5));
        p.spawn(Node {
            width: percent(100.0),
            ..row(12.0)
        })
        .with_children(|p| {
            p.spawn(column(3.0)).with_children(|p| {
                p.spawn(k.text(gun.name.clone(), Face::Strong, 20.0, k.cols.text));
                let on = format!("on the {} · {}", gun.tank_name, gun.year);
                p.spawn(k.text(on, Face::Text, 12.0, k.cols.text_dim));
            });
            p.spawn(filler());
            p.spawn(column(3.0)).with_children(|p| {
                let mm =
                    |m: Option<f64>| m.map_or("no rounds yet".into(), |m| format!("≈ {m:.0} mm"));
                let old = level.player_gun(data);
                for (name, m, color) in [
                    (
                        "Best round, head-on".to_string(),
                        best_mm(gun, &measured),
                        k.cols.text,
                    ),
                    (
                        format!("Your {}", old.map_or("gun", |o| o.name.as_str())),
                        old.and_then(|o| best_mm(o, &measured)),
                        k.cols.text_dim,
                    ),
                ] {
                    p.spawn(row(10.0)).with_children(|p| {
                        p.spawn(k.text(name, Face::Text, 12.0, k.cols.text_dim));
                        p.spawn(filler());
                        p.spawn(k.text(mm(m), Face::Mono, 12.0, color));
                    });
                }
            });
        });
        // Each round with what it gets through head-on at the muzzle, as the sim measures it.
        p.spawn(column(3.0)).with_children(|p| {
            p.spawn(k.text("Rounds, head-on", Face::Text, 12.0, k.cols.text_dim));
            let shells = gun.rounds.iter().filter_map(|id| data.shell(id));
            for s in shells {
                p.spawn(Node {
                    width: percent(100.0),
                    align_items: AlignItems::Center,
                    ..row(6.0)
                })
                .with_children(|p| {
                    badge(k, p, &s.short);
                    p.spawn(k.text(s.name.clone(), Face::Text, 12.0, k.cols.text));
                    p.spawn(filler());
                    let m = measured.iter().find(|m| m.shell == s.id);
                    let mm = m.map_or("–".into(), |m| format!("≈ {:.0} mm", m.mm));
                    p.spawn(k.text(mm, Face::Mono, 12.0, k.cols.text));
                });
            }
        });
        let levels = &a.levels.levels;
        let first = (0..levels.len()).find(|&n| levels[n].gun == gun.id && a.playable(data, n));
        if let Some(n) = first {
            let words = format!(
                "You fire it from level {}, the {}.",
                n + 1,
                tank_name(data, &levels[n])
            );
            p.spawn(k.text(words, Face::Text, 12.0, k.cols.text_dim));
        }
    });
}

/// How far along a way to win is, in a few words.
fn how_far(way: Way, p: &Progress, rules: &Rules) -> String {
    match way {
        Way::CookOff if p.cook_off => "yes".into(),
        Way::CookOff => "no".into(),
        Way::Ammo => format!("{} / {}", share(p.ammo_lost), share(rules.ammo_lost)),
        Way::Crew => format!("{} / {}", p.crew_down, p.crew_needed),
        Way::GunAndEngine => match (p.gun_out, p.engine_out) {
            (true, true) => "both out".into(),
            (true, false) => "gun out".into(),
            (false, true) => "engine out".into(),
            _ => "both work".into(),
        },
    }
}

/// How far the level is won, and the money.
pub fn objective(k: Kit, p: &mut Spawner, play: &Play, level: &Level, rules: &Rules) {
    p.spawn(k.panel(pad(column(9.0), 10.0))).with_children(|p| {
        p.spawn(k.text("OBJECTIVE", Face::Strong, 11.0, k.cols.text_dim));
        let name = level.objective.label();
        p.spawn(k.text(name, Face::Strong, 17.0, k.cols.text));
        let ways = play.progress.ways(level.objective, rules);
        for &(way, far) in &ways {
            p.spawn(column(4.0)).with_children(|p| {
                p.spawn(fill_row(6.0)).with_children(|p| {
                    p.spawn(k.text(way.label(), Face::Text, 13.0, k.cols.text));
                    p.spawn(filler());
                    let far = how_far(way, &play.progress, rules);
                    p.spawn(k.text(far, Face::Mono, 12.0, k.cols.text_dim));
                });
                k.bar(p, far, k.cols.white, None);
            });
        }
        let any = match ways.len() {
            1 => "A cook-off wins as well.",
            _ => "Any one of these wins.",
        };
        p.spawn(k.text(any, Face::Text, 12.0, k.cols.text_dim));
        p.spawn(k.rule());
        let a = &play.attempt;
        p.spawn(fill_row(6.0)).with_children(|p| {
            p.spawn(k.text("Budget left", Face::Text, 13.0, k.cols.text_dim));
            p.spawn(filler());
            p.spawn(k.text(format!("{}", a.left()), Face::Mono, 20.0, k.cols.text));
        });
        let of = |v: u32| v as f64 / a.budget.max(1) as f64;
        k.bar(p, of(a.spent), k.cols.white, Some(of(level.par)));
        p.spawn(fill_row(6.0)).with_children(|p| {
            let spent = format!("{} spent", a.spent);
            p.spawn(k.text(spent, Face::Mono, 12.0, k.cols.text_dim));
            p.spawn(filler());
            let par = format!("par {}", level.par);
            p.spawn(k.text(par, Face::Mono, 12.0, k.cols.brass));
        });
    });
}

/// The shop: a row for each shell of the level's gun.
pub fn shop(
    k: Kit,
    p: &mut Spawner,
    range: &Range,
    (play, hardcore): (&Play, bool),
    (level, shells, gun_row): (&Level, &[usize], bool),
    row_h: f32,
) {
    let a = &play.attempt;
    // (As wide as its place, not as its widest row: a long shell name pushed the buttons off.)
    let panel = Node {
        width: percent(100.0),
        min_width: px(0.0),
        ..pad(column(0.0), 8.0)
    };
    p.spawn(k.panel(panel)).with_children(|p| {
        p.spawn(Node {
            height: px(26.0),
            ..fill_row(8.0)
        })
        .with_children(|p| {
            p.spawn(k.text("Buy rounds", Face::Strong, 15.0, k.cols.text));
            p.spawn(filler());
            let gun = level.player_gun(&range.data);
            let calibre = gun.map_or(String::new(), |g| format!("{:.0} mm", g.caliber_mm));
            p.spawn(k.text(calibre, Face::Mono, 12.0, k.cols.text_dim));
        });
        // The level's gun, at the top: the shop sells only its rounds.
        if let Some(gun) = level.player_gun(&range.data).filter(|_| gun_row) {
            p.spawn(Node {
                height: px(GUN_ROW_H),
                flex_shrink: 0.0,
                align_items: AlignItems::Center,
                ..fill_row(10.0)
            })
            .with_children(|p| {
                sprite(k, p, &gun.tank, 0.5);
                p.spawn(column(3.0)).with_children(|p| {
                    p.spawn(k.text(gun.name.clone(), Face::Mono, 13.0, k.cols.brass));
                    let on = format!("on the {} · {}", gun.tank_name, gun.year);
                    p.spawn(k.text(on, Face::Text, 11.0, k.cols.text_dim));
                });
            });
        }
        for &i in shells {
            let s = &range.data.shells[i];
            let on = i == range.shell_idx;
            let ring = if on { k.cols.white } else { k.cols.line };
            p.spawn(k.slot(
                Node {
                    height: px(row_h - 6.0),
                    margin: UiRect::vertical(px(3.0)),
                    flex_shrink: 0.0,
                    ..pad(row(10.0), 6.0)
                },
                ring,
            ))
            .insert(k.hit(Act::Shell(i), Some(k.cols.slot)))
            .with_children(|p| {
                let long = 80.0;
                p.spawn((
                    ImageNode::new(k.art.shell(i)),
                    Node {
                        width: px(long),
                        height: px(long * (s.caliber_mm / s.length_mm) as f32),
                        flex_shrink: 0.0,
                        ..default()
                    },
                ));
                p.spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: px(0.0),
                    // (Clip alone keeps the longest name's width; this lets the column shrink.)
                    min_width: px(0.0),
                    overflow: Overflow::clip(),
                    ..column(3.0)
                })
                .with_children(|p| {
                    p.spawn(row(6.0)).with_children(|p| {
                        badge(k, p, &s.short);
                        p.spawn(k.text(s.name.clone(), Face::Strong, 12.0, k.cols.text));
                    });
                    // (As many whole lines as there is room for.)
                    let lines = ((row_h - 32.0) / 14.0).floor().max(1.0);
                    p.spawn(Node {
                        max_height: px(14.0 * lines),
                        overflow: Overflow::clip(),
                        ..default()
                    })
                    .with_children(|p| {
                        p.spawn(k.para(s.description.clone(), 11.0, k.cols.text_dim));
                    });
                });
                let cost = price(&range.data, s);
                let dear = cost > a.left();
                let color = if dear { k.cols.text_dim } else { k.cols.text };
                p.spawn(k.text(format!("{cost}"), Face::Mono, 14.0, color));
                p.spawn(row(5.0)).with_children(|p| {
                    let step = |p: &mut Spawner, act: Act, on: bool, s: &str| {
                        let node = Node {
                            width: px(22.0),
                            height: px(22.0),
                            ..default()
                        };
                        let tone = if on { Tone::Normal } else { Tone::Off };
                        k.button(p, act, tone, node, |p, c| {
                            p.spawn(k.text(s, Face::Mono, 14.0, c));
                        });
                    };
                    let have = a.rounds(&s.id);
                    step(p, Act::Sell(s.id.clone()), have > 0, "−");
                    p.spawn(Node {
                        width: px(20.0),
                        justify_content: JustifyContent::Center,
                        ..default()
                    })
                    .with_children(|p| {
                        p.spawn(k.text(format!("{have}"), Face::Mono, 14.0, k.cols.text));
                    });
                    step(p, Act::Buy(s.id.clone()), !dear, "+");
                });
            });
        }
        prediction_row(k, p, play, hardcore);
        p.spawn(Node {
            height: px(40.0),
            margin: UiRect::top(px(4.0)),
            ..fill_row(8.0)
        })
        .with_children(|p| {
            let costs = shells.iter().map(|&i| {
                let s = &range.data.shells[i];
                a.rounds(&s.id) * price(&range.data, s)
            });
            let total: u32 = costs.sum();
            p.spawn(column(1.0)).with_children(|p| {
                let have = format!("Loadout: {}, {total}", count(a.rounds_in_all(), "round"));
                p.spawn(k.text(have, Face::Mono, 13.0, k.cols.text));
                let left = format!("{} left to spend", a.left());
                p.spawn(k.text(left, Face::Mono, 12.0, k.cols.text_dim));
            });
            p.spawn(filler());
            let node = Node {
                width: px(120.0),
                height: px(34.0),
                ..default()
            };
            k.button(p, Act::Close, Tone::Brass, node, |p, c| {
                p.spawn(k.text("DONE", Face::Strong, 15.0, c));
            });
        });
    });
}

/// The shop's Prediction row: On, or Off for the no-prediction star.
fn prediction_row(k: Kit, p: &mut Spawner, play: &Play, hardcore: bool) {
    p.spawn(Node {
        height: px(44.0),
        margin: UiRect::top(px(4.0)),
        ..fill_row(8.0)
    })
    .with_children(|p| {
        p.spawn(column(2.0)).with_children(|p| {
            p.spawn(k.text("Prediction", Face::Strong, 13.0, k.cols.text));
            let line = match (play.attempt.shots.is_empty(), play.star_in_play(hardcore)) {
                (true, _) => "Turn it off before your first shot to earn a star.",
                (false, true) => "Off since the first shot: the star is in play.",
                (false, false) => "On for a shot: no no-prediction star this attempt.",
            };
            p.spawn(k.text(line, Face::Text, 11.0, k.cols.text_dim));
        });
        p.spawn(filler());
        p.spawn(row(0.0)).with_children(|p| {
            for (off, name) in [(false, "On"), (true, "Off")] {
                let act = Act::Set(Setting::Flag(Flag::Hardcore, off));
                let tone = if hardcore == off {
                    Tone::White
                } else {
                    Tone::Normal
                };
                let node = Node {
                    height: px(26.0),
                    padding: UiRect::horizontal(px(10.0)),
                    ..default()
                };
                k.button(p, act, tone, node, |p, c| {
                    p.spawn(row(4.0)).with_children(|p| {
                        p.spawn(k.text(name, Face::Strong, 12.0, c));
                        if off {
                            p.spawn(k.icon(Icon::Star, 11.0, k.cols.brass));
                        }
                    });
                });
            }
        });
    });
}

/// How the tank was knocked out, in a sentence.
fn how_won(p: &Progress, level: &Level, rules: &Rules) -> String {
    match p.won_by(level.objective, rules) {
        Some(Way::CookOff) => "The ammunition cooked off.".into(),
        Some(Way::Ammo) if p.cook_off => "An ammo rack cooked off.".into(),
        Some(Way::Ammo) => format!("An ammo rack lost {} of its rounds.", share(p.ammo_lost)),
        Some(Way::Crew) => format!("{} of the {} crew are down.", p.crew_down, p.crew),
        Some(Way::GunAndEngine) => "Gun and engine are both out.".into(),
        None => String::new(),
    }
}

/// What was closest to it, if it was not.
fn how_close(p: &Progress, level: &Level, rules: &Rules) -> String {
    let ways = p.ways(level.objective, rules).into_iter();
    match ways.max_by(|a, b| a.1.total_cmp(&b.1)) {
        Some((_, 0.0)) | None => "Nothing that counts was hit.".into(),
        Some((Way::Crew, _)) => format!(
            "The crew came closest: {} down, and it takes {}.",
            p.crew_down, p.crew_needed
        ),
        Some((Way::GunAndEngine, _)) => match (p.gun_out, p.engine_out) {
            (true, _) => "The gun is out, but the engine still runs.".into(),
            (_, true) => "The engine is out, but the gun still works.".into(),
            _ => "Gun and engine came closest, but both still work.".into(),
        },
        Some((Way::CookOff | Way::Ammo, _)) => format!(
            "An ammo rack lost {} of its rounds, and it takes {}.",
            share(p.ammo_lost),
            share(rules.ammo_lost)
        ),
    }
}

/// The end of a level.
pub fn result(
    k: Kit,
    p: &mut Spawner,
    (a, play, level): (&Attacker, &Play, &Level),
    (data, cell_mm): (&GameData, f32),
    end: Ending,
) {
    let (rules, far, at) = (&a.levels.rules, &play.progress, &play.attempt);
    let node = Node {
        width: px(RESULT_W),
        align_items: AlignItems::Center,
        ..pad(column(10.0), 18.0)
    };
    p.spawn(k.panel(node)).with_children(|p| {
        let line = format!(
            "{} · {}",
            heading(data, play.level, level),
            side(level.facing)
        );
        p.spawn(k.text(line, Face::Strong, 13.0, k.cols.text_dim));
        let (head, what) = match (end.won, level.objective) {
            (false, _) => ("OUT OF ROUNDS", how_close(far, level, rules)),
            (_, Objective::AmmoHunt) => ("AMMO DESTROYED", how_won(far, level, rules)),
            _ => ("KNOCKED OUT", how_won(far, level, rules)),
        };
        p.spawn(k.text(head, Face::Logo, 32.0, k.cols.text));
        if end.won {
            k.stars_of(p, end.stars, 44.0);
        }
        p.spawn(k.para(what, 14.0, k.cols.text));
        p.spawn(k.rule());
        let table = Node {
            width: percent(100.0),
            ..column(5.0)
        };
        p.spawn(table).with_children(|p| {
            if end.won {
                let spent = format!("{} of {} (par {})", at.spent, at.budget, level.par);
                fact(k, p, "Spent", spent);
                let shots = at.shots.len() as u32;
                let bonus = level.bonus.label(data, rules);
                fact(
                    k,
                    p,
                    "Shots fired",
                    format!("{shots} (bonus star: {bonus})"),
                );
                fact(
                    k,
                    p,
                    "Crew down",
                    format!("{} of {}", far.crew_down, far.crew),
                );
                fact(k, p, "Cell size", cell_label(cell_mm));
            } else {
                for (way, _) in far.ways(level.objective, rules) {
                    fact(k, p, way.label(), how_far(way, far, rules));
                }
            }
        });
        if end.won
            && let Some(g) = opened(a, data, play)
        {
            unlocked(k, p, a, data, (level, g));
        }
        p.spawn(k.rule());
        p.spawn(row(8.0)).with_children(|p| {
            let node = || Node {
                height: px(34.0),
                padding: UiRect::horizontal(px(12.0)),
                ..default()
            };
            let buttons = vec![
                (Act::Replay, Tone::Normal, "Replay (T)"),
                (Act::Go(Screen::Levels), Tone::Normal, "Level select"),
            ];
            let next = a.next_level(data).filter(|_| end.won);
            let tone = match end.won {
                true => Tone::Normal,
                false => Tone::Brass,
            };
            let mut buttons: Vec<(Act, Tone, String)> = (buttons.into_iter())
                .map(|(act, tone, name)| (act, tone, name.to_string()))
                .collect();
            buttons.push((Act::Retry, tone, "Retry".into()));
            buttons.extend(next.map(|n| {
                let name = format!("Next: {}", tank_name(data, &a.levels.levels[n]));
                (Act::Play(n), Tone::Brass, name)
            }));
            for (act, tone, name) in buttons {
                k.button(p, act, tone, node(), |p, c| {
                    p.spawn(k.text(name, Face::Strong, 14.0, c));
                });
            }
        });
    });
}
