//! Pixel rendering: colours of cells, the moving bodies and debris (a per-frame
//! vertex-coloured mesh drawn at screen resolution), and the camera. The cell grid itself is
//! painted in `canvas`.

use crate::canvas::Canvas;
use crate::palette::{Band, Ground, MatCols, Palettes, Pattern};
use crate::player::Player;
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::ScalingMode;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::sprite::Anchor;
use bevy::sprite_render::AlphaMode2d;
use overmatch_core::debris::DebrisKind;
use overmatch_core::recording::{CellLook, heat_kelvin, stress_mpa};
use overmatch_core::shell::ShellCell;
use overmatch_core::tank::{ModuleKind, Origin, Solid, owner};
use overmatch_core::{Body, GameData};

pub type C3 = [f32; 3];

/// Palette colours the painter needs this frame (linear), with the data views' steps laid
/// out for every stored stress and heat value.
pub struct Look {
    pub mats: Vec<MatCols>,
    pub bg: C3,
    pub bg_line: C3,
    /// By stress code (as u8); none below the first step.
    stress: Vec<Option<C3>>,
    /// By heat code.
    temperature: Vec<Option<C3>>,
    glow: Vec<C3>,
    pub armor: Vec<C3>,
    other: C3,
    spall: C3,
    /// Cut armor's bright edge where it meets the air outside.
    pub cut_edge: C3,
    /// By how whole a cell still is; none if it is.
    damage: Vec<Option<C3>>,
    pub gone: C3,
}

impl Look {
    pub fn new(pal: &Palettes, data: &GameData) -> Self {
        let p = pal.cur();
        let r = &pal.file.ramps;
        let step = |ramp: &[crate::palette::Rgb], thr: &[f32], v: f32| {
            let l = level(thr, v).checked_sub(1)?;
            Some(ramp[l.min(ramp.len() - 1)].lin())
        };
        let stress = |c: u8| {
            let p = stress_mpa(c as i8);
            let ramp = if p > 0.0 { &r.compression } else { &r.tension };
            step(ramp, &STRESS_THR, p.abs())
        };
        Look {
            mats: pal.mat_cols(data),
            bg: p.background.lin(),
            bg_line: p.grid_line.lin(),
            stress: (0..=255).map(stress).collect(),
            temperature: (0..=255)
                .map(|c| step(&r.temperature, &TEMP_THR, heat_kelvin(c)))
                .collect(),
            glow: (0..=255).map(|c| glow(heat_kelvin(c))).collect(),
            armor: r.armor.iter().map(|c| c.lin()).collect(),
            other: r.other.lin(),
            spall: pal.file.scene.spall.lin(),
            cut_edge: pal.file.scene.cut_edge.lin(),
            damage: (0..=255)
                .map(|sound| {
                    let step = damage_step(1.0 - sound as f32 / 255.0, r.damage.len())?;
                    Some(r.damage[step].lin())
                })
                .collect(),
            gone: r.gone.lin(),
        }
    }
    #[inline]
    pub fn mat(&self, m: overmatch_core::MatId) -> &MatCols {
        &self.mats[(m as usize).min(self.mats.len() - 1)]
    }
    /// What a material looks like in a data view where it shows nothing.
    fn idle(&self, m: overmatch_core::MatId) -> C3 {
        scale(self.mat(m).dark, 0.5)
    }
    /// What a cell of it looks like in the Damage view.
    fn damage(&self, m: overmatch_core::MatId, sound: f32) -> C3 {
        let whole = (sound.clamp(0.0, 1.0) * 255.0).round() as usize;
        self.damage[whole].unwrap_or_else(|| self.idle(m))
    }
    fn stress(&self, m: overmatch_core::MatId, mpa: f32) -> C3 {
        let code = overmatch_core::recording::stress_code(mpa) as u8;
        self.stress[code as usize].unwrap_or_else(|| self.idle(m))
    }
    fn temperature(&self, m: overmatch_core::MatId, kelvin: f32) -> C3 {
        let code = overmatch_core::recording::heat_code(kelvin);
        self.temperature[code as usize].unwrap_or_else(|| self.idle(m))
    }
}
/// The step of the Damage view's ramp for a cell that has lost this share of itself; none for one
/// that is as good as new.
pub fn damage_step(lost: f32, steps: usize) -> Option<usize> {
    (lost > 0.02).then(|| ((lost * steps as f32) as usize).min(steps - 1))
}

#[inline]
pub fn mix(a: C3, b: C3, t: f32) -> C3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
#[inline]
pub fn scale(a: C3, s: f32) -> C3 {
    [a[0] * s, a[1] * s, a[2] * s]
}
#[inline]
pub fn hash(i: usize, j: usize) -> f32 {
    let mut h = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// A cut face of armor: the material's colour as sliced metal (brighter than its surface, its own
/// grain kept) with a diagonal hatch fixed to the grid. Visual only. (A material with a tile is cut
/// as its tile shows it.)
#[inline]
pub fn cut(c: &MatCols, i: usize, j: usize) -> C3 {
    if c.tile.is_some() {
        return texture(c, i, j);
    }
    let face = mix(texture(c, i, j), c.light, CUT_LIGHT);
    if (i + j).is_multiple_of(HATCH) {
        mix(face, c.dark, CUT_HATCH)
    } else {
        face
    }
}

/// How much brighter a cut face is than the material, how dark its hatch lines and how far apart
/// (cells), and how bright its outer edge.
const CUT_LIGHT: f32 = 0.25;
const CUT_HATCH: f32 = 0.3;
const HATCH: usize = 4;
pub const CUT_EDGE: f32 = 0.55;

/// A material's colour at cell (i, j) (j up), before light, wear and heat: its tile, a cell to a
/// block, or else its pattern.
#[inline]
pub fn texture(c: &MatCols, i: usize, j: usize) -> C3 {
    if let Some(t) = &c.tile {
        return t.color(i as i64, -(j as i64), Band::Plain, false);
    }
    let fine = hash(i, j);
    let v = match c.pattern {
        Pattern::Grain => fine,
        // (Each column's streaks start at their own height.)
        Pattern::Rolled => 0.7 * hash(i, (j + i * 5 % 7) / 7) + 0.3 * fine,
        Pattern::Cast if fine < -0.86 => -1.0,
        Pattern::Cast => 0.6 * hash(i / 3, j / 3) + 0.4 * fine,
        Pattern::Tiles => {
            let row = j / 8;
            let seam = j.is_multiple_of(8) || (i + row % 2 * 6).is_multiple_of(12);
            if seam { -1.0 } else { 0.35 * fine }
        }
        Pattern::Weave => {
            let over = (i / 2 + j / 2).is_multiple_of(2);
            0.3 * fine + if over { 0.6 } else { -0.6 }
        }
    };
    mix(
        c.base,
        if v < 0.0 { c.dark } else { c.light },
        v.abs() * c.amount,
    )
}

/// A glowing surface loses its own colour: even a pale one turns red, not pink.
#[inline]
fn heated(surface: C3, glow: C3) -> C3 {
    scale(surface, (1.0 - 1.6 * glow[0]).max(0.0))
}

const STRESS_THR: [f32; 9] = [2.0, 10.0, 30.0, 80.0, 150.0, 300.0, 600.0, 1200.0, 2500.0];
const TEMP_THR: [f32; 9] = [
    305.0, 340.0, 400.0, 500.0, 620.0, 780.0, 950.0, 1150.0, 1400.0,
];
const ARMOR_THR: [f32; 9] = [15.0, 30.0, 50.0, 75.0, 100.0, 140.0, 190.0, 250.0, 330.0];

/// Below this nothing glows (K).
pub const GLOW_MIN_K: f32 = 750.0;
/// White heat (about where steel melts), K.
const GLOW_WHITE_K: f32 = 1800.0;

/// Incandescence of hot material (linear; past about 1300 K it exceeds 1 and blooms).
/// A smooth ramp, no cut-off: a faint dull red from about 800 K (the Draper point),
/// cherry red near 1000 K, orange near 1300 K, yellow near 1550 K and white near
/// melting.
pub fn glow(temp: f32) -> C3 {
    if temp <= GLOW_MIN_K {
        return [0.0; 3];
    }
    let t = ((temp - GLOW_MIN_K) / (GLOW_WHITE_K - GLOW_MIN_K)).min(1.2);
    const STOPS: [(f32, C3); 5] = [
        (0.0, [0.30, 0.02, 0.0]),
        (0.25, [0.80, 0.07, 0.01]),
        (0.5, [1.0, 0.32, 0.04]),
        (0.75, [1.0, 0.62, 0.22]),
        (1.0, [1.0, 0.92, 0.78]),
    ];
    let mut c = STOPS[4].1;
    for w in STOPS.windows(2) {
        if t < w[1].0 {
            c = mix(w[0].1, w[1].1, (t - w[0].0) / (w[1].0 - w[0].0));
            break;
        }
    }
    scale(c, 3.5 * t.powf(1.2))
}

fn level(thr: &[f32], v: f32) -> usize {
    thr.iter().take_while(|&&t| v >= t).count()
}

/// A surface colour in the given light. Lit surfaces stay at or below 1 whatever shines on
/// them (keeping their hue), so that only what glows itself blooms.
#[inline]
pub fn lit(c: C3, light: C3) -> C3 {
    let v = [c[0] * light[0], c[1] * light[1], c[2] * light[2]];
    let top = v[0].max(v[1]).max(v[2]);
    if top > 1.0 { scale(v, 1.0 / top) } else { v }
}

#[derive(Resource)]
pub struct BodyMesh(pub Handle<Mesh>);

/// Blood on plates and floor (see `dolls`).
#[derive(Resource)]
pub struct BloodMesh(pub Handle<Mesh>);

/// Lines over the plates but under the bodies (see `overlay`).
#[derive(Resource)]
pub struct LineMesh(pub Handle<Mesh>);

#[derive(Resource)]
pub struct CamState {
    /// The player's own zoom, physical pixels per mm, and place, mm. Once they are set, nothing
    /// but the player changes them (`automatic` gives them up).
    pub zoom: Option<f32>,
    pub center: Option<Vec2>,
    /// The player has moved the picture, so it does not follow the shell.
    pub panned: bool,
    /// What is on screen: physical pixels per cell (a whole number, or 1/2, 1/4 or 1/8), and the
    /// middle, mm.
    pub ppc: f32,
    pub at: Vec2,
    /// Where the camera really is, mm: `at` shaken and snapped to a physical pixel.
    pub shown: Vec2,
    pub fit_ppc: f32,
    pub scale_factor: f32,
    /// Size of the window, physical pixels.
    pub window: Vec2,
    /// What the camera shows when it is not told otherwise: so much of the range from its lower
    /// left corner, mm, and the middle of that view.
    pub view: Vec2,
    pub home: Vec2,
}

impl Default for CamState {
    fn default() -> Self {
        CamState {
            zoom: None,
            center: None,
            panned: false,
            ppc: 4.0,
            at: Vec2::ZERO,
            shown: Vec2::ZERO,
            fit_ppc: 4.0,
            scale_factor: 1.0,
            window: Vec2::new(1440.0, 860.0),
            view: VIEWS[0],
            home: Vec2::ZERO,
        }
    }
}

/// The closest and the furthest the player can look, pixels per cell.
const CLOSEST: f32 = 40.0;
const FURTHEST: f32 = 0.125;

/// The nearest scale at which cells fall on whole pixels, or whole groups of cells on one.
pub fn whole_scale(ppc: f32) -> f32 {
    if ppc >= 0.75 {
        ppc.round().clamp(1.0, CLOSEST)
    } else {
        2f32.powf(ppc.log2().round()).max(FURTHEST)
    }
}

/// The scale `steps` further in (or out).
pub fn zoomed(ppc: f32, steps: i32) -> f32 {
    let mut v = ppc;
    for _ in 0..steps.abs() {
        v = match (steps > 0, v) {
            (true, v) if v < 1.0 => v * 2.0,
            (true, v) => v + 1.0,
            (false, v) if v <= 1.0 => v * 0.5,
            (false, v) => v - 1.0,
        };
    }
    v.clamp(FURTHEST, CLOSEST)
}

impl CamState {
    /// Back to automatic framing.
    pub fn automatic(&mut self) {
        (self.zoom, self.center, self.panned) = (None, None, false);
    }

    /// Cells along one texel of the canvas: 1, or as many as fall on one pixel.
    pub fn cells_per_texel(&self) -> usize {
        (1.0 / self.ppc).round().max(1.0) as usize
    }

    /// The player zooms, with the point `about` staying where it is.
    pub fn zoom_to(&mut self, ppc: f32, about: Vec2, cell_mm: f32) {
        let (old, new) = (self.ppc, whole_scale(ppc));
        if new != old {
            self.at = about - (about - self.at) * (old / new);
            self.center = Some(self.at);
            self.zoom = Some(new / cell_mm);
            self.ppc = new;
        }
    }

    /// The player moves the picture by so many physical pixels, right and down.
    pub fn pan(&mut self, px: Vec2, cell_mm: f32) {
        if px == Vec2::ZERO {
            return;
        }
        self.at += Vec2::new(-px.x, px.y) * cell_mm / self.ppc;
        self.center = Some(self.at);
        self.zoom.get_or_insert(self.ppc / cell_mm);
        self.panned = true;
    }

    /// Where to look next. Left to itself the camera shows the range, or the place a replay is
    /// about; `shell` is what it follows, if it is to.
    fn look(&mut self, cell_mm: f32, replay: Option<Vec2>, shell: Option<Vec2>) {
        let fit = self.fit_ppc;
        let free = self.zoom.is_none() && self.center.is_none();
        (self.ppc, self.at) = match replay {
            // Impact camera: 4-8 screen pixels per cell around the impact.
            Some(place) if free => (fit.max(6.0), place),
            _ => {
                let ppc = self.zoom.map_or(fit, |z| whole_scale(z * cell_mm));
                let shell = shell.filter(|_| ppc > fit && !self.panned);
                (ppc, shell.or(self.center).unwrap_or(self.home))
            }
        };
    }
}

/// How much of the range the camera shows by itself: enough for plates, for a crew behind them,
/// for a vehicle, or all of it.
const VIEWS: [Vec2; 3] = [
    Vec2::new(1600.0, 900.0),
    Vec2::new(2400.0, 2000.0),
    Vec2::new(7200.0, 3200.0),
];

/// The smallest view that has everything in it.
fn home_view(range: &Range) -> Vec2 {
    let mut far = Vec2::ZERO;
    for p in &range.setup.plates {
        far = far.max(v2(p.shape().bbox().1));
    }
    if let Some((p, _)) = range.entry() {
        far.y = far.y.max(p.y as f32);
    }
    for (t, spec) in range.setup.tanks.iter().enumerate() {
        let top = range.section(t).and_then(|s| s.bounds());
        far = far.max(top.map_or(Vec2::ZERO, |(_, hi)| v2(spec.at + hi)));
    }
    for d in &range.setup.dummies {
        // (Room for one standing, wherever its feet are.)
        far = far.max(v2(d.at) + Vec2::new(0.0, 1900.0)).max(VIEWS[1]);
    }
    let fits = |v: &Vec2| far.x <= v.x && far.y <= v.y;
    let all = Vec2::new(range.params.window_w_mm, range.params.window_h_mm);
    VIEWS.into_iter().find(fits).unwrap_or(all)
}

/// Depths of the layers over the plates (which are at 0): blood, lines, crew dummies, then
/// bodies and debris, so no outline or aim line crosses a shell.
const BLOOD_Z: f32 = 1.0;
const LINES_Z: f32 = 2.0;
pub const DOLLS_Z: f32 = 3.0;
const BODIES_Z: f32 = 5.0;
const _: () = assert!(BLOOD_Z < LINES_Z && LINES_Z < DOLLS_Z && DOLLS_Z + 1.5 < BODIES_Z);

/// Coloured quads that make up one layer.
#[derive(Default)]
pub struct Shapes {
    pos: Vec<[f32; 3]>,
    col: Vec<[f32; 4]>,
    idx: Vec<u32>,
}

impl Shapes {
    pub fn disc(&mut self, c: Vec2, r: f32, color: Color) {
        const N: usize = 20;
        let col = color.to_linear().to_f32_array();
        let at = |k: usize| c + Vec2::from_angle(k as f32 / N as f32 * std::f32::consts::TAU) * r;
        for k in (0..N).step_by(2) {
            self.quad([c, at(k), at(k + 1), at(k + 2)], [col; 4]);
        }
    }

    pub fn quad(&mut self, corners: [Vec2; 4], colors: [[f32; 4]; 4]) {
        let base = self.pos.len() as u32;
        self.pos.extend(corners.map(|p| [p.x, p.y, 0.0]));
        self.col.extend(colors);
        self.idx
            .extend([0, 1, 2, 0, 2, 3].map(|corner| base + corner));
    }

    /// A line `width` wide from `a` to `b`, with square ends that close corners.
    pub fn line(&mut self, (a, ca): (Vec2, Color), (b, cb): (Vec2, Color), width: f32) {
        let along = (b - a).normalize_or_zero() * (0.5 * width);
        let side = along.perp();
        let (a, b) = (a - along, b + along);
        let [ca, cb] = [ca, cb].map(|c| c.to_linear().to_f32_array());
        self.quad([a - side, b - side, b + side, a + side], [ca, cb, cb, ca]);
    }

    fn fill(mut self, mesh: &mut Mesh) {
        // (A mesh cannot be empty.)
        if self.idx.is_empty() {
            self.quad([Vec2::ZERO; 4], [[0.0; 4]; 4]);
        }
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.pos);
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, self.col);
        mesh.insert_indices(Indices::U32(self.idx));
    }

    pub fn mesh(self) -> Mesh {
        let mut mesh = Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        );
        self.fill(&mut mesh);
        mesh
    }

    /// Show these shapes in the layer drawn from `mesh`.
    pub fn show(self, meshes: &mut Assets<Mesh>, mesh: &Handle<Mesh>) {
        if let Some(mut m) = meshes.get_mut(mesh) {
            self.fill(&mut m);
        }
    }
}

pub fn setup(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    commands.spawn((
        Camera2d,
        Camera {
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        bevy::camera::Hdr,
        bevy::core_pipeline::tonemapping::Tonemapping::None,
        bevy::post_process::bloom::Bloom {
            intensity: 0.22,
            prefilter: bevy::post_process::bloom::BloomPrefilter {
                threshold: 1.0,
                threshold_softness: 0.15,
            },
            ..bevy::post_process::bloom::Bloom::NATURAL
        },
        Projection::Orthographic(OrthographicProjection {
            scaling_mode: ScalingMode::WindowSize,
            ..OrthographicProjection::default_2d()
        }),
    ));
    // Ground below the window.
    commands.spawn((
        Sprite {
            color: Color::BLACK,
            custom_size: Some(Vec2::new(60000.0, 300.0)),
            ..default()
        },
        Anchor::TOP_CENTER,
        Transform::from_xyz(6000.0, 0.0, -1.0),
        Ground,
    ));
    let mut layer = |z: f32| {
        let mesh = meshes.add(Shapes::default().mesh());
        commands.spawn((
            Mesh2d(mesh.clone()),
            MeshMaterial2d(materials.add(ColorMaterial {
                color: Color::WHITE,
                alpha_mode: AlphaMode2d::Blend,
                ..default()
            })),
            Transform::from_xyz(0.0, 0.0, z),
            NoFrustumCulling,
        ));
        mesh
    };
    let (lines, bodies) = (layer(LINES_Z), layer(BODIES_Z));
    let blood = layer(BLOOD_Z);
    commands.insert_resource(BloodMesh(blood));
    commands.insert_resource(LineMesh(lines));
    commands.insert_resource(BodyMesh(bodies));
    commands.init_resource::<CamState>();
}

/// Is a cell drawn as cracked? Each cell gives way at its own amount of damage, so worse damage
/// shows as more cracked cells. (Darkening every cell by its damage put a soft grey disc round
/// a nose in the plate, where the metal is squeezed but whole, and it read as a shadow.)
fn cracked(sound: f32, i: usize, j: usize) -> bool {
    1.0 - sound > 0.6 + 0.3 * hash(i * 5 + 2, j * 11 + 7)
}

/// The step of the armor view's ramp for an effective thickness, mm.
pub fn armor_level(mm: f32) -> usize {
    level(&ARMOR_THR, mm)
}

/// Where nothing is: the background with a line every 100 mm.
#[inline]
pub fn air(look: &Look, cell: f32, i: usize, j: usize) -> C3 {
    let line = ((i as f32 * cell) % 100.0) < cell || ((j as f32 * cell) % 100.0) < cell;
    if line { look.bg_line } else { look.bg }
}

/// Where a cell lies in its part, for its tile in the Normal view (see `canvas::Painter::place`):
/// its display block (y down), and whether it is on the part's outline, on cut armor's bright
/// edge to the air outside, in the band under the part's top edge or over its bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub x: i64,
    pub y: i64,
    pub band: Band,
    pub outline: bool,
    pub bright: bool,
    pub top: bool,
    /// What the part paints on itself (see `Inner`).
    pub inner: Inner,
    /// On its outline next to air.
    pub open: bool,
    /// On a racked round's outline: that round's paint (`RackPaint`).
    pub paint: Option<C3>,
}

/// Inner structure painted on a part of one material (rule 5 of the cutaway), bound to its cells in
/// whole display blocks, so it goes with them as they are destroyed. Visual only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Inner {
    #[default]
    None,
    /// A radiator's fins: dark lines up and down.
    Fins,
    /// A radio's face: rows of small light dials.
    Dials,
    /// A breech's block and recoil cylinders: seams along it, with a rivet now and then.
    Seams,
    /// An ammo rack: its shots' outlines carry their round's paint (`RackPaint`; `Tile::stowed`
    /// for a round the tank does not name).
    Rack,
}

impl Inner {
    /// The pattern a module paints on itself.
    pub fn of(kind: ModuleKind) -> Inner {
        match kind {
            ModuleKind::Radiator => Inner::Fins,
            ModuleKind::Radio => Inner::Dials,
            ModuleKind::Breech => Inner::Seams,
            ModuleKind::AmmoRack => Inner::Rack,
            _ => Inner::None,
        }
    }
}

/// The paint of the rounds in the tanks' racks (Rounds board): each shot laid as `fill_racks` lays
/// it, in its named round's colour code of its nation and era (decision 18, modules.ron's
/// `rounds.codes`). Visual only.
#[derive(Clone, Debug, Default)]
pub struct RackPaint {
    shots: Vec<RackShot>,
}

#[derive(Clone, Debug)]
struct RackShot {
    /// Its nose, and along it toward the base (unit), in the grid's frame, mm.
    nose: overmatch_core::V2,
    dir: overmatch_core::V2,
    len: f64,
    half: f64,
    /// Its box round it, mm.
    lo: overmatch_core::V2,
    hi: overmatch_core::V2,
    /// Its paint, mm from its base (the last band that covers a place wins).
    bands: Vec<(f64, f64, C3)>,
    /// What its body is made of: only those cells wear the paint (a filler or core in its skin
    /// keeps its own outline).
    body: Option<overmatch_core::MatId>,
}

impl RackPaint {
    pub fn of(range: &Range) -> Self {
        Self::of_tanks(&range.data, &range.setup.tanks)
    }

    /// For `tanks` as placed on the range.
    pub fn of_tanks(data: &GameData, tanks: &[overmatch_core::TankSpec]) -> Self {
        let mut shots = Vec::new();
        for spec in tanks {
            let Some(def) = data.tank(&spec.tank) else {
                continue;
            };
            let calibre = def.calibre().unwrap_or(data.modules.rounds.calibre_mm);
            let section = def.section(spec.facing);
            let (stowed, _) = overmatch_core::modules::stowed(data, section, spec.at, calibre);
            for s in stowed {
                let c = s.shot;
                let (nose, end) = ((c[0] + c[3]) * 0.5, (c[1] + c[2]) * 0.5);
                let len = (end - nose).len();
                let Some(id) = s.round.as_deref().filter(|_| len > 0.0) else {
                    continue;
                };
                let Some(paint) = data.modules.rounds.named_paint(id, len) else {
                    continue;
                };
                let kinds = &data.modules.rounds.kinds;
                let body = (kinds.iter().find(|d| d.kind == s.kind))
                    .and_then(|d| data.material_id(&d.body));
                let bands = paint
                    .iter()
                    .map(|b| {
                        let (r, g, bl) = b.colour;
                        (b.from_mm, b.to_mm, crate::palette::Rgb(r, g, bl).lin())
                    })
                    .collect();
                let xs = c.map(|p| p.x);
                let ys = c.map(|p| p.y);
                let min = |v: [f64; 4]| v.into_iter().fold(f64::MAX, f64::min);
                let max = |v: [f64; 4]| v.into_iter().fold(f64::MIN, f64::max);
                shots.push(RackShot {
                    nose,
                    dir: (end - nose) * (1.0 / len),
                    len,
                    half: 0.5 * (c[0] - c[3]).len(),
                    lo: overmatch_core::V2::new(min(xs), min(ys)),
                    hi: overmatch_core::V2::new(max(xs), max(ys)),
                    bands,
                    body,
                });
            }
        }
        RackPaint { shots }
    }

    /// The paint of the racked round whose shot's outer skin, `skin` mm deep at its sides and nose,
    /// holds the point `p` (a cell's middle, the grid's frame, mm), if any, for a cell of `mat`:
    /// only the shot's body wears it, so its filler or core keeps its own outline. (A shot fills
    /// its box as `fill_racks` lays it.)
    pub fn at(&self, p: overmatch_core::V2, skin: f64, mat: overmatch_core::MatId) -> Option<C3> {
        let (s, u) = self.shots.iter().find_map(|s| {
            if p.x < s.lo.x || p.x > s.hi.x || p.y < s.lo.y || p.y > s.hi.y {
                return None;
            }
            if s.body.is_some_and(|b| b != mat) {
                return None;
            }
            let d = p - s.nose;
            let (u, v) = (d.dot(s.dir), d.dot(s.dir.perp()).abs());
            let inside = (0.0..s.len).contains(&u) && v < s.half;
            (inside && (v >= s.half - skin || u < skin)).then_some((s, u))
        })?;
        let a = s.len - u;
        s.bands
            .iter()
            .rev()
            .find(|b| a >= b.0 && a <= b.1)
            .or(s.bands.first())
            .map(|b| b.2)
    }
}

/// The patterns the tanks' modules paint on themselves, by owner (none for plates and armor).
pub fn patterns(range: &Range) -> Owners<Inner> {
    let tank = |t: usize| {
        let Some(section) = range.section(t) else {
            return Vec::new();
        };
        let of = |s: &Solid| match s.from {
            Origin::Module(m) => {
                Some(Inner::of(section.modules[m].kind)).filter(|&p| p != Inner::None)
            }
            Origin::Armor(_) => None,
        };
        section.solids(&range.data).iter().map(of).collect()
    };
    Owners {
        plates: Vec::new(),
        tanks: (0..range.setup.tanks.len()).map(tank).collect(),
    }
}

/// A tiled cell as the cutaway draws it (CutawaySpec, MaterialTiles): cut armor's bright edge to
/// the air outside, else the outline in a darker shade of its own colour, else its tile in its band.
#[inline]
pub fn tiled(look: &Look, t: &crate::palette::TileCols, p: Place) -> C3 {
    if p.bright {
        look.cut_edge
    } else if p.outline {
        match (p.inner, p.paint, t.stowed) {
            (_, Some(paint), _) => paint,
            (Inner::Rack, None, Some(paint)) if p.open => paint,
            _ => t.outline,
        }
    } else {
        let plain = t.color(p.x, p.y, p.band, p.top);
        let (x, y) = (p.x.rem_euclid(12), p.y.rem_euclid(12));
        let dark = || mix(plain, t.outline, 0.6);
        let light = || t.color(p.x, p.y, Band::Lit, p.top);
        match p.inner {
            Inner::None => plain,
            Inner::Fins if x % 2 == 0 => dark(),
            Inner::Dials if x % 4 == 1 && y % 4 == 1 => light(),
            Inner::Dials if x % 4 == 2 && y % 4 == 1 => dark(),
            Inner::Seams if y % 6 == 0 => dark(),
            Inner::Seams if x == 3 && y % 6 == 3 => light(),
            _ => plain,
        }
    }
}

/// Surface colour and glow of a tiled cell in the Normal view, at `p` in its part.
fn tiled_cell(
    look: &Look,
    (t, p): (&crate::palette::TileCols, Place),
    (c, heat): (CellLook, u8),
    i: usize,
    j: usize,
) -> (C3, C3) {
    let pal = look.mat(c.mat);
    let cov = c.cover().clamp(0.35, 1.0);
    let mut rgb = tiled(look, t, p);
    // (Bent and broken surfaces still catch the light by their normals.)
    if c.sound() < 1.0
        && let Some((nx, ny)) = c.normal()
    {
        let l = -0.55 * nx + 0.83 * ny;
        rgb = if l > 0.0 {
            mix(rgb, pal.light, l * 0.4)
        } else {
            mix(rgb, pal.dark, -l * 0.45)
        };
    }
    if cracked(c.sound(), i, j) {
        let crack = if hash(j * 7 + 3, i * 13 + 1) > 0.2 {
            0.25
        } else {
            0.5
        };
        rgb = mix(scale(pal.dark, crack), rgb, 0.5 * c.sound());
    }
    let glow = look.glow[heat as usize];
    (heated(mix(look.bg, rgb, cov), glow), glow)
}

/// Surface colour and glow of a grid cell that looks like `c`, with these stress and heat
/// codes; in the Normal view, where it lies in its part, if that is known.
#[allow(clippy::too_many_arguments)]
pub fn cell_colors(
    look: &Look,
    view: View,
    armor: &Owners<C3>,
    (c, stress, heat): (CellLook, i8, u8),
    cell: f32,
    i: usize,
    j: usize,
    place: Option<Place>,
) -> (C3, C3) {
    const NONE: C3 = [0.0; 3];
    if c.mat == overmatch_core::AIR {
        return (air(look, cell, i, j), NONE);
    }
    let cov = c.cover().clamp(0.35, 1.0);
    match view {
        View::Normal => {
            let pal = look.mat(c.mat);
            if let (Some(t), Some(p)) = (&pal.tile, place) {
                return tiled_cell(look, (t, p), (c, heat), i, j);
            }
            let (dark, light) = (pal.dark, pal.light);
            // Armor that is still whole is drawn as cut (in this view `armor` marks it).
            let whole = c.sound() >= 1.0 && armor.get(c.owner).is_some();
            let mut rgb = if whole {
                cut(pal, i, j)
            } else {
                texture(pal, i, j)
            };
            if !whole && let Some((nx, ny)) = c.normal() {
                let l = -0.55 * nx + 0.83 * ny;
                rgb = if l > 0.0 {
                    mix(rgb, light, l * 0.55)
                } else {
                    mix(rgb, dark, -l * 0.6)
                };
            }
            if cracked(c.sound(), i, j) {
                let crack = if hash(j * 7 + 3, i * 13 + 1) > 0.2 {
                    0.25
                } else {
                    0.5
                };
                rgb = mix(scale(dark, crack), rgb, 0.5 * c.sound());
            }
            let glow = look.glow[heat as usize];
            (heated(mix(look.bg, rgb, cov), glow), glow)
        }
        View::Stress => {
            let rgb = look.stress[stress as u8 as usize].unwrap_or_else(|| look.idle(c.mat));
            (mix(look.bg, rgb, cov), NONE)
        }
        View::Temperature => {
            let rgb = look.temperature[heat as usize].unwrap_or_else(|| look.idle(c.mat));
            (mix(look.bg, rgb, cov), NONE)
        }
        View::Armor => {
            let rgb = armor.get(c.owner).copied().unwrap_or(look.other);
            let n = 1.0 + hash(i, j) * 0.06;
            (mix(look.bg, scale(rgb, n), cov), NONE)
        }
        View::Damage => (mix(look.bg, look.damage(c.mat, c.sound()), cov), NONE),
    }
}

/// Something for every plate and every piece of a tank's armor, by the owner numbers of cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Owners<T> {
    pub plates: Vec<T>,
    /// For each tank, by its solids. (None: not armor.)
    pub tanks: Vec<Vec<Option<T>>>,
}

impl<T> Owners<T> {
    pub fn get(&self, number: u16) -> Option<&T> {
        if let Some((t, n)) = owner::tank(number) {
            return self.tanks.get(t)?.get(n)?.as_ref();
        }
        self.plates.get(owner::plate(number)?)
    }

    pub fn map<U>(&self, f: impl Fn(&T) -> U) -> Owners<U> {
        let tank = |t: &Vec<Option<T>>| t.iter().map(|v| v.as_ref().map(&f)).collect();
        Owners {
            plates: self.plates.iter().map(&f).collect(),
            tanks: self.tanks.iter().map(tank).collect(),
        }
    }
}

/// Every plate and every piece of a tank's armor (not its modules), for drawing them as cut.
pub fn shells(range: &Range) -> Owners<C3> {
    let tank = |t: usize| {
        let Some(section) = range.section(t) else {
            return Vec::new();
        };
        let of = |s: &Solid| matches!(s.from, Origin::Armor(_)).then_some([0.0; 3]);
        section.solids(&range.data).iter().map(of).collect()
    };
    Owners {
        plates: vec![[0.0; 3]; range.setup.plates.len()],
        tanks: (0..range.setup.tanks.len()).map(tank).collect(),
    }
}

/// Effective thickness of every plate and piece of armor for the shot as it is aimed, mm.
pub fn effective(range: &Range) -> Owners<f32> {
    let dir = range.shot_dir();
    let tank = |t: usize| {
        let Some(section) = range.section(t) else {
            return Vec::new();
        };
        let pieces = section.armor.iter();
        let mm: Vec<f32> = pieces
            .map(|p| p.effective_mm(&range.data, dir) as f32)
            .collect();
        let of = |s: &Solid| match s.from {
            Origin::Armor(i) => Some(mm[i]),
            Origin::Module(_) => None,
        };
        section.solids(&range.data).iter().map(of).collect()
    };
    Owners {
        plates: range
            .setup
            .plates
            .iter()
            .map(|p| p.effective_mm(dir) as f32)
            .collect(),
        tanks: (0..range.setup.tanks.len()).map(tank).collect(),
    }
}

/// Stress in a body's cells, MPa. The sim keeps no stress field in bodies; this is what
/// follows from the force a plate pushes it with: highest where it touches, falling to
/// nothing at the far end as there is less and less mass left to slow down.
pub struct BodyLoad {
    /// Unit vector (body frame) toward the loaded end.
    dir: Vec2,
    far: f32,
    near: f32,
    mpa: f32,
}

impl BodyLoad {
    fn of(b: &Body) -> Option<BodyLoad> {
        let force = b.push.len();
        if force <= 0.0 {
            return None;
        }
        let to_contact = v2(b.push) * (-1.0 / force as f32);
        let dir = Vec2::from_angle(-b.angle as f32).rotate(to_contact);
        let along = |c: &ShellCell| dir.dot(Vec2::new(c.a as f32, c.b as f32));
        let live = || b.cells.iter().filter(|c| c.alive);
        let far = live().map(along).fold(f32::MAX, f32::min);
        let near = live().map(along).fold(f32::MIN, f32::max);
        let r = b.penetrator_radius();
        Some(BodyLoad {
            dir,
            far,
            near,
            mpa: (force / (std::f64::consts::PI * r * r).max(1.0)) as f32,
        })
    }
    fn at(&self, c: &ShellCell) -> f32 {
        let x = self.dir.dot(Vec2::new(c.a as f32, c.b as f32));
        self.mpa * ((x - self.far) / (self.near - self.far).max(1e-3)).clamp(0.0, 1.0)
    }
}

/// A round's look beyond the materials of its cells (visual only): the paint on its outline, by
/// lattice place (linear colour), and the places of the tracer's cavity in its base, which has no
/// cells in the sim but glows in flight (the Rounds board).
#[derive(Debug, Default)]
pub struct Paint {
    skin: std::collections::BTreeMap<(i32, i32), C3>,
    tracer: Vec<(i32, i32)>,
}

impl Paint {
    /// The paint at a lattice place, if it is on the painted outline.
    pub fn get(&self, at: &(i32, i32)) -> Option<&C3> {
        self.skin.get(at)
    }
}

/// How deep a round's paint shows where it is cut, mm: one cell at Standard, so pictures of a round
/// look like the round on the range.
pub const PAINT_MM: f64 = 4.0;

/// The tracer's compound before it burns (Rounds board, #5A2A22), linear.
pub fn tracer_compound() -> C3 {
    crate::palette::Rgb(0.353, 0.165, 0.133).lin()
}

/// The round's paint at `a` mm from its base (the last band listed wins), linear; none where it is
/// bare.
pub fn paint_at(def: &overmatch_core::ShellDef, a: f64) -> Option<C3> {
    let band = def
        .paint
        .iter()
        .rev()
        .find(|p| a >= p.from_mm && a <= p.to_mm)?;
    let (r, g, b) = band.colour;
    Some(crate::palette::Rgb(r, g, b).lin())
}

/// Is the point `a` mm from the base and `r` mm off the axis in the tracer's cavity?
pub fn in_tracer(def: &overmatch_core::ShellDef, a: f64, r: f64) -> bool {
    let tracer = def.profile.as_ref().and_then(|p| p.tracer);
    tracer.is_some_and(|t| a >= 0.0 && a < t.len_mm && r.abs() < 0.5 * t.dia_mm)
}

thread_local! {
    /// Each round's paint at each cell size, worked out once.
    static PAINTS: std::cell::RefCell<std::collections::BTreeMap<(String, u32, u64), std::rc::Rc<Paint>>> =
        Default::default();
}

/// The paint of a body that is a round (visual only; none for pieces of plate).
pub fn paint_of(data: &GameData, b: &Body, cell: f32) -> Option<std::rc::Rc<Paint>> {
    if b.shell_id.is_empty() {
        return None;
    }
    let def = data.shell(&b.shell_id)?;
    let traced = def.profile.as_ref().is_some_and(|p| p.tracer.is_some());
    if def.paint.is_empty() && !traced {
        return None;
    }
    // (Keyed by the paint too, so a data file read again repaints the rounds.)
    let bands = def.paint.iter().fold(0u64, |h, p| {
        let (r, g, bl) = p.colour;
        [
            p.from_mm.to_bits(),
            p.to_mm.to_bits(),
            (r.to_bits() as u64) << 32 | g.to_bits() as u64,
            bl.to_bits() as u64,
        ]
        .into_iter()
        .fold(h, |h, v| (h ^ v).wrapping_mul(0x100_0000_01b3))
    });
    PAINTS.with(|p| {
        p.borrow_mut()
            .entry((b.shell_id.clone(), cell.to_bits(), bands))
            .or_insert_with(|| {
                let mm = cell as f64;
                let skin = overmatch_core::shell::painted_skin(def, data, mm);
                let skin = skin.into_iter();
                // (Where the fresh round has no cell, as `build_cells` lays them out.)
                let there: std::collections::BTreeSet<(i32, i32)> =
                    overmatch_core::shell::build_cells(def, data, mm)
                        .iter()
                        .map(|c| (c.ka, c.kb))
                        .collect();
                let n = |len: f64| (len / mm).ceil().max(1.0) as i32;
                let (na, nb) = (n(def.length_mm), n(def.caliber_mm));
                let mut tracer = Vec::new();
                for ka in 0..na {
                    let a = def.length_mm * 0.5 + (ka as f64 - (na - 1) as f64 * 0.5) * mm;
                    for kb in 0..nb {
                        let r = (kb as f64 - (nb - 1) as f64 * 0.5) * mm;
                        if in_tracer(def, a, r) && !there.contains(&(ka, kb)) {
                            tracer.push((ka, kb));
                        }
                    }
                }
                // (The cavity is the round's, not the air outside: its walls are not painted.)
                let wall = |&(ka, kb): &(i32, i32)| {
                    [(1, 0), (-1, 0), (0, 1), (0, -1)]
                        .iter()
                        .any(|(da, db)| tracer.contains(&(ka + da, kb + db)))
                        && ka > 0
                };
                let skin = skin.filter(|(k, _)| !wall(k));
                std::rc::Rc::new(Paint {
                    skin: skin
                        .map(|(k, (r, g, b))| (k, crate::palette::Rgb(r, g, b).lin()))
                        .collect(),
                    tracer,
                })
            })
            .clone()
            .into()
    })
}

/// Surface colour and glow of one body cell.
fn body_cell_colors(
    look: &Look,
    view: View,
    load: Option<&BodyLoad>,
    paint: Option<&Paint>,
    c: &ShellCell,
) -> (C3, C3) {
    match view {
        View::Stress => {
            let mpa = load.map_or(0.0, |l| l.at(c));
            return (look.stress(c.mat, mpa), [0.0; 3]);
        }
        View::Temperature => return (look.temperature(c.mat, c.temp), [0.0; 3]),
        View::Damage => return (look.damage(c.mat, c.integ), [0.0; 3]),
        View::Normal | View::Armor => {}
    }
    let pal = look.mat(c.mat);
    let mut rgb = match paint.and_then(|p| p.get(&(c.ka, c.kb))) {
        Some(&painted) => painted,
        None => texture(pal, c.ka as usize & 0xFFFF, c.kb as usize & 0xFFFF),
    };
    let integ = c.integ.clamp(0.0, 1.0);
    rgb = mix(scale(pal.dark, 0.4), rgb, 0.4 + 0.6 * integ);
    let glow = glow(c.temp);
    (heated(rgb, glow), glow)
}

/// A piece of debris in flight: freshly broken, so mostly bare bright metal with a hint of
/// what it came from. (Never drawn dimmer than its full colour.)
fn spall_color(look: &Look, m: overmatch_core::MatId, kelvin: f32, light: C3) -> C3 {
    let glow = glow(kelvin);
    let light = light.map(|v| v.max(1.0));
    let c = lit(
        heated(mix(look.mat(m).light, look.spall, 0.85), glow),
        light,
    );
    [c[0] + glow[0], c[1] + glow[1], c[2] + glow[2]]
}

/// A squash head's pad on the armor's face before it goes off: putty yellow (Solomon's HESH look),
/// whatever the palette paints the filler.
const PUTTY: C3 = [0.72, 0.62, 0.34];

/// The tracer burning at a fired shell's base (visual only), and the dimmer glow behind it.
pub const TRACER: C3 = [1.6, 1.25, 0.7];
pub const TRACER_TAIL: C3 = [0.9, 0.55, 0.25];
/// The faint end of the trail.
pub const TRACER_TRAIL: C3 = [0.55, 0.2, 0.07];

/// The places of a round's tracer cavity that still have the round around them, as display blocks
/// of `n` x `n` lattice places: the summed surface and glow of their places, and how many.
/// Burning, the base glows white-hot and the rest orange; unlit, the compound shows. (None outside
/// the Normal and Armor views.)
fn tracer_cavity(
    b: &Body,
    view: View,
    paint: Option<&Paint>,
    burning: bool,
    n: i32,
) -> std::collections::BTreeMap<(i32, i32), (C3, C3, f32)> {
    let mut out = std::collections::BTreeMap::new();
    let Some(p) = paint.filter(|_| matches!(view, View::Normal | View::Armor)) else {
        return out;
    };
    let Some(&(base, _)) = p.tracer.first() else {
        return out;
    };
    let (lo, hi) = p
        .tracer
        .iter()
        .fold((i32::MAX, i32::MIN), |(lo, hi), &(_, kb)| {
            (lo.min(kb), hi.max(kb))
        });
    let alive = |ka: i32, kb: i32| b.lattice.get(ka, kb).is_some_and(|c| b.cells[c].alive);
    for &(ka, kb) in &p.tracer {
        // (Shown while the wall beside it holds.)
        if !alive(ka, lo - 1) && !alive(ka, hi + 1) {
            continue;
        }
        let (s, g) = match burning {
            true if ka == base => ([0.0; 3], TRACER),
            true => ([0.0; 3], TRACER_ORANGE),
            false => (tracer_compound(), [0.0; 3]),
        };
        let e = out
            .entry((ka.div_euclid(n), kb.div_euclid(n)))
            .or_insert(([0.0; 3], [0.0; 3], 0.0));
        for i in 0..3 {
            e.0[i] += s[i];
            e.1[i] += g[i];
        }
        e.2 += 1.0;
    }
    out
}

/// The tracer burning inside its cavity, away from the base (Rounds board #FF9A3C, emissive).
pub const TRACER_ORANGE: C3 = [1.5, 0.45, 0.06];
/// Above this speed a fired shell shows its tracer, m/s.
const TRACER_MS: f64 = 30.0;

/// One body as `bodies` draws it (unless snapped to the grid): its live cells' seamless quad mesh
/// (bent, worn and hot as they are now), `n` x `n` cells of `cell` mm per quad, each the mean of
/// its cells in the light `light` gives there (in the Normal view), with a subtle, stable shade
/// per block so a moving body reads as pixels rather than a smooth slab; on a fired shell under
/// way, the tracer at its base. (The cinematic shot draws its round with this, so that it is the
/// same pixels as the sim's shell it hands over to.)
pub fn body_quads(
    shapes: &mut Shapes,
    b: &Body,
    (look, view, load): (&Look, View, Option<&BodyLoad>),
    paint: Option<&Paint>,
    (cell, n): (f32, i32),
    light: &dyn Fn(Vec2) -> C3,
) {
    let full = (n * n) as f32;
    let add = |a: &mut C3, b: C3, k: f32| *a = [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
    let shade = |a: i32, b: i32| match view {
        View::Normal | View::Armor => {
            1.0 + 0.07 * hash(a as usize & 0xFFFF, (b as usize & 0xFFFF) ^ 0x5A5A)
        }
        _ => 1.0,
    };
    let burning = view == View::Normal && b.primary && b.alive && b.vel.len() > TRACER_MS;
    // The tracer's cavity, by display block: surface, glow and how many places of it show.
    let mut cavity = tracer_cavity(b, view, paint, burning, n);
    b.each_block(cell as f64, n, |key, members, corners| {
        let (mut surface, mut glow) = ([0.0f32; 3], [0.0f32; 3]);
        for &ci in members {
            let (a, e) = body_cell_colors(look, view, load, paint, &b.cells[ci]);
            add(&mut surface, a, 1.0);
            add(&mut glow, e, 1.0);
        }
        let mut cnt = members.len() as f32;
        if let Some((s, g, k)) = cavity.remove(&key) {
            add(&mut surface, s, 1.0);
            add(&mut glow, g, 1.0);
            cnt += k;
        }
        let corners = corners.map(v2);
        let mid = (corners[0] + corners[2]) * 0.5;
        let k = shade(key.0, key.1) / cnt;
        let c = scale(surface, k);
        let c = match view {
            View::Normal => lit(c, light(mid)),
            _ => c,
        };
        let c = [c[0] + glow[0] * k, c[1] + glow[1] * k, c[2] + glow[2] * k];
        let alpha = (cnt / full).min(1.0);
        shapes.quad(corners, [[c[0], c[1], c[2], alpha]; 4]);
    });
    // Blocks of the cavity with no cell in them, placed by the rearmost live cell's lattice.
    let rear = b
        .cells
        .iter()
        .filter(|c| c.alive)
        .min_by_key(|c| (c.ka, c.kb));
    if let Some(r) = rear {
        for ((ga, gb), (s, g, k)) in cavity {
            let at = |ka: f32, kb: f32| {
                let p = overmatch_core::V2::new(
                    r.a + (ka as f64 - r.ka as f64) * cell as f64,
                    r.b + (kb as f64 - r.kb as f64) * cell as f64,
                );
                v2(b.pos + b.body_to_world_vec(p))
            };
            let (a0, b0) = ((ga * n) as f32 - 0.5, (gb * n) as f32 - 0.5);
            let (a1, b1) = (a0 + n as f32, b0 + n as f32);
            let corners = [at(a0, b0), at(a1, b0), at(a1, b1), at(a0, b1)];
            let mid = (corners[0] + corners[2]) * 0.5;
            let c = scale(s, 1.0 / k);
            let c = match view {
                View::Normal => lit(c, light(mid)),
                _ => c,
            };
            let c = [c[0] + g[0] / k, c[1] + g[1] / k, c[2] + g[2] / k];
            shapes.quad(corners, [[c[0], c[1], c[2], (k / full).min(1.0)]; 4]);
        }
    }
    if burning {
        // Behind the base, on the world's pixel grid: the trail, brightest nearest the round. (A
        // round without a cavity burns in its last pixel instead.)
        let px = cell * n as f32;
        let axis = Vec2::from_angle(b.angle as f32);
        let tail = v2(b.pos) + axis * b.extent.tail_a as f32;
        let lit_cavity = paint.is_some_and(|p| !p.tracer.is_empty());
        let trail = match lit_cavity {
            true => [TRACER_TAIL, TRACER_TRAIL],
            false => [TRACER, TRACER_TAIL],
        };
        let skip = lit_cavity as usize;
        for (k, c) in trail.into_iter().enumerate().map(|(k, c)| (k + skip, c)) {
            let at = ((tail - axis * px * k as f32) / px).floor() * px;
            let corners = [
                at,
                at + Vec2::X * px,
                at + Vec2::splat(px),
                at + Vec2::Y * px,
            ];
            shapes.quad(corners, [[c[0], c[1], c[2], 1.0]; 4]);
        }
    }
}

/// Rebuild the body/debris mesh. Everything shares the canvas's pixel grid: one world
/// pixel is one cell times the display pixel size. Bodies are drawn as rotated
/// squares of that size (or rasterized onto the grid when the snap toggle is on), and
/// debris as squares of that size on the grid. In the normal view they stand in the same
/// light as the plates.
#[allow(clippy::too_many_arguments)]
pub fn bodies(
    range: Res<Range>,
    pal: Res<Palettes>,
    player: Res<Player>,
    settings: Res<Settings>,
    canvas: Res<Canvas>,
    mesh: Res<BodyMesh>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut times: ResMut<DrawTimes>,
    cine: Option<Res<crate::cinematic::Cine>>,
) {
    let start = Instant::now();
    let s = &player.scene;
    // (While the cinematic shot plays, it draws the fired shell itself, where it is in its flight.)
    let held = cine.is_some_and(|c| c.holds());
    let view = settings.view;
    let look = Look::new(&pal, &range.data);
    let cell = s.cell_mm;
    let n = canvas.block.max(1) as i32;
    let px = cell * n as f32;
    let mut shapes = Shapes::default();
    let poly = |shapes: &mut Shapes, corners: [Vec2; 4], color: C3, alpha: f32| {
        shapes.quad(corners, [[color[0], color[1], color[2], alpha]; 4]);
    };
    let square = |c: Vec2| {
        let r = px * 0.5;
        [(-r, -r), (r, -r), (r, r), (-r, r)].map(|(x, y)| c + Vec2::new(x, y))
    };
    // A block's colour at a place: the mean of its cells, in the light there.
    let shown = |surface: C3, glow: C3, k: f32, at: Vec2| {
        let c = scale(surface, k);
        let c = match view {
            View::Normal => lit(c, canvas.light_on(at)),
            _ => c,
        };
        [c[0] + glow[0] * k, c[1] + glow[1] * k, c[2] + glow[2] * k]
    };
    let full = (n * n) as f32;
    let add = |a: &mut C3, b: C3, k: f32| *a = [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
    let on_screen = |b: &&Body| {
        let long = (b.extent.nose_a - b.extent.tail_a).abs();
        canvas.sees(b.pos, long + 200.0)
    };
    for b in s.bodies.iter().filter(on_screen) {
        if held && b.primary {
            continue;
        }
        let load = match view {
            View::Stress => BodyLoad::of(b),
            _ => None,
        };
        let paint = paint_of(&range.data, b, cell);
        let cell_colors = |ci: usize| {
            body_cell_colors(&look, view, load.as_ref(), paint.as_deref(), &b.cells[ci])
        };
        if settings.snap_chunks {
            // Exactly what settling would put into the grid, averaged into blocks.
            let mut blocks: std::collections::BTreeMap<(i32, i32), (C3, C3, f32)> =
                Default::default();
            for r in b.raster(cell as f64, s.w, s.h) {
                let (surface, glow) = cell_colors(r.cell);
                let e = blocks
                    .entry((r.i as i32 / n, r.j as i32 / n))
                    .or_insert(([0.0; 3], [0.0; 3], 0.0));
                add(&mut e.0, surface, r.cover);
                add(&mut e.1, glow, r.cover);
                e.2 += r.cover;
            }
            for ((bi, bj), (surface, glow, cover)) in blocks {
                let p = Vec2::new((bi as f32 + 0.5) * px, (bj as f32 + 0.5) * px);
                let c = shown(surface, glow, 1.0 / cover, p);
                poly(&mut shapes, square(p), c, (cover / full).min(1.0));
            }
        } else {
            let light = |at: Vec2| canvas.light_on(at);
            body_quads(
                &mut shapes,
                b,
                (&look, view, load.as_ref()),
                paint.as_deref(),
                (cell, n),
                &light,
            );
        }
    }
    // Debris: one world pixel each, on the grid.
    for (d, (x, y)) in s.debris() {
        if !canvas.sees(overmatch_core::V2::new(x as f64, y as f64), px as f64) {
            continue;
        }
        let p = ((Vec2::new(x, y) / px).floor() + Vec2::splat(0.5)) * px;
        let c = match view {
            // (Free particles carry no load.)
            View::Stress => look.stress(d.mat, 0.0),
            View::Temperature => look.temperature(d.mat, d.temp()),
            View::Normal if d.kind == DebrisKind::Pad => lit(PUTTY, canvas.light_on(p)),
            View::Normal => spall_color(&look, d.mat, d.temp(), canvas.light_on(p)),
            View::Armor | View::Damage => look.mat(d.mat).light,
        };
        poly(&mut shapes, square(p), c, 1.0);
    }
    shapes.show(&mut meshes, &mesh.0);
    times.mesh_ms = start.elapsed().as_secs_f64() * 1e3;
}

/// Room the camera leaves to the left of the range, for the marker where the shell comes in, mm.
const EDGE: f32 = 340.0;

/// Integer upscale camera: a whole number of physical pixels per cell, snapped.
pub fn camera(
    windows: Query<&Window>,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    buttons: Res<ButtonInput<MouseButton>>,
    attacker: Res<crate::attacker::Attacker>,
    mut cine: ResMut<crate::cinematic::Cine>,
    mut cam: ResMut<CamState>,
    q: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    let Ok(win) = windows.single() else { return };
    let sf = win.scale_factor();
    let (pw, ph) = (win.physical_width() as f32, win.physical_height() as f32);
    let cell = range.cell_mm() as f32;
    // (Not while something is being dragged: it would slip from under the mouse.)
    if !buttons.pressed(MouseButton::Left) {
        cam.view = home_view(&range);
    }
    let Vec2 { x: ww, y: wh } = cam.view;
    let framed = attacker.framing(&range, Vec2::new(pw, ph) / sf);
    let fit = match &framed {
        Some((lo, hi, free)) => (free.size() * sf * cell / (*hi - *lo)).min_element(),
        None => (pw / ((ww + EDGE) / cell)).min(ph / (wh / cell)),
    };
    let fit = if fit >= 1.0 {
        fit.floor()
    } else {
        2f32.powf(fit.log2().floor()).max(FURTHEST)
    };
    cam.fit_ppc = fit;
    cam.scale_factor = sf;
    cam.window = Vec2::new(pw, ph);
    // Some ground below the range, as far as there is room.
    let spare = (ph * cell / fit - wh).max(0.0) * 0.5;
    cam.home = match framed {
        // The middle of the one in the middle of the other.
        Some((lo, hi, free)) => {
            let off = (free.center() * sf - 0.5 * cam.window) * cell / fit;
            0.5 * (lo + hi) - Vec2::new(off.x, -off.y)
        }
        None => Vec2::new((ww - EDGE) * 0.5, wh * 0.5 - spare.min(30.0)),
    };
    let focus = player.focus();
    let mut shell = player.scene.bodies.iter().filter(|b| b.primary);
    let shell = shell.next().map(|b| v2(b.com_world()));
    // (While the cinematic shot plays, the shell the camera would follow is where it will be at
    // the hand-over: the shot ends on the view the camera has then, so nothing jumps after.)
    let shell = cine.shell_target().or(shell);
    cam.look(cell, focus, shell.filter(|_| settings.follow));
    cine.set_natural(cam.at, cam.ppc);
    // (The cinematic shot moves the camera while it plays; the player's own view is untouched.)
    if let Some((at, ppc)) = cine.view() {
        (cam.at, cam.ppc) = (at, ppc);
    }
    let (ppc, mut center) = (cam.ppc, cam.at);
    if feel.shake > 0.05 {
        let t = feel.shake;
        center += Vec2::new(
            hash((t * 1e4) as usize, 3) * t,
            hash(7, (t * 1e4) as usize) * t,
        );
    }
    let mm_per_px = cell / ppc;
    let snapped = (center / mm_per_px).round() * mm_per_px;
    cam.shown = snapped;
    let (mut tf, mut proj) = q.into_inner();
    tf.translation.x = snapped.x;
    tf.translation.y = snapped.y;
    if let Projection::Orthographic(o) = &mut *proj {
        o.scale = mm_per_px * sf;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{AMBIENT, INTERIOR};

    /// Every racked or chambered round of every stock tank, in both cuts, wears its named round's
    /// colour code on its skin (decision 18): its body colour near its nose, its markings where the
    /// code has them; the shot's middle keeps its own look.
    #[test]
    fn every_stowed_round_wears_its_code() {
        use overmatch_core::{Facing, TankSpec, V2};
        let data = GameData::embedded();
        let r = &data.modules.rounds;
        let mut painted = 0;
        for t in data.tanks.iter().filter(|t| !t.nation.is_empty()) {
            for facing in [Facing::Front, Facing::Side] {
                let spec = TankSpec {
                    tank: t.id.clone(),
                    facing,
                    at: V2::new(2000.0, 1000.0),
                    crew: Vec::new(),
                };
                let paint = RackPaint::of_tanks(&data, std::slice::from_ref(&spec));
                let calibre = t.calibre().unwrap_or(r.calibre_mm);
                let (stowed, _) =
                    overmatch_core::modules::stowed(&data, t.section(facing), spec.at, calibre);
                for s in stowed.iter().filter(|s| s.round.is_some()) {
                    let id = s.round.as_deref().unwrap();
                    let body = (r.kinds.iter().find(|d| d.kind == s.kind))
                        .and_then(|d| data.material_id(&d.body))
                        .unwrap();
                    let filler = data.material_id(&r.filler).unwrap();
                    let c = s.shot;
                    let (nose, end) = ((c[0] + c[3]) * 0.5, (c[1] + c[2]) * 0.5);
                    let len = (end - nose).len();
                    let dir = (end - nose) * (1.0 / len);
                    let half = 0.5 * (c[0] - c[3]).len();
                    let want = r.named_paint(id, len).unwrap();
                    let lin = |b: &overmatch_core::data::PaintBand| {
                        let (a, g, bl) = b.colour;
                        crate::palette::Rgb(a, g, bl).lin()
                    };
                    // (Near the nose, on its side: the body colour.)
                    let side = nose + dir * (0.1 * len) + dir.perp() * (half - 1.0);
                    assert_eq!(
                        paint.at(side, 4.0, body),
                        Some(lin(&want[0])),
                        "{} {id}",
                        t.id
                    );
                    // (Not on another material there: a filler or core keeps its own outline.)
                    assert_eq!(paint.at(side, 4.0, filler), None, "{} {id}", t.id);
                    if let Some(marks) = want.get(1) {
                        let a = 0.5 * (marks.from_mm + marks.to_mm);
                        let p = nose + dir * (len - a) + dir.perp() * (half - 1.0);
                        assert_eq!(paint.at(p, 4.0, body), Some(lin(marks)), "{} {id}", t.id);
                    }
                    // (Its middle, well inside: not its skin.)
                    let mid = nose + dir * (0.5 * len);
                    assert!(
                        half < 8.0 || paint.at(mid, 4.0, body).is_none(),
                        "{} {id}",
                        t.id
                    );
                    painted += 1;
                }
            }
        }
        assert!(painted > 20, "{painted}");
    }

    /// Radiators, radios and breeches paint their inner structure on themselves (fins, dials,
    /// seams), in the colours of their own tile, and a part without one is plain.
    #[test]
    fn modules_paint_their_inner_structure() {
        let data = GameData::embedded();
        let look = Look::new(&Palettes::embedded(), &data);
        let t = look
            .mat(data.material_id("engine_metal").unwrap())
            .tile
            .unwrap();
        let at = |x: i64, inner: Inner| {
            let p = Place {
                x,
                y: -4,
                band: Band::Plain,
                outline: false,
                bright: false,
                top: false,
                inner,
                open: true,
                paint: None,
            };
            tiled(&look, &t, p)
        };
        let sum = |c: C3| c[0] + c[1] + c[2];
        for x in 0..6 {
            assert_eq!(at(x, Inner::None), t.color(x, -4, Band::Plain, false));
        }
        // (Fins on every other block, darker than the metal between them.)
        assert!(sum(at(0, Inner::Fins)) < sum(at(1, Inner::Fins)));
        assert!(sum(at(2, Inner::Fins)) < sum(at(3, Inner::Fins)));
        assert_eq!(Inner::of(ModuleKind::Radiator), Inner::Fins);
        // A stowed shot's outline is its round's paint; anywhere else, its steel's darker shade.
        let shot = look
            .mat(data.material_id("ap_steel").unwrap())
            .tile
            .unwrap();
        let edge = |inner: Inner| {
            let p = Place {
                x: 0,
                y: 0,
                band: Band::Plain,
                outline: true,
                bright: false,
                top: false,
                inner,
                open: true,
                paint: None,
            };
            tiled(&look, &shot, p)
        };
        assert_eq!(edge(Inner::Rack), shot.stowed.unwrap());
        assert_eq!(edge(Inner::None), shot.outline);
        assert_eq!(Inner::of(ModuleKind::AmmoRack), Inner::Rack);
        assert_eq!(Inner::of(ModuleKind::Engine), Inner::None);
    }

    /// Whatever the camera would do by itself, it leaves the player's zoom and place alone until
    /// it is sent home.
    #[test]
    fn the_players_view_stays_until_home() {
        let (place, at_shell) = (Vec2::new(900.0, 450.0), Vec2::new(300.0, 450.0));
        let (impact, shell) = (Some(place), Some(at_shell));
        let mut cam = CamState {
            fit_ppc: 3.0,
            home: Vec2::new(630.0, 440.0),
            ..default()
        };
        cam.look(4.0, None, None);
        assert_eq!((cam.ppc, cam.at), (3.0, cam.home));
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (6.0, place));
        // Zooming keeps the point under the cursor where it is.
        cam.look(4.0, None, None);
        let about = Vec2::new(100.0, 800.0);
        let seen = (about - cam.at) * cam.ppc;
        cam.zoom_to(7.0, about, 4.0);
        assert!(((about - cam.at) * 7.0 - seen).length() < 1e-2);
        let (zoomed, at) = (cam.ppc, cam.at);
        for (fit, replay) in [(3.0, None), (3.0, impact), (9.0, None), (0.5, impact)] {
            (cam.fit_ppc, cam.home) = (fit, Vec2::splat(fit));
            cam.look(4.0, replay, None);
            assert_eq!((cam.ppc, cam.at), (zoomed, at));
        }
        // (The shell may be followed at that zoom, but not once the player has moved on.)
        cam.look(4.0, None, shell);
        assert_eq!((cam.ppc, Some(cam.at)), (zoomed, shell));
        cam.pan(Vec2::new(70.0, -14.0), 4.0);
        let at = cam.at;
        assert_eq!(at, at_shell + Vec2::new(-40.0, -8.0));
        cam.look(4.0, impact, shell);
        assert_eq!((cam.ppc, cam.at), (zoomed, at));
        // Finer cells: the same view.
        cam.look(2.0, None, None);
        assert_eq!((cam.ppc, cam.at), (4.0, at));
        // Zoomed out as far as it was at first is still the player's view.
        cam.zoom_to(1.0, at, 4.0);
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (1.0, at));
        cam.automatic();
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (6.0, place));
        // A pan alone also holds the zoom it was made at.
        cam.pan(Vec2::X, 4.0);
        let at = cam.at;
        cam.fit_ppc = 2.0;
        cam.look(4.0, None, None);
        assert_eq!((cam.ppc, cam.at), (6.0, at));
    }

    /// Zoomed out past one pixel a cell, whole groups of cells fall on a pixel; and the way back
    /// leads over the same steps.
    #[test]
    fn zoom_steps_keep_cells_on_pixels() {
        let mut seen = vec![3.0f32];
        for _ in 0..8 {
            seen.push(zoomed(*seen.last().unwrap(), -1));
        }
        assert_eq!(seen[..6], [3.0, 2.0, 1.0, 0.5, 0.25, 0.125]);
        assert_eq!(*seen.last().unwrap(), FURTHEST);
        assert_eq!(zoomed(FURTHEST, 5), 3.0);
        assert_eq!(zoomed(39.0, 3), CLOSEST);
        for v in [0.1f32, 0.3, 0.6, 0.8, 1.4, 7.6, 90.0] {
            let w = whole_scale(v);
            assert!(w == w.round() || (1.0 / w) == (1.0 / w).round(), "{v}");
            assert!((w / v.clamp(FURTHEST, CLOSEST)).log2().abs() <= 0.6, "{v}");
        }
        let cells = |ppc: f32| CamState { ppc, ..default() }.cells_per_texel();
        assert_eq!([0.25, 1.0, 7.0].map(cells), [4, 1, 1]);
    }

    /// Metal squeezed round a nose but still whole keeps its colour; worse damage shows as
    /// more cracked cells among whole ones, not as an even shade.
    #[test]
    fn damage_shows_as_cracked_cells_not_as_a_shadow() {
        let share = |sound: f32| {
            let n = (0..10_000).filter(|k| cracked(sound, k % 100, k / 100));
            n.count() as f32 / 1e4
        };
        assert_eq!(share(1.0), 0.0);
        assert_eq!(share(0.75), 0.0);
        assert!((0.2..0.5).contains(&share(0.5)), "{}", share(0.5));
        assert!(share(0.5) < share(0.3) && share(0.3) < share(0.15));
        assert_eq!(share(0.0), 1.0);
    }

    #[test]
    fn lines_close_their_corners_and_keep_their_width() {
        let mut s = Shapes::default();
        let c = Color::WHITE;
        s.line((Vec2::ZERO, c), (Vec2::new(10.0, 0.0), c), 2.0);
        let (mut lo, mut hi) = (Vec2::MAX, Vec2::MIN);
        for p in &s.pos {
            lo = lo.min(Vec2::new(p[0], p[1]));
            hi = hi.max(Vec2::new(p[0], p[1]));
        }
        assert_eq!((lo, hi), (Vec2::new(-1.0, -1.0), Vec2::new(11.0, 1.0)));
        assert_eq!((s.col.len(), s.idx.len()), (4, 6));
    }

    #[test]
    fn glow_ramps_smoothly_from_dull_red_to_white() {
        assert_eq!(glow(GLOW_MIN_K), [0.0; 3]);
        let lum = |c: C3| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let mut prev = 0.0;
        for t in (760..2000).step_by(10) {
            let c = glow(t as f32);
            let l = lum(c);
            assert!(l >= prev, "glow dims at {t} K");
            assert!(l - prev < 0.12, "glow jumps at {t} K");
            prev = l;
        }
        // Dull red at 800 K: dim and red.
        let c = glow(800.0);
        assert!(c[0] > 0.02 && c[0] < 0.3 && c[1] < 0.2 * c[0]);
        // White near melting: all channels high.
        let c = glow(1800.0);
        assert!(c[2] > 0.6 * c[0] && c[0] > 2.0);
    }

    /// However strong the light, a lit surface never gets bright enough to bloom, and it
    /// keeps its hue.
    #[test]
    fn lit_surfaces_never_bloom() {
        let pal = Palettes::embedded();
        let data = GameData::embedded();
        for p in 0..pal.file.palettes.len() {
            let pal = Palettes {
                current: p,
                ..Palettes::embedded()
            };
            for m in Look::new(&pal, &data).mats {
                for light in [[0.9; 3], [3.0, 1.8, 1.0], [80.0, 45.0, 20.0]] {
                    let c = lit(m.light, light);
                    assert!(c.iter().all(|&v| v <= 1.0), "{c:?}");
                }
            }
        }
        let c = lit([0.8, 0.4, 0.2], [5.0; 3]);
        assert!((c[0] - 1.0).abs() < 1e-6 && (c[1] - 0.5).abs() < 1e-6);
    }

    /// Every material of every palette has a visible texture, and neither flying spall nor
    /// hot cells get lost on it.
    #[test]
    fn glow_and_spall_stand_out_on_every_material() {
        let data = GameData::embedded();
        let lum = |c: C3| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let contrast = |a: C3, b: C3| (lum(a) + 0.05) / (lum(b) + 0.05);
        for current in 0..Palettes::embedded().file.palettes.len() {
            let pal = Palettes {
                current,
                ..Palettes::embedded()
            };
            let look = Look::new(&pal, &data);
            for (i, m) in data.materials.iter().enumerate() {
                let who = format!("{} in {}", m.id, pal.cur().id);
                let c = look.mats[i + 1];
                let cells = (0..576).map(|k| texture(&c, k % 24, k / 24));
                let (mut lo, mut hi, mut mean) = (f32::MAX, 0.0f32, [0.0; 3]);
                for t in cells {
                    (lo, hi) = (lo.min(lum(t)), hi.max(lum(t)));
                    mean = [0, 1, 2].map(|n| mean[n] + t[n] / 576.0);
                }
                assert!(hi > 1.2 * lo, "{who} looks flat: {lo} to {hi}");
                let open = lit(mean, [AMBIENT; 3]);
                for (k, _) in data.materials.iter().enumerate() {
                    let s = spall_color(&look, (k + 1) as _, 300.0, [INTERIOR; 3]);
                    assert!(s.iter().all(|&v| v <= 1.0));
                    assert!(
                        contrast(s, open) > 1.7,
                        "spall on {who}: {}",
                        contrast(s, open)
                    );
                }
                // From cherry red up, a hot cell is red or brighter than anything cold.
                for kelvin in [1000.0, 1200.0, 1500.0, 1800.0] {
                    let g = glow(kelvin);
                    let h = lit(heated(mean, g), [AMBIENT; 3]);
                    let hot = [0, 1, 2].map(|n| h[n] + g[n]);
                    let red = hot[0] / hot[1] > 2.0 * open[0] / open[1];
                    assert!(
                        red || contrast(hot, open) > 2.0,
                        "{who} at {kelvin} K: {hot:?}"
                    );
                }
            }
        }
    }

    /// A round's look follows the Rounds board in flight and when broken: paint on its outline
    /// only, the tracer's cavity glowing while it flies (white-hot at the base) and dull when it
    /// does not, and gone with the cells around it.
    #[test]
    fn a_round_glows_in_its_tracer_while_it_flies() {
        let data = GameData::embedded();
        let vel = overmatch_core::V2::new(700.0, 0.0);
        let at = overmatch_core::V2::new(100.0, 100.0);
        for cell in overmatch_core::testing::cells() {
            let mut b = Body::new(data.shell("ap").unwrap(), &data, cell as f64, at, vel, 0.3);
            b.primary = true;
            let paint = paint_of(&data, &b, cell).unwrap();
            assert!(!paint.tracer.is_empty(), "{cell} mm");
            // (Every cavity place is air in the sim.)
            for &(ka, kb) in &paint.tracer {
                assert!(b.lattice.get(ka, kb).is_none(), "{cell} mm: {ka}, {kb}");
                assert!(paint.get(&(ka, kb)).is_none());
            }
            let sum = |c: C3| c[0] + c[1] + c[2];
            let flying = tracer_cavity(&b, View::Normal, Some(&paint), true, 1);
            assert_eq!(flying.len(), paint.tracer.len());
            let glow: f32 = flying.values().map(|v| sum(v.1)).sum();
            assert!(glow > 1.0 * paint.tracer.len() as f32, "{cell} mm: {glow}");
            let base = paint.tracer[0].0;
            let at_base = flying.get(&(base, paint.tracer[0].1)).unwrap();
            assert_eq!(at_base.1, TRACER);
            let still = tracer_cavity(&b, View::Normal, Some(&paint), false, 1);
            assert!(
                still
                    .values()
                    .all(|v| v.1 == [0.0; 3] && v.0 == tracer_compound())
            );
            // (Other views show only the cells.)
            assert!(tracer_cavity(&b, View::Stress, Some(&paint), true, 1).is_empty());
            // Its walls gone, so is the glow.
            for c in b.cells.iter_mut() {
                let near = paint.tracer.iter().any(|&(ka, _)| ka == c.ka);
                c.alive &= !near;
            }
            assert!(tracer_cavity(&b, View::Normal, Some(&paint), true, 1).is_empty());
        }
    }

    /// A shell pushed back by a plate is under load at the nose and not at the tail.
    #[test]
    fn body_stress_is_highest_at_the_contact() {
        let data = GameData::embedded();
        let vel = overmatch_core::V2::new(700.0, 0.0);
        let at = overmatch_core::V2::new(100.0, 100.0);
        let mut b = Body::new(data.shell("ap").unwrap(), &data, 4.0, at, vel, 0.3);
        assert!(BodyLoad::of(&b).is_none());
        b.push = overmatch_core::V2::from_angle(0.3) * -5e6;
        let load = BodyLoad::of(&b).unwrap();
        let by_a = |x: &&ShellCell, y: &&ShellCell| x.a.total_cmp(&y.a);
        let (nose, tail) = (
            load.at(b.cells.iter().max_by(by_a).unwrap()),
            load.at(b.cells.iter().min_by(by_a).unwrap()),
        );
        assert!(tail < 0.05 * nose, "{nose} {tail}");
        assert!(nose > 500.0 && nose < 5000.0, "{nose} MPa");
    }
}
