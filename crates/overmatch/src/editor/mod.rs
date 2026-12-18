//! The armor editor: a tank on the drawing board. It is shown as a range of its own with
//! nothing but that tank on it, so what is drawn is made of the same cells as on the test range.
//! That range waits, as it was, until the editor is closed.

mod act;
pub use act::outline_value;
pub mod doc;
pub mod draw;
mod mouse;
pub mod snap;

pub use mouse::{Press, close_polygon, mouse};

use crate::player::Player;
use crate::state::*;
use crate::storage::Store;
use bevy::prelude::*;
use doc::{Array, Doc, Handle, Part};
use overmatch_core::tank::{Fill, ModuleKind};
use overmatch_core::{RangeSetup, Section, TankDef, TankSpec, V2};
use snap::Snap;

/// The id under which the range has the tank on the board.
pub const ON_BOARD: &str = "on the board";

/// Where the board has the origin of the cross-section, mm.
pub const ORIGIN: V2 = V2::new(2000.0, 0.0);

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Tool {
    #[default]
    Select,
    /// Click on parts to make them of what is picked in the parts panel.
    Brush,
    Plate,
    Polygon,
    Arc,
    Module(ModuleKind),
    /// A seat for this role.
    Seat(String),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EditTab {
    #[default]
    Materials,
    Layers,
    Modules,
    Crew,
    Tanks,
}

/// What the mouse is doing on the board.
#[derive(Clone, Debug)]
pub enum Hold {
    /// Pulling a handle of the picked part.
    Pull(Handle),
    /// Moving what is picked: where the mouse took it, and how it was then.
    Move {
        from: V2,
        was: Box<Section>,
        moved: bool,
    },
    /// Drawing something new from here.
    New(V2),
    /// A slider in the inspector.
    Slider,
    Axis,
}

#[derive(Resource)]
pub struct Editor {
    /// The test range, while the editor is open.
    away: Option<Box<(Range, Player)>>,
    pub doc: Doc,
    pub tool: Tool,
    pub tab: EditTab,
    /// What the brush paints and new pieces are made of.
    pub fill: Fill,
    pub snap: Snap,
    /// The array being set up.
    pub array: Option<Array>,
    /// Corners of the polygon being drawn.
    pub points: Vec<V2>,
    pub hold: Option<Hold>,
    /// The version of the document on screen.
    shown: Option<u64>,
    /// Mass of the cross-section for every metre across, kg.
    pub mass_kg: f64,
    /// Asked to leave unsaved changes behind: what was asked for.
    warned: Option<Leaving>,
    /// Where the player's own tanks are kept, and those in there that do not fit the data.
    store: Store,
    unfit: Vec<TankDef>,
    /// Tanks of the player's that have changed since the editor was opened.
    changed: Vec<String>,
    /// The highest number a tank of the player's has ever had.
    last_number: u32,
    /// The page of the list of tanks: the newest are on the first.
    pub page: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Leaving {
    New,
    Open(String),
    Delete(String),
}

/// Names the player's own tanks and the last number given to one are kept under.
const SAVED: &str = "tanks";
const LAST_NUMBER: &str = "last-tank";

impl Default for Editor {
    fn default() -> Self {
        Editor {
            away: None,
            doc: Doc::new(doc::blank(String::new(), "Tank 1".into())),
            tool: Tool::Select,
            tab: EditTab::Materials,
            fill: Fill::Solid("rha".into()),
            snap: Snap::default(),
            array: None,
            points: Vec::new(),
            hold: None,
            shown: None,
            mass_kg: 0.0,
            warned: None,
            store: Store::default(),
            unfit: Vec::new(),
            changed: Vec::new(),
            last_number: 0,
            page: 0,
        }
    }
}

impl Editor {
    pub fn is_open(&self) -> bool {
        self.away.is_some()
    }

    /// Put the test range aside and the board in its place.
    pub fn open(&mut self, range: &mut Range, player: &mut Player) {
        if self.is_open() {
            return;
        }
        let mut board = Range::new(range.data.clone());
        board.stock_tanks = range.stock_tanks;
        board.setup = RangeSetup {
            terrain: Vec::new(),
            resolution: range.setup.resolution,
            plates: Vec::new(),
            dummies: Vec::new(),
            tanks: Vec::new(),
        };
        board.selected = None;
        let screen = Player::new(&board.data);
        let range = std::mem::replace(range, board);
        let player = std::mem::replace(player, screen);
        self.away = Some(Box::new((range, player)));
        self.shown = None;
    }

    /// Put the test range back as it was. (Only if tanks of the player's have changed is it set
    /// up anew.)
    pub fn close(&mut self, range: &mut Range, player: &mut Player) {
        let Some(away) = self.away.take() else {
            return;
        };
        self.drop_tool();
        self.doc.settle();
        let resolution = range.setup.resolution;
        let data = without_board(range.data.clone());
        (*range, *player) = *away;
        let same = range.setup.resolution == resolution;
        range.setup.resolution = resolution;
        let changed = std::mem::take(&mut self.changed);
        let renewed = !changed.is_empty() && range.renew_tanks(data, &changed, player);
        if !same && !renewed {
            range.rebuild(player);
            range.solve_aim();
        }
    }

    /// The mouse lets go of what it holds, where that is now. (Sliders end with the mouse button
    /// in `ui`.) A name that was being typed is done too.
    pub fn let_go(&mut self) {
        if !matches!(self.hold, Some(Hold::Slider)) {
            self.hold = None;
            self.doc.settle();
        }
    }

    /// Is this data from the files another than what is in use?
    pub fn is_new(&self, data: &overmatch_core::GameData, range: &Range) -> bool {
        let mut now = range.data.clone();
        now.tanks.truncate(range.stock_tanks);
        now != *data
    }

    /// New data from the files, for the range as well as for the board. The player's own tanks
    /// are added again; those that do not fit it are kept aside. False if it is all the same.
    pub fn new_data(
        &mut self,
        mut data: overmatch_core::GameData,
        range: &mut Range,
        player: &mut Player,
    ) -> bool {
        let own = range.data.tanks[range.stock_tanks..].iter();
        let own = own.filter(|t| t.id != ON_BOARD).cloned();
        let own: Vec<TankDef> = own.chain(std::mem::take(&mut self.unfit)).collect();
        for t in own {
            if data.tank(&t.id).is_none() && t.validate(&data).is_ok() {
                data.tanks.push(t);
            } else {
                self.unfit.push(t);
            }
        }
        if data == without_board(range.data.clone()) {
            return false;
        }
        if let Some(away) = &mut self.away {
            away.0.set_data(data.clone(), &mut away.1);
            // (The board is gone from this range until it is shown again.)
            self.shown = None;
        }
        range.set_data(data, player);
        true
    }

    /// Put down whatever is half done.
    pub fn drop_tool(&mut self) {
        self.tool = Tool::Select;
        self.points.clear();
        self.array = None;
        if self.hold.take().is_some() {
            self.doc.give_up();
        }
    }

    /// The number of the board's tank for a part of it.
    pub fn part(origin: overmatch_core::tank::Origin) -> Part {
        use overmatch_core::tank::Origin;
        match origin {
            Origin::Armor(i) => Part::Armor(i),
            Origin::Module(i) => Part::Module(i),
        }
    }

    /// Read the player's own tanks and add them to `range`. Err says what is wrong, if
    /// anything; the game goes on without them.
    pub fn keep_tanks_in(
        &mut self,
        store: Store,
        range: &mut Range,
        player: &mut Player,
    ) -> Result<(), String> {
        let read = store.load_list::<TankDef>(SAVED);
        let last = store.load(LAST_NUMBER).and_then(|t| match t {
            Some(t) => t.trim().parse().map_err(|_| format!("it says {t:?}")),
            None => Ok(0),
        });
        self.last_number = *last.as_ref().unwrap_or(&0);
        self.store = store;
        let mut data = range.data.clone();
        let mut read_all = Ok(());
        let last = last.map_err(|e| format!("the number of the last tank cannot be read: {e}"));
        let read = match (read, &last) {
            (Err(e), Err(l)) => return Err(format!("{e}; {l}")),
            (read, _) => read?,
        };
        for mut t in read {
            // (Stored without the cells of its running gear: they are made from it.)
            t.fit_running_gear();
            match t.validate(&data) {
                Ok(()) if data.tank(&t.id).is_none() => data.tanks.push(t),
                other => {
                    read_all = other.and(Err(format!("there are two tanks \"{}\"", t.id)));
                    self.unfit.push(t);
                }
            }
        }
        if data.tanks.len() > range.data.tanks.len() {
            range.set_data(data, player);
        }
        last?;
        read_all
    }

    /// Keep the tank on the board as one of the player's own.
    fn save(&mut self, range: &mut Range) -> Result<(), String> {
        self.doc.settle();
        self.doc.tank.validate(&range.data)?;
        let own = |t: &TankDef| {
            range.data.tanks[range.stock_tanks..]
                .iter()
                .any(|o| o.id == t.id)
        };
        if !own(&self.doc.tank) || self.doc.tank.id == ON_BOARD {
            self.doc.tank.id = self.free_id(range);
        }
        let tank = self.doc.tank.clone();
        match range.data.tanks.iter_mut().find(|t| t.id == tank.id) {
            Some(t) => *t = tank.clone(),
            None => {
                // (The one on the board stays the last.)
                let at = range.data.tanks.len() - range.data.tank(ON_BOARD).is_some() as usize;
                range.data.tanks.insert(at, tank.clone());
            }
        }
        self.doc.saved();
        self.note(tank.id);
        self.write(range)
    }

    fn delete(&mut self, id: &str, range: &mut Range) -> Result<(), String> {
        range.data.tanks.retain(|t| t.id != id);
        self.note(id.into());
        self.write(range)
    }

    fn note(&mut self, id: String) {
        if !self.changed.contains(&id) {
            self.changed.push(id);
        }
    }

    fn write(&self, range: &Range) -> Result<(), String> {
        self.store
            .save(LAST_NUMBER, &self.last_number.to_string())?;
        let own = range.data.tanks[range.stock_tanks..].iter();
        let own = own.filter(|t| t.id != ON_BOARD).chain(&self.unfit);
        self.store.save_list(SAVED, &own.collect::<Vec<_>>())
    }

    /// An id no tank has or ever had: saved setups may still ask for one that was deleted.
    fn free_id(&mut self, range: &Range) -> String {
        let all = range.data.tanks.iter().chain(&self.unfit);
        let number = |t: &TankDef| t.id.strip_prefix("own-")?.parse::<u32>().ok();
        let last = all.filter_map(number).max().unwrap_or(0);
        self.last_number = self.last_number.max(last) + 1;
        format!("own-{}", self.last_number)
    }

    /// A name for a new tank: the number after the highest one in use.
    fn free_name(range: &Range) -> String {
        let number = |t: &TankDef| t.name.strip_prefix("Tank ")?.parse::<u32>().ok();
        let last = range.data.tanks.iter().filter_map(number).max();
        format!("Tank {}", last.unwrap_or(0) + 1)
    }

    /// Show the board as it is now.
    fn show(&mut self, range: &mut Range, player: &mut Player) {
        let mut tank = self.doc.tank.clone();
        tank.id = ON_BOARD.into();
        let facing = self.doc.facing;
        let section = tank.section(facing);
        self.mass_kg = section.mass_kg(&range.data, MASS_CELL, tank.calibre());
        range.setup.dummies = section.dummies(facing, ORIGIN);
        range.setup.tanks = vec![TankSpec {
            tank: ON_BOARD.into(),
            facing,
            at: ORIGIN,
            crew: (0..section.crew.len()).collect(),
        }];
        range.data.tanks.retain(|t| t.id != ON_BOARD);
        range.data.tanks.push(tank);
        player.set_data(&range.data);
        range.rebuild(player);
        self.shown = Some(self.doc.version);
    }

    /// Edges and the like for a horizontal shot at this height, in the section's own
    /// coordinates: from the gun's side.
    pub fn level_shot(&self, y: f64) -> (V2, V2) {
        (V2::new(-1e5, y), V2::new(1.0, 0.0))
    }

    /// What a level shot at height `y` meets: the number of each piece and its way through it,
    /// in order, mm.
    pub fn line_of_sight(&self, range: &Range, y: f64) -> Vec<(usize, f64)> {
        let (from, dir) = self.level_shot(y);
        self.doc.section().armor_met(&range.data, from, dir)
    }
}

/// Cells the weight is measured with, mm: fine enough for 1 %.
const MASS_CELL: f32 = 10.0;

fn without_board(mut data: overmatch_core::GameData) -> overmatch_core::GameData {
    data.tanks.retain(|t| t.id != ON_BOARD);
    data
}

/// Bring the picture up to date with the document, also while something is being pulled: the
/// next picture starts when the last one is there.
pub fn sync(mut editor: ResMut<Editor>, mut range: ResMut<Range>, mut player: ResMut<Player>) {
    // (A player that has not been given anything yet waits for it.)
    let ready = editor.shown.is_none() || !player.computing();
    if editor.is_open() && editor.shown != Some(editor.doc.version) && ready {
        editor.show(&mut range, &mut player);
    }
}

pub fn load_tanks(
    mut editor: ResMut<Editor>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut feel: ResMut<Feel>,
) {
    if let Err(e) = editor.keep_tanks_in(Store::of_player(), &mut range, &mut player) {
        warn!("saved tanks: {e}");
        feel.say(format!("cannot read all of your own tanks: {e}"));
    }
}

#[cfg(test)]
mod tests;
