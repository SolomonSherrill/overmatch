//! Material, shell and crew data as Bevy assets. On native builds the files are watched and a
//! change resets the range and re-rasterizes it with the new data. The game starts from
//! the embedded copy, so it runs even before (or without) the files loading.

use crate::player::Player;
use crate::state::{Feel, Range};
use bevy::asset::io::Reader;
use bevy::asset::{AssetLoader, LoadContext};
use bevy::prelude::*;
use overmatch_core::GameData;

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
) {
    let files = [&handles.materials, &handles.shells, &handles.crew];
    let ids = files.map(|h| h.id());
    let changed = events.read().any(|e| match e {
        AssetEvent::Added { id } | AssetEvent::Modified { id } => ids.contains(id),
        _ => false,
    });
    if !changed {
        return;
    }
    let [Some(m), Some(s), Some(c)] = files.map(|h| texts.get(h)) else {
        return;
    };
    match GameData::from_ron(&m.0, &s.0, &c.0) {
        Ok(data) => {
            if data != range.data {
                range.set_data(data, &mut player);
                feel.say("data files changed: range reset with the new data");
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
