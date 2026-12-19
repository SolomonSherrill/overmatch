//! Material, shell, crew, recipe, module and tank data as Bevy assets. On native builds the files are watched and a
//! change resets the range and re-rasterizes it with the new data. The game starts from
//! the embedded copy, so it runs even before (or without) the files loading.

use crate::attacker::{Attacker, Screen};
use crate::editor::Editor;
use crate::player::Player;
use crate::state::{Feel, Range};
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use overmatch_core::GameData;
use overmatch_core::attack::Levels;
use overmatch_core::data::{EMBEDDED_TANKS, Texts};

#[derive(Asset, TypePath, Debug)]
pub struct RonText(pub String);

#[derive(Default, TypePath)]
pub struct RonTextLoader;

impl AssetLoader for RonTextLoader {
    type Asset = RonText;
    type Settings = ();
    type Error = std::io::Error;
    async fn load(
        &self,
        reader: &mut dyn Reader,
        _settings: &(),
        _cx: &mut LoadContext<'_>,
    ) -> Result<RonText, std::io::Error> {
        let mut bytes = Vec::new();
        reader.read_to_end(&mut bytes).await?;
        Ok(RonText(String::from_utf8_lossy(&bytes).into_owned()))
    }
    fn extensions(&self) -> &[&str] {
        &["ron"]
    }
}

#[derive(Resource)]
pub struct DataHandles {
    materials: Handle<RonText>,
    shells: Handle<RonText>,
    crew: Handle<RonText>,
    bodies: Handle<RonText>,
    recipes: Handle<RonText>,
    modules: Handle<RonText>,
    levels: Handle<RonText>,
    prediction: Handle<RonText>,
    guns: Handle<RonText>,
    tanks: Vec<Handle<RonText>>,
    palettes: Handle<RonText>,
}

pub struct DataPlugin;

impl Plugin for DataPlugin {
    fn build(&self, app: &mut App) {
        app.init_asset::<RonText>()
            .init_asset_loader::<RonTextLoader>()
            .add_systems(Startup, load)
            .add_systems(Update, (reload, reload_palettes));
    }
}

fn load(mut commands: Commands, server: Res<AssetServer>) {
    commands.insert_resource(DataHandles {
        materials: server.load("data/materials.ron"),
        shells: server.load("data/shells.ron"),
        crew: server.load("data/crew.ron"),
        bodies: server.load("data/bodies.ron"),
        recipes: server.load("data/recipes.ron"),
        modules: server.load("data/modules.ron"),
        levels: server.load("data/levels.ron"),
        prediction: server.load("data/prediction.ron"),
        guns: server.load("data/guns.ron"),
        tanks: EMBEDDED_TANKS
            .iter()
            .map(|(file, _)| server.load(format!("data/tanks/{file}")))
            .collect(),
        palettes: server.load("data/palettes.ron"),
    });
}

fn reload(
    mut events: MessageReader<AssetEvent<RonText>>,
    handles: Res<DataHandles>,
    texts: Res<Assets<RonText>>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut feel: ResMut<Feel>,
    mut editor: ResMut<Editor>,
    mut attacker: ResMut<Attacker>,
) {
    let files = [
        &handles.materials,
        &handles.shells,
        &handles.crew,
        &handles.bodies,
        &handles.recipes,
        &handles.modules,
        &handles.levels,
        &handles.prediction,
        &handles.guns,
    ];
    let ids: Vec<_> = files
        .into_iter()
        .chain(&handles.tanks)
        .map(|h| h.id())
        .collect();
    let changed = events.read().any(|e| match e {
        AssetEvent::Added { id } | AssetEvent::Modified { id } => ids.contains(id),
        _ => false,
    });
    if !changed {
        return;
    }
    let [
        Some(m),
        Some(s),
        Some(c),
        Some(b),
        Some(r),
        Some(modules),
        Some(levels),
        Some(p),
        Some(g),
    ] = files.map(|h| texts.get(h))
    else {
        return;
    };
    let names = EMBEDDED_TANKS.iter().map(|t| t.0);
    let tanks: Option<Vec<(&str, &str)>> = names
        .zip(&handles.tanks)
        .map(|(name, h)| Some((name, &*texts.get(h)?.0)))
        .collect();
    let Some(tanks) = tanks else {
        return;
    };
    let read = GameData::from_ron(Texts {
        materials: &m.0,
        shells: &s.0,
        crew: &c.0,
        bodies: &b.0,
        recipes: &r.0,
        modules: &modules.0,
        prediction: &p.0,
        guns: &g.0,
        tanks: &tanks,
    });
    let read = read.and_then(|data| {
        let levels = Levels::from_ron(&levels.0, &data)?;
        Ok((data, levels))
    });
    match read {
        Ok((data, levels)) => {
            let same = attacker.levels == levels;
            if same && !editor.is_new(&data, &range) {
                return;
            }
            // (It is the test range that gets the new data. What else is on screen begins again.)
            let (screen, level) = (attacker.screen, attacker.level().map(|l| l.1.id.clone()));
            attacker.go(Screen::Range, &mut range, &mut player);
            attacker.set_levels(levels);
            if editor.new_data(data, &mut range, &mut player) {
                feel.say("data files changed: range reset with the new data");
            }
            let mut all = attacker.levels.levels.iter();
            let n = level
                .as_ref()
                .and_then(|id| all.position(|l| l.id == *id && l.closed.is_none()));
            match (level, n) {
                (_, Some(n)) => attacker.begin(n, &mut range, &mut player),
                (Some(_), None) => attacker.go(Screen::Levels, &mut range, &mut player),
                _ => attacker.go(screen, &mut range, &mut player),
            }
        }
        Err(e) => feel.say(format!("data file error (keeping old data): {e}")),
    }
}

/// Palette file edits apply live (visual only: the range is not reset).
fn reload_palettes(
    mut events: MessageReader<AssetEvent<RonText>>,
    handles: Res<DataHandles>,
    texts: Res<Assets<RonText>>,
    mut pal: ResMut<crate::palette::Palettes>,
    mut feel: ResMut<Feel>,
) {
    let id = handles.palettes.id();
    let changed = events.read().any(|e| match e {
        AssetEvent::Added { id: i } | AssetEvent::Modified { id: i } => *i == id,
        _ => false,
    });
    if !changed {
        return;
    }
    let Some(t) = texts.get(&handles.palettes) else {
        return;
    };
    match crate::palette::parse(&t.0) {
        Ok(file) => {
            if file != pal.file {
                pal.replace(file);
                feel.say(format!("palettes reloaded ({})", pal.cur().name));
            }
        }
        Err(e) => feel.say(format!("palettes.ron error (keeping old palettes): {e}")),
    }
}
