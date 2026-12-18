//! The settings window, over the dimmed game: pages down the left, a row per setting with a line
//! of help and its choices on the right (Solomon's boards Settings, SettingsSim, SettingsDisplay
//! and SettingsControls). Changes apply at once.

use super::act::{Act, Flag, Page, Setting};
use super::keys;
use super::kit::*;
use super::layout::GAP;
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::Resolution;

const W: f32 = 980.0;
const H: f32 = 680.0;
const PAGES_W: f32 = 220.0;
/// What a row says while what it sets is not in the game yet.
const NOT_YET: &str = "Not built yet.";

/// What the window shows.
pub struct Of<'a> {
    pub settings: &'a Settings,
    pub frames: &'a FrameTimes,
    pub page: Page,
    /// The cell size the sim runs at now, mm.
    pub cell_mm: f32,
    pub in_level: bool,
    /// The palettes, what picks each, and which is in use.
    pub palettes: Vec<(String, Act, bool)>,
}

enum Choices {
    /// Buttons: name, what it does, chosen.
    Pick(Vec<(String, Act, bool)>),
    /// Shown but not usable yet: names, and the one chosen.
    NotYet(Vec<&'static str>, usize),
    /// Keys, only to read.
    Keys(Vec<&'static str>),
    Nothing,
}

/// A frame time against the 120 fps budget, ms.
struct Cost(f64, bool);

struct Row {
    label: String,
    key: &'static str,
    help: String,
    choices: Choices,
    cost: Option<Cost>,
}

fn row(label: &str, key: &'static str, help: &str, choices: Choices) -> Row {
    Row {
        label: label.into(),
        key,
        help: help.into(),
        choices,
        cost: None,
    }
}

/// Buttons for each of `all`, the one equal to `now` chosen.
fn pick<T: PartialEq + Copy>(
    all: &[T],
    now: T,
    name: impl Fn(T) -> String,
    act: impl Fn(T) -> Act,
) -> Choices {
    Choices::Pick(all.iter().map(|&v| (name(v), act(v), v == now)).collect())
}

fn on_off(f: Flag, s: &Settings, on_first: bool) -> Choices {
    let set = |on: bool| Act::Set(Setting::Flag(f, on));
    let order = if on_first {
        [true, false]
    } else {
        [false, true]
    };
    let name = |on: bool| if on { "On" } else { "Off" }.to_string();
    pick(&order, f.of(s), name, set)
}

fn rows(of: &Of) -> Vec<Row> {
    let s = of.settings;
    match of.page {
        Page::Gameplay => {
            let prediction = [false, true].map(|hard| {
                let name = if hard { "Off ★" } else { "On" };
                let act = Act::Set(Setting::Flag(Flag::Hardcore, hard));
                (name.to_string(), act, s.hardcore == hard)
            });
            let stays = |on: bool| Act::Set(Setting::DamageStays(on));
            let yes = |on: bool| if on { "On" } else { "Off" }.to_string();
            vec![
                row(
                    "Cinematic shot",
                    "",
                    "When you fire, the camera goes to your tank and follows the shell to the hit. \
                     Any key skips to the hit.",
                    pick(
                        &Cinematic::ALL,
                        s.cinematic,
                        |c| c.label().into(),
                        |c| Act::Set(Setting::Cinematic(c)),
                    ),
                ),
                row(
                    "Prediction",
                    "F9",
                    "The \"If you fire now\" card and the outcome labels on plates. Off means \
                     Hardcore: it earns the no-prediction star in levels.",
                    Choices::Pick(prediction.into()),
                ),
                row(
                    "Shot dispersion in the test range",
                    "",
                    "On: each shot lands within the gun's spread, which grows with range (always \
                     so in levels). Off: shots repeat exactly.",
                    pick(&[false, true], s.dispersion, yes, |on| {
                        Act::Set(Setting::Dispersion(on))
                    }),
                ),
                row(
                    "Damage stays between shots",
                    "G",
                    "Test range only. Off repairs everything before each shot.",
                    pick(&[true, false], s.damage_stays, yes, stays),
                ),
                row(
                    "Playback after a shot",
                    "",
                    "How fast things settle once the shell is done. You can always slow down \
                     with the time controls.",
                    pick(
                        &AfterShot::ALL,
                        s.after_shot,
                        |a| a.label().into(),
                        |a| Act::Set(Setting::AfterShot(a)),
                    ),
                ),
                row(
                    "Automatic replay",
                    "F8",
                    "Plays each shot again once it is done.",
                    on_off(Flag::AutoReplay, s, false),
                ),
                row(
                    "Label the armor",
                    "L",
                    "In the Armor view, every plate is labelled, not only the one under the mouse.",
                    on_off(Flag::Labels, s, false),
                ),
            ]
        }
        Page::Simulation => {
            let now = Resolution::PRESETS.iter().position(|p| p.1 == of.cell_mm);
            let sizes = Resolution::PRESETS.iter().enumerate();
            let sizes = sizes.map(|(i, (name, cell))| {
                (
                    format!("{name} · {cell} mm"),
                    Act::Resolution(i),
                    now == Some(i),
                )
            });
            let expected = IMPACT_ESTIMATE_MS[now.unwrap_or(1)];
            let mut rows = vec![Row {
                cost: Some(Cost(expected, of.frames.over_budget(expected))),
                ..row(
                    "Cell size",
                    "V",
                    "Finer cells are more exact and slower. This changes the physics: replays \
                     and saved setups always re-run at the size they were made at.",
                    Choices::Pick(sizes.collect()),
                )
            }];
            if let Some(ms) = s.fine_impact_ms {
                let fine = Resolution::PRESETS[0];
                rows.push(Row {
                    cost: Some(Cost(ms, of.frames.over_budget(ms))),
                    ..row(
                        &format!("Cell size: {}, measured on this Mac", fine.0),
                        "",
                        &format!(
                            "What {} cost the last time it ran here, during an impact.",
                            fine.0
                        ),
                        Choices::Nothing,
                    )
                });
            }
            rows.push(row(
                "Performance overlay",
                "F3",
                "Frame time, sim time and recording size in a corner.",
                on_off(Flag::Perf, s, false),
            ));
            rows.push(row(
                "Debug overlay",
                "O",
                "The setup, the shot and the clock, as text.",
                on_off(Flag::Debug, s, false),
            ));
            rows.push(row(
                "Snap moving chunks to the grid",
                "K",
                "Loose pieces are drawn on the cell grid instead of turned. Visual only.",
                on_off(Flag::Snap, s, false),
            ));
            rows
        }
        Page::Display => {
            // Plain, or the next scene each time "Pick…" is pressed.
            let scenes = crate::backdrop::scenes();
            let now = scenes.iter().position(|d| Some(&d.id) == s.backdrop.as_ref());
            let next = &scenes[now.map_or(0, |i| (i + 1) % scenes.len())];
            let backdrop = [
                ("Plain".to_string(), Act::Set(Setting::Backdrop(None)), now.is_none()),
                ("Pick…".to_string(), Act::Set(Setting::Backdrop(Some(next.id.clone()))), now.is_some()),
            ];
            let shown = now.map_or_else(String::new, |i| format!(" Now: {}.", scenes[i].name));
            vec![
                row(
                    "Display pixel size",
                    "B",
                    "How chunky the world looks. Visual only: it never changes the physics. Auto \
                     is detailed when zoomed out and chunky when zoomed in.",
                    pick(&PixelSize::ALL, s.pixel_size, PixelSize::label, |p| {
                        Act::Set(Setting::Pixels(p))
                    }),
                ),
                row(
                    "Gore",
                    "",
                    "Visual only. Off: grey mannequins with grey stumps. Pixel: wound marks and a \
                     few blood pixels. Full: blood spatter on the walls.",
                    pick(&Gore::ALL, s.gore, |g| g.label().into(), Act::Gore),
                ),
                row(
                    "Backdrop in the test range",
                    "",
                    &format!(
                        "A scene behind the range in the Normal view. Visual only. Pick… shows \
                         the next of the ten.{shown}"
                    ),
                    Choices::Pick(backdrop.into()),
                ),
                row(
                    "Hide the UI",
                    "H",
                    "For screenshots and watching. Press again to bring it back.",
                    Choices::Pick(vec![("Press H".into(), Act::HideUi, false)]),
                ),
                row(
                    "Screen shake",
                    "F6",
                    "When the gun fires and when something blows up. Visual only.",
                    on_off(Flag::Shake, s, false),
                ),
                row(
                    "Follow the shell",
                    "F7",
                    "The camera goes along with the shell in flight.",
                    on_off(Flag::Follow, s, false),
                ),
                row(
                    "Palette",
                    "P",
                    "The colours of the materials and the views. To choose from.",
                    Choices::Pick(of.palettes.clone()),
                ),
            ]
        }
        Page::Controls => keys::controls(of.in_level)
            .into_iter()
            .map(|(g, what, keys)| row(g.label(), "", &what, Choices::Keys(keys)))
            .collect(),
    }
}

/// The palettes to choose from, as choices.
pub fn palettes(pal: &crate::palette::Palettes) -> Vec<(String, Act, bool)> {
    let all = pal.file.palettes.iter().enumerate();
    all.map(|(i, p)| {
        (
            p.name.clone(),
            Act::Set(Setting::Palette(i)),
            i == pal.current,
        )
    })
    .collect()
}

/// The window, centred in `window` over a dark veil.
pub fn fill(k: Kit, p: &mut Spawner, of: Of, window: Vec2) {
    let size = Vec2::new(W, H).min(window - 2.0 * GAP);
    let veil = Node {
        width: percent(100.0),
        height: percent(100.0),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    };
    let dark = BackgroundColor(Color::srgba(8.0 / 255.0, 9.0 / 255.0, 10.0 / 255.0, 0.66));
    p.spawn((veil, dark, Block(k.layer))).with_children(|p| {
        let panel = Node {
            width: px(size.x),
            height: px(size.y),
            ..default()
        };
        p.spawn(k.panel(panel)).with_children(|p| {
            pages(k, p, of.page);
            p.spawn((
                Node {
                    width: px(1.0),
                    height: percent(100.0),
                    ..default()
                },
                BackgroundColor(k.cols.line.color()),
            ));
            page(k, p, &of);
        });
    });
}

fn pages(k: Kit, p: &mut Spawner, now: Page) {
    let node = Node {
        width: px(PAGES_W),
        flex_shrink: 0.0,
        padding: UiRect::axes(px(12.0), px(16.0)),
        ..column(6.0)
    };
    p.spawn(node).with_children(|p| {
        p.spawn(Node {
            padding: UiRect::new(px(12.0), px(12.0), px(4.0), px(12.0)),
            ..default()
        })
        .with_children(|p| {
            p.spawn(k.text("SETTINGS", Face::Strong, 11.0, k.cols.text));
        });
        for (n, page) in Page::ALL.into_iter().enumerate() {
            let tone = if page == now {
                Tone::Brass
            } else {
                Tone::Normal
            };
            let node = Node {
                width: percent(100.0),
                height: px(40.0),
                padding: UiRect::horizontal(px(12.0)),
                column_gap: px(10.0),
                justify_content: JustifyContent::FlexStart,
                ..default()
            };
            k.button(p, Act::Page(page), tone, node, |p, c| {
                p.spawn(k.text(format!("{}", n + 1), Face::Mono, 13.0, c));
                p.spawn(k.text(page.label(), Face::Strong, 14.0, c));
            });
        }
        p.spawn(Node {
            flex_grow: 1.0,
            ..default()
        });
        p.spawn(Node {
            padding: UiRect::horizontal(px(12.0)),
            ..default()
        })
        .with_children(|p| {
            let note = "Changes apply at once. Cell size restarts the current level or shot.";
            p.spawn(k.para(note, 12.0, k.cols.text_dim));
        });
    });
}

fn page(k: Kit, p: &mut Spawner, of: &Of) {
    let node = Node {
        flex_grow: 1.0,
        flex_basis: px(0.0),
        min_width: px(0.0),
        ..column(0.0)
    };
    p.spawn(node).with_children(|p| {
        // Its name, and a way out.
        let head = Node {
            height: px(58.0),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(px(20.0)),
            ..default()
        };
        p.spawn(head).with_children(|p| {
            p.spawn(Node {
                flex_grow: 1.0,
                ..default()
            })
            .with_children(|p| {
                p.spawn(k.text(of.page.label(), Face::Strong, 20.0, k.cols.text));
            });
            k.icon_button(p, Act::Close, Tone::Normal, super::art::Icon::Close, 32.0);
        });
        p.spawn(k.rule());
        let body = Node {
            flex_grow: 1.0,
            flex_basis: px(0.0),
            overflow: Overflow::clip(),
            padding: UiRect::axes(px(20.0), px(4.0)),
            ..column(0.0)
        };
        p.spawn(body).with_children(|p| {
            for (n, r) in rows(of).into_iter().enumerate() {
                if n > 0 {
                    p.spawn(k.rule());
                }
                setting(k, p, r);
            }
        });
        p.spawn(k.rule());
        let foot = Node {
            height: px(60.0),
            flex_shrink: 0.0,
            align_items: AlignItems::Center,
            padding: UiRect::horizontal(px(20.0)),
            column_gap: px(8.0),
            ..default()
        };
        p.spawn(foot).with_children(|p| {
            let reset = match of.page {
                Page::Controls => Tone::Off,
                _ => Tone::Normal,
            };
            let node = Node {
                height: px(32.0),
                padding: UiRect::horizontal(px(11.0)),
                ..default()
            };
            k.button(p, Act::ResetPage, reset, node, |p, c| {
                p.spawn(k.text("Reset this page", Face::Strong, 13.0, c));
            });
            p.spawn(Node {
                flex_grow: 1.0,
                ..default()
            });
            let done = Node {
                width: px(120.0),
                height: px(36.0),
                ..default()
            };
            k.button(p, Act::Close, Tone::Brass, done, |p, c| {
                p.spawn(k.text("DONE", Face::Strong, 14.0, c));
            });
        });
    });
}

fn setting(k: Kit, p: &mut Spawner, r: Row) {
    let node = Node {
        align_items: AlignItems::Center,
        column_gap: px(18.0),
        padding: UiRect::vertical(px(10.0)),
        flex_shrink: 0.0,
        ..default()
    };
    p.spawn(node).with_children(|p| {
        let words = Node {
            flex_grow: 1.0,
            flex_basis: px(0.0),
            min_width: px(0.0),
            ..column(4.0)
        };
        p.spawn(words).with_children(|p| {
            p.spawn(Node {
                column_gap: px(8.0),
                align_items: AlignItems::Baseline,
                ..default()
            })
            .with_children(|p| {
                p.spawn(k.text(r.label, Face::Strong, 14.0, k.cols.text));
                if !r.key.is_empty() {
                    p.spawn(k.text(r.key, Face::Mono, 11.0, k.cols.text_dim));
                }
            });
            p.spawn(k.para(r.help, 12.0, k.cols.text_dim));
            if let Some(Cost(ms, over)) = r.cost {
                cost(k, p, ms, over);
            }
        });
        let right = Node {
            column_gap: px(4.0),
            row_gap: px(4.0),
            flex_shrink: 0.0,
            flex_wrap: FlexWrap::Wrap,
            justify_content: JustifyContent::FlexEnd,
            max_width: px(330.0),
            ..default()
        };
        p.spawn(right).with_children(|p| {
            let node = || Node {
                height: px(30.0),
                padding: UiRect::horizontal(px(11.0)),
                ..default()
            };
            match r.choices {
                Choices::Pick(all) => {
                    for (name, act, on) in all {
                        let tone = if on { Tone::White } else { Tone::Normal };
                        k.button(p, act, tone, node(), |p, c| {
                            p.spawn(k.text(name, Face::Strong, 13.0, c));
                        });
                    }
                }
                Choices::NotYet(all, chosen) => {
                    for (n, name) in all.into_iter().enumerate() {
                        let c = if n == chosen {
                            k.cols.text_dim
                        } else {
                            k.cols.line
                        };
                        p.spawn(k.slot(node(), k.cols.line))
                            .insert(Node {
                                align_items: AlignItems::Center,
                                ..node()
                            })
                            .with_children(|p| {
                                p.spawn(k.text(name, Face::Strong, 13.0, c));
                            });
                    }
                }
                Choices::Keys(all) => {
                    for key in all {
                        let chip = Node {
                            height: px(26.0),
                            padding: UiRect::horizontal(px(8.0)),
                            align_items: AlignItems::Center,
                            ..default()
                        };
                        p.spawn(k.slot(chip, k.cols.line)).with_children(|p| {
                            p.spawn(k.text(key, Face::Mono, 12.0, k.cols.text));
                        });
                    }
                }
                Choices::Nothing => {}
            }
        });
    });
}

/// A frame time as a bar against the 120 fps budget (the brass mark).
fn cost(k: Kit, p: &mut Spawner, ms: f64, over: bool) {
    let line = Node {
        column_gap: px(10.0),
        align_items: AlignItems::Center,
        margin: UiRect::top(px(4.0)),
        ..default()
    };
    p.spawn(line).with_children(|p| {
        let fill = if over { k.cols.brass } else { k.cols.white };
        p.spawn(Node {
            width: px(200.0),
            flex_shrink: 0.0,
            ..default()
        })
        .with_children(|p| {
            // (Twice the budget fills it.)
            k.bar(p, ms / (2.0 * FRAME_BUDGET_MS), fill, Some(0.5));
        });
        p.spawn(k.text(
            format!("{ms:.1} ms per frame"),
            Face::Mono,
            12.0,
            k.cols.text,
        ));
        let (note, c) = match over {
            true => ("over budget: impacts play slower", k.cols.brass),
            false => ("within the 120 fps budget", k.cols.text_dim),
        };
        p.spawn(k.text(note, Face::Text, 12.0, c));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::UiState;
    use crate::ui::act::Ctx;
    use bevy::ecs::system::RunSystemOnce;

    fn act(w: &mut World, a: Act) {
        w.run_system_once(move |mut ctx: Ctx| ctx.run(a.clone()))
            .unwrap();
    }

    /// Per row of the page that is open: each choice's name, and whether it is the one chosen.
    fn shown(w: &World) -> Vec<Vec<(String, Act, bool)>> {
        let of = Of {
            settings: w.resource::<Settings>(),
            frames: w.resource::<FrameTimes>(),
            page: w.resource::<UiState>().page,
            cell_mm: w.resource::<Range>().setup.resolution.cell_mm,
            in_level: false,
            palettes: palettes(w.resource::<crate::palette::Palettes>()),
        };
        let rows = rows(&of).into_iter().map(|r| match r.choices {
            Choices::Pick(all) => all,
            _ => Vec::new(),
        });
        rows.collect()
    }

    /// Every choice on every page takes effect at once and is then shown as the one chosen; the
    /// sim's inputs follow (cell size, damage staying); and "Reset this page" brings the page back
    /// to how the game comes.
    #[test]
    fn every_choice_is_taken_and_shown_chosen() {
        let fresh = crate::ui::tests::world_for_tests();
        let mut w = crate::ui::tests::world_for_tests();
        let mut tried = 0;
        for page in Page::ALL {
            act(&mut w, Act::Page(page));
            let mut new = crate::ui::tests::world_for_tests();
            act(&mut new, Act::Page(page));
            let rows = shown(&w);
            for (n, row) in rows.iter().enumerate() {
                for (name, a, _) in row.iter().rev() {
                    if *a == Act::HideUi {
                        continue;
                    }
                    act(&mut w, a.clone());
                    tried += 1;
                    let now = &shown(&w)[n];
                    assert!(
                        now.iter().any(|c| &c.0 == name && c.2),
                        "{page:?}: {name} is not shown chosen"
                    );
                }
            }
            act(&mut w, Act::ResetPage);
            assert_eq!(
                format!("{:?}", shown(&w)),
                format!("{:?}", shown(&new)),
                "{page:?}"
            );
        }
        assert!(tried > 25, "{tried}");
        assert_eq!(*w.resource::<Settings>(), *fresh.resource::<Settings>());
        // What reaches the sim goes there.
        act(&mut w, Act::Set(Setting::DamageStays(true)));
        assert!(w.resource::<Range>().persist_damage);
        act(&mut w, Act::Persist);
        assert!(!w.resource::<Settings>().damage_stays);
        assert!(!w.resource::<Range>().persist_damage);
        act(&mut w, Act::Resolution(0));
        assert_eq!(w.resource::<Settings>().cell_mm, 2.0);
        assert_eq!(w.resource::<Range>().setup.resolution.cell_mm, 2.0);
    }

    /// With the window open the number keys turn its pages, and leave the view as it is; G in a
    /// level leaves the test range's setting alone.
    #[test]
    fn number_keys_turn_the_pages() {
        use bevy::input::keyboard::KeyboardInput;
        let mut w = crate::ui::tests::world_for_tests();
        w.init_resource::<Messages<KeyboardInput>>();
        let press = |w: &mut World, key: KeyCode| {
            let mut keys = w.resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(key);
            w.run_system_once(crate::input::keyboard).unwrap();
        };
        act(&mut w, Act::Open(crate::ui::Popup::Settings));
        for (key, page) in [
            (KeyCode::Digit3, Page::Display),
            (KeyCode::Digit4, Page::Controls),
        ] {
            press(&mut w, key);
            assert_eq!(w.resource::<UiState>().page, page);
            assert_eq!(w.resource::<Settings>().view, View::Normal);
        }
        act(&mut w, Act::Close);
        press(&mut w, KeyCode::Digit2);
        assert_eq!(w.resource::<Settings>().view, View::Stress);
    }
}
