//! Everything the player can do, as one list of actions. Buttons and keys both go through
//! `Ctx::run`, so they cannot drift apart.

use super::{Popup, Tab, UiState};
use crate::attacker::{Attacker, Play, Screen};
use crate::editor::{EditTab, Editor, Hold, Tool};
use crate::palette::Palettes;
use crate::player::Player;
use crate::render::CamState;
use crate::state::*;
use crate::stepping::start_replay;
use bevy::app::AppExit;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use overmatch_core::attack::Aimed;
use overmatch_core::setup::Fire;
use overmatch_core::tank::{Group, ModuleKind};
use overmatch_core::{Cut, Facing, Input, Resolution, SavedSetup, ShellDef, V2};

/// What a slider or a drag changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    Thickness,
    Angle,
    Length,
    /// Of an arc in the editor.
    Radius,
    Start,
    End,
    /// Of an array there.
    Count,
    Gap,
}

/// Something the keys can be typed into.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    Search,
    TankName,
}

/// The pages of the settings window.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Gameplay,
    Simulation,
    Display,
    Controls,
}

impl Page {
    pub const ALL: [Page; 4] = [
        Page::Gameplay,
        Page::Simulation,
        Page::Display,
        Page::Controls,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Gameplay => "Gameplay",
            Page::Simulation => "Simulation",
            Page::Display => "Display",
            Page::Controls => "Controls",
        }
    }
}

/// A setting given a value (from the settings window; keys flip them instead).
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    Cinematic(Cinematic),
    Dispersion(bool),
    DamageStays(bool),
    AfterShot(AfterShot),
    Pixels(PixelSize),
    Backdrop(Option<String>),
    /// By its place in the palettes file.
    Palette(usize),
    Flag(Flag, bool),
}

/// On/off settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flag {
    Snap,
    Labels,
    Hardcore,
    Debug,
    Perf,
    Shake,
    Follow,
    AutoReplay,
}

impl Flag {
    pub const ALL: [Flag; 8] = [
        Flag::Hardcore,
        Flag::AutoReplay,
        Flag::Shake,
        Flag::Follow,
        Flag::Labels,
        Flag::Snap,
        Flag::Perf,
        Flag::Debug,
    ];

    /// Name, key as written, and key.
    pub fn about(self) -> (&'static str, &'static str, KeyCode) {
        match self {
            Flag::Snap => ("Snap moving chunks to the grid", "K", KeyCode::KeyK),
            Flag::Labels => ("Label all plates (Armor view)", "L", KeyCode::KeyL),
            Flag::Hardcore => ("Hardcore: no prediction", "F9", KeyCode::F9),
            Flag::Debug => ("Debug overlay", "O", KeyCode::KeyO),
            Flag::Perf => ("Performance overlay", "F3", KeyCode::F3),
            Flag::Shake => ("Screen shake", "F6", KeyCode::F6),
            Flag::Follow => ("Follow the shell", "F7", KeyCode::F7),
            Flag::AutoReplay => ("Automatic replay", "F8", KeyCode::F8),
        }
    }

    pub fn of(self, s: &Settings) -> bool {
        match self {
            Flag::Snap => s.snap_chunks,
            Flag::Labels => s.label_all,
            Flag::Hardcore => s.hardcore,
            Flag::Debug => s.debug_overlay,
            Flag::Perf => s.perf_overlay,
            Flag::Shake => s.shake,
            Flag::Follow => s.follow,
            Flag::AutoReplay => s.auto_replay,
        }
    }

    fn of_mut(self, s: &mut Settings) -> &mut bool {
        match self {
            Flag::Snap => &mut s.snap_chunks,
            Flag::Labels => &mut s.label_all,
            Flag::Hardcore => &mut s.hardcore,
            Flag::Debug => &mut s.debug_overlay,
            Flag::Perf => &mut s.perf_overlay,
            Flag::Shake => &mut s.shake,
            Flag::Follow => &mut s.follow,
            Flag::AutoReplay => &mut s.auto_replay,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    HideUi,
    Open(Popup),
    Close,
    View(View),
    Tab(Tab),
    Type(Field),
    /// A material slot: click to look at it, drag it onto the range to place it.
    Part(String),
    /// The dummy's slot, likewise.
    DummyPart,
    /// A tank's slot, by its id, likewise.
    TankPart(String),
    /// A slot of the Terrain tab, likewise.
    GroundPart(Ground),
    /// Turn the selected tank.
    Face(Facing),
    Role(String),
    Pose(String),
    /// Show the selected dummy from the front, or from the side.
    FrontOn(bool),
    SaveSetup,
    LoadSetup(usize),
    Deselect,
    Material(String),
    NextMaterial(i32),
    /// The slider of the selected plate; the mouse says where to.
    Slider(Dim),
    /// The action bar's buttons: click for a step, drag for any amount.
    Nudge(Dim),
    Change(Dim, f64),
    Repair,
    Duplicate,
    Delete,
    RepairAll,
    NewPlate(Vec2),
    Persist,
    Pause,
    Step,
    Speed(Speed),
    Replay,
    /// The timeline; the mouse says where to.
    Timeline,
    Scrub(f64),
    StopReplay,
    Shell(usize),
    NextShell(i32),
    Range(f64),
    Aim(f64),
    /// Zoom in (or out) so many steps, about the middle of the picture.
    Zoom(i32),
    /// The pause menu asks this before doing it; none takes the question back.
    Ask(Option<super::Ask>),
    Fire,
    /// Turn the prediction on in a level after all, losing the no-prediction star.
    PredictionOn,
    Resolution(usize),
    Pixels,
    Palette(bool),
    Home,
    Flag(Flag),
    Gore(Gore),
    /// A page of the settings window.
    Page(Page),
    Set(Setting),
    /// Every setting on the page that is open back to how the game comes.
    ResetPage,
    Quit,
    /// Open or close the armor editor. What follows is done there.
    Editor(bool),
    EditTab(EditTab),
    Tool(Tool),
    Recipe(String),
    /// The cross-section to work on.
    Cut(Facing),
    SnapGrid,
    SnapAngle,
    Undo,
    Redo,
    Mirror,
    Array,
    /// One behind the other?
    ArrayWay(bool),
    MakeArray,
    Group(Group),
    ModuleKind(ModuleKind),
    SaveTank,
    NewTank,
    /// Turn the page of the list of tanks.
    MoreTanks,
    OpenTank(String),
    DeleteTank,
    /// Between the menus and the test range.
    Go(Screen),
    /// Look at a level in the list.
    PickLevel(usize),
    /// Scroll the campaign map left (-1) or right (1).
    Road(i8),
    /// The next clip of the reel behind the main menu.
    NextClip,
    /// Begin it.
    Play(usize),
    /// Begin the level that is being played again.
    Retry,
    /// One more round of a shell, by its id, or one less.
    Buy(String),
    Sell(String),
}

#[derive(SystemParam)]
pub struct Ctx<'w> {
    pub range: ResMut<'w, Range>,
    pub player: ResMut<'w, Player>,
    pub settings: ResMut<'w, Settings>,
    pub clock: ResMut<'w, Clock>,
    pub feel: ResMut<'w, Feel>,
    pub cam: ResMut<'w, CamState>,
    pub pal: ResMut<'w, Palettes>,
    pub frames: Res<'w, FrameTimes>,
    pub ui: ResMut<'w, UiState>,
    pub editor: ResMut<'w, Editor>,
    pub attacker: ResMut<'w, Attacker>,
    exit: MessageWriter<'w, AppExit>,
}

impl Ctx<'_> {
    fn set_setting(&mut self, s: Setting) {
        let set = &mut self.settings;
        match s {
            Setting::Cinematic(c) => set.cinematic = c,
            Setting::Dispersion(on) => set.dispersion = on,
            Setting::DamageStays(on) => {
                set.damage_stays = on;
                // (In a level it always stays.)
                if self.attacker.play.is_none() {
                    self.range.persist_damage = on;
                }
            }
            Setting::AfterShot(a) => set.after_shot = a,
            Setting::Pixels(p) => set.pixel_size = p,
            Setting::Backdrop(b) => set.backdrop = b,
            Setting::Palette(i) => {
                let all = &self.pal.file.palettes;
                if i < all.len() && i != self.pal.current {
                    set.palette = Some(all[i].name.clone());
                    self.pal.current = i;
                    self.pal.generation += 1;
                }
            }
            Setting::Flag(f, on) => {
                if f.of(set) != on {
                    self.run(Act::Flag(f));
                }
            }
        }
    }

    fn reset_page(&mut self) {
        let new = Settings::default();
        let flags: &[Flag] = match self.ui.page {
            Page::Gameplay => {
                self.set_setting(Setting::Cinematic(new.cinematic));
                self.set_setting(Setting::Dispersion(new.dispersion));
                self.set_setting(Setting::DamageStays(new.damage_stays));
                self.set_setting(Setting::AfterShot(new.after_shot));
                &[Flag::Hardcore, Flag::AutoReplay, Flag::Labels]
            }
            Page::Simulation => &[Flag::Perf, Flag::Debug, Flag::Snap],
            Page::Display => {
                let at = Resolution::PRESETS.iter().position(|p| p.1 == new.cell_mm);
                if self.range.setup.resolution.cell_mm != new.cell_mm {
                    self.run(Act::Resolution(at.unwrap_or(0)));
                }
                self.set_setting(Setting::Pixels(new.pixel_size));
                self.set_setting(Setting::Backdrop(new.backdrop.clone()));
                self.settings.gore = new.gore;
                self.set_setting(Setting::Palette(self.pal.first()));
                self.settings.palette = new.palette.clone();
                &[Flag::Shake, Flag::Follow]
            }
            Page::Controls => &[],
        };
        for &f in flags {
            self.set_setting(Setting::Flag(f, f.of(&new)));
        }
    }

    /// The selected plate, if any.
    pub fn plate(&self) -> Option<usize> {
        self.range.plate()
    }

    /// The place (as in its setup) by which dummy `k` is held when it is picked up: where it was
    /// put, or, if it has fallen since, the floor under it.
    pub fn grip(&self, k: usize) -> V2 {
        let spec = &self.range.setup.dummies[k];
        match self.player.scene.crew.get(k) {
            Some(f) if f.look.spec == *spec => f.look.foot(&f.places),
            _ => spec.at,
        }
    }

    /// Give the selected dummy another role or pose. It keeps its wounds.
    fn change_dummy(&mut self, f: impl FnOnce(&mut overmatch_core::DummySpec)) {
        let Some(k) = self.range.dummy() else { return };
        let mut new = self.range.setup.dummies[k].clone();
        f(&mut new);
        if new != self.range.setup.dummies[k] {
            self.player.input(Input::ChangeDummy {
                index: k,
                role: new.role.clone(),
                pose: new.pose.clone(),
            });
            self.range.setup.dummies[k] = new;
        }
    }

    /// Set a dimension of the selected plate.
    pub fn set(&mut self, dim: Dim, v: f64) {
        if self.editor.is_open() {
            return self.set_on_board(dim, v);
        }
        let Some(i) = self.plate() else { return };
        let aim = self.range.entry().map(|(p, v)| (p, v * (1.0 / v.len())));
        let before = self.range.setup.plates[i].clone();
        let p = &mut self.range.setup.plates[i];
        match dim {
            Dim::Thickness => p.set_thickness(v),
            Dim::Angle => p.set_angle(v, aim),
            Dim::Length => p.set_length(v),
            _ => {}
        }
        if *p != before {
            self.range.edit_plate(i, &mut self.player);
        }
    }

    /// As `set`, by a slider that is let go when it is `done`.
    pub fn slide(&mut self, dim: Dim, v: f64, done: bool) {
        if self.editor.is_open() {
            self.editor.hold = Some(Hold::Slider);
            self.set_on_board(dim, v);
            if done {
                self.editor.hold = None;
                self.editor.doc.settle();
            }
        } else {
            self.set(dim, v);
        }
    }

    pub fn value(&self, dim: Dim) -> Option<f64> {
        if self.editor.is_open() {
            return self.board_value(dim);
        }
        let p = &self.range.setup.plates[self.plate()?];
        Some(match dim {
            Dim::Thickness => p.thickness_mm,
            Dim::Angle => p.angle_deg,
            Dim::Length => p.height_mm,
            _ => return None,
        })
    }

    fn set_material(&mut self, id: String) {
        if let Some(i) = self.plate()
            && self.range.setup.plates[i].material != id
        {
            self.range.setup.plates[i].material = id;
            self.range.edit_plate(i, &mut self.player);
        }
    }

    /// A new plate of the given material, or of the selected plate's.
    pub fn place(&mut self, material: Option<String>, at: Vec2) {
        if self.on_range(at) {
            let range = &mut *self.range;
            range.add_plate(from_v2(at), material, &mut self.player);
        }
    }

    pub fn place_dummy(&mut self, at: Vec2) {
        if self.on_range(at) {
            self.range.add_dummy(from_v2(at), &mut self.player);
        }
    }

    pub fn place_tank(&mut self, id: &str, at: Vec2) {
        if self.on_range(at)
            && let Err(e) = self
                .range
                .add_tank(id, Facing::Front, from_v2(at), &mut self.player)
        {
            self.feel.say(e);
        }
    }

    pub fn place_terrain(&mut self, what: &Ground, at: Vec2) {
        if self.on_range(at)
            && let Err(e) = self.range.add_terrain(what, from_v2(at), &mut self.player)
        {
            self.feel.say(e);
        }
    }

    /// Another one behind tank `t`, if there is room.
    fn duplicate_tank(&mut self, t: usize) {
        let spec = self.range.setup.tanks[t].clone();
        let Some(section) = self.range.section(t) else {
            return;
        };
        let (lo, hi) = section.bounds().unwrap_or_default();
        let long = hi.x - lo.x + 200.0;
        let middle = self.range.middle(t) + V2::new(long, 0.0);
        if middle.x + 0.5 * long > self.range.params.window_w_mm as f64 {
            self.feel.say("there is no room for another one behind it");
            return;
        }
        let (range, player) = (&mut *self.range, &mut self.player);
        if let Err(e) = range.add_tank(&spec.tank, spec.facing, middle, player) {
            self.feel.say(e);
        }
    }

    fn on_range(&mut self, at: Vec2) -> bool {
        let (w, h) = (self.range.params.window_w_mm, self.range.params.window_h_mm);
        let on = at.x >= 0.0 && at.y >= 0.0 && at.x <= w && at.y <= h;
        if !on {
            self.feel
                .say("that goes on the range, right of where the shells come in");
        }
        on
    }

    /// Between the test range and the editor.
    fn switch(&mut self, editor: bool) {
        if editor == self.editor.is_open() {
            return;
        }
        self.ui.popup = None;
        if editor {
            self.editor.open(&mut self.range, &mut self.player);
        } else {
            self.editor.close(&mut self.range, &mut self.player);
        }
        *self.feel = Feel::default();
        self.cam.automatic();
    }

    /// Another screen, with everything as it is at first.
    fn turn_to(&mut self, f: impl FnOnce(&mut Attacker, &mut Range, &mut Player)) {
        self.switch(false);
        f(&mut self.attacker, &mut self.range, &mut self.player);
        if self.attacker.screen == Screen::Range {
            self.range.persist_damage = self.settings.damage_stays;
        }
        (self.ui.popup, self.ui.typing, self.ui.hidden) = (None, None, false);
        (self.ui.asking, self.ui.held_pause, self.ui.restart_ask) = (None, None, 0.0);
        *self.feel = Feel::default();
        self.clock.paused = false;
        self.cam.automatic();
    }

    /// Fire a round in a level, if there is one.
    /// Fire a round of those bought, `aside` mm across the path from the aim.
    fn fire_round(&mut self, aside: f64) {
        // (Where it is aimed in the tank's own drawing, kept for the reel.)
        let aimed = self.attacker.play.as_ref().and_then(|p| {
            let level = self.attacker.levels.levels.get(p.level)?;
            let place = level.place(&self.range.data)?;
            let g = &self.range.gun;
            Some(Aimed {
                shell: self.range.shell().id.clone(),
                at: V2::new(g.aim_x_mm, g.aim_mm) - place,
                gun_height_m: g.height_m,
            })
        });
        let (range, player) = (&mut *self.range, &mut *self.player);
        let Some(play) = &mut self.attacker.play else {
            return;
        };
        let hardcore = self.settings.hardcore;
        let (id, short) = (range.shell().id.clone(), range.shell().short.clone());
        if play.attempt.rounds(&id) == 0 {
            (self.ui.popup, self.ui.hidden) = (Some(Popup::Shells), false);
            self.feel.say(format!("no {short} rounds: buy some first"));
        } else if !player.ready() {
            self.feel.say("the range is not ready yet");
        } else if let Err(e) = range.fire(player, aside) {
            self.feel.say(e);
        } else {
            play.fire(&id, hardcore);
            play.aims.extend(aimed);
            self.load_what_there_is();
        }
    }

    /// None of the loaded shell left: load another there are still rounds of.
    fn load_what_there_is(&mut self) {
        let (range, Some(play)) = (&mut *self.range, &self.attacker.play) else {
            return;
        };
        let left = |s: &ShellDef| play.attempt.rounds(&s.id) > 0;
        if !left(range.shell())
            && let Some(n) = range.data.shells.iter().position(left)
        {
            range.shell_idx = n;
            range.solve_aim();
        }
    }

    /// Buy a round (or give one back), and load a shell there are rounds of.
    fn trade(&mut self, id: &str, buy: bool) {
        let (range, Some(play)) = (&mut *self.range, &mut self.attacker.play) else {
            return;
        };
        let Some(n) = range.data.shells.iter().position(|s| s.id == id) else {
            return;
        };
        let shell = &range.data.shells[n];
        if buy {
            play.attempt.buy(&range.data, shell);
        } else {
            play.attempt.give_back(&range.data, shell);
        }
        self.load_what_there_is();
    }

    /// The shells to choose from, by their numbers: those in the level's gun, or all of them.
    pub fn shells(&self) -> Vec<usize> {
        let all = self.range.data.shells.iter();
        match self.attacker.level() {
            Some((_, level)) => {
                let fit = level.shells(&self.range.data);
                let number = |s: &&overmatch_core::ShellDef| all.clone().position(|o| o.id == s.id);
                fit.iter().filter_map(number).collect()
            }
            None => (0..all.len()).collect(),
        }
    }

    pub fn run(&mut self, act: Act) {
        self.run_one(act);
        self.hold_pause();
    }

    /// While the pause menu is open playback is paused; once it closes, as it was before. (Its
    /// question goes with it.)
    pub fn hold_pause(&mut self) {
        let open = self.ui.popup == Some(Popup::Menu);
        match (open, self.ui.held_pause) {
            (true, None) => {
                self.ui.held_pause = Some(self.clock.paused);
                self.clock.paused = true;
            }
            (false, Some(was)) => {
                self.clock.paused = was;
                (self.ui.held_pause, self.ui.asking) = (None, None);
            }
            _ => {}
        }
    }

    fn run_one(&mut self, act: Act) {
        if !self.attacker.allows(&act) {
            return;
        }
        if self.editor.is_open() && self.run_in_editor(&act) {
            return;
        }
        match act {
            Act::HideUi => {
                self.ui.hidden = !self.ui.hidden;
                self.ui.popup = None;
            }
            Act::Open(p) => {
                self.ui.popup = (self.ui.popup != Some(p)).then_some(p);
            }
            // (The prediction question goes back to where it was asked from.)
            Act::Close if self.ui.popup == Some(Popup::Prediction) => {
                self.ui.popup = self.ui.asked_from.take();
            }
            Act::Close => self.ui.popup = None,
            Act::Ask(a) => self.ui.asking = a,
            Act::Zoom(steps) => {
                let (cell, at) = (self.range.cell_mm() as f32, self.cam.at);
                let ppc = crate::render::zoomed(self.cam.ppc, steps);
                self.cam.zoom_to(ppc, at, cell);
            }
            Act::View(v) => self.settings.view = v,
            Act::Tab(t) => self.ui.tab = t,
            Act::Type(f) => self.ui.typing = Some(f),
            Act::Editor(on) => self.switch(on),
            Act::Part(id) => self.ui.part = Some(id),
            Act::DummyPart => {}
            Act::GroundPart(g) => self.ui.ground = Some(g),
            Act::TankPart(id) => self.ui.tank = Some(id),
            Act::Face(f) => {
                if let Some(t) = self.range.tank()
                    && self.range.setup.tanks[t].facing != f
                {
                    self.range.face_tank(t, f, &mut self.player);
                }
            }
            Act::Role(id) => {
                self.ui.popup = None;
                self.change_dummy(|d| d.role = id);
            }
            Act::Pose(id) => self.change_dummy(|d| d.pose = id),
            Act::FrontOn(on) => {
                let Some(k) = self.range.dummy() else { return };
                let cut = if on { Cut::FrontOn } else { Cut::SideOn };
                let d = &mut self.range.setup.dummies[k];
                if d.cut != cut {
                    // (Another cut is another body: it starts out whole.)
                    d.cut = cut;
                    self.range.edit_dummy(k, &mut self.player);
                }
            }
            Act::Gore(g) => self.settings.gore = g,
            Act::Page(page) => self.ui.page = page,
            Act::Set(s) => self.set_setting(s),
            Act::ResetPage => self.reset_page(),
            Act::SaveSetup => {
                let setup = SavedSetup {
                    name: self.ui.next_setup_name(),
                    range: self.range.setup.clone(),
                    shell: self.range.shell().id.clone(),
                    fire: Fire::Gun(self.range.gun.clone()),
                    seed: self.range.seed.wrapping_add(self.range.shots),
                };
                let name = setup.name.clone();
                self.feel.say(match self.ui.save_setup(setup) {
                    Ok(()) => format!("saved as \"{name}\""),
                    Err(e) => format!("\"{name}\" is only saved until you quit: {e}"),
                });
            }
            Act::LoadSetup(i) => {
                if let Some(s) = self.ui.setups.get(i).cloned() {
                    self.feel.say(match self.range.load(&s, &mut self.player) {
                        Ok(None) => format!("loaded \"{}\"", s.name),
                        Ok(Some(note)) => format!("loaded \"{}\": {note}", s.name),
                        Err(e) => format!("cannot load this setup: {e}"),
                    });
                }
            }
            Act::Deselect => self.range.selected = None,
            Act::Material(id) => {
                self.ui.popup = None;
                self.set_material(id);
            }
            Act::NextMaterial(by) => {
                if let Some(i) = self.plate() {
                    let all: Vec<String> = self
                        .range
                        .data
                        .armor_materials()
                        .map(|(_, m)| m.id.clone())
                        .collect();
                    let now = &self.range.setup.plates[i].material;
                    let now = all.iter().position(|m| m == now).unwrap_or(0) as i32;
                    let next = (now + by).rem_euclid(all.len() as i32);
                    self.set_material(all[next as usize].clone());
                }
            }
            // (These follow the mouse; see `mouse` in this module's parent.)
            Act::Slider(_) | Act::Nudge(_) | Act::Timeline => {}
            // (These are the editor's.)
            Act::EditTab(_)
            | Act::Tool(_)
            | Act::Recipe(_)
            | Act::Cut(_)
            | Act::SnapGrid
            | Act::SnapAngle
            | Act::Undo
            | Act::Redo
            | Act::Mirror
            | Act::Array
            | Act::ArrayWay(_)
            | Act::MakeArray
            | Act::Group(_)
            | Act::ModuleKind(_)
            | Act::SaveTank
            | Act::NewTank
            | Act::MoreTanks
            | Act::OpenTank(_)
            | Act::DeleteTank => {}
            Act::Change(dim, by) => {
                if let Some(v) = self.value(dim) {
                    self.set(dim, v + by);
                }
            }
            Act::Repair => {
                if let Some(i) = self.plate() {
                    self.range.edit_plate(i, &mut self.player);
                    self.feel.say("plate repaired");
                } else if let Some(k) = self.range.dummy() {
                    self.range.edit_dummy(k, &mut self.player);
                    self.feel.say("dummy reset");
                } else if let Some(t) = self.range.tank() {
                    self.range.edit_tank(t, &mut self.player);
                    self.feel.say("tank repaired, its crew reset");
                } else if let Some(t) = self.range.terrain() {
                    self.range.edit_terrain(t, &mut self.player);
                    self.feel.say("terrain put back as it was");
                }
            }
            Act::Duplicate => {
                if let Some(i) = self.plate() {
                    let mut p = self.range.setup.plates[i].clone();
                    // Behind the original, with a gap.
                    let w = self.range.params.window_w_mm as f64;
                    let behind = p.front_normal() * -(p.thickness_mm + 60.0);
                    p.center = p.center + behind;
                    p.center.x = p.center.x.clamp(20.0, w - 20.0);
                    self.range.setup.plates.push(p);
                    let new = self.range.setup.plates.len() - 1;
                    self.range.selected = Some(Pick::Plate(new));
                    self.range.edit_plate(new, &mut self.player);
                } else if let Some(k) = self.range.dummy() {
                    let mut d = self.range.setup.dummies[k].clone();
                    d.at = self.range.footing(d.at + V2::new(450.0, 0.0), 0.0);
                    self.range.setup.dummies.push(d);
                    let new = self.range.setup.dummies.len() - 1;
                    self.range.selected = Some(Pick::Dummy(new));
                    self.range.edit_dummy(new, &mut self.player);
                } else if let Some(t) = self.range.tank() {
                    self.duplicate_tank(t);
                } else if let Some(t) = self.range.terrain()
                    && self.range.setup.terrain.len() < overmatch_core::tank::owner::MAX_TERRAIN
                {
                    let piece = &self.range.setup.terrain[t];
                    let (lo, hi) = piece.bounds().unwrap_or_default();
                    let copy = piece.shifted(V2::new(hi.x - lo.x + 100.0, 0.0));
                    self.range.setup.terrain.push(copy);
                    let new = self.range.setup.terrain.len() - 1;
                    self.range.selected = Some(Pick::Terrain(new));
                    self.range.edit_terrain(new, &mut self.player);
                }
            }
            Act::Delete => {
                if let Some(i) = self.plate() {
                    self.range.remove_plate(i, &mut self.player);
                    self.range.selected = None;
                } else if let Some(k) = self.range.dummy() {
                    self.range.remove_dummy(k, &mut self.player);
                    self.range.selected = None;
                } else if let Some(t) = self.range.tank() {
                    self.range.remove_tank(t, &mut self.player);
                    self.range.selected = None;
                } else if let Some(t) = self.range.terrain() {
                    self.range.remove_terrain(t, &mut self.player);
                    self.range.selected = None;
                }
            }
            Act::RepairAll => {
                self.range.rebuild(&mut self.player);
                self.feel.say(if self.range.setup.dummies.is_empty() {
                    "everything repaired"
                } else {
                    "everything repaired, dummies reset"
                });
            }
            Act::NewPlate(at) => self.place(None, at),
            Act::Persist if self.attacker.play.is_some() => {
                self.feel.say("damage always stays in a level");
            }
            Act::Persist => {
                let on = !self.settings.damage_stays;
                self.set_setting(Setting::DamageStays(on));
                self.feel.say(match on {
                    true => "damage stays between shots",
                    false => "plates reset before each shot",
                });
            }
            Act::Pause => self.clock.paused = !self.clock.paused,
            Act::Step => {
                self.clock.paused = true;
                self.clock.step_once = true;
            }
            Act::Speed(s) => {
                (self.clock.speed, self.clock.by_hand) = (s, true);
                // (After the hit, 1x is normal speed: real time at once, until the shot ends.)
                self.clock.normal = s == Speed::X1 && self.player.past_hit();
                self.clock.normal_seen = (self.player.replay.is_some(), self.player.at());
            }
            Act::Replay => {
                self.feel.replay_in = None;
                start_replay(&mut self.player, &mut self.feel);
            }
            Act::Scrub(share) => {
                if let Some((from, to)) = self.player.shown().map(|t| t.span()) {
                    let to = self.player.at() + share * (to - from);
                    self.player.scrub(to, false);
                }
            }
            Act::StopReplay => self.player.stop_replay(),
            Act::Go(to) => self.turn_to(|a, range, player| a.go(to, range, player)),
            Act::PickLevel(n) => self.attacker.chosen = n,
            Act::Road(dir) => self.ui.road.nudge(dir),
            Act::NextClip => {
                let ctx = &mut *self;
                ctx.attacker.next_clip(&mut ctx.range, &mut ctx.player);
            }
            Act::Play(n) => self.turn_to(|a, range, player| a.begin(n, range, player)),
            Act::Retry => self.turn_to(|a, range, player| a.retry(range, player)),
            Act::Buy(id) => self.trade(&id, true),
            Act::Sell(id) => self.trade(&id, false),
            Act::Shell(i) => {
                // (The shop stays open: there is more to do in it.)
                if self.attacker.play.is_none() {
                    self.ui.popup = None;
                }
                self.range.shell_idx = i.min(self.range.data.shells.len() - 1);
                self.range.solve_aim();
            }
            Act::NextShell(by) => {
                let all = self.shells();
                let now = all.iter().position(|&i| i == self.range.shell_idx);
                let next = now.map_or(0, |n| (n as i32 + by).rem_euclid(all.len() as i32));
                if let Some(&i) = all.get(next as usize) {
                    self.range.shell_idx = i;
                    self.range.solve_aim();
                }
            }
            Act::Range(by) => {
                self.range.gun.range_m = (self.range.gun.range_m + by).clamp(10.0, 4000.0);
                self.range.solve_aim();
            }
            Act::Aim(by) => {
                self.range.gun.aim_mm += by;
                self.range.solve_aim();
            }
            Act::Fire => {
                self.feel.replay_in = None;
                self.ui.popup = None;
                self.clock.by_hand = false;
                self.clock.normal = false;
                let aside = self
                    .attacker
                    .next_aside(&self.range, self.settings.dispersion);
                if self.attacker.play.is_some() {
                    self.fire_round(aside);
                } else if let Err(e) = self.range.fire(&mut self.player, aside) {
                    self.feel.say(e);
                }
            }
            Act::Resolution(i) => {
                let res = Resolution::preset(i);
                self.settings.cell_mm = res.cell_mm;
                // (In the menus the reel plays at Standard: the player's size waits for them.)
                if self.attacker.in_menus() {
                    self.attacker.cells = res;
                } else if res != self.range.setup.resolution {
                    self.range.setup.resolution = res;
                    self.range.rebuild(&mut self.player);
                    self.range.solve_aim();
                    // (Other cells, other physics: a level starts again.)
                    let ctx = &mut *self;
                    ctx.attacker.again(&mut ctx.range, &mut ctx.player);
                }
                let note = self.frames.note(res);
                self.feel.say(format!("sim resolution: {note}"));
            }
            Act::Pixels => {
                self.settings.pixel_size = match self.settings.pixel_size {
                    PixelSize::Auto => PixelSize::Fixed(1),
                    PixelSize::Fixed(4) => PixelSize::Auto,
                    PixelSize::Fixed(n) => PixelSize::Fixed(n + 1),
                };
            }
            Act::Palette(back) => {
                self.pal.cycle(back);
                let name = self.pal.cur().name.clone();
                self.settings.palette = Some(name.clone());
                self.feel.say(format!("palette: {name}"));
            }
            Act::Home => self.cam.automatic(),
            // (Turning the prediction on mid-level asks first, while the star is in play.)
            Act::Flag(Flag::Hardcore)
                if self.settings.hardcore
                    && self.attacker.play.as_ref().is_some_and(Play::asks_first) =>
            {
                self.ui.asked_from = self.ui.popup.filter(|p| *p != Popup::Prediction);
                (self.ui.popup, self.ui.hidden) = (Some(Popup::Prediction), false);
            }
            Act::PredictionOn => {
                self.ui.popup = self.ui.asked_from.take();
                if self.settings.hardcore {
                    self.settings.hardcore = false;
                    self.attacker.saw_the_prediction();
                    self.feel
                        .say("prediction on: the no-prediction star is gone for this attempt");
                }
            }
            Act::Flag(f) => {
                let v = f.of_mut(&mut self.settings);
                *v = !*v;
                if f == Flag::Hardcore && !*v {
                    self.attacker.saw_the_prediction();
                }
                let on = if *v { "on" } else { "off" };
                if f == Flag::Follow {
                    self.cam.panned = false;
                }
                self.feel
                    .say(format!("{}: {on}", f.about().0.to_lowercase()));
            }
            Act::Quit => {
                self.exit.write(AppExit::Success);
            }
        }
    }

    /// Aim through a point of the range.
    pub fn aim_at(&mut self, world: Vec2) {
        self.range.gun.aim_x_mm = world.x.max(0.0) as f64;
        self.range.gun.aim_mm = world.y as f64;
        self.range.solve_aim();
        if self.range.entry().is_none() {
            self.feel
                .say("cannot reach that point from this gun position");
        }
    }
}
