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
use overmatch_core::{Facing, GameData};

fn side(facing: Facing) -> &'static str {
    match facing {
        Facing::Front => "Front",
        Facing::Side => "Side",
    }
}

fn tank_name<'a>(data: &'a GameData, level: &Level) -> &'a str {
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

fn tag(k: Kit, p: &mut Spawner, s: &str) {
    let node = Node {
        padding: UiRect::axes(px(6.0), px(1.0)),
        ..default()
    };
    p.spawn(k.slot(node, k.cols.line)).with_children(|p| {
        p.spawn(k.text(s, Face::Text, 11.0, k.cols.text_dim));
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
        p.spawn(k.text("Attacker", Face::Strong, 17.0, c));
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

/// Over the list of levels.
pub fn levels_title(k: Kit, p: &mut Spawner) {
    p.spawn(k.panel(pad(fill_row(10.0), 5.0)))
        .with_children(|p| {
            k.icon_button(p, Act::Go(Screen::Home), Tone::Normal, Icon::Back, 27.0);
            p.spawn(k.text("OVERMATCH", Face::Logo, 19.0, k.cols.text));
            p.spawn(k.text("ATTACKER", Face::Strong, 13.0, k.cols.text_dim));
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

/// A card for each level.
pub fn cards(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, size: Vec2) {
    let all: Vec<(usize, &Level)> = a.levels.levels.iter().enumerate().collect();
    for three in all.chunks(CARDS) {
        p.spawn(Node {
            column_gap: px(CARD_GAP),
            ..default()
        })
        .with_children(|p| {
            for &(n, level) in three {
                card(k, p, a, data, (n, level), size);
            }
        });
    }
}

fn card(
    k: Kit,
    p: &mut Spawner,
    a: &Attacker,
    data: &GameData,
    (n, level): (usize, &Level),
    size: Vec2,
) {
    let picked = n == a.chosen;
    let ring = if picked { k.cols.white } else { k.cols.outline };
    let closed = level.closed.as_ref();
    let text = if closed.is_some() {
        k.cols.text_dim
    } else {
        k.cols.text
    };
    let node = Node {
        width: px(size.x),
        height: px(size.y),
        justify_content: JustifyContent::SpaceBetween,
        ..pad(column(3.0), 8.0)
    };
    p.spawn(k.raised(node, k.cols.panel.color()))
        .insert(Outline::new(
            px(if picked { 2.0 } else { 1.0 }),
            px(0.0),
            ring.color(),
        ))
        .insert((k.hit(Act::PickLevel(n), Some(k.cols.panel)), Block(k.layer)))
        .with_children(|p| {
            // (As large as leaves room for the rest.)
            let scale = match size.y {
                y if y >= 168.0 => 1.5,
                y if y >= 134.0 => 1.0,
                _ => 0.75,
            };
            let row = |gap| Node {
                flex_grow: 0.0,
                ..fill_row(gap)
            };
            p.spawn(Node {
                column_gap: px(8.0),
                ..default()
            })
            .with_children(|p| {
                let number = format!("{}", n + 1);
                p.spawn(k.text(number, Face::Mono, 18.0, text));
                p.spawn(filler());
                picture(k, p, data, level, scale);
                p.spawn(filler());
            });
            p.spawn(row(6.0)).with_children(|p| {
                p.spawn(k.text(tank_name(data, level), Face::Strong, 14.0, text));
                p.spawn(filler());
                if closed.is_none() {
                    k.stars(p, a.best_of(level).map_or(0, |b| b.stars), 13.0);
                }
            });
            if let Some(why) = closed {
                p.spawn(k.para(why.clone(), 11.0, k.cols.text_dim));
                return;
            }
            p.spawn(row(5.0)).with_children(|p| {
                tag(k, p, side(level.facing));
                tag(k, p, level.objective.label());
                p.spawn(filler());
                p.spawn(k.text(format!("{}", level.budget), Face::Mono, 13.0, text));
            });
        });
}

/// Everything about the level that is picked.
pub fn detail(k: Kit, p: &mut Spawner, a: &Attacker, data: &GameData, window: Vec2) {
    let Some(level) = a.levels.levels.get(a.chosen) else {
        return;
    };
    let (best, rules) = (a.best_of(level), &a.levels.rules);
    p.spawn(k.panel(pad(column(6.0), 12.0))).with_children(|p| {
        let frame = Node {
            justify_content: JustifyContent::Center,
            ..pad(Node::default(), 4.0)
        };
        p.spawn(k.slot(frame, k.cols.line)).with_children(|p| {
            let scale = if window.y >= 780.0 { 3.0 } else { 2.0 };
            picture(k, p, data, level, scale);
        });
        p.spawn(column(3.0)).with_children(|p| {
            let number = format!("LEVEL {}", a.chosen + 1);
            p.spawn(k.text(number, Face::Strong, 12.0, k.cols.text_dim));
            let name = tank_name(data, level);
            p.spawn(k.text(name, Face::Strong, 22.0, k.cols.text));
            let about = data.tank(&level.tank).map(|t| t.description.clone());
            p.spawn(k.para(about.unwrap_or_default(), 12.0, k.cols.text_dim));
        });
        p.spawn(k.rule());
        p.spawn(column(3.0)).with_children(|p| {
            let gun = level
                .player_gun(data)
                .map(|g| format!("{} ({})", g.name, g.tank_name));
            fact(k, p, "Your gun", gun.unwrap_or_default());
            let from = format!("{}, {:.0} m", side(level.facing), level.range_m);
            fact(k, p, "Shoot", from);
            if level.closed.is_none() {
                fact(k, p, "Budget", format!("{}", level.budget));
                fact(k, p, "Par", format!("{}", level.par));
            }
        });
        p.spawn(k.rule());
        p.spawn(column(3.0)).with_children(|p| {
            let name = level.objective.label();
            p.spawn(k.text(name, Face::Strong, 14.0, k.cols.text));
            let what = objective_text(data, level, rules);
            p.spawn(k.para(what, 12.0, k.cols.text_dim));
        });
        p.spawn(k.rule());
        if let Some(why) = &level.closed {
            p.spawn(k.para(why.clone(), 13.0, k.cols.text));
            let wide = Node {
                height: px(48.0),
                ..default()
            };
            k.button(p, Act::Close, Tone::Off, wide, |p, c| {
                p.spawn(k.text("PLAY", Face::Strong, 20.0, c));
            });
            return;
        }
        p.spawn(column(4.0)).with_children(|p| {
            let earned = best.map_or(Stars::default(), |b| b.earned);
            let tags = best.and_then(|b| b.tags).unwrap_or([None; 3]);
            p.spawn(k.text("Win, and for each star:", Face::Text, 12.0, k.cols.text_dim));
            for ((done, rule), tag) in [
                (earned.par, format!("At or under par ({})", level.par)),
                (
                    earned.no_prediction,
                    "Prediction off from before the first shot".to_string(),
                ),
                (earned.bonus, level.bonus.label(data, rules)),
            ]
            .into_iter()
            .zip(tags)
            {
                // (Earned at another cell size: it says which.)
                let (icon, color, word) = match (done, tag) {
                    (true, None) => (Icon::Star, k.cols.brass, "Done".to_string()),
                    (true, Some(c)) => (Icon::Star, k.cols.brass, format!("Done · {c} mm")),
                    (false, _) => (Icon::NoStar, k.cols.text_dim, "Not yet".to_string()),
                };
                p.spawn(fill_row(8.0)).with_children(|p| {
                    p.spawn(k.icon(icon, 14.0, color));
                    p.spawn(k.text(rule, Face::Text, 13.0, k.cols.text));
                    p.spawn(filler());
                    let color = if done { k.cols.text } else { k.cols.text_dim };
                    p.spawn(k.text(word, Face::Text, 12.0, color));
                });
            }
        });
        p.spawn(k.rule());
        match best {
            None => {
                p.spawn(k.text("Not won yet", Face::Text, 13.0, k.cols.text_dim));
            }
            Some(b) => {
                p.spawn(column(3.0)).with_children(|p| {
                    p.spawn(fill_row(8.0)).with_children(|p| {
                        p.spawn(k.text("Best", Face::Text, 13.0, k.cols.text_dim));
                        k.stars(p, b.stars, 14.0);
                        p.spawn(filler());
                        let at = cell_label(b.cell_mm);
                        p.spawn(k.text(at, Face::Mono, 12.0, k.cols.text_dim));
                    });
                    let cost = format!("{} spent, {}", b.spent, count(b.shots, "shot"));
                    p.spawn(k.text(cost, Face::Mono, 13.0, k.cols.text));
                });
            }
        }
        let wide = Node {
            height: px(48.0),
            flex_shrink: 0.0,
            ..default()
        };
        k.button(p, Act::Play(a.chosen), Tone::Brass, wide, |p, c| {
            p.spawn(k.text("PLAY", Face::Strong, 22.0, c));
        });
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
    (level, shells): (&Level, &[usize]),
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
            let gun = level
                .player_gun(&range.data)
                .map_or(String::new(), |g| g.name.clone());
            p.spawn(k.text(gun, Face::Mono, 12.0, k.cols.text_dim));
        });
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
        p.spawn(k.rule());
        p.spawn(row(8.0)).with_children(|p| {
            let node = || Node {
                height: px(34.0),
                padding: UiRect::horizontal(px(12.0)),
                ..default()
            };
            let mut buttons = vec![
                (Act::Replay, Tone::Normal, "Replay (T)"),
                (Act::Go(Screen::Levels), Tone::Normal, "Level select"),
            ];
            let next = a.next_level().filter(|_| end.won);
            let tone = match end.won {
                true => Tone::Normal,
                false => Tone::Brass,
            };
            buttons.push((Act::Retry, tone, "Retry"));
            buttons.extend(next.map(|n| (Act::Play(n), Tone::Brass, "Next level")));
            for (act, tone, name) in buttons {
                k.button(p, act, tone, node(), |p, c| {
                    p.spawn(k.text(name, Face::Strong, 14.0, c));
                });
            }
        });
    });
}
