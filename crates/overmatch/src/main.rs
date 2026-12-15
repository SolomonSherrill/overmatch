//! Overmatch test range.

// Bevy system parameters are naturally long and deeply generic.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

mod assets;
mod autorun;
mod input;
mod overlay;
mod render;
mod state;
mod stepping;
mod ui;

use bevy::prelude::*;
use bevy::window::PresentMode;
use overmatch_core::GameData;
use state::*;

fn main() {
    let mut app = App::new();
    app.add_plugins(
        DefaultPlugins
            .set(ImagePlugin::default_nearest())
            .set(WindowPlugin {
                primary_window: Some(Window {
                    title: "Overmatch".into(),
                    resolution: (1440u32, 860u32).into(),
                    present_mode: PresentMode::AutoVsync,
                    ..default()
                }),
                ..default()
            })
            .set(AssetPlugin {
                // Data lives in the workspace-level assets folder.
                file_path: "../../assets".into(),
                watch_for_changes_override: Some(cfg!(feature = "native")),
                ..default()
            }),
    )
    .add_plugins(assets::DataPlugin)
    .insert_resource(Range::new(GameData::embedded()))
    .init_resource::<Settings>()
    .init_resource::<Clock>()
    .init_resource::<Replay>()
    .init_resource::<Feel>()
    .init_resource::<overlay::Hover>()
    .add_systems(
        Startup,
        (autorun::configure, render::setup, ui::setup).chain(),
    )
    .add_systems(
        Update,
        (
            input::hover,
            input::keyboard,
            input::mouse,
            stepping::advance,
            stepping::handle_events,
            stepping::replay_bookkeeping,
            stepping::feel_tick,
            render::camera,
            render::paint,
            render::bodies,
            overlay::draw,
            ui::update,
            autorun::tick,
        )
            .chain(),
    );
    if let Some(a) = autorun::from_env() {
        app.insert_resource(a);
    }
    app.run();
}
