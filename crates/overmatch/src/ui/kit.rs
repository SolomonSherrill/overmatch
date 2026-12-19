//! Building blocks of the panels: bevelled boxes, text, icons, buttons.

use super::act::Act;
use super::art::{Art, Icon};
use crate::palette::{Rgb, UiCols};
use bevy::ecs::hierarchy::ChildSpawnerCommands;
use bevy::prelude::*;
use bevy::text::{FontSize, LineBreak};
use overmatch_core::attack::Stars;

#[derive(Resource)]
pub struct Fonts {
    pub text: Handle<Font>,
    strong: Handle<Font>,
    pub mono: Handle<Font>,
    logo: Handle<Font>,
}

pub fn load_fonts(mut commands: Commands, mut fonts: ResMut<Assets<Font>>) {
    let mut add = |bytes: &[u8]| fonts.add(Font::from_bytes(bytes.to_vec()));
    commands.insert_resource(Fonts {
        text: add(include_bytes!(
            "../../../../assets/fonts/ChakraPetch-Medium.ttf"
        )),
        strong: add(include_bytes!(
            "../../../../assets/fonts/ChakraPetch-SemiBold.ttf"
        )),
        mono: add(include_bytes!(
            "../../../../assets/fonts/IBMPlexMono-Medium.ttf"
        )),
        logo: add(include_bytes!(
            "../../../../assets/fonts/Silkscreen-Regular.ttf"
        )),
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Face {
    Text,
    Strong,
    /// Numbers.
    Mono,
    Logo,
}

/// Something that reacts to the mouse. Where several lie on top of each other, the highest
/// layer counts, then the smallest.
#[derive(Component, Clone, Debug)]
pub struct Hit {
    pub act: Act,
    pub layer: u8,
    /// Background when the mouse is not over it; none if it does not light up.
    pub rest: Option<Color>,
}

/// A panel: the mouse does not reach the range (or lower layers) through it.
#[derive(Component, Clone, Copy)]
pub struct Block(pub u8);

/// What everything is drawn with.
#[derive(Clone, Copy)]
pub struct Kit<'a> {
    pub cols: &'a UiCols,
    pub fonts: &'a Fonts,
    pub art: &'a Art,
    pub layer: u8,
}

pub type Spawner<'a> = ChildSpawnerCommands<'a>;

/// How a button looks.
#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Normal,
    /// An active tab or the selected item.
    Brass,
    /// The active speed.
    White,
    Fire,
    /// FIRE with nothing to fire.
    NoFire,
    /// Shown, but not usable yet.
    Off,
}

/// A button, whether it does something now or not.
#[derive(Component)]
pub struct IsButton;

impl Kit<'_> {
    pub fn font(&self, face: Face, size: f32) -> TextFont {
        let f = match face {
            Face::Text => &self.fonts.text,
            Face::Strong => &self.fonts.strong,
            Face::Mono => &self.fonts.mono,
            Face::Logo => &self.fonts.logo,
        };
        TextFont {
            font: f.clone().into(),
            font_size: FontSize::Px(size),
            ..default()
        }
    }

    /// One line of text.
    pub fn text(&self, s: impl Into<String>, face: Face, size: f32, color: Rgb) -> impl Bundle {
        (
            Text::new(s),
            self.font(face, size),
            TextColor(color.color()),
            TextLayout::new(Justify::Left, LineBreak::NoWrap),
        )
    }

    /// Text that wraps at the width of its box.
    pub fn para(&self, s: impl Into<String>, size: f32, color: Rgb) -> impl Bundle {
        (
            Text::new(s),
            self.font(Face::Text, size),
            TextColor(color.color()),
        )
    }

    /// Bevel: a light line on top, a dark one below, and a black outline.
    pub fn raised(&self, mut node: Node, fill: Color) -> impl Bundle + use<> {
        node.border = UiRect {
            top: px(1.0),
            bottom: px(2.0),
            ..default()
        };
        (
            node,
            BackgroundColor(fill),
            BorderColor {
                top: self.cols.bevel_light.color(),
                bottom: self.cols.bevel_dark.color(),
                left: fill,
                right: fill,
            },
            Outline::new(px(1.0), px(0.0), self.cols.outline.color()),
        )
    }

    pub fn panel(&self, node: Node) -> impl Bundle {
        (
            self.raised(node, self.cols.panel.color()),
            Block(self.layer),
        )
    }

    /// A recess: darker than the panel, with a line round it.
    pub fn slot(&self, mut node: Node, ring: Rgb) -> impl Bundle {
        node.border = UiRect::all(px(1.0));
        (
            node,
            BackgroundColor(self.cols.slot.color()),
            BorderColor::all(ring.color()),
        )
    }

    /// A thin line across.
    pub fn rule(&self) -> impl Bundle {
        (
            Node {
                height: px(1.0),
                width: percent(100.0),
                flex_shrink: 0.0,
                ..default()
            },
            BackgroundColor(self.cols.line.color()),
        )
    }

    pub fn hit(&self, act: Act, rest: Option<Rgb>) -> Hit {
        Hit {
            act,
            layer: self.layer,
            rest: rest.map(Rgb::color),
        }
    }

    pub fn icon(&self, i: Icon, size: f32, color: Rgb) -> impl Bundle {
        (
            ImageNode::new(self.art.icon(i)).with_color(color.color()),
            Node {
                width: px(size),
                height: px(size),
                flex_shrink: 0.0,
                ..default()
            },
        )
    }

    fn tone(&self, tone: Tone) -> (Rgb, Rgb) {
        let c = self.cols;
        match tone {
            Tone::Normal => (c.button, c.text),
            Tone::Brass => (c.brass, c.brass_text),
            Tone::White => (c.white, c.brass_text),
            Tone::Fire => (c.fire, c.brass_text),
            Tone::NoFire => {
                let mix = |a: f32, b: f32| 0.3 * a + 0.7 * b;
                let (f, p) = (c.fire, c.panel);
                let dim = Rgb(mix(f.0, p.0), mix(f.1, p.1), mix(f.2, p.2));
                (dim, c.text_dim)
            }
            Tone::Off => (c.panel, c.line),
        }
    }

    /// A raised button around whatever `inside` puts into it (given the text colour).
    pub fn button(
        &self,
        p: &mut Spawner,
        act: Act,
        tone: Tone,
        node: Node,
        inside: impl FnOnce(&mut Spawner, Rgb),
    ) {
        let (fill, text) = self.tone(tone);
        let node = Node {
            align_items: AlignItems::Center,
            justify_content: match node.justify_content {
                JustifyContent::Default => JustifyContent::Center,
                j => j,
            },
            ..node
        };
        let mut e = p.spawn((self.raised(node, fill.color()), IsButton));
        if tone != Tone::Off {
            let rest = (tone == Tone::Normal).then_some(fill);
            e.insert(self.hit(act, rest));
        }
        e.with_children(|p| inside(p, text));
    }

    pub fn text_button(&self, p: &mut Spawner, act: Act, tone: Tone, s: &str, node: Node) {
        let node = Node {
            height: px(26.0),
            padding: UiRect::horizontal(px(9.0)),
            ..node
        };
        self.button(p, act, tone, node, |p, c| {
            p.spawn(self.text(s, Face::Strong, 13.0, c));
        });
    }

    pub fn icon_button(&self, p: &mut Spawner, act: Act, tone: Tone, i: Icon, side: f32) {
        let node = Node {
            width: px(side),
            height: px(side),
            flex_shrink: 0.0,
            ..default()
        };
        self.button(p, act, tone, node, |p, c| {
            p.spawn(self.icon(i, 18.0, c));
        });
    }

    /// A bar filled to a share of its length, with a mark somewhere along it.
    pub fn bar(&self, p: &mut Spawner, share: f64, fill: Rgb, mark: Option<f64>) {
        let wide = |v: f64| percent(v.clamp(0.0, 1.0) as f32 * 100.0);
        let node = Node {
            height: px(10.0),
            width: percent(100.0),
            flex_shrink: 0.0,
            ..default()
        };
        p.spawn(self.slot(node, self.cols.line)).with_children(|p| {
            p.spawn((
                Node {
                    width: wide(share),
                    height: percent(100.0),
                    ..default()
                },
                BackgroundColor(fill.color()),
            ));
            if let Some(at) = mark {
                p.spawn((
                    Node {
                        position_type: PositionType::Absolute,
                        left: wide(at),
                        top: px(-3.0),
                        width: px(2.0),
                        height: px(14.0),
                        margin: UiRect::left(px(-1.0)),
                        ..default()
                    },
                    BackgroundColor(self.cols.brass.color()),
                ));
            }
        });
    }

    /// So many stars of three.
    pub fn stars(&self, p: &mut Spawner, n: u8, size: f32) {
        p.spawn(row(size * 0.2)).with_children(|p| {
            for i in 0..3 {
                let (icon, color) = match i < n {
                    true => (Icon::Star, self.cols.brass),
                    false => (Icon::NoStar, self.cols.text_dim),
                };
                p.spawn(self.icon(icon, size, color));
            }
        });
    }

    /// The three stars of a win, each lit if it was earned, with what it is for under it.
    pub fn stars_of(&self, p: &mut Spawner, s: Stars, size: f32) {
        p.spawn(row(size * 0.4)).with_children(|p| {
            for (on, name) in [
                (s.par, "Par"),
                (s.no_prediction, "No prediction"),
                (s.bonus, "Bonus"),
            ] {
                let (icon, color) = match on {
                    true => (Icon::Star, self.cols.brass),
                    false => (Icon::NoStar, self.cols.text_dim),
                };
                let node = Node {
                    align_items: AlignItems::Center,
                    ..column(4.0)
                };
                p.spawn(node).with_children(|p| {
                    p.spawn(self.icon(icon, size, color));
                    let text = if on {
                        self.cols.text
                    } else {
                        self.cols.text_dim
                    };
                    p.spawn(self.text(name, Face::Text, 11.0, text));
                });
            }
        });
    }

    /// Four ratings, each a name and a bar of five segments.
    pub fn ratings(&self, p: &mut Spawner, ratings: &[overmatch_core::ratings::Rating]) {
        use overmatch_core::ratings::{SEGMENTS, segments};
        for &(name, value) in ratings {
            p.spawn(row(6.0)).with_children(|p| {
                p.spawn(Node {
                    width: px(96.0),
                    ..default()
                })
                .with_children(|p| {
                    p.spawn(self.text(name, Face::Text, 12.0, self.cols.text_dim));
                });
                for s in 0..SEGMENTS {
                    let on = s < segments(value);
                    p.spawn((
                        Node {
                            flex_grow: 1.0,
                            height: px(8.0),
                            ..default()
                        },
                        BackgroundColor(if on {
                            self.cols.white.color()
                        } else {
                            self.cols.line.color()
                        }),
                    ));
                }
            });
        }
    }
}

pub fn row(gap: f32) -> Node {
    Node {
        align_items: AlignItems::Center,
        column_gap: px(gap),
        ..default()
    }
}

pub fn column(gap: f32) -> Node {
    Node {
        flex_direction: FlexDirection::Column,
        row_gap: px(gap),
        ..default()
    }
}

pub fn pad(node: Node, all: f32) -> Node {
    Node {
        padding: UiRect::all(px(all)),
        ..node
    }
}
