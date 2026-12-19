//! The test range's panels, over a full-window range. Built on bevy_ui: a panel is filled
//! anew when what it shows changes, and mouse input goes by where things are on screen
//! rather than by widget state, so filling a panel anew never interrupts a drag.

pub mod act;
mod art;
mod debug;
mod editpanels;
pub mod guncard;
mod keys;
pub mod kit;
mod layout;
mod levels;
mod panels;
pub mod road;
mod settings;

use crate::attacker::{Attacker, Best, Ending, Screen};
use crate::canvas::Canvas;
use crate::damage::Damage;
use crate::editor::doc::Part;
use crate::editor::{EditTab, Editor};
use crate::overlay::Hover;
use crate::palette::Palettes;
use crate::player::Player;
use crate::predict::Prediction;
use crate::state::*;
use crate::storage::Store;
use act::{Act, Ctx, Dim, Field};
use art::{Art, Icon};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use kit::{Block, Face, Fonts, Hit, Kit};
use layout::*;
use overmatch_core::modules::ModuleCard;
use overmatch_core::tank::{Origin, Outline};
use overmatch_core::{RangeSetup, SavedSetup, V2};
use panels::{Moving, scale};

pub use layout::{MIN_WINDOW, free_in_level};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Popup {
    Menu,
    Help,
    Settings,
    Shells,
    /// The inspector's material list.
    Material,
    /// The inspector's list of crew roles.
    Role,
    /// Turn the prediction on mid-level? (It loses the no-prediction star.)
    Prediction,
}

/// A question the pause menu asks before doing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Start the level again.
    Restart,
    /// Leave: to the main menu from a level, or quit the game from the test range.
    Quit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Armor,
    Crew,
    Tanks,
    Terrain,
    Setups,
}

/// Something pulled out of the parts panel.
#[derive(Clone, Debug, PartialEq)]
enum Held {
    Material(String),
    Dummy,
    Tank(String),
    Ground(Ground),
}

impl Held {
    fn from(act: &Act) -> Option<Held> {
        match act {
            Act::Part(id) => Some(Held::Material(id.clone())),
            Act::DummyPart => Some(Held::Dummy),
            Act::TankPart(id) => Some(Held::Tank(id.clone())),
            Act::GroundPart(g) => Some(Held::Ground(g.clone())),
            _ => None,
        }
    }
}

/// Something held by the mouse. Places and sizes are physical pixels.
#[derive(Clone, Debug)]
enum Drag {
    Slider {
        dim: Dim,
        left: f32,
        width: f32,
    },
    Timeline {
        left: f32,
        width: f32,
    },
    /// A button of the action bar, pulled sideways.
    Nudge {
        dim: Dim,
        from: f64,
        x: f32,
        moved: bool,
    },
    /// Something from its slot.
    Part {
        what: Held,
        at: Vec2,
        moved: bool,
    },
}

#[derive(Resource, Default)]
pub struct UiState {
    pub hidden: bool,
    /// The cinematic shot is playing: the panels are hidden while it does.
    pub cinematic: bool,
    pub popup: Option<Popup>,
    /// What the pause menu asks before it does it.
    pub asking: Option<Ask>,
    /// Whether playback was paused before the pause menu paused it (while it is open).
    pub held_pause: Option<bool>,
    /// R was pressed in a level: seconds left for R again or Enter to start it over.
    pub restart_ask: f32,
    /// Where the campaign map has scrolled to.
    pub road: road::View,
    /// The page the settings window shows.
    pub page: act::Page,
    pub tab: Tab,
    /// Material picked in the parts panel.
    pub part: Option<String>,
    /// Tank picked there, by its id.
    pub tank: Option<String>,
    /// Terrain picked there.
    pub ground: Option<Ground>,
    pub search: String,
    /// Keys go to the search box.
    pub typing: Option<Field>,
    /// The setups that come with the game, then the player's own.
    pub setups: Vec<SavedSetup>,
    /// How many of them come with the game.
    pub stock: usize,
    /// Where the player's own are kept.
    pub store: Store,
    /// What the mouse is over, if it does something.
    pub hot: Option<Act>,
    /// The mouse is over a panel, or holds something from one: keep it from the range.
    pub over: bool,
    /// What was open when the prediction question came up: it comes back after it.
    pub asked_from: Option<Popup>,
    drag: Option<Drag>,
}

pub const SETUPS: &str = include_str!("../../../../assets/data/setups.ron");

/// Name the player's own setups are kept under.
const SAVED: &str = "setups";

impl UiState {
    /// Add the player's own setups from `store`, and keep new ones there. Err says what is
    /// wrong with it, if anything; the game goes on without them.
    pub fn keep_setups_in(&mut self, store: Store) -> Result<(), String> {
        let read = store.load_list(SAVED).map(|own| self.setups.extend(own));
        self.store = store;
        read
    }

    /// Add one of the player's own setups and keep it for the next run.
    pub fn save_setup(&mut self, setup: SavedSetup) -> Result<(), String> {
        self.setups.push(setup);
        self.store.save_list(SAVED, &self.setups[self.stock..])
    }

    /// A name for the next setup: the number after the highest one in use.
    pub fn next_setup_name(&self) -> String {
        let number = |s: &SavedSetup| s.name.strip_prefix("Setup ")?.parse::<u32>().ok();
        let last = self.setups.iter().filter_map(number).max().unwrap_or(0);
        format!("Setup {}", last + 1)
    }
}

pub struct UiPlugin;

impl Plugin for UiPlugin {
    fn build(&self, app: &mut App) {
        let setups: Vec<SavedSetup> =
            ron::from_str(SETUPS).expect("embedded setups.ron must parse");
        app.insert_resource(UiState {
            stock: setups.len(),
            setups,
            ..default()
        })
        .add_systems(
            Startup,
            (kit::load_fonts, art::setup, spawn_roots, load_setups),
        )
        .add_systems(Update, road::scroll);
    }
}

fn load_setups(mut ui: ResMut<UiState>, mut feel: ResMut<Feel>) {
    if let Err(e) = ui.keep_setups_in(Store::of_player()) {
        warn!("saved setups: {e}");
        feel.say(format!("cannot read your saved setups: {e}"));
    }
}

/// The panels, in drawing order.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
pub enum Root {
    /// Dims what is behind the menus.
    Shade,
    /// The campaign map (under the panels at its top), and the panel under it.
    Levels,
    Actions,
    Title,
    Tabs,
    Buttons,
    Parts,
    Inspector,
    Time,
    Timeline,
    Gun,
    /// What firing now would do.
    Odds,
    /// What has been hit, in the Damage view.
    Summary,
    /// The editor's tools, and what it says about the tank.
    Tools,
    Readout,
    /// The main menu, the cell size in its corner, and what the reel behind it shows.
    Home,
    Version,
    Caption,
    Detail,
    /// Dims a level that is over; and how it ended.
    Veil,
    Result,
    Perf,
    Debug,
    Toast,
    Popup,
    UnderMouse,
    Ghost,
}

const ROOTS: [Root; 27] = [
    Root::Shade,
    // (The campaign map lies under the panels at the top.)
    Root::Levels,
    Root::Actions,
    Root::Title,
    Root::Tabs,
    Root::Buttons,
    Root::Parts,
    Root::Inspector,
    Root::Time,
    Root::Timeline,
    Root::Gun,
    Root::Odds,
    Root::Summary,
    Root::Tools,
    Root::Readout,
    Root::Home,
    Root::Version,
    Root::Caption,
    Root::Detail,
    Root::Veil,
    Root::Result,
    Root::Perf,
    Root::Debug,
    Root::Toast,
    Root::Popup,
    Root::UnderMouse,
    Root::Ghost,
];

fn spawn_roots(mut commands: Commands) {
    for (z, r) in ROOTS.into_iter().enumerate() {
        commands.spawn((
            Node {
                position_type: PositionType::Absolute,
                display: Display::None,
                ..default()
            },
            GlobalZIndex(z as i32),
            r,
        ));
    }
}

type Laid = (&'static ComputedNode, &'static UiGlobalTransform);

/// Mouse on the panels. Runs before the range gets to see it.
pub fn mouse(
    mut ctx: Ctx,
    windows: Query<&Window>,
    buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    hover: Res<Hover>,
    hits: Query<(&Hit, Laid)>,
    blocks: Query<(&Block, Laid)>,
) {
    let cursor = windows
        .single()
        .ok()
        .and_then(|w| w.physical_cursor_position());
    let inside = |(n, t): (&ComputedNode, &UiGlobalTransform)| {
        cursor.is_some_and(|c| !n.is_empty() && n.contains_point(*t, c))
    };
    let top = blocks
        .iter()
        .filter(|(_, laid)| inside(*laid))
        .map(|(b, _)| b.0)
        .max();
    let hit = hits
        .iter()
        .filter(|(h, laid)| Some(h.layer) >= top && inside(*laid))
        .min_by(|(a, (na, _)), (b, (nb, _))| {
            let area = |n: &ComputedNode| n.size().x * n.size().y;
            b.layer.cmp(&a.layer).then(area(na).total_cmp(&area(nb)))
        });
    let hot = hit.map(|(h, _)| h.act.clone());
    if ctx.ui.hot != hot {
        ctx.ui.hot = hot.clone();
    }
    let shift = keys.any_pressed([KeyCode::ShiftLeft, KeyCode::ShiftRight]);
    let at = cursor.unwrap_or_default();
    if buttons.just_pressed(MouseButton::Left) {
        ctx.ui.typing = None;
        // A click anywhere else closes what is open.
        if ctx.ui.popup.is_some() && top.is_none_or(|l| l < 2) && hot != ctx.ui.popup.map(Act::Open)
        {
            ctx.ui.popup = None;
        }
        if let Some((h, (n, t))) = hit {
            let width = n.size().x;
            let left = t.transform_point2(Vec2::ZERO).x - width * 0.5;
            match &h.act {
                Act::Slider(dim) => {
                    let dim = *dim;
                    ctx.ui.drag = Some(Drag::Slider { dim, left, width });
                }
                Act::Timeline => ctx.ui.drag = Some(Drag::Timeline { left, width }),
                Act::Nudge(dim) => {
                    let (dim, from) = (*dim, ctx.value(*dim).unwrap_or(0.0));
                    ctx.ui.drag = Some(Drag::Nudge {
                        dim,
                        from,
                        x: at.x,
                        moved: false,
                    });
                }
                act => {
                    if let Some(what) = Held::from(act) {
                        ctx.ui.drag = Some(Drag::Part {
                            what,
                            at,
                            moved: false,
                        });
                    }
                    ctx.run(act.clone());
                }
            }
        }
    }
    // (Half a point of movement on a click is not a drag.)
    const SLACK: f32 = 8.0;
    let released = buttons.just_released(MouseButton::Left);
    if let Some(mut drag) = ctx.ui.drag.take() {
        match &mut drag {
            Drag::Slider { dim, left, width } => {
                let scale = if ctx.editor.is_open() {
                    editpanels::scale(*dim)
                } else {
                    scale(*dim)
                };
                let v = scale.at((at.x - *left) / *width);
                if cursor.is_some() {
                    ctx.slide(*dim, v, released);
                }
            }
            Drag::Timeline { left, width } => {
                let f = ((at.x - *left) / *width).clamp(0.0, 1.0) as f64;
                if let Some((from, to)) = ctx.player.shown().map(|t| t.span())
                    && cursor.is_some()
                {
                    ctx.player.scrub(from + f * (to - from), !released);
                }
            }
            Drag::Nudge {
                dim,
                from,
                x,
                moved,
            } => {
                let dx = at.x - *x;
                *moved |= dx.abs() > SLACK;
                if *moved && cursor.is_some() {
                    // Half a degree or millimetre per physical pixel.
                    ctx.set(*dim, (*from + dx as f64 * 0.5).round());
                } else if released {
                    ctx.run(Act::Change(*dim, if shift { -5.0 } else { 5.0 }));
                }
            }
            Drag::Part {
                what,
                at: from,
                moved,
            } => {
                *moved |= at.distance(*from) > SLACK;
                if released
                    && *moved
                    && top.is_none()
                    && let Some(w) = hover.world
                {
                    match what {
                        // On the board it paints what it is let go on.
                        _ if ctx.editor.is_open() => {
                            if let (Held::Material(_), Some(p)) = (what, ctx.editor.under(&hover)) {
                                ctx.paint(p);
                            }
                        }
                        Held::Material(id) => ctx.place(Some(id.clone()), w),
                        Held::Dummy => ctx.place_dummy(w),
                        Held::Tank(id) => ctx.place_tank(id, w),
                        Held::Ground(g) => ctx.place_terrain(g, w),
                    }
                }
            }
        }
        if !released {
            ctx.ui.drag = Some(drag);
        }
    }
    let over = top.is_some() || ctx.ui.drag.is_some();
    if ctx.ui.over != over {
        ctx.ui.over = over;
    }
}

/// Light up what the mouse is over.
pub fn tint(ui: Res<UiState>, pal: Res<Palettes>, mut hits: Query<(&Hit, &mut BackgroundColor)>) {
    for (h, mut bg) in &mut hits {
        let Some(rest) = h.rest else { continue };
        let want = if ui.hot.as_ref() == Some(&h.act) {
            rest.mix(&pal.file.ui.white.color(), 0.12)
        } else {
            rest
        };
        if bg.0 != want {
            bg.0 = want;
        }
    }
}

#[derive(SystemParam)]
pub struct Shown<'w> {
    range: Res<'w, Range>,
    player: Res<'w, Player>,
    settings: Res<'w, Settings>,
    clock: Res<'w, Clock>,
    feel: Res<'w, Feel>,
    frames: Res<'w, FrameTimes>,
    times: Res<'w, DrawTimes>,
    canvas: Res<'w, Canvas>,
    pal: Res<'w, Palettes>,
    hover: Res<'w, Hover>,
    fonts: Res<'w, Fonts>,
    editor: Res<'w, Editor>,
    attacker: Res<'w, Attacker>,
    prediction: Res<'w, Prediction>,
    damage: Res<'w, Damage>,
}

/// A panel that is to be shown: where, and what its contents depend on.
struct Show {
    place: Rect,
    key: String,
}

/// What to mark on the timeline (as a share of its length), once the shot's outcome has been
/// on screen. What is recorded but still ahead of the display is not given away.
fn seen_marks(player: &Player) -> Option<Vec<(f32, &'static str)>> {
    let t = player.shown().filter(|t| t.is_shot())?;
    let past = player.replay.as_ref().is_some_and(|r| r.past);
    let seen = if past { f64::MAX } else { player.live };
    if seen < t.decided_s()? {
        return None;
    }
    let (from, to) = t.span();
    let share = |at: f64| ((at - from) / (to - from).max(1e-9)).clamp(0.0, 1.0) as f32;
    let marks = t.marks().into_iter().filter(|m| m.0 <= seen);
    Some(marks.map(|(at, name)| (share(at), name)).collect())
}

/// What a module's hover card was made from: the picture on screen, the tank, the module.
type CardOf = ((u64, u64, bool, usize), usize, usize);

/// Fill each panel anew if what it shows has changed.
pub fn refresh(
    mut commands: Commands,
    s: Shown,
    mut ui: ResMut<UiState>,
    mut art: ResMut<Art>,
    mut images: ResMut<Assets<Image>>,
    windows: Query<&Window>,
    cam_q: Single<(&Camera, &GlobalTransform)>,
    mut roots: Query<(Entity, &Root, &mut Node)>,
    mut keys: Local<[Option<String>; ROOTS.len()]>,
    mut setup: Local<Option<RangeSetup>>,
    mut card: Local<Option<(CardOf, Option<ModuleCard>)>>,
) {
    let Ok(win) = windows.single() else { return };
    let window = Vec2::new(win.width(), win.height());
    if art::refresh(&mut art, &mut images, &s.pal, &s.range.data) {
        *keys = default();
    }
    road::paint(&mut art, &mut images, &s.attacker, &s.range.data, window);
    // Starting an edit brings the panels back.
    if setup.as_ref() != Some(&s.range.setup) {
        if setup.is_some() && ui.hidden {
            ui.hidden = false;
        }
        *setup = Some(s.range.setup.clone());
    }
    let ui = &*ui;
    let selected = s.range.plate();
    let tank = s.range.tank();
    let figures = if s.range.dummy().is_some() || tank.is_some() {
        crate::dolls::figures(&s.range, &s.player)
    } else {
        Vec::new()
    };
    // The crew that came with the selected tank: who, and how they are.
    let crew: Vec<(String, &'static str)> = tank.map_or(Vec::new(), |t| {
        let seats = s.range.setup.tanks[t].crew.iter();
        let one = |&k: &usize| {
            let look = &figures.get(k)?.look;
            let role = s.range.data.crew.role(&look.spec.role);
            Some((role.map(|r| r.name.clone())?, look.state.label()))
        };
        seats.filter_map(one).collect()
    });
    let dummy = s.range.dummy().and_then(|k| Some((k, figures.get(k)?)));
    let picking = ui.popup == Some(Popup::Shells);
    let a = &*s.attacker;
    let level = a.level();
    // (Those in the shop, in a level.)
    let shells: Vec<usize> = match level {
        _ if !picking => Vec::new(),
        Some((_, l)) => {
            let number = |id: &str| s.range.data.shells.iter().position(|o| o.id == id);
            let fit = l.shells(&s.range.data);
            fit.iter().filter_map(|f| number(&f.id)).collect()
        }
        None => (0..s.range.data.shells.len()).collect(),
    };
    let editing = s.editor.is_open();
    let places = match a.screen {
        _ if editing => editor_places(window),
        Screen::Range => places(window, shells.len()),
        Screen::Level => level_places(window, shells.len()),
        Screen::Home | Screen::Levels => menu_places(window),
    };
    let ending = level.and_then(|(play, _)| play.ending);
    let ending = ending.filter(|_| s.player.replay.is_none());
    let place = |name: &str| {
        let p = places.iter().find(|p| p.0 == name);
        p.map_or(Rect::default(), |p| p.1)
    };
    // As high as its content; the layout only keeps the room free.
    let grow = |r: Rect| Rect::new(r.min.x, r.min.y, r.max.x, r.min.y);
    let cursor = s.hover.screen.unwrap_or_default();
    // The module under the mouse, in every view. (Looked at again only when there is another
    // picture: it counts its cells.)
    let module = match (s.hover.tank, s.hover.world) {
        (Some((t, Origin::Module(m))), Some(at)) if !editing && !ui.over => {
            let at = V2::new(at.x as f64, at.y as f64);
            s.player.scene.module_at(t, m, at).map(|n| (t, n))
        }
        _ => None,
    };
    let module = module.and_then(|(t, m)| {
        let at = (s.player.picture(), t, m);
        if card.as_ref().is_none_or(|c| c.0 != at) {
            let new = s.player.scene.module_card(&s.range.data.modules, t, m);
            *card = Some((at, new));
        }
        card.as_ref()?.1.clone()
    });
    let marks = seen_marks(&s.player);
    let report_key = |i: usize| {
        let fragments = s.player.report().map_or(0, |r| r.debris_spawned);
        panels::last_hit(&s.player, i).map(|h| (h, fragments))
    };
    let free = |at: Vec2| Rect::from_corners(at, at);
    // What comes below the tabs makes room for the line of the Damage view.
    let under = if s.damage.line.is_some() && !editing {
        SUMMARY_H + GAP
    } else {
        0.0
    };
    let what = |r: Root| -> Option<Show> {
        let show = |place: Rect, key: String| Some(Show { place, key });
        if (ui.hidden || ui.cinematic) && r != Root::Ghost {
            return None;
        }
        if editing && let Some(name) = editpanels::place_of(r) {
            let key = editpanels::key(r, &s.editor, &s.range, &s.hover, ui)?;
            let place = place(name);
            let grows = matches!(r, Root::Parts | Root::Inspector);
            return show(if grows { grow(place) } else { place }, key);
        }
        let whole = Rect::from_corners(Vec2::ZERO, window);
        let stars = (a.stars(), a.chosen, &a.best, a.last_level());
        // (What there is of the range behind the menus has no panels.)
        let menu_root = matches!(
            r,
            Root::Shade
                | Root::Home
                | Root::Version
                | Root::Levels
                | Root::Detail
                | Root::Title
                | Root::Buttons
                | Root::Toast
                | Root::Perf
                | Root::Debug
                | Root::Popup
        );
        if a.in_menus() && !menu_root {
            return None;
        }
        match r {
            Root::Time
            | Root::Timeline
            | Root::Gun
            | Root::Odds
            | Root::Summary
            | Root::Actions
                if editing =>
            {
                None
            }
            Root::Tools | Root::Readout => None,
            Root::Shade => a
                .in_menus()
                .then(|| show(whole, format!("{:?}", a.screen)))?,
            Root::Caption => {
                let clip = a.reel.clip().filter(|_| a.screen == Screen::Home)?;
                let (w, h) = (380.0, 52.0);
                let corner = window - Vec2::new(48.0 + w, 40.0 + h);
                let key = format!("{:?}", (&clip.caption, clip.yours));
                show(Rect::from_corners(corner, corner + Vec2::new(w, h)), key)
            }
            Root::Home => {
                let place = Rect::new(48.0, 56.0, 48.0 + 330.0, 56.0);
                (a.screen == Screen::Home).then(|| show(place, format!("{stars:?}")))?
            }
            Root::Version => {
                // (The player's own: the reel behind the menu always plays at Standard.)
                let cell = a.cells.cell_mm;
                let text = format!("v{}   {cell} mm cells", env!("CARGO_PKG_VERSION"));
                let at = Vec2::new(48.0, window.y - 34.0);
                (a.screen == Screen::Home).then(|| show(free(at), text))?
            }
            Root::Levels | Root::Detail => {
                let key = format!("{:?}", (&stars, window, a.levels.levels.len()));
                let place = match r {
                    Root::Levels => road::map_rect(window),
                    _ => {
                        let top = window.y - GAP - road::BOTTOM_H;
                        Rect::new(GAP, top, window.x - GAP, window.y - GAP)
                    }
                };
                (a.screen == Screen::Levels).then(|| show(place, key))?
            }
            Root::Veil => ending.map(|_| show(whole, String::new()))?,
            Root::Result => {
                let end = ending?;
                let (play, _) = level?;
                let size = Vec2::new(RESULT_W, 360.0);
                let corner = ((window - size) * 0.5).floor();
                let cell = s.range.setup.resolution.cell_mm;
                let key = format!("{:?}", (end, play.level, play.progress, cell));
                show(grow(Rect::from_corners(corner, corner + size)), key)
            }
            Root::Title if a.screen == Screen::Home => None,
            Root::Buttons if a.screen == Screen::Home => None,
            Root::Title => show(
                place("title"),
                format!("{:?}", (editing, a.screen, level.map(|l| l.0.level))),
            ),
            Root::Buttons if a.screen == Screen::Levels => {
                show(place("buttons"), format!("{:?}", (a.stars(), ui.popup)))
            }
            Root::Parts if level.is_some() => {
                let (play, l) = level?;
                let key = format!("{:?}", (play.progress, &play.attempt, l.par));
                show(grow(place("objective")), key)
            }
            Root::Tabs => show(place("tabs"), format!("{:?}", s.settings.view)),
            Root::Buttons => show(place("buttons"), format!("{:?}", ui.popup)),
            Root::Parts => show(
                grow(place("parts")),
                format!(
                    "{:?}",
                    (
                        ui.tab,
                        &ui.part,
                        panels::card_tank(&s.range, ui),
                        &ui.search,
                        ui.typing,
                        ui.setups.len(),
                        panels::card_material(&s.range, ui),
                        &ui.ground,
                        matches!(&ui.hot, Some(Act::GroundPart(_))).then_some(&ui.hot)
                    )
                ),
            ),
            Root::Inspector if !picking && dummy.is_some() => {
                let (i, f) = dummy?;
                let menu = ui.popup == Some(Popup::Role);
                let (look, hit) = (&f.look, panels::crew_hit(&s.player, i));
                let hit = hit.map(|r| (r.hits, r.energy_j as u64 / 100));
                show(
                    grow(place("inspector")),
                    format!(
                        "{:?}",
                        (i, &look.spec, look.state, look.conditions, menu, hit)
                    ),
                )
            }
            Root::Inspector if !picking && tank.is_some() => {
                let t = tank?;
                let spec = &s.range.setup.tanks[t];
                let hit = panels::tank_hit(&s.range, &s.player, t);
                let aim = s.range.entry().map(|e| (e.0, s.range.shot_dir()));
                show(
                    grow(place("inspector")),
                    format!("{:?}", (t, spec, aim, hit, &crew)),
                )
            }
            Root::Inspector => {
                let i = selected.filter(|_| !picking)?;
                let menu = ui.popup == Some(Popup::Material);
                let dir = s.range.shot_dir();
                let plate = &s.range.setup.plates[i];
                show(
                    grow(place("inspector")),
                    format!("{:?}", (i, plate, dir, menu, report_key(i))),
                )
            }
            Root::Actions => {
                let (at, size, key) = if let Some((_, f)) = dummy {
                    let (lo, hi) = f.look.bounds(&f.places, true);
                    let at = Vec2::new(0.5 * (lo.x + hi.x) as f32, hi.y as f32);
                    let key = format!("{:?}", (&f.look.spec.role, &f.look.spec.pose));
                    (at, panels::DUMMY_ACTIONS, key)
                } else if let Some(t) = s.range.terrain() {
                    let piece = &s.range.setup.terrain[t];
                    let (lo, hi) = piece.bounds()?;
                    let at = V2::new(0.5 * (lo.x + hi.x), hi.y);
                    (v2(at), panels::TERRAIN_ACTIONS, format!("{piece:?}"))
                } else if let Some(t) = tank {
                    let spec = &s.range.setup.tanks[t];
                    let (lo, hi) = s.range.section(t)?.bounds()?;
                    let at = spec.at + V2::new(0.5 * (lo.x + hi.x), hi.y);
                    let key = format!("{:?}", (&spec.tank, spec.facing));
                    (v2(at), panels::TANK_ACTIONS, key)
                } else {
                    let p = &s.range.setup.plates[selected?];
                    let top = p.shape().bbox().1.y as f32;
                    let key = format!("{:?}", (&p.material, p.thickness_mm, p.angle_deg));
                    (Vec2::new(p.center.x as f32, top), panels::ACTIONS, key)
                };
                let (camera, gt) = *cam_q;
                let at = camera.world_to_viewport(gt, at.extend(0.0)).ok()?;
                let corner = above(at, size, window);
                show(Rect::from_corners(corner, corner + size), key)
            }
            Root::Time => show(
                place("time"),
                format!(
                    "{:?}",
                    (
                        s.clock.paused,
                        s.clock.speed,
                        s.player.replay.is_some(),
                        s.player.has_shot(),
                        level.map(|l| l.0.attempt.shots.len())
                    )
                ),
            ),
            Root::Timeline => show(place("timeline"), format!("{:?}", marks.as_ref()?)),
            Root::Gun => {
                let g = &s.range.gun;
                show(
                    place("gun"),
                    format!(
                        "{:?}",
                        (
                            s.range.shell_idx,
                            g.range_m,
                            g.height_m,
                            picking,
                            level.map(|l| l.0.attempt.rounds(&s.range.shell().id))
                        )
                    ),
                )
            }
            Root::Odds if ending.is_some() => None,
            Root::Odds if s.settings.hardcore => {
                // (In a level a chip says so; in the test range the card is simply gone.)
                let (play, _) = level?;
                let unseen = play.star_in_play(true);
                show(place("odds"), format!("{:?}", ("off", unseen)))
            }
            Root::Odds => {
                let p = &s.prediction;
                show(place("odds"), format!("{:?}", (p.possible, p.odds, p.done)))
            }
            Root::Summary => {
                let line = s.damage.line.as_ref()?;
                show(grow(place("summary")), line.clone())
            }
            Root::Toast => {
                // (R in a level asks here, without stopping anything.)
                let text = match ui.restart_ask > 0.0 && level.is_some() {
                    true => "Start again? R again or Enter".to_string(),
                    false => s.feel.toast.as_ref()?.0.clone(),
                };
                let y = TOP_H + 2.0 * GAP + under;
                show(Rect::new(0.0, y, window.x, y), text)
            }
            Root::Perf => {
                let on = s.settings.perf_overlay;
                let text = || {
                    let note = s.frames.note(s.range.setup.resolution);
                    format!(
                        "{}\n{note}",
                        debug::perf(&s.clock, &s.times, &s.player, &s.canvas)
                    )
                };
                let at = Vec2::new(PARTS_W + 2.0 * GAP, TOP_H + 2.0 * GAP + 40.0 + under);
                on.then(text).and_then(|t| show(free(at), t))
            }
            Root::Debug => {
                if !s.settings.debug_overlay {
                    return None;
                }
                let text = debug::status(
                    &s.range,
                    &s.player,
                    &s.settings,
                    &s.clock,
                    &s.frames,
                    &s.canvas,
                );
                let at = Vec2::new(PARTS_W + 2.0 * GAP, TOP_H + 2.0 * GAP + 160.0 + under);
                show(free(at), text)
            }
            Root::UnderMouse => {
                if ui.over || s.hover.screen.is_none() {
                    return None;
                }
                // (The readout says it all; the rest is about hits.)
                if editing && s.settings.view == View::Normal {
                    return None;
                }
                let t =
                    debug::under_mouse(&s.range, &s.player, &s.settings, &s.hover, &s.prediction);
                let at = cursor + Vec2::new(16.0, 14.0);
                if let Some(m) = &module {
                    // (Kept inside the window.)
                    let high = 120.0 + 15.0 * t.lines().count() as f32;
                    let room = window - Vec2::new(panels::MODULE_CARD_W, high) - GAP;
                    let percent = panels::whole_percent(m.lost);
                    let key = format!("{:?}", (m.name, m.condition, percent, &m.meaning, &t));
                    return show(free(at.min(room)), key);
                }
                (!t.is_empty()).then(|| show(free(at), t))?
            }
            Root::Popup => {
                let body = TOP_H + 2.0 * GAP;
                let place = match ui.popup? {
                    Popup::Menu => {
                        let size = Vec2::new(panels::MENU_W, 360.0);
                        free(((window - size) * 0.5).floor())
                    }
                    Popup::Help => {
                        let w = if editing { 560.0 } else { panels::KEYS_W };
                        free(Vec2::new(((window.x - w) * 0.5).max(GAP), body))
                    }
                    Popup::Settings => Rect::from_corners(Vec2::ZERO, window),
                    Popup::Shells => place("picker"),
                    Popup::Prediction => {
                        let size = Vec2::new(panels::CONFIRM_W, 170.0);
                        free((window - size) * 0.5)
                    }
                    Popup::Material | Popup::Role => return None,
                };
                show(
                    place,
                    format!(
                        "{:?}",
                        (
                            ui.popup,
                            s.range.shell_idx,
                            s.range.persist_damage,
                            (
                                &*s.settings,
                                ui.page,
                                s.range.setup.resolution.cell_mm,
                                window
                            ),
                            picking.then(|| picker_grid(window, shells.len())),
                            (ui.popup == Some(Popup::Settings))
                                .then(|| s.frames.note(s.range.setup.resolution)),
                            (a.screen, level.map(|l| (&l.0.attempt, l.0.progress))),
                            ui.asking,
                        )
                    ),
                )
            }
            Root::Ghost => match &ui.drag {
                Some(Drag::Part {
                    what, moved: true, ..
                }) => show(free(cursor - 18.0), format!("{what:?}")),
                _ => None,
            },
        }
    };
    for (entity, &root, mut node) in &mut roots {
        let show = what(root);
        let display = if show.is_some() {
            Display::Flex
        } else {
            Display::None
        };
        if node.display != display {
            node.display = display;
        }
        let known = &mut keys[root as usize];
        let Some(show) = show else {
            if known.take().is_some() {
                commands.entity(entity).despawn_related::<Children>();
            }
            continue;
        };
        let up = root == Root::Popup && picking || matches!(root, Root::Readout | Root::Odds);
        let size = show.place.size();
        let size = if up { Vec2::new(size.x, 0.0) } else { size };
        let val = |v: f32| if v > 0.0 { px(v) } else { Val::Auto };
        let new = Node {
            left: px(show.place.min.x),
            // (The picker grows up from the shell button, the odds from the gun, the readout from
            // its corner.)
            top: if up { Val::Auto } else { px(show.place.min.y) },
            bottom: if up {
                px(window.y - show.place.max.y)
            } else {
                Val::Auto
            },
            width: val(size.x),
            height: val(size.y),
            justify_content: if root == Root::Toast {
                JustifyContent::Center
            } else {
                JustifyContent::Start
            },
            ..node.clone()
        };
        if *node != new {
            *node = new;
        }
        if known.as_ref() == Some(&show.key) {
            continue;
        }
        let text = show.key.clone();
        *known = Some(show.key);
        let k = Kit {
            cols: &s.pal.file.ui,
            fonts: &s.fonts,
            art: &art,
            layer: match root {
                Root::Popup | Root::Veil | Root::Result => 2,
                _ => 1,
            },
        };
        let mut e = commands.entity(entity);
        e.despawn_related::<Children>();
        e.with_children(|p| match root {
            _ if editing && editpanels::place_of(root).is_some() => {
                editpanels::fill(root, k, p, &s.editor, &s.range, &s.hover, ui);
            }
            Root::Tools | Root::Readout => {}
            // On the main menu, the reel stays bright: a soft fade behind the menu only.
            Root::Shade if a.screen == Screen::Home => {
                let fade = Node {
                    width: percent(62.0),
                    height: percent(100.0),
                    ..default()
                };
                p.spawn((ImageNode::new(art.fade.clone()), fade));
            }
            Root::Caption => {
                if let Some(clip) = a.reel.clip() {
                    levels::caption(k, p, &clip.caption, clip.yours);
                }
            }
            Root::Shade | Root::Veil => {
                let alpha = if root == Root::Veil { 0.6 } else { 0.5 };
                let all = Node {
                    width: percent(100.0),
                    height: percent(100.0),
                    ..default()
                };
                let dark = BackgroundColor(Color::srgba(0.0, 0.0, 0.0, alpha));
                p.spawn((all, dark, Block(k.layer)));
            }
            Root::Home => {
                let all = Node {
                    width: percent(100.0),
                    ..kit::pad(kit::column(8.0), 20.0)
                };
                p.spawn(k.panel(all))
                    .with_children(|p| levels::home(k, p, a, &s.range.data));
            }
            Root::Version => {
                p.spawn(k.text(text, Face::Mono, 11.0, k.cols.text_dim));
            }
            Root::Levels => road::map(k, p, a, &s.range.data, (window, ui.road.x)),
            Root::Detail => {
                let all = Node {
                    width: percent(100.0),
                    height: percent(100.0),
                    ..kit::row(GAP)
                };
                p.spawn(all).with_children(|p| {
                    levels::detail(k, p, a, &s.range.data, window);
                    road::mini(k, p, a, &s.range.data, (window, ui.road.x));
                });
            }
            Root::Result => {
                let (play, l) = level.expect("shown only in a level");
                let end = ending.expect("shown only at its end");
                let cell = s.range.setup.resolution.cell_mm;
                levels::result(k, p, (a, play, l), (&s.range.data, cell), end);
            }
            Root::Title => match level {
                Some((play, l)) => {
                    let name = levels::heading(&s.range.data, play.level, l);
                    levels::level_title(k, p, &name);
                }
                None if a.screen == Screen::Levels => levels::levels_title(k, p),
                None => panels::title(k, p, editing),
            },
            Root::Tabs => panels::tabs(k, p, s.settings.view),
            Root::Buttons if a.screen == Screen::Levels => {
                levels::total(k, p, a.stars(), ui.popup == Some(Popup::Settings));
            }
            Root::Buttons => panels::buttons(k, p, ui.popup),
            Root::Parts => match level {
                Some((play, l)) => levels::objective(k, p, play, l, &a.levels.rules),
                None => panels::parts(k, p, &s.range, ui),
            },
            Root::Inspector if dummy.is_some() => {
                let menu = ui.popup == Some(Popup::Role);
                let (i, f) = dummy.expect("just checked");
                panels::dummy(k, p, &s.range, &s.player, (i, &f.look), menu);
            }
            Root::Inspector if tank.is_some() => {
                let t = tank.expect("just checked");
                panels::tank(k, p, &s.range, &s.player, t, &crew);
            }
            Root::Inspector => {
                let menu = ui.popup == Some(Popup::Material);
                let i = selected.expect("shown only with a selection");
                panels::inspector(k, p, &s.range, &s.player, i, menu);
            }
            Root::Actions => {
                let pick = s.range.selected.expect("shown only with a selection");
                panels::actions(k, p, &s.range, pick);
            }
            Root::Time => {
                let shown = (s.player.replay.is_some(), s.player.has_shot());
                let hint = level.map(|(play, _)| {
                    let n = play.attempt.shots.len();
                    match n {
                        0 => "No shot fired yet. Damage stays from shot to shot.".to_string(),
                        n => format!("Shot {n}. Damage stays from shot to shot."),
                    }
                });
                panels::time(k, p, &s.clock, shown, hint);
            }
            Root::Timeline => panels::timeline(k, p, marks.as_deref().unwrap_or_default()),
            Root::Gun => {
                let rounds = level.map(|l| l.0.attempt.rounds(&s.range.shell().id));
                panels::gun(k, p, &s.range, picking, rounds);
            }
            Root::Odds if s.settings.hardcore => {
                let unseen = level.is_some_and(|l| l.0.star_in_play(true));
                panels::prediction_off(k, p, unseen);
            }
            Root::Odds => {
                let goal = level.map(|l| l.1.objective.label());
                panels::odds(k, p, &s.prediction, goal);
            }
            Root::Summary => panels::summary(k, p, &text, &s.pal.file.marks),
            Root::Popup => match ui.popup {
                Some(Popup::Menu) => {
                    let about = level.map(|(play, l)| {
                        let data = &s.range.data;
                        let far = &play.progress;
                        let at = &play.attempt;
                        let summary = format!(
                            "Shots {} · spent {} of {} · crew down {} of {}",
                            at.shots.len(),
                            at.spent,
                            at.budget,
                            far.crew_down,
                            far.crew
                        );
                        (levels::heading(data, play.level, l), summary)
                    });
                    panels::menu(k, p, about, ui.asking);
                }
                Some(Popup::Help) => panels::help(k, p, editing, level.is_some()),
                Some(Popup::Settings) => {
                    let of = settings::Of {
                        settings: &s.settings,
                        frames: &s.frames,
                        page: ui.page,
                        cell_mm: s.range.setup.resolution.cell_mm,
                        in_level: level.is_some(),
                        palettes: settings::palettes(&s.pal),
                    };
                    settings::fill(k, p, of, window);
                }
                Some(Popup::Prediction) => panels::confirm_prediction(k, p),
                Some(Popup::Shells) => match level {
                    Some((play, l)) => {
                        let row_h = shop_row(window, shells.len());
                        let gun_row = shop_gun_row(window, shells.len());
                        let hardcore = s.settings.hardcore;
                        let fit = (l, &shells[..], gun_row);
                        levels::shop(k, p, &s.range, (play, hardcore), fit, row_h);
                    }
                    None => {
                        let grid = picker_grid(window, shells.len());
                        panels::picker(k, p, &s.range, grid);
                    }
                },
                _ => {}
            },
            Root::Toast => panels::note(k, p, text, Face::Text),
            Root::UnderMouse if module.is_some() => {
                let more =
                    debug::under_mouse(&s.range, &s.player, &s.settings, &s.hover, &s.prediction);
                panels::module_card(k, p, module.as_ref().expect("just checked"), &more);
            }
            Root::Perf | Root::Debug | Root::UnderMouse => panels::note(k, p, text, Face::Mono),
            Root::Ghost => {
                let Some(Drag::Part { what, .. }) = &ui.drag else {
                    return;
                };
                let data = &s.range.data;
                let (image, size) = match what {
                    Held::Dummy => {
                        p.spawn(k.icon(Icon::Crew, 36.0, k.cols.fine));
                        return;
                    }
                    Held::Material(id) => {
                        let m = data.material_id(id).unwrap_or_default();
                        (k.art.swatch(m), Vec2::splat(36.0))
                    }
                    Held::Ground(g) => {
                        let m = data.material_id(g.material()).unwrap_or_default();
                        (k.art.swatch(m), Vec2::splat(36.0))
                    }
                    Held::Tank(id) => {
                        let i = data.tanks.iter().position(|t| t.id == *id);
                        let (w, h) = art::TANK_PICTURE;
                        let size = 2.0 * Vec2::new(w as f32, h as f32);
                        (k.art.tank(i.unwrap_or_default()), size)
                    }
                };
                p.spawn((
                    ImageNode::new(image),
                    Node {
                        width: px(size.x),
                        height: px(size.y),
                        ..default()
                    },
                ));
            }
        });
    }
}

/// Keep the timeline moving with the playback.
pub fn follow(player: Res<Player>, mut nodes: Query<(&Moving, &mut Node, Option<&mut Text>)>) {
    let Some(t) = player.shown().filter(|t| t.is_shot()) else {
        return;
    };
    let (from, to) = t.span();
    let at = player.at();
    let share = ((at - from) / (to - from).max(1e-9)).clamp(0.0, 1.0) as f32 * 100.0;
    let contact = t.rec.frames[t.rec.frame_at(from).0].time;
    let end = t.rec.frames[t.rec.frame_at(to).0].time;
    let passed = t.marks().into_iter().rfind(|m| m.0 <= at);
    for (m, mut node, text) in &mut nodes {
        let say = |text: Option<Mut<Text>>, s: String| {
            if let Some(mut t) = text
                && t.0 != s
            {
                t.0 = s;
            }
        };
        match m {
            Moving::Fill => node.width = percent(share),
            Moving::Head => node.left = percent(share),
            Moving::Label => {
                let what = match &player.replay {
                    Some(r) if r.focus.is_some() => "Replay",
                    Some(_) => "Shot (scrubbing)",
                    None => "Shot",
                };
                let name = passed.map_or(String::new(), |(_, n)| format!("  ·  {n}"));
                say(text, format!("{what}{name}"));
            }
            Moving::Clock => {
                let now = (player.scene.time - contact).clamp(0.0, (end - contact).max(0.0));
                say(
                    text,
                    format!(
                        "{} / {}",
                        debug::sim_time(now),
                        debug::sim_time(end - contact)
                    ),
                );
            }
        }
    }
}

/// With `OM_UI=1` in an unattended run: go through every state of the panels and log whatever
/// sticks out of its panel or is squeezed.
#[derive(Resource, Default)]
pub struct LayoutCheck {
    state: usize,
    wait: u32,
    pub found: usize,
}

pub fn check_layout(
    check: Option<ResMut<LayoutCheck>>,
    mut ctx: Ctx,
    blocks: Query<(Entity, Laid), With<Block>>,
    nodes: Query<(Laid, Option<&Text>, Option<&Node>)>,
    children: Query<&Children>,
    parents: Query<&ChildOf>,
    buttons: Query<(), Or<(With<Hit>, With<kit::IsButton>)>>,
) {
    let Some(mut check) = check else { return };
    const HIT: usize = 16;
    const STATES: usize = 37;
    if check.state > STATES {
        return;
    }
    // (One state is after a hit: with the timeline and a full inspector,
    // given time to be laid out.)
    let hit = |i| panels::last_hit(&ctx.player, i).is_some() && seen_marks(&ctx.player).is_some();
    if check.state == HIT && !ctx.plate().is_some_and(hit) {
        check.wait = 0;
        return;
    }
    check.wait += 1;
    if check.wait < 12 {
        return;
    }
    check.wait = 0;
    let rect = |(n, t): (&ComputedNode, &UiGlobalTransform)| {
        Rect::from_center_size(t.transform_point2(Vec2::ZERO), n.size())
    };
    if check.state > 0 {
        let mut texts = 0;
        let mut seen: Vec<(Entity, Rect, String)> = Vec::new();
        for (panel, laid) in &blocks {
            // (What only dims the rest has nothing in it.)
            if children.get(panel).is_err() {
                continue;
            }
            let outer = rect(laid).inflate(1.5);
            // No large empty area, from top to bottom. (A button is not one, whatever is on it.)
            let mut spans: Vec<(f32, f32)> = children
                .iter_descendants(panel)
                .filter(|&e| children.get(e).is_err() || buttons.contains(e))
                .filter_map(|e| nodes.get(e).ok())
                .map(|(laid, ..)| rect(laid))
                .filter(|r| !r.is_empty())
                .map(|r| (r.min.y, r.max.y))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            spans.push((outer.max.y, outer.max.y));
            let (mut reached, mut gap) = (outer.min.y, 0.0f32);
            for (from, to) in spans {
                gap = gap.max(from - reached);
                reached = reached.max(to);
            }
            let gap = gap * laid.0.inverse_scale_factor();
            if gap > 24.0 {
                check.found += 1;
                warn!(
                    "ui check, state {}: {gap:.0} px of a panel are empty",
                    check.state
                );
            }
            for e in children.iter_descendants(panel) {
                let Ok((laid, text, node)) = nodes.get(e) else {
                    continue;
                };
                texts += text.is_some() as usize;
                let own_panel = blocks.contains(e);
                let absolute = node.is_some_and(|n| n.position_type == PositionType::Absolute);
                let r = rect(laid);
                if let Some(text) = text {
                    let mut up = parents.iter_ancestors(e);
                    if up.find(|&a| blocks.contains(a)) == Some(panel) && !r.is_empty() {
                        for (_, other, what) in seen.iter().filter(|o| o.0 == panel) {
                            if !other.inflate(-0.5).intersect(r).is_empty() {
                                check.found += 1;
                                warn!(
                                    "ui check, state {}: \"{}\" runs into \"{what}\"",
                                    check.state, text.0
                                );
                            }
                        }
                        seen.push((panel, r, text.0.clone()));
                    }
                }
                if !own_panel && !absolute && outer.union(r) != outer {
                    check.found += 1;
                    let what = text.map_or("a box", |t| &t.0);
                    warn!(
                        "ui check, state {}: \"{what}\" sticks out of its panel: {r:?} of {outer:?}",
                        check.state
                    );
                }
            }
        }
        info!(
            "ui check: state {}, {} panels, {texts} texts",
            check.state,
            blocks.iter().len()
        );
    }
    check.state += 1;
    ctx.ui.popup = None;
    match check.state {
        1 => {}
        2 => ctx.ui.part = Some("hhs".into()),
        3 => ctx.ui.part = Some("ceramic".into()),
        4 => ctx.ui.tab = Tab::Crew,
        5 => ctx.ui.tab = Tab::Setups,
        6 => ctx.ui.popup = Some(Popup::Menu),
        7 => ctx.ui.popup = Some(Popup::Help),
        8 => ctx.ui.popup = Some(Popup::Settings),
        9 => ctx.ui.popup = Some(Popup::Shells),
        10 => {
            ctx.ui.tab = Tab::Armor;
            ctx.ui.popup = Some(Popup::Material);
        }
        11 => {
            ctx.run(Act::NextShell(1));
            ctx.place_dummy(Vec2::new(1300.0, 600.0));
        }
        12 => ctx.ui.popup = Some(Popup::Role),
        13 => ctx.range.selected = Some(Pick::Dummy(0)),
        14 => {
            ctx.ui.tab = Tab::Tanks;
            ctx.place_tank("zorin", Vec2::new(6000.0, 1000.0));
        }
        15 => {
            let t = ctx.range.setup.tanks.len() - 1;
            let ctx = &mut ctx;
            ctx.range.remove_tank(t, &mut ctx.player);
            ctx.ui.tab = Tab::Armor;
        }
        HIT => ctx.range.selected = Some(Pick::Plate(0)),
        17 => ctx.run(Act::Editor(true)),
        18 => {
            ctx.run(Act::OpenTank("warden".into()));
            ctx.editor.doc.picked = vec![Part::Armor(0)];
        }
        19 => {
            ctx.run(Act::EditTab(EditTab::Layers));
            ctx.run(Act::Recipe("composite_heavy".into()));
            ctx.editor.doc.picked = vec![Part::Armor(0), Part::Module(0)];
        }
        20 => {
            ctx.run(Act::EditTab(EditTab::Modules));
            ctx.editor.doc.picked = vec![Part::Module(0)];
        }
        21 => {
            ctx.run(Act::EditTab(EditTab::Crew));
            ctx.editor.doc.picked = vec![Part::Seat(0)];
        }
        22 => {
            ctx.run(Act::OpenTank("kupol".into()));
            ctx.run(Act::OpenTank("kupol".into()));
            ctx.run(Act::EditTab(EditTab::Tanks));
            let armor = ctx.editor.doc.section().armor.iter();
            let arc = armor
                .clone()
                .position(|p| matches!(p.outline, Outline::Arc { .. }));
            ctx.editor.doc.picked = arc.map(Part::Armor).into_iter().collect();
        }
        23 => ctx.run(Act::Array),
        24 => {
            ctx.ui.popup = Some(Popup::Help);
            ctx.run(Act::Array);
        }
        25 => {
            let first = ctx.attacker.levels.levels.first().map(|l| l.id.clone());
            ctx.attacker.last = first;
            ctx.run(Act::Go(Screen::Home));
        }
        26 => ctx.ui.popup = Some(Popup::Settings),
        27 => ctx.run(Act::Go(Screen::Levels)),
        28 => {
            let (stars, cell_mm, spent, shots) = (2, 4.0, 348, 1);
            let level = ctx.attacker.levels.levels[0].id.clone();
            let earned = overmatch_core::attack::Stars {
                par: true,
                no_prediction: false,
                bonus: true,
            };
            ctx.attacker.best = vec![Best {
                level,
                stars,
                earned,
                tags: Some([None, Some(2.0), None]),
                cell_mm,
                spent,
                shots,
            }];
            let closed = |l: &overmatch_core::attack::Level| l.closed.is_some();
            let closed = ctx.attacker.levels.levels.iter().position(closed);
            ctx.attacker.chosen = closed.unwrap_or(0);
        }
        29 => ctx.run(Act::Play(0)),
        30 => ctx.ui.popup = Some(Popup::Shells),
        31 => {
            ctx.run(Act::Buy("ap".into()));
            ctx.ui.popup = Some(Popup::Shells);
        }
        32 => ctx.ui.popup = Some(Popup::Menu),
        33 => ctx.ui.popup = Some(Popup::Help),
        34 | 35 => {
            let won = check.state == 34;
            let stars = overmatch_core::attack::Stars {
                par: won,
                no_prediction: false,
                bonus: won,
            };
            if let Some(p) = &mut ctx.attacker.play {
                p.ending = Some(Ending { won, stars });
            }
        }
        36 => {
            // (The one with the longest name, an ammo hunt if there is one.)
            use overmatch_core::attack::Objective;
            let mut all = ctx.attacker.levels.levels.iter();
            let hunt = all.position(|l| l.objective == Objective::AmmoHunt);
            ctx.run(Act::Play(hunt.unwrap_or(0)));
        }
        37 => {
            if let Some(p) = &mut ctx.attacker.play {
                let (won, stars) = (false, Default::default());
                p.ending = Some(Ending { won, stars });
            }
        }
        // The prediction off in a level: the chip, then the question before turning it on.
        38 => {
            if let Some(p) = &mut ctx.attacker.play {
                p.ending = None;
            }
            ctx.settings.hardcore = true;
        }
        39 => ctx.ui.popup = Some(Popup::Prediction),
        _ => info!("ui check done: {} problems", check.found),
    }
}

#[cfg(test)]
pub use tests::world_for_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::app::AppExit;
    use bevy::ecs::system::RunSystemOnce;
    use bevy::math::Affine2;
    use overmatch_core::{GameData, SimParams};

    #[test]
    fn the_setups_that_come_with_the_game_fit_the_data() {
        let setups: Vec<SavedSetup> = ron::from_str(SETUPS).unwrap();
        let data = GameData::embedded();
        for s in &setups {
            s.start(&data, SimParams::test_range()).unwrap();
        }
    }

    /// The same for tests elsewhere.
    pub fn world_for_tests() -> World {
        world(Act::Close, 1)
    }

    /// A range with the panels' state, and one thing on screen that reacts to the mouse.
    fn world(act: Act, layer: u8) -> World {
        let mut w = World::new();
        let mut range = Range::new(GameData::embedded());
        range.setup.resolution = overmatch_core::Resolution { cell_mm: 4.0 };
        let mut player = Player::new(&range.data);
        range.rebuild(&mut player);
        w.insert_resource(range);
        w.insert_resource(player);
        w.init_resource::<Settings>();
        w.init_resource::<Clock>();
        w.init_resource::<Feel>();
        w.init_resource::<FrameTimes>();
        w.init_resource::<UiState>();
        w.init_resource::<Editor>();
        w.init_resource::<Attacker>();
        w.init_resource::<Hover>();
        w.init_resource::<ButtonInput<MouseButton>>();
        w.init_resource::<ButtonInput<KeyCode>>();
        w.init_resource::<Messages<AppExit>>();
        w.insert_resource(Palettes::embedded());
        w.init_resource::<crate::render::CamState>();
        w.init_resource::<crate::cinematic::Cine>();
        w.init_resource::<crate::aim::AimMarker>();
        w.spawn(Window::default());
        let laid = |size: Vec2| {
            let node = ComputedNode { size, ..default() };
            let at = Affine2::from_translation(Vec2::new(200.0, 100.0));
            (node, UiGlobalTransform::from(at))
        };
        // A panel from 50 to 350, and in it something from 100 to 300.
        w.spawn((Block(1), laid(Vec2::new(300.0, 80.0))));
        let hit = Hit {
            act,
            layer,
            rest: None,
        };
        w.spawn((hit, laid(Vec2::new(200.0, 20.0))));
        w
    }

    /// Move the mouse, with the button down or up, and let the panels see it.
    fn point(w: &mut World, at: Vec2, down: bool) {
        let mut windows = w.query::<&mut Window>();
        let mut win = windows.single_mut(w).unwrap();
        win.set_physical_cursor_position(Some(at.as_dvec2()));
        let mut b = w.resource_mut::<ButtonInput<MouseButton>>();
        b.clear();
        if down {
            b.press(MouseButton::Left);
        } else {
            b.release(MouseButton::Left);
        }
        w.run_system_once(mouse).unwrap();
    }

    fn act(w: &mut World, act: Act) {
        w.run_system_once(move |mut ctx: Ctx| ctx.run(act.clone()))
            .unwrap();
    }

    /// A setup kept from when there were 8 mm cells: it opens at 4 mm, the player is told, and the shot
    /// is the one a setup saved at 4 mm gives. What is kept stays as it is.
    #[cfg(feature = "native")]
    #[test]
    fn a_setup_kept_at_8_mm_opens_at_4_mm_and_says_so() {
        let dir = std::env::temp_dir().join(format!("overmatch-8mm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = || Store::in_folder(&dir);
        let mut w = world(Act::Close, 1);
        w.resource_mut::<UiState>().keep_setups_in(store()).unwrap();
        act(&mut w, Act::SaveSetup);
        let new = store().load(SAVED).unwrap().unwrap();
        let old = new.replace("cell_mm: 4.0", "cell_mm: 8.0");
        assert_ne!(new, old);
        // Opened in the next run, and fired.
        let fired = |text: &str| {
            store().save(SAVED, text).unwrap();
            let mut w = world(Act::Close, 1);
            w.resource_mut::<Range>().setup.resolution = overmatch_core::Resolution::preset(0);
            w.resource_mut::<UiState>().keep_setups_in(store()).unwrap();
            act(&mut w, Act::LoadSetup(0));
            let said = w.resource::<Feel>().toast.clone().unwrap().0;
            assert_eq!(w.resource::<Range>().cell_mm(), 4.0);
            act(&mut w, Act::Fire);
            let mut player = w.resource_mut::<Player>();
            while player.computing() {
                player.advance(crate::player::Tick {
                    dt: 0.0,
                    speed: 0.0,
                    step: false,
                });
            }
            let end = format!("{:?}", player.report().unwrap());
            assert_eq!(store().load(SAVED).unwrap().as_deref(), Some(text));
            (said, end)
        };
        let ((plain, shot), (note, same)) = (fired(&new), fired(&old));
        assert_eq!(shot, same);
        assert_eq!(plain, "loaded \"Setup 1\"");
        assert!(
            note.contains("8 mm") && note.contains("re-run at 4 mm"),
            "{note}"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_slider_follows_the_mouse_until_it_is_let_go() {
        let mut w = world(Act::Slider(Dim::Thickness), 1);
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        let thick = |w: &World| w.resource::<Range>().setup.plates[0].thickness_mm;
        point(&mut w, Vec2::new(150.0, 100.0), true);
        let quarter = scale(Dim::Thickness).at(0.25);
        assert_eq!(thick(&w), quarter);
        // Off the slider's end and off the panel: still held, at its maximum.
        point(&mut w, Vec2::new(900.0, 400.0), true);
        assert_eq!(thick(&w), scale(Dim::Thickness).max);
        assert!(w.resource::<UiState>().over);
        point(&mut w, Vec2::new(200.0, 100.0), false);
        let half = thick(&w);
        point(&mut w, Vec2::new(120.0, 100.0), false);
        assert_eq!(thick(&w), half);
    }

    #[test]
    fn a_material_is_placed_where_it_is_dropped() {
        let mut w = world(Act::Part("hhs".into()), 1);
        let plates = |w: &World| w.resource::<Range>().setup.plates.len();
        let before = plates(&w);
        w.resource_mut::<Hover>().world = Some(Vec2::new(500.0, 300.0));
        // A click only picks it.
        point(&mut w, Vec2::new(200.0, 100.0), true);
        point(&mut w, Vec2::new(200.0, 100.0), false);
        assert_eq!(plates(&w), before);
        assert_eq!(w.resource::<UiState>().part.as_deref(), Some("hhs"));
        // Let go over a panel: nothing happens.
        point(&mut w, Vec2::new(200.0, 100.0), true);
        point(&mut w, Vec2::new(340.0, 100.0), false);
        assert_eq!(plates(&w), before);
        point(&mut w, Vec2::new(200.0, 100.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), false);
        let range = w.resource::<Range>();
        assert_eq!(range.setup.plates.len(), before + 1);
        let new = range.setup.plates.last().unwrap();
        assert_eq!(new.material, "hhs");
        assert_eq!((new.center.x, new.center.y), (500.0, 300.0));
        assert_eq!(range.selected, Some(Pick::Plate(before)));
    }

    #[test]
    fn what_lies_under_a_panel_is_not_clicked() {
        let mut w = world(Act::Fire, 1);
        let mut blocks = w.query::<&mut Block>();
        for mut b in blocks.iter_mut(&mut w) {
            b.0 = 2;
        }
        point(&mut w, Vec2::new(200.0, 100.0), true);
        assert_eq!(w.resource::<UiState>().hot, None);
        assert_eq!(w.resource::<Range>().shots, 0);
        for mut b in blocks.iter_mut(&mut w) {
            b.0 = 1;
        }
        point(&mut w, Vec2::new(200.0, 100.0), false);
        point(&mut w, Vec2::new(200.0, 100.0), true);
        assert_eq!(w.resource::<Range>().shots, 1);
        // Beside the panels the mouse is the range's.
        point(&mut w, Vec2::new(800.0, 400.0), false);
        assert!(!w.resource::<UiState>().over);
    }

    /// Setups saved in one run are there in the next, after those that come with the game, and
    /// a file the game cannot read is put aside instead of overwritten.
    #[cfg(feature = "native")]
    #[test]
    fn saved_setups_are_there_in_the_next_run() {
        let dir = std::env::temp_dir().join(format!("overmatch-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let start = || {
            let mut w = world(Act::Fire, 1);
            let mut ui = w.resource_mut::<UiState>();
            ui.setups = ron::from_str(SETUPS).unwrap();
            ui.stock = ui.setups.len();
            let read = ui.keep_setups_in(Store::in_folder(&dir));
            (w, read)
        };
        let (mut w, read) = start();
        assert_eq!(read, Ok(()));
        let stock = w.resource::<UiState>().stock;
        act(&mut w, Act::SaveSetup);
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        act(&mut w, Act::Change(Dim::Thickness, 35.0));
        act(&mut w, Act::SaveSetup);
        let saved = w.resource::<UiState>().setups.clone();

        let (mut w, read) = start();
        assert_eq!(read, Ok(()));
        assert_eq!(w.resource::<UiState>().setups, saved);
        assert_eq!(saved[stock..].len(), 2);
        assert_eq!(saved[stock + 1].name, "Setup 2");
        act(&mut w, Act::LoadSetup(stock + 1));
        assert_eq!(w.resource::<Range>().setup, saved[stock + 1].range);
        act(&mut w, Act::SaveSetup);
        assert_eq!(w.resource::<UiState>().setups[stock + 2].name, "Setup 3");

        std::fs::write(dir.join("setups.ron"), "not a setup").unwrap();
        let (mut w, read) = start();
        assert!(read.is_err());
        assert_eq!(w.resource::<UiState>().setups.len(), stock);
        act(&mut w, Act::SaveSetup);
        let aside = std::fs::read_to_string(dir.join("setups-unreadable.ron"));
        assert_eq!(aside.unwrap(), "not a setup");
        assert_eq!(start().0.resource::<UiState>().setups.len(), stock + 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plates_can_be_duplicated_deleted_and_loaded() {
        let mut w = world(Act::Fire, 1);
        let n = w.resource::<Range>().setup.plates.len();
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        act(&mut w, Act::Duplicate);
        let r = w.resource::<Range>();
        assert_eq!(
            (r.setup.plates.len(), r.selected),
            (n + 1, Some(Pick::Plate(n)))
        );
        let (old, new) = (&r.setup.plates[0], &r.setup.plates[n]);
        assert_eq!(old.material, new.material);
        assert!(new.center.x > old.center.x + old.thickness_mm);
        act(&mut w, Act::Delete);
        let r = w.resource::<Range>();
        assert_eq!((r.setup.plates.len(), r.selected), (n, None));
        // Saving and loading brings a setup back.
        let saved = r.setup.clone();
        act(&mut w, Act::SaveSetup);
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        act(&mut w, Act::Change(Dim::Thickness, 35.0));
        assert_ne!(w.resource::<Range>().setup, saved);
        act(&mut w, Act::LoadSetup(0));
        assert_eq!(w.resource::<Range>().setup, saved);
    }

    #[test]
    fn terrain_can_be_placed_duplicated_and_deleted() {
        for what in [Ground::Berm, Ground::Sandbags, Ground::Block("rock".into())] {
            let mut w = world(Act::GroundPart(what.clone()), 1);
            w.resource_mut::<Hover>().world = Some(Vec2::new(3000.0, 200.0));
            point(&mut w, Vec2::new(200.0, 100.0), true);
            point(&mut w, Vec2::new(800.0, 400.0), true);
            point(&mut w, Vec2::new(800.0, 400.0), false);
            let r = w.resource::<Range>();
            assert_eq!(r.selected, Some(Pick::Terrain(0)), "{what:?}");
            // (Dropped near the floor, it stands on it.)
            assert_eq!(r.setup.terrain[0], what.piece(V2::new(3000.0, 0.0)));
            act(&mut w, Act::Duplicate);
            let r = w.resource::<Range>();
            assert_eq!(
                (r.setup.terrain.len(), r.selected),
                (2, Some(Pick::Terrain(1)))
            );
            act(&mut w, Act::Delete);
            act(&mut w, Act::Deselect);
            let r = w.resource::<Range>();
            assert_eq!(r.setup.terrain.len(), 1);
        }
    }

    #[test]
    fn a_dummy_can_be_placed_posed_and_deleted() {
        let mut w = world(Act::DummyPart, 1);
        w.resource_mut::<Hover>().world = Some(Vec2::new(1200.0, 500.0));
        // Dropped with its middle at half a metre, it stands on the floor.
        point(&mut w, Vec2::new(200.0, 100.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), false);
        let r = w.resource::<Range>();
        assert_eq!(r.selected, Some(Pick::Dummy(0)));
        let at = r.setup.dummies[0].at;
        assert_eq!((at.x, at.y), (1200.0, 0.0));
        act(&mut w, Act::Role("gunner".into()));
        act(&mut w, Act::Pose("seated".into()));
        act(&mut w, Act::Duplicate);
        let r = w.resource::<Range>();
        assert_eq!(r.selected, Some(Pick::Dummy(1)));
        let (a, b) = (&r.setup.dummies[0], &r.setup.dummies[1]);
        assert_eq!(
            (&*a.role, &*b.role, &*b.pose),
            ("gunner", "gunner", "seated")
        );
        assert!(b.at.x > a.at.x);
        // What acts on plates leaves dummies alone.
        let before = r.setup.clone();
        act(&mut w, Act::Change(Dim::Thickness, 35.0));
        act(&mut w, Act::NextMaterial(1));
        act(&mut w, Act::Repair);
        assert_eq!(w.resource::<Range>().setup, before);
        // The sim has them too.
        w.run_system_once(|mut p: ResMut<Player>| {
            while p.computing() {
                p.advance(crate::player::Tick {
                    dt: 0.0,
                    speed: 0.0,
                    step: false,
                });
            }
            assert_eq!(p.scene.crew.len(), 2);
            assert_eq!(p.scene.crew[1].look.spec.pose, "seated");
        })
        .unwrap();
        act(&mut w, Act::Delete);
        let r = w.resource::<Range>();
        assert_eq!((r.setup.dummies.len(), r.selected), (1, None));
        assert_eq!(r.setup.plates.len(), before.plates.len());
    }

    /// Hovering a module tells what it is, how it is and what that means; the sim's own count.
    #[test]
    fn a_module_under_the_mouse_has_a_card() {
        use overmatch_core::modules::ModuleCondition;
        use overmatch_core::tank::ModuleKind;
        let mut w = world(Act::Fire, 1);
        w.run_system_once(|mut ctx: Ctx| ctx.place_tank("hartmann", Vec2::new(6000.0, 1300.0)))
            .unwrap();
        w.run_system_once(|mut p: ResMut<Player>, range: Res<Range>| {
            while p.computing() {
                p.advance(crate::player::Tick {
                    dt: 0.0,
                    speed: 0.0,
                    step: false,
                });
            }
            let section = range.section(0).unwrap();
            let rules = &range.data.modules;
            for (m, module) in section.modules.iter().enumerate() {
                let (lo, hi) = module.shape.bbox();
                let at = (lo + hi) * 0.5 + range.setup.tanks[0].at;
                assert_eq!(range.tank_at(at), Some((0, Origin::Module(m))));
                let n = p.scene.module_at(0, m, at).unwrap();
                let card = p.scene.module_card(rules, 0, n).unwrap();
                assert_eq!(card.name, module.name());
                assert_eq!((card.condition, card.lost), (ModuleCondition::Intact, 0.0));
                if module.kind == ModuleKind::Engine {
                    assert_eq!(card.meaning, "Runs.");
                }
                // The barrel has a card of its own.
                if let Some(b) = &module.barrel {
                    let wall = b.muzzle() - b.dir() * 100.0 + V2::new(0.0, 0.45 * b.outer);
                    let at = wall + range.setup.tanks[0].at;
                    assert_eq!(range.tank_at(at), Some((0, Origin::Module(m))));
                    let n = p.scene.module_at(0, m, at).unwrap();
                    let card = p.scene.module_card(rules, 0, n).unwrap();
                    assert_eq!(card.name, "Gun barrel");
                    assert_eq!((card.condition, card.lost), (ModuleCondition::Intact, 0.0));
                }
            }
        })
        .unwrap();
    }

    /// A tank dropped on the range stands on the floor with its crew in their seats, and they
    /// come and go with it.
    #[test]
    fn a_tank_comes_with_its_crew() {
        let mut w = world(Act::TankPart("zorin".into()), 1);
        act(&mut w, Act::RepairAll);
        w.run_system_once(|mut ctx: Ctx| ctx.place_dummy(Vec2::new(900.0, 700.0)))
            .unwrap();
        w.resource_mut::<Hover>().world = Some(Vec2::new(6000.0, 1100.0));
        point(&mut w, Vec2::new(200.0, 100.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), true);
        point(&mut w, Vec2::new(800.0, 400.0), false);
        let seats = |r: &Range, t: usize| {
            let spec = &r.setup.tanks[t];
            let want = r.section(t).unwrap().dummies(spec.facing, spec.at);
            let have: Vec<_> = spec
                .crew
                .iter()
                .map(|&k| r.setup.dummies[k].clone())
                .collect();
            (want, have)
        };
        let r = w.resource::<Range>();
        assert_eq!(r.selected, Some(Pick::Tank(0)));
        assert_eq!(r.setup.tanks[0].at.y, 0.0);
        assert_eq!(r.setup.tanks[0].crew, [1, 2, 3]);
        let (want, have) = seats(r, 0);
        assert_eq!(want, have);
        // A part of it can be picked; the space inside is not a part.
        let middle = r.section(0).unwrap().armor[0].middle() + r.setup.tanks[0].at;
        assert_eq!(r.tank_at(middle).map(|t| t.0), Some(0));
        assert_eq!(r.tank_at(V2::new(20.0, 2000.0)), None);

        // Someone else leaves: the crew is still the crew.
        w.resource_mut::<Range>().selected = Some(Pick::Dummy(0));
        act(&mut w, Act::Delete);
        let mut r = w.resource_mut::<Range>();
        assert_eq!(r.setup.tanks[0].crew, [0, 1, 2]);
        r.selected = Some(Pick::Tank(0));
        // Side on it is another cut, with other seats.
        act(&mut w, Act::Face(overmatch_core::Facing::Side));
        let r = w.resource::<Range>();
        let (want, have) = seats(r, 0);
        assert_eq!((want.len(), &want), (have.len(), &have));
        assert_eq!(r.setup.dummies.len(), have.len());
        let long = r.setup.clone();
        // Moved, with its crew.
        w.run_system_once(|mut ctx: Ctx| {
            let ctx = &mut *ctx.range;
            let to = ctx.setup.tanks[0].at - V2::new(500.0, 0.0);
            ctx.shift_tank(0, to);
        })
        .unwrap();
        let r = w.resource::<Range>();
        let (want, have) = seats(r, 0);
        assert_eq!(want, have);
        assert_ne!(r.setup, long);
        // The sim agrees, and saved setups can hold it.
        act(&mut w, Act::Repair);
        act(&mut w, Act::SaveSetup);
        let saved = w.resource::<Range>().setup.clone();
        w.run_system_once(|mut p: ResMut<Player>| {
            while p.computing() {
                p.advance(crate::player::Tick {
                    dt: 0.0,
                    speed: 0.0,
                    step: false,
                });
            }
            assert_eq!(p.scene.crew.len(), 2);
            let tank = |k: usize| overmatch_core::tank::owner::tank(p.scene.look(k).owner);
            let cells = (0..600).flat_map(|i| (0..150).map(move |j| (i, j)));
            let at = |(i, j): (usize, usize)| p.scene.cell_at(i as f32 * 20.0, j as f32 * 20.0);
            assert!(cells.filter_map(at).any(|k| tank(k).is_some()));
        })
        .unwrap();
        act(&mut w, Act::Delete);
        let r = w.resource::<Range>();
        assert!(r.setup.tanks.is_empty() && r.setup.dummies.is_empty());
        act(&mut w, Act::LoadSetup(0));
        assert_eq!(w.resource::<Range>().setup, saved);
    }

    /// A dummy can be turned to face the shot, and one that is put where a plate is moves over:
    /// then that is where it is put.
    #[test]
    fn dummies_turn_and_make_room() {
        let mut w = world(Act::DummyPart, 1);
        let run = |w: &mut World| {
            w.run_system_once(|mut p: ResMut<Player>, mut r: ResMut<Range>| {
                let tick = crate::player::Tick {
                    dt: 0.01,
                    speed: 1.0,
                    step: false,
                };
                while p.computing() {
                    p.advance(tick);
                    r.follow_crew(&mut p);
                }
                assert_eq!(r.setup.dummies[0], p.scene.crew[0].look.spec);
                r.setup.dummies[0].clone()
            })
            .unwrap()
        };
        w.run_system_once(|mut ctx: Ctx| ctx.place_dummy(Vec2::new(800.0, 600.0)))
            .unwrap();
        let put = w.resource::<Range>().setup.dummies[0].clone();
        let is = run(&mut w);
        assert!((is.at.x - put.at.x).abs() > 100.0, "{put:?}, {is:?}");
        assert_eq!(is.cut, overmatch_core::Cut::SideOn);
        for (on, cut) in [
            (true, overmatch_core::Cut::FrontOn),
            (false, overmatch_core::Cut::SideOn),
        ] {
            act(&mut w, Act::FrontOn(on));
            assert_eq!(run(&mut w).cut, cut);
        }
    }

    /// Role, pose and dragging leave a wounded dummy wounded; only a reset heals it.
    #[test]
    fn only_a_reset_heals() {
        let mut w = world(Act::DummyPart, 1);
        // Behind a plate that does not hold.
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        act(&mut w, Act::Change(Dim::Thickness, -200.0));
        w.run_system_once(|mut ctx: Ctx| ctx.place_dummy(Vec2::new(1300.0, 600.0)))
            .unwrap();
        // How much of each cell is gone.
        fn wear(look: &overmatch_core::dummy::Look) -> Vec<Option<Vec<u8>>> {
            let pieces = look.pieces.iter();
            pieces.map(|p| p.wear.as_ref().map(|w| w.gone())).collect()
        }
        let shown = |w: &mut World, acts: &[Act]| {
            for a in acts {
                act(w, a.clone());
            }
            w.run_system_once(|mut p: ResMut<Player>| {
                let tick = crate::player::Tick {
                    dt: 10.0,
                    speed: 1.0,
                    step: false,
                };
                while p.computing() {
                    p.advance(tick);
                }
                (0..20).for_each(|_| p.advance(tick));
                let look = &p.scene.crew[0].look;
                (wear(look), look.state, look.spec.clone())
            })
            .unwrap()
        };
        let (wounds, state, _) = shown(&mut w, &[Act::Fire]);
        assert_ne!(state, overmatch_core::CrewState::Fine, "the shot missed");
        let (same, _, spec) = shown(
            &mut w,
            &[Act::Role("commander".into()), Act::Pose("seated".into())],
        );
        assert_eq!((&*spec.role, &*spec.pose), ("commander", "seated"));
        assert_eq!(same, wounds);
        // Nor does dragging it.
        w.run_system_once(|mut ctx: Ctx| {
            let ctx = &mut ctx;
            ctx.range.setup.dummies[0].at.x += 300.0;
            let drawn = crate::dolls::figures(&ctx.range, &ctx.player);
            assert_eq!(wear(&drawn[0].look), wear(&ctx.player.scene.crew[0].look));
            ctx.range.move_dummy(0, &mut ctx.player);
        })
        .unwrap();
        let (same, _, moved) = shown(&mut w, &[]);
        assert_eq!((same, moved.at.x), (wounds, spec.at.x + 300.0));
        let (none, state, spec) = shown(&mut w, &[Act::Repair]);
        assert!(none.iter().all(|w| w.is_none()));
        assert_eq!(state, overmatch_core::CrewState::Fine);
        assert_eq!(&*spec.pose, "seated");
    }

    #[test]
    fn the_timeline_does_not_give_away_the_outcome() {
        let mut w = world(Act::Fire, 1);
        act(&mut w, Act::Fire);
        w.run_system_once(|mut p: ResMut<Player>| {
            let tick = |dt: f64| crate::player::Tick {
                dt,
                speed: 1.0,
                step: false,
            };
            // The sim is done long before the display.
            while p.computing() {
                p.advance(tick(0.0));
            }
            let decided = p.shown().unwrap().decided_s().unwrap();
            while p.live < decided {
                assert_eq!(seen_marks(&p), None);
                p.advance(tick(1.0 / 120.0));
            }
            let marks = seen_marks(&p).unwrap();
            assert_eq!(marks[0].1, "impact");
            assert!(marks.iter().all(|m| m.1 != "settled"));
            assert!(p.shown().unwrap().settled_s().is_some());
        })
        .unwrap();
    }

    #[test]
    fn every_root_has_its_own_slot() {
        for (i, r) in ROOTS.into_iter().enumerate() {
            assert_eq!(r as usize, i);
        }
    }
}
