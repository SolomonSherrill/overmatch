//! The Damage view: what is left of things, what has become of modules and crew, and where the
//! fragments of the last shot went. It only reads what is on screen: the scene, and the state of
//! modules and crew that the core works out from it.

use crate::palette::Palettes;
use crate::player::Player;
use crate::render::Shapes;
use crate::state::*;
use bevy::prelude::*;
use overmatch_core::CrewState;
use overmatch_core::V2;
use overmatch_core::damage::{only_cut, summary};
use overmatch_core::modules::{ModuleCondition, TankState};
use overmatch_core::recording::{Figure, Scene};
use overmatch_core::tank::ModuleKind;
use overmatch_core::tracks::Stretch;
use std::collections::BTreeMap;

/// Pieces of fragment tracks drawn at most: the latest.
const MOST_TRACKS: usize = 12_000;

/// Where the fragments of the shot on screen have gone so far. (Like its timeline they are gone
/// once something is edited.)
fn tracks(player: &Player) -> impl Iterator<Item = (&Stretch, (f32, f32))> {
    let shown = player.shown().filter(|t| t.is_shot());
    let all = shown.map_or(&[][..], |t| &t.rec.tracks);
    let time = player.scene.time;
    let flown = all.iter().rev();
    let flown = flown.filter_map(move |s| Some((s, s.reached(time)?)));
    flown.take(MOST_TRACKS)
}

/// What to call a dummy: by its role, if it has one.
fn who(range: &Range, f: &Figure) -> String {
    let role = range.data.crew.role(&f.look.spec.role);
    let role = role.filter(|r| r.id != "none");
    role.map_or_else(|| "Dummy".into(), |r| r.name.clone())
}

/// Which picture (see `Player::picture`).
type Picture = (u64, u64, bool, usize);

/// What has become of the modules and the crew in the picture on screen.
#[derive(Resource, Default)]
pub struct Damage {
    tanks: Vec<Counted>,
    /// In a line of text; none if there is neither.
    pub line: Option<String>,
}

/// A tank's modules as they were counted last: in which picture, and how long ago, s.
#[derive(Default)]
struct Counted {
    of: Option<Picture>,
    age: f64,
    state: TankState,
}

/// Counting the cells of a tank's modules takes a few ms at the finest cells: not for each frame of
/// a moving picture, s, and only one tank in any frame.
const EVERY_S: f64 = 0.05;

pub fn look(
    time: Res<Time>,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    editor: Res<crate::editor::Editor>,
    mut damage: ResMut<Damage>,
) {
    if settings.view != View::Damage || editor.is_open() {
        if damage.line.is_some() || !damage.tanks.is_empty() {
            *damage = Damage::default();
        }
        return;
    }
    let (scene, now) = (&player.scene, Some(player.picture()));
    damage
        .tanks
        .resize_with(scene.stood.tanks(), Counted::default);
    let mut next: Option<(usize, f64)> = None;
    for (t, c) in damage.tanks.iter_mut().enumerate() {
        c.age = if c.of.is_some() {
            c.age + time.delta_secs_f64()
        } else {
            f64::MAX
        };
        let due = c.of != now && c.age >= EVERY_S;
        if due && next.is_none_or(|n| c.age > n.1) {
            next = Some((t, c.age));
        }
    }
    if let Some((t, _)) = next {
        damage.tanks[t] = Counted {
            of: now,
            age: 0.0,
            state: scene.tank_state(&range.data.modules, t),
        };
    }
    let figures = crate::dolls::figures(&range, &player);
    let crew: Vec<_> = (figures.iter().map(|f| (who(&range, f), f.look.state))).collect();
    let line = summary(damage.tanks.iter().map(|c| &c.state), &crew);
    if damage.line != line {
        damage.line = line;
    }
}

/// The outlines of the parts of the tanks' modules, from their cells as they are now (see
/// `Scene::part_outline`): what has moved or come off takes its outline along. What is in the grid
/// is kept until the cells under it change; loose pieces are few cells, and looked at every time.
#[derive(Resource, Default)]
pub struct Outlines {
    /// By tank and part: the scene, the version of its cells, and the lines.
    kept: BTreeMap<(usize, usize), (u64, u64, Vec<(V2, V2)>)>,
}

impl Outlines {
    /// Part `n` of tank `t`'s modules, as lines, mm: where it is in the grid, and in loose pieces.
    pub fn of(&mut self, scene: &Scene, t: usize, n: usize) -> [Vec<(Vec2, Vec2)>; 2] {
        let now = (scene.generation(), scene.part_version(t, n));
        let kept = self.kept.entry((t, n)).or_default();
        if (kept.0, kept.1) != now {
            *kept = (now.0, now.1, scene.part_outline(t, n));
        }
        let loose = scene.part_loose_outline(t, n);
        let mm = |l: &[(V2, V2)]| l.iter().map(|&(a, b)| (v2(a), v2(b))).collect();
        [mm(&kept.2), mm(&loose)]
    }

    /// Draw part `n` of tank `t`'s modules; the box round what is left of it in its place (or
    /// else round its loose pieces), if anything is.
    pub fn draw(
        &mut self,
        lines: &mut Shapes,
        scene: &Scene,
        (t, n): (usize, usize),
        color: Color,
        width: f32,
    ) -> Option<(Vec2, Vec2)> {
        let mut around = [None, None];
        for (all, around) in self.of(scene, t, n).into_iter().zip(&mut around) {
            for (a, b) in all {
                lines.line((a, color), (b, color), width);
                let (lo, hi): (Vec2, Vec2) = around.unwrap_or((a, a));
                *around = Some((lo.min(a).min(b), hi.max(a).max(b)));
            }
        }
        around[0].or(around[1])
    }
}

/// Draw it over the cells.
pub fn draw(
    damage: &Damage,
    outlines: &mut Outlines,
    lines: &mut Shapes,
    text: &mut dyn FnMut(Vec2, &str, Color),
    range: &Range,
    player: &Player,
    pal: &Palettes,
    width: f32,
) {
    let marks = &pal.file.marks;
    let c = marks.track;
    let [near, far] = [0.5, 0.3].map(|a| Color::srgba(c.0, c.1, c.2, a).to_linear().into());
    for (s, to) in tracks(player) {
        lines.line((s.from.into(), far), (to.into(), near), 0.7 * width);
    }
    let scene = &player.scene;
    for (t, state) in damage.tanks.iter().map(|c| &c.state).enumerate() {
        for (n, m) in state.modules.iter().enumerate() {
            let barrel = m.kind == ModuleKind::Barrel;
            let cut = barrel && only_cut(state);
            let color = match m.condition {
                _ if cut => marks.out,
                ModuleCondition::Intact => marks.whole,
                ModuleCondition::Damaged => marks.hurt,
                ModuleCondition::Destroyed => marks.out,
            };
            let around = outlines.draw(lines, scene, (t, n), color.color(), 1.5 * width);
            // (One that is all gone has no outline left, but it is still told about, where it was.)
            let Some((lo, hi)) =
                around.or_else(|| scene.part_box(t, n).map(|(a, b)| (v2(a), v2(b))))
            else {
                continue;
            };
            if cut || m.vital || m.condition != ModuleCondition::Intact {
                let what = if cut { "cut" } else { m.condition.label() };
                // (A vital part gone is said by name: the share lost still gives the colour.)
                let vital: Vec<&str> = state.vitals_of(n).collect();
                let what = match vital.is_empty() {
                    true => what.to_string(),
                    false => format!("{what} · {} hit", vital.join(", ")),
                };
                let top = Vec2::new(0.5 * (lo.x + hi.x), hi.y);
                text(top, &format!("{} {what}", m.kind.label()), color.color());
            }
        }
    }
    for f in crate::dolls::figures(range, player) {
        let color = match f.look.state {
            CrewState::Fine => marks.whole,
            CrewState::Wounded => marks.hurt,
            CrewState::Incapacitated => marks.out,
        };
        crate::dolls::rim(lines, &f, width, color.color());
        if f.look.state != CrewState::Fine {
            let (lo, hi) = f.look.bounds(&f.places, true);
            let top = Vec2::new(0.5 * (lo.x + hi.x) as f32, hi.y as f32);
            let said = format!("{} {}", who(range, &f), f.look.state.label());
            text(top, &said, color.color());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::ecs::system::RunSystemOnce;
    use overmatch_core::{Facing, V2};

    #[test]
    fn key_5_shows_it() {
        use bevy::ecs::message::Messages;
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Messages<bevy::input::keyboard::KeyboardInput>>();
        let mut keys = w.resource_mut::<ButtonInput<KeyCode>>();
        keys.press(KeyCode::Digit5);
        w.run_system_once(crate::input::keyboard).unwrap();
        assert_eq!(w.resource::<Settings>().view, View::Damage);
    }

    /// Below the middle of the engine, mm (see `a_splinter_goes_to_sleep`).
    const LOW: f64 = 150.0;

    /// A range with the Renault FT (thin plates) cut lengthwise and nothing else, aimed at its engine,
    /// `low` mm below the middle.
    fn engine_shot(view: View, low: f64) -> World {
        let mut w = crate::ui::world_for_tests();
        w.init_resource::<Time>();
        w.init_resource::<Damage>();
        w.resource_mut::<Settings>().view = view;
        let fire = move |mut range: ResMut<Range>, mut player: ResMut<Player>| {
            let at = V2::new(6000.0, 1300.0);
            let added = range.add_tank("ft", Facing::Front, at, &mut player);
            added.unwrap();
            let section = range.section(0).unwrap();
            let mut all = section.modules.iter();
            let engine = all.find(|m| m.kind == ModuleKind::Engine).unwrap();
            let (lo, hi) = engine.shape.bbox();
            let at = (lo + hi) * 0.5 - V2::new(0.0, low) + range.setup.tanks[0].at;
            assert!(at.y > lo.y + range.setup.tanks[0].at.y);
            (range.gun.aim_x_mm, range.gun.aim_mm) = (at.x, at.y);
            range.solve_aim();
            range.fire(&mut player, 0.0).unwrap();
        };
        w.run_system_once(fire).unwrap();
        w
    }

    /// Play on, looking at it and drawing it as the game does, until `done`.
    fn play(w: &mut World, done: impl Fn(&Player) -> bool) {
        let start = std::time::Instant::now();
        while !done(w.resource::<Player>()) {
            assert!(start.elapsed().as_secs() < 900, "it never comes to that");
            // (The sim runs on a thread of its own.)
            std::thread::sleep(std::time::Duration::from_millis(2));
            let dt = 0.05;
            w.resource_mut::<Player>().advance(crate::player::Tick {
                dt,
                speed: 1.0,
                step: false,
            });
            w.resource_mut::<Time>()
                .advance_by(std::time::Duration::from_secs_f64(dt));
            w.run_system_once(look).unwrap();
            if w.resource::<Settings>().view == View::Damage {
                drawn(w);
            }
        }
    }

    /// What is written over things now, and where; and how many pieces of tracks there are.
    fn drawn(w: &mut World) -> (Vec<(Vec2, String)>, usize) {
        let system =
            |damage: Res<Damage>, range: Res<Range>, player: Res<Player>, pal: Res<Palettes>| {
                let mut said = Vec::new();
                let mut text = |at: Vec2, s: &str, _: Color| said.push((at, s.to_string()));
                let mut lines = Shapes::default();
                let outlines = &mut Outlines::default();
                draw(
                    &damage, outlines, &mut lines, &mut text, &range, &player, &pal, 1.0,
                );
                (said, tracks(&player).count())
            };
        w.run_system_once(system).unwrap()
    }

    /// Every piece goes to sleep in the end, even one leaning on a dummy (which is eased out of it
    /// and drops back, touching it only every other step), so the shot is over.
    #[test]
    fn a_splinter_goes_to_sleep() {
        let mut w = engine_shot(View::Normal, 0.0);
        play(&mut w, |p| p.at_rest().is_some());
    }

    /// The same shot into a tank with the view on and off ends in the same world.
    #[test]
    fn looking_changes_nothing() {
        let end = |view: View| {
            let mut w = engine_shot(view, LOW);
            play(&mut w, |p| p.at_rest().is_some());
            let end = w.resource::<Player>().at_rest().unwrap();
            (end.sim.state_hash(), w.resource::<Damage>().line.clone())
        };
        let (on, off) = (end(View::Damage), end(View::Normal));
        assert_eq!(on.0, off.0);
        assert!(on.1.is_some() && off.1.is_none());
    }

    /// Tracks go with the shot they are of: an edit clears them, a replay brings them back. And a
    /// replay shows what was hit where it was then, not where the tank has been put since.
    #[test]
    fn marks_belong_to_the_picture() {
        // (Nearer the middle of the engine than `LOW`: from there the recalibrated shot can be
        // turned upward inside the tank and only graze the engine, leaving no module marked.)
        let mut w = engine_shot(View::Damage, 50.0);
        play(&mut w, |p| p.at_rest().is_some());
        let (said, pieces) = drawn(&mut w);
        assert!(!said.is_empty() && pieces > 100, "{said:?}, {pieces}");
        let shift = |by: f64| {
            move |mut range: ResMut<Range>, mut player: ResMut<Player>| {
                range.setup.tanks[0].at.x += by;
                range.edit_tank(0, &mut player);
            }
        };
        // Dragged, but not let go yet: the sim knows nothing of it, and nothing looks gone.
        let stood = w.resource::<Player>().scene.stood.clone();
        w.resource_mut::<Range>().setup.tanks[0].at.x -= 300.0;
        assert_eq!(drawn(&mut w).0, said);
        assert_eq!(w.resource::<Player>().scene.stood, stood);
        w.run_system_once(shift(0.0)).unwrap();
        play(&mut w, |p| !p.starting() && !p.computing());
        assert_eq!(drawn(&mut w).1, 0);
        assert_ne!(w.resource::<Player>().scene.stood, stood);
        assert!(w.resource_mut::<Player>().start_replay());
        // (Near its end: the fuel this shot sets alight burns until late, and its mark with it.)
        let late = |p: &Player| p.replay.as_ref().is_some_and(|r| r.at > r.to - 0.1);
        play(&mut w, late);
        let (again, pieces) = drawn(&mut w);
        assert!(pieces > 100);
        // (A module's mark: the first that is not a crew member's. Which modules this tank's shot
        // reaches (the engine, or in the Renault FT the fuel tank behind it) moves with small
        // changes to the physics, so it is not named.)
        let crew = ["Driver", "Commander", "Gunner", "Loader", "Radio", "Dummy"];
        let module = |all: &[(Vec2, String)]| {
            let mut all = all.iter();
            all.find(|s| !crew.iter().any(|c| s.1.starts_with(c)))
                .cloned()
        };
        assert_eq!(module(&again), module(&said), "{again:?} {said:?}");
        assert!(module(&said).is_some(), "{said:?}");
    }
}
