//! The settings, kept between sessions in the player's storage (a file on native builds, the
//! browser's local storage on the web: see `storage`), and put back when the game starts.

use crate::autorun::AutoRun;
use crate::palette::Palettes;
use crate::player::Player;
use crate::state::*;
use crate::storage::Store;
use bevy::prelude::*;
use overmatch_core::Resolution;

/// Name the settings are kept under.
const NAME: &str = "settings";

/// Where the settings are kept, and what was last written there.
#[derive(Resource, Default)]
pub struct Kept {
    store: Store,
    last: Option<String>,
}

impl Kept {
    pub fn in_store(store: Store) -> Self {
        Kept { store, last: None }
    }

    /// The settings kept there; none if there are none yet.
    pub fn load(&mut self) -> Result<Option<Settings>, String> {
        let Some(text) = self.store.load(NAME)? else {
            return Ok(None);
        };
        self.last = Some(text.clone());
        ron::from_str(&text).map(Some).map_err(|e| e.to_string())
    }

    /// Keep `settings`, if they are not what is kept already.
    pub fn save(&mut self, settings: &Settings) -> Result<(), String> {
        let text = ron::ser::to_string_pretty(settings, ron::ser::PrettyConfig::default())
            .map_err(|e| e.to_string())?;
        if self.last.as_ref() != Some(&text) {
            self.store.save(NAME, &text)?;
            self.last = Some(text);
        }
        Ok(())
    }
}

/// Put back the settings kept from the last session, before anything is shown. (Not when the game
/// is being measured: that runs as the game comes.)
pub fn start(
    auto: Option<Res<AutoRun>>,
    mut kept: ResMut<Kept>,
    mut settings: ResMut<Settings>,
    mut range: ResMut<Range>,
    mut player: ResMut<Player>,
    mut pal: ResMut<Palettes>,
    mut feel: ResMut<Feel>,
) {
    if auto.is_some() {
        return;
    }
    *kept = Kept::in_store(Store::of_player());
    match kept.load() {
        Ok(Some(s)) => *settings = s,
        Ok(None) => {}
        Err(e) => {
            warn!("settings: {e}");
            feel.say(format!("cannot read your settings: {e}"));
        }
    }
    apply(&mut settings, &mut range, &mut player, &mut pal);
}

/// Make the range and the palette follow `settings`; what they cannot take is set back to what
/// they have.
pub fn apply(settings: &mut Settings, range: &mut Range, player: &mut Player, pal: &mut Palettes) {
    if Resolution::PRESETS.iter().any(|p| p.1 == settings.cell_mm) {
        if range.setup.resolution.cell_mm != settings.cell_mm {
            range.setup.resolution = Resolution {
                cell_mm: settings.cell_mm,
            };
            range.rebuild(player);
            range.solve_aim();
        }
    } else {
        // (Such as 8 mm, from before it was dropped.)
        settings.cell_mm = range.setup.resolution.cell_mm;
    }
    range.persist_damage = settings.damage_stays;
    if let Some(name) = &settings.palette {
        match pal.file.palettes.iter().position(|p| &p.name == name) {
            Some(i) if i != pal.current => {
                pal.current = i;
                pal.generation += 1;
            }
            Some(_) => {}
            None => settings.palette = None,
        }
    }
}

/// Keep the settings whenever they change, and what impacts cost at the finest cell size here.
pub fn keep(
    mut kept: ResMut<Kept>,
    mut settings: ResMut<Settings>,
    frames: Res<FrameTimes>,
    mut said: Local<bool>,
) {
    let fine = Resolution::PRESETS[0].1;
    if let Some(ms) = frames.impact_ms(fine)
        && settings
            .fine_impact_ms
            .is_none_or(|was| (was - ms).abs() > 0.05)
    {
        settings.fine_impact_ms = Some(ms);
    }
    if !settings.is_changed() {
        return;
    }
    if let Err(e) = kept.save(&settings)
        && !*said
    {
        // (Once: it would say so every frame.)
        *said = true;
        warn!("settings are only kept until you quit: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Settings that are not as the game comes, all of them.
    fn changed() -> Settings {
        Settings {
            view: View::Normal,
            pixel_size: PixelSize::Fixed(3),
            snap_chunks: true,
            label_all: true,
            hardcore: true,
            debug_overlay: true,
            perf_overlay: true,
            shake: false,
            follow: true,
            auto_replay: true,
            gore: Gore::Full,
            cinematic: Cinematic::Everywhere,
            backdrop: Some("night".into()),
            dispersion: true,
            damage_stays: true,
            after_shot: AfterShot::Quarter,
            cell_mm: 2.0,
            palette: Some("B".into()),
            fine_impact_ms: Some(11.8),
        }
    }

    /// Every setting comes back as it was kept; the view is not kept.
    #[cfg(feature = "native")]
    #[test]
    fn settings_come_back_as_they_were_kept() {
        let dir = std::env::temp_dir().join(format!("overmatch-settings-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = || Store::in_folder(&dir);
        assert_eq!(Kept::in_store(store()).load(), Ok(None));
        let mut s = changed();
        // (Each differs from the default, so none can come back by chance.)
        let d = format!("{:?}", Settings::default());
        let fields = format!("{s:?}");
        let n = |t: &str| t.split(", ").count();
        assert_eq!(n(&d), n(&fields));
        for (a, b) in d.split(", ").zip(fields.split(", ")).skip(1) {
            assert_ne!(a, b);
        }
        Kept::in_store(store()).save(&s).unwrap();
        s.view = View::Stress;
        Kept::in_store(store()).save(&s).unwrap();
        let back = Kept::in_store(store()).load().unwrap().unwrap();
        assert_eq!(
            back,
            Settings {
                view: View::Normal,
                ..changed()
            }
        );
        // Settings from an older game, with fewer of them, are read with the rest as it comes.
        store().save(NAME, "(gore: Off, hardcore: true)").unwrap();
        let old = Kept::in_store(store()).load().unwrap().unwrap();
        let want = Settings {
            gore: Gore::Off,
            hardcore: true,
            ..default()
        };
        assert_eq!(old, want);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// What is only drawn never reaches the sim: a shot played frame by frame with every visual
    /// setting changed (the panels hidden, playback slower) ends in the same full state as one
    /// played with the settings the game comes with, and its replay, re-simulated from seed and
    /// inputs, is identical to it. So does one with everything drawn every frame (the backdrop,
    /// the cells with a tank's back wall and cut faces, the contact shadows), a different view and
    /// scene each frame (every one of them and none) and the camera panning.
    #[test]
    fn visual_settings_never_change_the_shot() {
        use crate::editor::Editor;
        use crate::render::CamState;
        use crate::ui::UiState;
        use crate::ui::act::{Act, Ctx};
        use bevy::app::AppExit;
        use bevy::ecs::system::RunSystemOnce;
        use overmatch_core::GameData;
        use std::time::Duration;
        let shot = |settings: Settings, hidden: bool, speed: Speed, cycle: bool| {
            let settings_cinematic = settings.cinematic;
            let mut w = World::new();
            let mut range = Range::new(GameData::embedded());
            range.setup.resolution = Resolution { cell_mm: 4.0 };
            let mut player = Player::new(&range.data);
            range.rebuild(&mut player);
            // (Out of the way of the shot, for its inside and the ground under it to be drawn.)
            range
                .add_tank(
                    "hartmann",
                    overmatch_core::Facing::Front,
                    overmatch_core::V2::new(10500.0, 0.0),
                    &mut player,
                )
                .unwrap();
            w.insert_resource(range);
            w.insert_resource(player);
            w.insert_resource(settings);
            w.insert_resource(Clock { speed, ..default() });
            w.insert_resource(Palettes::embedded());
            w.init_resource::<Feel>();
            w.init_resource::<FrameTimes>();
            w.init_resource::<UiState>();
            w.init_resource::<Editor>();
            w.init_resource::<crate::attacker::Attacker>();
            w.init_resource::<Messages<AppExit>>();
            w.init_resource::<CamState>();
            w.init_resource::<Time>();
            w.init_resource::<Time<bevy::time::Real>>();
            w.init_resource::<Assets<Image>>();
            let backdrop = crate::backdrop::Backdrop::new(&mut w.resource_mut::<Assets<Image>>());
            w.insert_resource(backdrop);
            w.init_resource::<crate::upload::CanvasPatches>();
            w.init_resource::<DrawTimes>();
            w.init_resource::<crate::cinematic::Cine>();
            w.init_resource::<crate::aim::AimMarker>();
            let cinematic = settings_cinematic;
            let mut held = false;
            w.run_system_once(crate::canvas::setup).unwrap();
            w.run_system_once(crate::contact::setup).unwrap();
            let camera = w.spawn((Camera2d, Transform::default())).id();
            w.resource_mut::<UiState>().hidden = hidden;
            let scenes: Vec<Option<String>> = std::iter::once(None)
                .chain(crate::backdrop::scenes().iter().map(|d| Some(d.id.clone())))
                .collect();
            let mut n = 0;
            let act = |w: &mut World, a: Act| {
                w.run_system_once(move |mut ctx: Ctx| ctx.run(a.clone()))
                    .unwrap();
            };
            let mut frame = |w: &mut World| {
                w.resource_mut::<Time>()
                    .advance_by(Duration::from_millis(8));
                w.run_system_once(crate::stepping::advance).unwrap();
                w.run_system_once(crate::cinematic::tick).unwrap();
                held |= w.resource::<crate::cinematic::Cine>().holds();
                if cycle {
                    n += 1;
                    let views = [
                        View::Normal,
                        View::Stress,
                        View::Normal,
                        View::Temperature,
                        View::Armor,
                        View::Damage,
                    ];
                    let view = views[n % views.len()];
                    {
                        let mut s = w.resource_mut::<Settings>();
                        (s.backdrop, s.view) = (scenes[n % scenes.len()].clone(), view);
                    }
                    w.get_mut::<Transform>(camera).unwrap().translation.x =
                        3000.0 + (n % 97) as f32 * 61.0;
                    w.resource_mut::<Time<bevy::time::Real>>()
                        .update_with_duration(Duration::from_millis(8));
                    w.run_system_once(crate::backdrop::show).unwrap();
                    w.run_system_once(crate::canvas::paint).unwrap();
                    w.run_system_once(crate::contact::draw).unwrap();
                    let drawn = w
                        .resource::<crate::backdrop::Backdrop>()
                        .shown()
                        .map(String::from);
                    let want = if view == View::Normal {
                        scenes[n % scenes.len()].clone()
                    } else {
                        None
                    };
                    assert_eq!(drawn, want);
                }
            };
            act(&mut w, Act::Fire);
            // Played as the game plays it, a frame at a time.
            for _ in 0..300 {
                frame(&mut w);
            }
            while w.resource::<Player>().computing() {
                frame(&mut w);
            }
            let end = w.resource::<Player>().end_state().unwrap();
            let start = std::time::Instant::now();
            let mut replayed = false;
            // (Where the check's answer is kept: the frame takes `checked` to say it on screen.)
            let verified = |w: &World| w.resource::<Player>().take.as_ref()?.verified;
            while start.elapsed() < Duration::from_secs(300) {
                if verified(&w).is_some() {
                    break;
                }
                // (Once: each replay asks for a check of its own.)
                if !replayed {
                    act(&mut w, Act::Replay);
                    replayed = w.resource::<Player>().replay.is_some();
                }
                frame(&mut w);
                std::thread::sleep(Duration::from_micros(200));
            }
            assert_eq!(verified(&w), Some(true));
            // (The cinematic shot did play where it was asked to, and nowhere else.)
            assert_eq!(held, cinematic == Cinematic::Everywhere);
            end
        };
        let plain = shot(Settings::default(), false, Speed::X1, false);
        let drawn = Settings {
            view: View::Stress,
            pixel_size: PixelSize::Fixed(3),
            gore: Gore::Full,
            cinematic: Cinematic::Off,
            backdrop: Some("night".into()),
            after_shot: AfterShot::Quarter,
            shake: false,
            follow: true,
            snap_chunks: true,
            label_all: true,
            perf_overlay: true,
            debug_overlay: true,
            palette: Some("B".into()),
            ..default()
        };
        let backdrops = Settings {
            view: View::Normal,
            ..drawn.clone()
        };
        assert_eq!(shot(drawn, true, Speed::Quarter, false), plain);
        assert_eq!(shot(backdrops, false, Speed::X1, true), plain);
        // The cinematic shot, played in the test range: the shot is held, then shown from just
        // before its hit.
        let cinematic = Settings {
            cinematic: Cinematic::Everywhere,
            ..default()
        };
        assert_eq!(shot(cinematic, false, Speed::X1, false), plain);
    }

    /// Without a place to keep them they are still saved and read back, as text.
    #[test]
    fn settings_survive_their_text() {
        let s = changed();
        let text = ron::ser::to_string_pretty(&s, ron::ser::PrettyConfig::default()).unwrap();
        let back: Settings = ron::from_str(&text).unwrap();
        assert_eq!(
            back,
            Settings {
                view: View::Normal,
                ..s
            }
        );
    }
}
