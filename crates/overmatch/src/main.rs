//! Overmatch test range.

// Bevy system parameters are naturally long and deeply generic.
#![allow(clippy::type_complexity, clippy::too_many_arguments)]

mod aim;
mod assets;
mod attacker;
mod autorun;
mod backdrop;
#[cfg(feature = "native")]
mod bench;
mod canvas;
mod cinematic;
mod contact;
mod damage;
mod dolls;
mod edge;
mod editor;
mod input;
mod overlay;
mod palette;
mod player;
mod predict;
mod prefs;
mod reel;
mod render;
mod shadow;
mod state;
mod stepping;
mod storage;
mod ui;
mod upload;
mod worker;

use bevy::prelude::*;
use bevy::window::{PresentMode, WindowLevel, WindowResizeConstraints};
use bevy::winit::{UpdateMode, WinitSettings};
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

/// Full speed whether or not the window has the focus. Bevy's own setting for games puts a
/// window without it on a 60 Hz timer, and a game started from a terminal does not always
/// get it. The timer here is faster than the display, so vsync sets the pace; it only
/// counts when the window cannot be seen and nothing else holds the game back.
fn full_speed() -> WinitSettings {
    let timer = std::time::Duration::from_secs_f64(1.0 / 240.0);
    WinitSettings {
        focused_mode: UpdateMode::Continuous,
        // (A benchmark's window has no focus, and its frames must not wait for a timer.)
        unfocused_mode: if bench_wanted() {
            UpdateMode::Continuous
        } else {
            UpdateMode::reactive_low_power(timer)
        },
    }
}

/// A frame-time benchmark is running (see `bench`).
fn bench_wanted() -> bool {
    #[cfg(feature = "native")]
    return bench::wanted();
    #[cfg(not(feature = "native"))]
    false
}

fn main() {
    #[cfg(feature = "native")]
    if bench::run_all() {
        return;
    }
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
                    // (A frame being timed takes as long as its work, not as long as the display.)
                    present_mode: if bench_wanted() {
                        PresentMode::AutoNoVsync
                    } else {
                        PresentMode::AutoVsync
                    },
                    // (Measuring must not pull the player out of what they are doing.)
                    focused: !autorun::wanted(),
                    window_level: if autorun::wanted() {
                        WindowLevel::AlwaysOnBottom
                    } else {
                        WindowLevel::Normal
                    },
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
    .init_resource::<predict::Prediction>()
    .init_resource::<damage::Damage>()
    .init_resource::<damage::Outlines>()
    .init_resource::<overlay::Hover>()
    .init_resource::<editor::Editor>()
    .init_resource::<attacker::Attacker>()
    .init_resource::<dolls::Blood>()
    .init_resource::<prefs::Kept>()
    .init_resource::<aim::AimMarker>()
    .init_resource::<cinematic::Cine>()
    .insert_resource(full_speed())
    .add_systems(
        Startup,
        (
            editor::load_tanks,
            autorun::configure,
            prefs::start,
            attacker::start,
            canvas::setup,
            render::setup,
            backdrop::setup,
            contact::setup,
        )
            .chain(),
    )
    .add_systems(
        Update,
        (
            (cinematic::skip, input::hover).chain(),
            ui::mouse,
            input::keyboard,
            input::mouse,
            editor::sync,
            (
                stepping::advance,
                cinematic::tick,
                attacker::tick,
                stepping::handle_events,
                stepping::feel_tick,
                predict::tick,
                damage::look,
                aim::update,
            )
                .chain(),
            render::camera,
            (backdrop::show, cinematic::draw).chain(),
            (canvas::paint, contact::draw).chain(),
            render::bodies,
            (dolls::draw, dolls::blood).chain(),
            overlay::draw,
            ui::guncard::refresh,
            ui::refresh,
            ui::follow,
            ui::tint,
            ui::check_layout,
            autorun::tick,
            palette::apply,
            prefs::keep,
        )
            .chain(),
    );
    if let Some(a) = autorun::from_env() {
        app.insert_resource(a);
    }
    #[cfg(feature = "native")]
    if let Some(b) = bench::from_args() {
        bench::add(&mut app, b);
    }
    app.run();
}
