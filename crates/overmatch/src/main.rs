//! Overmatch test range.

// Bevy system parameters are naturally long and deeply generic.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

mod assets;
mod autorun;
mod input;
mod overlay;
mod palette;
mod player;
mod render;
mod state;
mod stepping;
mod storage;
mod ui;
mod upload;
mod worker;

use bevy::prelude::*;
use bevy::window::{PresentMode, WindowResizeConstraints};
use overmatch_core::GameData;
use state::*;

/// Where the data files live. The game always starts from the embedded copy; the files
/// on disk are for hot reload. On native builds look for an `assets` folder holding
/// `data/materials.ron` next to the working directory, the executable or any of their
/// parents (so `cargo run` from anywhere, a binary in target/, or a copied build all
/// find it). Web builds use the server's `assets` path.
fn asset_root() -> String {
    #[cfg(feature = "native")]
    {
        let mut starts = Vec::new();
        if let Ok(d) = std::env::current_dir() {
            starts.push(d);
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(d) = exe.parent()
        {
            starts.push(d.to_path_buf());
        }
        starts.push(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")));
        for start in starts {
            for dir in start.ancestors() {
                let cand = dir.join("assets");
                if cand.join("data").join("materials.ron").is_file() {
                    return cand.to_string_lossy().into_owned();
                }
            }
        }
    }
    "assets".into()
}

fn main() {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(ImagePlugin::default_nearest())
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Overmatch".into(),
                    resolution: autorun::window_size().into(),
                    resize_constraints: WindowResizeConstraints {
                        min_width: ui::MIN_WINDOW.x,
                        min_height: ui::MIN_WINDOW.y,
                        ..default()
                    },
                    present_mode: PresentMode::AutoVsync,
                    ..default()
                }),
                ..default()
            })
            .set(AssetPlugin {
                file_path: asset_root(),
                watch_for_changes_override: Some(cfg!(feature = "native")),
                ..default()
            }),
    )
    .add_plugins((assets::DataPlugin, upload::UploadPlugin, ui::UiPlugin))
    .insert_resource(Range::new(GameData::embedded()))
    .insert_resource(palette::Palettes::embedded())
    .init_resource::<Settings>()
    .init_resource::<Clock>()
    .init_resource::<DrawTimes>()
    .init_resource::<FrameTimes>()
    .insert_resource(player::Player::new(&GameData::embedded()))
    .init_resource::<Feel>()
    .init_resource::<overlay::Hover>()
    .add_systems(Startup, (autorun::configure, render::setup).chain())
    .add_systems(
        Update,
        (
            input::hover,
            ui::mouse,
            input::keyboard,
            input::mouse,
            stepping::advance,
            stepping::handle_events,
            stepping::feel_tick,
            render::camera,
            render::paint,
            render::bodies,
            overlay::draw,
            ui::refresh,
            ui::follow,
            ui::tint,
            ui::check_layout,
            autorun::tick,
            palette::apply,
        )
            .chain(),
    );
    if let Some(a) = autorun::from_env() {
        app.insert_resource(a);
    }
    app.run();
}
