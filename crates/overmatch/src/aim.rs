//! The aim marker: a dashed line from the edge marker along the real arrival path to the first
//! thing the shell will meet, a ring there as wide as the shot's spread, and a dotted path on to
//! the aim point. The core works out where that is (`overmatch_core::aim`); this only draws it,
//! in whole blocks on the screen's pixel grid.

use crate::attacker::Attacker;
use crate::palette::Rgb;
use crate::player::Player;
use crate::render::{CamState, Shapes};
use crate::state::{Range, Settings};
use bevy::prelude::*;
use overmatch_core::aim::{FirstContact, Met, first_contact_laid, lay_out};
use overmatch_core::gun::Gun;
use overmatch_core::shell::Body;
use overmatch_core::terrain::Terrain;

/// A block of the marker, logical pixels.
pub const BLOCK_PX: f32 = 4.0;
/// The dashes move one block toward the target this often, s.
const MARCH_S: f32 = 0.2;
/// The ring's radius with no spread (dispersion off), blocks.
const TIGHT: i32 = 2;
/// How often the marker follows a picture that keeps changing (a shot playing), s.
const FOLLOW_S: f32 = 0.1;

#[derive(Clone, PartialEq)]
struct Asked {
    gun: Gun,
    shell: usize,
    cell_mm: f64,
    /// What is on screen: the frame shown, and the versions of the cells' chunks (edits and
    /// damage change them).
    picture: (u64, u64, bool, usize),
    cells: u64,
}

#[derive(Resource, Default)]
pub struct AimMarker {
    asked: Option<Asked>,
    since: f32,
    pub contact: Option<FirstContact>,
    /// Blocks the dashes have moved.
    pub march: u32,
    /// How far the shot spreads at this range (radius), mm. None while dispersion is off.
    pub spread_mm: Option<f64>,
    /// The shell laid out in cells, kept: at fine cells that is most of the work.
    laid: Option<Body>,
}

/// Where a shot fired now first meets something, from the picture on screen.
pub fn update(
    (range, player, settings, attacker): (Res<Range>, Res<Player>, Res<Settings>, Res<Attacker>),
    time: Res<Time<Real>>,
    mut aim: ResMut<AimMarker>,
) {
    aim.march = (time.elapsed_secs() / MARCH_S) as u32;
    aim.since += time.delta_secs();
    // Hidden while a shot plays, and nothing to work out: once it has come to rest, the marker
    // is worked out again from there. (What it was is kept for the cinematic, which starts from
    // it as the shot is fired.)
    if player.playing_shot() {
        aim.asked = None;
        return;
    }
    // (The same spread the shot and the prediction use.)
    let spread = attacker.spread_mm(&range, settings.dispersion);
    if aim.spread_mm != spread {
        aim.spread_mm = spread;
    }
    let asked = Asked {
        gun: range.gun.clone(),
        shell: range.shell_idx,
        cell_mm: player.scene.cell_mm as f64,
        picture: player.picture(),
        cells: player.scene.cells_version(),
    };
    let Some(was) = &aim.asked else {
        return work(&range, &player, &mut aim, asked);
    };
    let only_the_picture = Asked {
        picture: was.picture,
        cells: was.cells,
        ..asked.clone()
    } == *was;
    if *was != asked && (!only_the_picture || aim.since >= FOLLOW_S) {
        work(&range, &player, &mut aim, asked);
    }
}

fn work(range: &Range, player: &Player, aim: &mut AimMarker, asked: Asked) {
    let window_h = range.params.window_h_mm as f64;
    // (Nothing to meet before the first picture is shown.)
    let shown = player.scene.w > 0 && player.scene.cell_mm > 0.0;
    let (shell, cell) = (range.shell(), player.scene.cell_mm as f64);
    let fits = |b: &&Body| b.shell_id == shell.id && b.cell_mm == cell;
    if shown && aim.laid.as_ref().filter(fits).is_none() {
        aim.laid = Some(lay_out(shell, &range.data, cell));
    }
    let laid = aim.laid.as_ref();
    aim.contact = range.entry().filter(|_| shown).map(|_| {
        let scene = &player.scene;
        first_contact_laid(scene, &range.data, &range.gun, shell, window_h, laid)
    });
    aim.asked = Some(asked);
    aim.since = 0.0;
}

/// What the tag says when the shot would not meet the target first: what takes the hit (with
/// the terrain of the setup, by piece). Whatever it is lies low, in front of the target (ground,
/// terrain, something loose on it), or the shot goes over everything: the aim goes up, or onto
/// the target.
pub fn tag(met: Met, terrain: &[Terrain]) -> Option<String> {
    let what = match met {
        Met::Tank { .. } | Met::Plate { .. } | Met::Dummy { .. } => return None,
        Met::Terrain { piece, .. } => match piece.and_then(|p| terrain.get(p)) {
            Some(Terrain::Sandbags { .. }) => "the sandbags",
            Some(Terrain::Hedgerow { .. }) => "the hedgerow",
            Some(Terrain::Berm { material, .. }) if material == "rock" => "the rock",
            Some(_) => "the berm",
            None => "rubble",
        },
        Met::Loose { .. } => "a loose piece",
        Met::Ground => "the ground",
        Met::Nothing => return Some("Hits nothing · move the aim onto the target".into()),
    };
    Some(format!("Hits {what} · move the aim up"))
}

/// The blocks a line from `a` to `b` passes through (block coordinates), in order.
pub fn blocks(a: Vec2, b: Vec2) -> Vec<IVec2> {
    let n = (a.distance(b) * 4.0).ceil().max(1.0) as usize;
    let mut out: Vec<IVec2> = Vec::new();
    for i in 0..=n {
        let p = a.lerp(b, i as f32 / n as f32).floor().as_ivec2();
        if out.last() != Some(&p) {
            out.push(p);
        }
    }
    out
}

/// A dash block `i` blocks from the edge is lit after the dashes have moved `march` blocks: three
/// on, two off, moving toward the target.
pub fn lit(i: usize, march: u32) -> bool {
    (march as i64 - i as i64).rem_euclid(5) < 3
}

/// The ring of radius `r` blocks round a block, and its middle.
pub fn ring(r: i32) -> Vec<IVec2> {
    let mut out = Vec::new();
    for y in -r - 1..=r + 1 {
        for x in -r - 1..=r + 1 {
            let d = ((x * x + y * y) as f32).sqrt();
            if (d - r as f32).abs() < 0.5 || (x == 0 && y == 0) {
                out.push(IVec2::new(x, y));
            }
        }
    }
    out
}

/// What a block of the marker is part of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// The drop shadow, one block under the dashes and the ring.
    Shadow,
    /// The dashed line from the edge marker.
    Dash,
    /// The ring at the first contact, and its middle.
    Ring,
    /// The dotted path on to the aim point, and the + there.
    Path,
}

/// The marker as blocks: (block, part, opacity), the shadow first.
pub struct Marker {
    pub blocks: Vec<(IVec2, Part, f32)>,
}

/// Blocks between the end of the dashes and the ring, so the ring stands alone.
const GAP: f32 = 2.0;

/// The marker's blocks for a shot from `entry` meeting something at `at`, aimed at `aim` (all in
/// block coordinates), a ring of `radius` blocks, the dashes moved `march` blocks.
pub fn layout(entry: Vec2, at: Vec2, aim: Vec2, radius: i32, march: u32) -> Marker {
    let middle = at.floor().as_ivec2();
    // (The dashes stop a little short of the ring.)
    let short = (radius as f32 + 0.5 + GAP).powi(2);
    let dashes: Vec<IVec2> = blocks(entry, at)
        .into_iter()
        .enumerate()
        .filter(|&(i, b)| lit(i, march) && (b - middle).length_squared() as f32 > short)
        .map(|(_, b)| b)
        .collect();
    let ring: Vec<IVec2> = ring(radius).into_iter().map(|b| middle + b).collect();
    // (On past where it meets something, only if the aim point lies further on.)
    let on = (aim - at).dot(at - entry) > 0.0;
    let inside: Vec<IVec2> = if on {
        let all = blocks(at, aim);
        all.into_iter()
            .enumerate()
            .filter(|&(i, _)| i % 3 == 0 && i as i32 > radius)
            .map(|(_, b)| b)
            .collect()
    } else {
        Vec::new()
    };
    let k = aim.floor().as_ivec2();
    let plus = [IVec2::ZERO, IVec2::X, -IVec2::X, IVec2::Y, -IVec2::Y].map(|d| k + d);
    let mut out = Vec::new();
    // The shadow: one block lower on the screen.
    for &b in dashes.iter().chain(&ring) {
        out.push((b - IVec2::Y, Part::Shadow, 0.45));
    }
    out.extend(inside.into_iter().map(|b| (b, Part::Path, 0.5)));
    out.extend(dashes.into_iter().map(|b| (b, Part::Dash, 1.0)));
    out.extend(ring.into_iter().map(|b| (b, Part::Ring, 1.0)));
    out.extend(plus.into_iter().map(|b| (b, Part::Path, 0.6)));
    Marker { blocks: out }
}

/// Whether a colour reads as about the same green as `sight` (hue close, clearly coloured).
pub fn greenish(c: Rgb, sight: Rgb) -> bool {
    let hue_sat = |c: Rgb| {
        let (hi, lo) = (c.0.max(c.1).max(c.2), c.0.min(c.1).min(c.2));
        let span = hi - lo;
        if span <= 1e-6 {
            return (0.0, 0.0);
        }
        let h = if hi == c.0 {
            ((c.1 - c.2) / span).rem_euclid(6.0)
        } else if hi == c.1 {
            (c.2 - c.0) / span + 2.0
        } else {
            (c.0 - c.1) / span + 4.0
        };
        (h * 60.0, span / hi)
    };
    let ((h, s), (sh, _)) = (hue_sat(c), hue_sat(sight));
    let d = (h - sh).abs();
    s > 0.4 && d.min(360.0 - d) < 35.0
}

/// The screen's block grid in the world: its origin (lower left corner of the window) and the
/// size of a block, mm.
pub fn grid(cam: &CamState, cell_mm: f32) -> (Vec2, f32) {
    let mm_per_px = cell_mm / cam.ppc;
    // (Where the camera really is: snapped to a pixel, shaken.)
    let origin = cam.shown - cam.window * 0.5 * mm_per_px;
    (origin, BLOCK_PX * cam.scale_factor * mm_per_px)
}

/// Draw the marker: white with a `sight` green ring, or all `miss` red when the shot would meet
/// something else first. Returns where its tag goes (world, mm) and what it says, on a miss.
pub fn draw(
    lines: &mut Shapes,
    cam: &CamState,
    cell_mm: f32,
    marker: &AimMarker,
    aim: Vec2,
    terrain: &[Terrain],
    [white, sight, miss]: [Rgb; 3],
) -> Option<(Vec2, String)> {
    let c = marker.contact?;
    let (origin, size) = grid(cam, cell_mm);
    let to_block = |p: Vec2| (p - origin) / size;
    let (entry, at) = (to_block(v2(c.entry)), to_block(v2(c.at)));
    let radius = marker
        .spread_mm
        .map_or(TIGHT, |s| ((s as f32 / size).round() as i32).max(TIGHT));
    let target = c.met.is_target();
    let colour = |part: Part| match part {
        Part::Shadow => Rgb(0.0, 0.0, 0.0),
        _ if !target => miss,
        Part::Ring => sight,
        Part::Dash | Part::Path => white,
    };
    let screen = (cam.window / (BLOCK_PX * cam.scale_factor))
        .ceil()
        .as_ivec2()
        + IVec2::ONE;
    for (b, part, alpha) in layout(entry, at, to_block(aim), radius, marker.march).blocks {
        if b.x < -1 || b.y < -1 || b.x > screen.x || b.y > screen.y {
            continue;
        }
        let rgb = colour(part);
        let col = Color::srgba(rgb.0, rgb.1, rgb.2, alpha)
            .to_linear()
            .to_f32_array();
        let lo = origin + b.as_vec2() * size;
        let corners = [
            lo,
            lo + Vec2::X * size,
            lo + Vec2::splat(size),
            lo + Vec2::Y * size,
        ];
        lines.quad(corners, [col; 4]);
    }
    let words = tag(c.met, terrain)?;
    Some((v2(c.at), words))
}

fn v2(p: overmatch_core::V2) -> Vec2 {
    Vec2::new(p.x as f32, p.y as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Pick;
    use crate::ui::act::{Act, Ctx};
    use crate::ui::world_for_tests;
    use bevy::ecs::system::RunSystemOnce;

    /// The marker is worked out again when what is in the way changes: here the plate it sits on
    /// is deleted.
    #[test]
    fn the_marker_follows_what_is_there() {
        let mut w = world_for_tests();
        w.init_resource::<Time<Real>>();
        w.init_resource::<AimMarker>();
        let mut range = w.resource_mut::<Range>();
        let middle = range.setup.plates[0].center;
        (range.gun.aim_x_mm, range.gun.aim_mm) = (middle.x, middle.y);
        range.solve_aim();
        // (Show the first picture.)
        for _ in 0..6000 {
            let mut player = w.resource_mut::<Player>();
            if player.scene.w > 0 {
                break;
            }
            let tick = crate::player::Tick {
                dt: 0.01,
                speed: 1.0,
                step: false,
            };
            player.advance(tick);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(w.resource::<Player>().scene.w > 0, "no picture shown");
        w.run_system_once(update).unwrap();
        let met = |w: &World| w.resource::<AimMarker>().contact.map(|c| c.met);
        assert!(
            matches!(met(&w), Some(Met::Plate { plate: 0, .. })),
            "{:?}",
            met(&w)
        );
        let plates = w.resource::<Range>().setup.plates.len();
        let was = w.resource::<AimMarker>().contact.unwrap();
        w.resource_mut::<Range>().selected = Some(Pick::Plate(0));
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Delete))
            .unwrap();
        assert_eq!(w.resource::<Range>().setup.plates.len(), plates - 1);
        // (The range is built again without it, and shown.)
        let before = w.resource::<Player>().scene.cells_version();
        for _ in 0..6000 {
            let mut player = w.resource_mut::<Player>();
            if player.scene.cells_version() != before {
                break;
            }
            let tick = crate::player::Tick {
                dt: 0.01,
                speed: 1.0,
                step: false,
            };
            player.advance(tick);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_ne!(
            w.resource::<Player>().scene.cells_version(),
            before,
            "not shown"
        );
        // (A picture that keeps changing is followed every so often.)
        w.resource_mut::<AimMarker>().since = FOLLOW_S;
        w.run_system_once(update).unwrap();
        let now = w.resource::<AimMarker>().contact.unwrap();
        assert!((now.at - was.at).len() > 1.0, "{was:?} then {now:?}");
    }

    /// From firing until all it set moving has come to rest, the marker works nothing out (it is
    /// hidden then); after that it is worked out again from what is left.
    #[test]
    fn the_marker_waits_while_a_shot_plays() {
        let mut w = world_for_tests();
        w.init_resource::<Time<Real>>();
        w.init_resource::<AimMarker>();
        let mut range = w.resource_mut::<Range>();
        let middle = range.setup.plates[0].center;
        (range.gun.aim_x_mm, range.gun.aim_mm) = (middle.x, middle.y);
        range.solve_aim();
        let tick = |w: &mut World| {
            let mut player = w.resource_mut::<Player>();
            player.advance(crate::player::Tick {
                dt: 0.01,
                speed: 1.0,
                step: false,
            });
            std::thread::sleep(std::time::Duration::from_millis(2));
        };
        for _ in 0..6000 {
            if w.resource::<Player>().ready() && w.resource::<Player>().scene.w > 0 {
                break;
            }
            tick(&mut w);
        }
        w.run_system_once(update).unwrap();
        let before = w.resource::<AimMarker>().contact.unwrap();
        w.run_system_once(|mut ctx: Ctx| ctx.run(Act::Fire))
            .unwrap();
        assert!(w.resource::<Player>().playing_shot());
        let mut frames = 0;
        loop {
            assert!(frames < 60_000, "the shot never comes to rest");
            tick(&mut w);
            if !w.resource::<Player>().playing_shot() {
                break;
            }
            w.run_system_once(update).unwrap();
            let aim = w.resource::<AimMarker>();
            assert!(aim.asked.is_none(), "worked out while the shot plays");
            assert_eq!(aim.contact.map(|c| c.at), Some(before.at));
            frames += 1;
        }
        assert!(frames > 10, "{frames}");
        w.run_system_once(update).unwrap();
        assert!(w.resource::<AimMarker>().asked.is_some());
    }

    #[test]
    fn the_marker_is_laid_out_in_blocks() {
        // A line along a row: every block on it, once.
        let line = blocks(Vec2::new(0.5, 0.5), Vec2::new(10.5, 0.5));
        assert_eq!(line.len(), 11);
        assert!(line.iter().all(|b| b.y == 0));
        // Three dashes on, two off, moving on one block per step toward the target.
        let on: Vec<bool> = (0..10).map(|i| lit(i, 0)).collect();
        assert_eq!(
            on,
            [
                true, false, false, true, true, true, false, false, true, true
            ]
        );
        let on1: Vec<bool> = (0..10).map(|i| lit(i, 1)).collect();
        assert_eq!(&on1[1..], &on[..9]);
        // The tight ring: blocks two away, and the middle.
        let r = ring(TIGHT);
        assert!(r.contains(&IVec2::ZERO) && r.contains(&IVec2::new(2, 0)));
        assert!(r.contains(&IVec2::new(-2, 1)) && !r.contains(&IVec2::new(1, 0)));
        assert!(!r.contains(&IVec2::new(2, 2)));
        // Laid out: the ring round where it meets, the plus at the aim, dotted between them.
        let m = layout(
            Vec2::new(0.5, 5.5),
            Vec2::new(40.5, 5.5),
            Vec2::new(60.5, 5.5),
            2,
            0,
        );
        let at = |b: IVec2| {
            m.blocks
                .iter()
                .filter(move |x| x.0 == b && x.1 != Part::Shadow)
        };
        assert!(at(IVec2::new(40, 5)).any(|x| x.1 == Part::Ring));
        assert!(at(IVec2::new(60, 5)).any(|x| x.2 == 0.6));
        assert!(at(IVec2::new(61, 5)).count() == 1 && at(IVec2::new(60, 6)).count() == 1);
        let dots: Vec<i32> = m
            .blocks
            .iter()
            .filter(|x| x.2 == 0.5)
            .map(|x| x.0.x)
            .collect();
        assert_eq!(dots, [43, 46, 49, 52, 55, 58]);
        // Each dash and ring block has its shadow one block lower.
        let shadows = m.blocks.iter().filter(|x| x.1 == Part::Shadow).count();
        let lit_blocks = m.blocks.iter().filter(|x| x.2 == 1.0).count();
        assert_eq!(shadows, lit_blocks);
        assert!(
            m.blocks
                .iter()
                .any(|x| x.1 == Part::Shadow && x.0 == IVec2::new(40, 4))
        );
        // The dashes stop a few blocks short of the ring: it stands alone.
        let dashes = m.blocks.iter().filter(|x| x.1 == Part::Dash);
        let last = dashes.map(|x| x.0.x).max().unwrap();
        assert!(last <= 40 - 2 - 3, "{last}");
        // An aim point short of where it meets something has no path on.
        let short = layout(
            Vec2::new(0.5, 5.5),
            Vec2::new(40.5, 5.5),
            Vec2::new(30.5, 5.5),
            2,
            0,
        );
        assert!(!short.blocks.iter().any(|x| x.2 == 0.5));
    }

    /// The ring is sight green, except in a view whose colours have a green like it.
    #[test]
    fn the_ring_is_white_where_a_view_is_green() {
        let pal = crate::palette::Palettes::embedded();
        let file = &pal.file;
        let sight = file.ui.sight;
        assert!(greenish(sight, sight));
        assert!(!greenish(file.ui.white, sight));
        assert!(!greenish(file.ui.miss, sight));
        // (The armor view's ramp starts in greens.)
        assert!(file.ramps.armor.iter().any(|&c| greenish(c, sight)));
        assert!(!file.ramps.temperature.iter().any(|&c| greenish(c, sight)));
    }

    #[test]
    fn a_miss_says_what_takes_the_hit() {
        let t = [
            Terrain::berm("soil", 0.0, 1000.0, 500.0, 200.0),
            Terrain::Sandbags {
                at: overmatch_core::V2::new(0.0, 0.0),
                across: 3,
                high: 2,
            },
        ];
        let hit = |piece| Met::Terrain { piece, material: 3 };
        assert_eq!(
            tag(
                Met::Tank {
                    tank: 0,
                    material: 2
                },
                &t
            ),
            None
        );
        assert_eq!(
            tag(
                Met::Plate {
                    plate: 1,
                    material: 2
                },
                &t
            ),
            None
        );
        assert_eq!(tag(Met::Dummy { dummy: 0 }, &t), None);
        assert_eq!(
            tag(hit(Some(0)), &t).unwrap(),
            "Hits the berm · move the aim up"
        );
        assert_eq!(
            tag(hit(Some(1)), &t).unwrap(),
            "Hits the sandbags · move the aim up"
        );
        assert_eq!(tag(hit(None), &t).unwrap(), "Hits rubble · move the aim up");
        assert_eq!(
            tag(Met::Loose { material: 2 }, &t).unwrap(),
            "Hits a loose piece · move the aim up"
        );
        assert_eq!(
            tag(Met::Ground, &t).unwrap(),
            "Hits the ground · move the aim up"
        );
        assert!(tag(Met::Nothing, &t).is_some());
    }
}
