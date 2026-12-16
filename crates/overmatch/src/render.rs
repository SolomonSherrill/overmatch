//! Pixel rendering: the cell grid is painted on the CPU into a low-resolution HDR
//! texture (one texel per cell), lit at quarter resolution, and drawn as a sprite that
//! the camera upscales by an integer factor with nearest filtering. Moving bodies and
//! debris are a per-frame vertex-coloured mesh drawn at screen resolution.
//!
//! Only chunks whose cells or light changed are painted, and only those are sent to the
//! GPU (`upload`).

use crate::palette::{Ground, MatCols, Palettes, Pattern};
use crate::player::Player;
use crate::state::*;
use crate::upload::{CanvasPatches, Patch};
use bevy::asset::RenderAssetUsages;
use bevy::camera::ScalingMode;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::image::ImageSampler;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use bevy::sprite_render::AlphaMode2d;
use half::{f16, slice::HalfFloatSliceExt};
use overmatch_core::grid::CHUNK;
use overmatch_core::recording::{CellLook, Scene, heat_kelvin, stress_mpa};
use overmatch_core::shell::ShellCell;
use overmatch_core::{Body, GameData, PlateSpec};

pub type C3 = [f32; 3];

/// Light with nothing in the way, and inside (behind armor), as a share of full colour.
const AMBIENT: f32 = 0.9;
const INTERIOR: f32 = 0.42;
const WARM: C3 = [1.0, 0.55, 0.25];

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
    armor: Vec<C3>,
    other: C3,
    spall: C3,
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
        }
    }
    #[inline]
    fn mat(&self, m: overmatch_core::MatId) -> &MatCols {
        &self.mats[(m as usize).min(self.mats.len() - 1)]
    }
    /// What a material looks like in a data view where it shows nothing.
    fn idle(&self, m: overmatch_core::MatId) -> C3 {
        scale(self.mat(m).dark, 0.5)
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
#[inline]
pub fn mix(a: C3, b: C3, t: f32) -> C3 {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}
#[inline]
fn scale(a: C3, s: f32) -> C3 {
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

/// A material's colour at cell (i, j), before light, wear and heat.
#[inline]
pub fn texture(c: &MatCols, i: usize, j: usize) -> C3 {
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

/// What the whole picture depends on: view, palette, display block, plate colours.
type Key = (View, u64, u32, Vec<i32>);

#[derive(Resource)]
pub struct Canvas {
    pub image: Handle<Image>,
    pub sprite: Entity,
    pub w: usize,
    pub h: usize,
    pub cell: f32,
    pub block: u32,
    base: Vec<C3>,
    emis: Vec<C3>,
    out: Vec<C3>,
    /// Scene versions painted, per chunk.
    versions: Vec<(u32, u32)>,
    key: Option<Key>,
    /// Light at a quarter of the cell resolution, and a buffer for blurring it.
    light: Vec<C3>,
    blur: Vec<C3>,
    /// Solid share of each quarter cell, and the ambient light there.
    solid: Vec<f32>,
    ambient: Vec<f32>,
    /// Per chunk: to repaint this frame; has glowing cells; was lit last frame.
    dirty: Vec<bool>,
    glows: Vec<bool>,
    lit_prev: Vec<bool>,
    /// Scratch for one row of texels.
    texels: (Vec<f32>, Vec<f16>),
}

impl Canvas {
    /// For a scene of this size.
    fn new(image: Handle<Image>, sprite: Entity, (w, h, cell): (usize, usize, f32)) -> Self {
        let chunks = w.div_ceil(CHUNK) * h.div_ceil(CHUNK);
        let quarters = w.div_ceil(4) * h.div_ceil(4);
        Canvas {
            image,
            sprite,
            w,
            h,
            cell,
            block: 1,
            base: vec![[0.0; 3]; w * h],
            emis: vec![[0.0; 3]; w * h],
            out: vec![[0.0; 3]; w * h],
            versions: vec![(u32::MAX, u32::MAX); chunks],
            key: None,
            light: vec![[0.0; 3]; quarters],
            blur: Vec::new(),
            solid: vec![0.0; quarters],
            ambient: vec![AMBIENT; quarters],
            dirty: vec![true; chunks],
            glows: vec![false; chunks],
            lit_prev: vec![false; chunks],
            texels: Default::default(),
        }
    }

    /// Light falling on a point (world mm) outside the grid texture: bodies and debris.
    pub fn light_on(&self, p: Vec2) -> C3 {
        if self.w == 0 {
            return [AMBIENT; 3];
        }
        let (lw, lh) = (self.w.div_ceil(4), self.h.div_ceil(4));
        let at = |v: f32, n: usize| ((v / self.cell).max(0.0) as usize).min(n - 1);
        let (i, j) = (at(p.x, self.w), at(p.y, self.h));
        let l = light_at(&self.light, lw, lh, i, j);
        let a = light_at(&self.ambient, lw, lh, i, j);
        [l[0] + a, l[1] + a, l[2] + a]
    }
}

/// A surface colour in the given light. Lit surfaces stay at or below 1 whatever shines on
/// them (keeping their hue), so that only what glows itself blooms.
#[inline]
fn lit(c: C3, light: C3) -> C3 {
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
    /// What is on screen: physical pixels per cell, and the middle, mm.
    pub ppc: u32,
    pub at: Vec2,
    pub fit_ppc: u32,
    pub scale_factor: f32,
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
            ppc: 4,
            at: Vec2::ZERO,
            fit_ppc: 4,
            scale_factor: 1.0,
            view: CLOSE,
            home: Vec2::ZERO,
        }
    }
}

/// The closest the player can look, pixels per cell.
const CLOSEST: u32 = 40;

impl CamState {
    /// Back to automatic framing.
    pub fn automatic(&mut self) {
        (self.zoom, self.center, self.panned) = (None, None, false);
    }

    /// The player zooms: whole pixels per cell, with the point `about` staying where it is.
    pub fn zoom_to(&mut self, ppc: u32, about: Vec2, cell_mm: f32) {
        let (old, new) = (self.ppc.max(1), ppc.clamp(1, CLOSEST));
        if new != old {
            self.at = about - (about - self.at) * (old as f32 / new as f32);
            self.center = Some(self.at);
            self.zoom = Some(new as f32 / cell_mm);
            self.ppc = new;
        }
    }

    /// The player moves the picture by so many physical pixels, right and down.
    pub fn pan(&mut self, px: Vec2, cell_mm: f32) {
        if px == Vec2::ZERO {
            return;
        }
        let ppc = self.ppc.max(1) as f32;
        self.at += Vec2::new(-px.x, px.y) * cell_mm / ppc;
        self.center = Some(self.at);
        self.zoom.get_or_insert(ppc / cell_mm);
        self.panned = true;
    }

    /// Where to look next. Left to itself the camera shows the range, or the place a replay is
    /// about; `shell` is what it follows, if it is to.
    fn look(&mut self, cell_mm: f32, replay: Option<Vec2>, shell: Option<Vec2>) {
        let fit = self.fit_ppc;
        let free = self.zoom.is_none() && self.center.is_none();
        (self.ppc, self.at) = match replay {
            // Impact camera: 4-8 screen pixels per cell around the impact.
            Some(place) if free => (fit.max(6), place),
            _ => {
                let own = |z: f32| ((z * cell_mm).round() as u32).clamp(1, CLOSEST);
                let ppc = self.zoom.map_or(fit, own);
                let shell = shell.filter(|_| ppc > fit && !self.panned);
                (ppc, shell.or(self.center).unwrap_or(self.home))
            }
        };
    }
}

/// The view while everything is in this part of the range: enough for plates.
const CLOSE: Vec2 = Vec2::new(1600.0, 900.0);

/// All of the range once a dummy stands in it or something is beyond the close view.
fn home_view(range: &Range) -> Vec2 {
    let far = |p: Vec2| p.x > CLOSE.x || p.y > CLOSE.y;
    let mut plates = range.setup.plates.iter();
    let beyond = plates.any(|p| far(v2(p.shape().bbox().1)))
        || range.entry().is_some_and(|(p, _)| far(v2(p)));
    if beyond || !range.setup.dummies.is_empty() {
        Vec2::new(range.params.window_w_mm, range.params.window_h_mm)
    } else {
        CLOSE
    }
}

fn new_image(w: usize, h: usize) -> Image {
    let mut img = Image::new_fill(
        Extent3d {
            width: w as u32,
            height: h as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0u8; 8],
        TextureFormat::Rgba16Float,
        // (Painted chunks go to the GPU directly; the main world needs no copy.)
        RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    img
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

    fn mesh(self) -> Mesh {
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
    mut images: ResMut<Assets<Image>>,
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
    // (Sized when the first scene arrives.)
    let image = images.add(new_image(1, 1));
    let sprite = commands
        .spawn((
            Sprite {
                image: image.clone(),
                custom_size: Some(Vec2::ONE),
                ..default()
            },
            Anchor::BOTTOM_LEFT,
            Transform::from_xyz(0.0, 0.0, 0.0),
        ))
        .id();
    commands.insert_resource(Canvas::new(image, sprite, (0, 0, 1.0)));
    // Ground below the window.
    commands.spawn((
        Sprite {
            color: Color::BLACK,
            custom_size: Some(Vec2::new(16000.0, 300.0)),
            ..default()
        },
        Anchor::TOP_CENTER,
        Transform::from_xyz(800.0, 0.0, -1.0),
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

/// Surface colour and glow of grid cell `k`.
fn cell_colors(
    look: &Look,
    s: &Scene,
    view: View,
    plates: &[C3],
    k: usize,
    i: usize,
    j: usize,
) -> (C3, C3) {
    const NONE: C3 = [0.0; 3];
    let c: CellLook = s.cells[k];
    if s.is_air(k) {
        let cell = s.cell_mm;
        let line = ((i as f32 * cell) % 100.0) < cell || ((j as f32 * cell) % 100.0) < cell;
        return (if line { look.bg_line } else { look.bg }, NONE);
    }
    let cov = c.cover().clamp(0.35, 1.0);
    match view {
        View::Normal => {
            let pal = look.mat(c.mat);
            let (dark, light) = (pal.dark, pal.light);
            let mut rgb = texture(pal, i, j);
            if let Some((nx, ny)) = c.normal() {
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
            let glow = look.glow[s.heat[k] as usize];
            (heated(mix(look.bg, rgb, cov), glow), glow)
        }
        View::Stress => {
            let rgb = look.stress[s.stress[k] as u8 as usize].unwrap_or_else(|| look.idle(c.mat));
            (mix(look.bg, rgb, cov), NONE)
        }
        View::Temperature => {
            let rgb = look.temperature[s.heat[k] as usize].unwrap_or_else(|| look.idle(c.mat));
            (mix(look.bg, rgb, cov), NONE)
        }
        View::Armor => {
            let o = (c.owner as usize).wrapping_sub(1);
            let rgb = plates.get(o).copied().unwrap_or(look.other);
            let n = 1.0 + hash(i, j) * 0.06;
            (mix(look.bg, scale(rgb, n), cov), NONE)
        }
    }
}

/// Effective thickness of each plate along direction `dir`, mm.
pub fn plate_eff(plates: &[PlateSpec], dir: overmatch_core::V2) -> Vec<f32> {
    plates.iter().map(|p| p.effective_mm(dir) as f32).collect()
}

/// A value that light can be made of.
trait Blend: Copy {
    fn mix(self, to: Self, t: f32) -> Self;
}
impl Blend for f32 {
    #[inline]
    fn mix(self, to: f32, t: f32) -> f32 {
        self + (to - self) * t
    }
}
impl Blend for C3 {
    #[inline]
    fn mix(self, to: C3, t: f32) -> C3 {
        mix(self, to, t)
    }
}

/// A quarter-resolution map at cell (i, j), interpolated between texel centres so light
/// falls off smoothly instead of in 4x4 blocks.
#[inline]
fn light_at<T: Blend>(light: &[T], lw: usize, lh: usize, i: usize, j: usize) -> T {
    let u = ((i as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (lw - 1) as f32);
    let v = ((j as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (lh - 1) as f32);
    let (i0, j0) = (u.floor() as usize, v.floor() as usize);
    let (i1, j1) = ((i0 + 1).min(lw - 1), (j0 + 1).min(lh - 1));
    let (fx, fy) = (u - i0 as f32, v - j0 as f32);
    let top = light[j0 * lw + i0].mix(light[j0 * lw + i1], fx);
    let bot = light[j1 * lw + i0].mix(light[j1 * lw + i1], fx);
    top.mix(bot, fy)
}

/// Blur the light inside `area` (x0, y0, x1, y1), which includes everything it spreads to.
fn blur(
    light: &mut [C3],
    tmp: &mut Vec<C3>,
    (lw, lh): (usize, usize),
    area: (usize, usize, usize, usize),
) {
    let (x0, y0, x1, y1) = area;
    tmp.clear();
    tmp.resize(lw * lh, [0.0; 3]);
    let sum = |f: &dyn Fn(usize) -> C3, at: usize, n: usize| {
        let mut s = [0.0; 3];
        for d in -2i32..=2 {
            let v = f((at as i32 + d).clamp(0, n as i32 - 1) as usize);
            s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
        }
        s
    };
    for _ in 0..3 {
        for j in y0..y1 {
            for i in x0..x1 {
                tmp[j * lw + i] = scale(sum(&|i| light[j * lw + i], i, lw), 0.2);
            }
        }
        for j in y0..y1 {
            for i in x0..x1 {
                light[j * lw + i] = scale(sum(&|j| tmp[j * lw + i], j, lh), 0.2 * 1.6);
            }
        }
    }
}

/// Ambient light: full where nothing stands between a place and the open side (left, where
/// the gun is), dim behind armor, with a soft edge. A hole lets the light through.
fn ambient_light(solid: &[f32], (lw, lh): (usize, usize)) -> Vec<f32> {
    let mut shade = vec![0.0f32; lw * lh];
    for j in 0..lh {
        // Most solid quarter cell of the plates passed so far, and of the one being crossed.
        let (mut behind, mut plate) = (0.0f32, 0.0f32);
        for i in 0..lw {
            let s = solid[j * lw + i];
            if s > 0.25 {
                plate = plate.max(s);
            } else {
                behind = behind.max(plate);
                plate = 0.0;
            }
            shade[j * lw + i] = behind;
        }
    }
    // Two box blurs each way.
    const R: i32 = 4;
    let mut tmp = shade.clone();
    for _ in 0..2 {
        for (dx, dy) in [(1i32, 0i32), (0, 1)] {
            let n = (if dx > 0 { lw } else { lh }) as i32;
            for j in 0..lh {
                for i in 0..lw {
                    let at = if dx > 0 { i } else { j } as i32;
                    let sum: f32 = (-R..=R)
                        .map(|d| {
                            let q = (at + d).clamp(0, n - 1) - at;
                            let x = (i as i32 + q * dx) as usize;
                            let y = (j as i32 + q * dy) as usize;
                            shade[y * lw + x]
                        })
                        .sum();
                    tmp[j * lw + i] = sum / (2 * R + 1) as f32;
                }
            }
            std::mem::swap(&mut shade, &mut tmp);
        }
    }
    for s in &mut shade {
        *s = AMBIENT + (INTERIOR - AMBIENT) * *s;
    }
    shade
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    range: Res<Range>,
    pal: Res<Palettes>,
    player: Res<Player>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    cam: Res<CamState>,
    mut canvas: ResMut<Canvas>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<&mut Sprite>,
    mut patches: ResMut<CanvasPatches>,
    mut times: ResMut<DrawTimes>,
) {
    let start = Instant::now();
    times.paint_ms = 0.0;
    times.sent = 0;
    let s = &player.scene;
    if s.w == 0 {
        return;
    }
    let (w, h) = (s.w, s.h);
    if (w, h, s.cell_mm) != (canvas.w, canvas.h, canvas.cell) {
        let image = images.add(new_image(w, h));
        if let Ok(mut sp) = sprites.get_mut(canvas.sprite) {
            sp.image = image.clone();
            sp.custom_size = Some(Vec2::new(w as f32 * s.cell_mm, h as f32 * s.cell_mm));
        }
        *canvas = Canvas::new(image, canvas.sprite, (w, h, s.cell_mm));
    }
    let look = Look::new(&pal, &range.data);
    let view = settings.view;
    let block = match settings.pixel_size {
        PixelSize::Fixed(n) => n,
        PixelSize::Auto => ((cam.ppc as f32 / 6.0).round() as u32).clamp(1, 4),
    };
    let plates: Vec<usize> = plate_eff(&range.setup.plates, range.shot_dir())
        .iter()
        .map(|&e| level(&ARMOR_THR, e))
        .collect();
    let plate_cols: Vec<C3> = plates.iter().map(|&l| look.armor[l]).collect();
    let plate_key = match view {
        View::Armor => plates.iter().map(|&l| l as i32).collect(),
        _ => Vec::new(),
    };
    let key = (view, pal.generation, block, plate_key);
    let force = canvas.key.as_ref() != Some(&key);
    canvas.key = Some(key);
    canvas.block = block;
    let c = &mut *canvas;
    let (lw, lh) = (w.div_ceil(4), h.div_ceil(4));
    let mut reshaped = false;
    for ci in 0..c.dirty.len() {
        // (Stress is only drawn in its own view.)
        let now = (
            s.version[ci],
            match view {
                View::Stress => s.stress_version[ci],
                _ => 0,
            },
        );
        c.dirty[ci] = force || now != c.versions[ci];
        if !c.dirty[ci] {
            continue;
        }
        reshaped |= now.0 != c.versions[ci].0;
        c.versions[ci] = now;
        let (x0, y0) = (ci % s.chunks_w * CHUNK, ci / s.chunks_w * CHUNK);
        let mut glows = false;
        for j in y0..(y0 + CHUNK).min(h) {
            for i in x0..(x0 + CHUNK).min(w) {
                let k = j * w + i;
                let (b, e) = cell_colors(&look, s, view, &plate_cols, k, i, j);
                c.base[k] = b;
                c.emis[k] = e;
                glows |= e[0] > 0.0;
            }
        }
        c.glows[ci] = glows;
        for qj in y0 / 4..((y0 + CHUNK) / 4).min(lh) {
            for qi in x0 / 4..((x0 + CHUNK) / 4).min(lw) {
                let mut sum = 0.0;
                for j in qj * 4..(qj * 4 + 4).min(h) {
                    for i in qi * 4..(qi * 4 + 4).min(w) {
                        let k = j * w + i;
                        sum += if s.is_air(k) { 0.0 } else { s.cells[k].cover() };
                    }
                }
                c.solid[qj * lw + qi] = sum / 16.0;
            }
        }
    }
    let lighting = view == View::Normal;
    const MARGIN: usize = 2;
    let q = CHUNK / 4;
    if lighting && reshaped {
        let new = ambient_light(&c.solid, (lw, lh));
        for ci in 0..c.dirty.len() {
            let (cx, cy) = (ci % s.chunks_w * q, ci / s.chunks_w * q);
            let differs = |j: usize| {
                let (a, b) = (
                    j * lw + cx.saturating_sub(MARGIN),
                    j * lw + (cx + q + MARGIN).min(lw),
                );
                new[a..b]
                    .iter()
                    .zip(&c.ambient[a..b])
                    .any(|(n, o)| (n - o).abs() > 2e-3)
            };
            if !c.dirty[ci] {
                c.dirty[ci] = (cy.saturating_sub(MARGIN)..(cy + q + MARGIN).min(lh)).any(differs);
            }
        }
        c.ambient = new;
    }
    // Lights: hot cells (plate and bodies), hot debris, muzzle flash. Quarter
    // resolution, box-blurred.
    let cell = c.cell;
    // Light was left from the last frame, in (x0, y0)..(x1, y1) quarter cells.
    c.light.fill([0.0; 3]);
    let mut area = (lw, lh, 0usize, 0usize);
    if lighting {
        let light = &mut c.light;
        let mut add = |i: usize, j: usize, e: C3, k: f32| {
            let (li, lj) = (i / 4, j / 4);
            let l = &mut light[lj * lw + li];
            *l = [l[0] + e[0] * k, l[1] + e[1] * k, l[2] + e[2] * k];
            area = (
                area.0.min(li),
                area.1.min(lj),
                area.2.max(li + 1),
                area.3.max(lj + 1),
            );
        };
        for ci in (0..c.glows.len()).filter(|&ci| c.glows[ci]) {
            let (x0, y0) = (ci % s.chunks_w * CHUNK, ci / s.chunks_w * CHUNK);
            for j in y0..(y0 + CHUNK).min(h) {
                for i in x0..(x0 + CHUNK).min(w) {
                    let e = c.emis[j * w + i];
                    if e[0] > 0.0 {
                        add(i, j, e, 1.0 / 16.0);
                    }
                }
            }
        }
        let inside = |p: Vec2| {
            let (x, y) = (p.x / cell, p.y / cell);
            (x >= 0.0 && y >= 0.0 && x < w as f32 && y < h as f32)
                .then_some((x as usize, y as usize))
        };
        for b in &s.bodies {
            for bc in b.cells.iter().filter(|c| c.alive && c.temp > GLOW_MIN_K) {
                let p = v2(b.pos + b.body_to_world_vec(overmatch_core::V2::new(bc.a, bc.b)));
                if let Some((i, j)) = inside(p) {
                    add(i, j, glow(bc.temp), 1.0 / 16.0);
                }
            }
        }
        for (d, (x, y)) in s.debris() {
            if d.temp() > GLOW_MIN_K
                && let Some((i, j)) = inside(Vec2::new(x, y))
            {
                add(i, j, glow(d.temp()), d.alpha() / 8.0);
            }
        }
        if feel.flash > 0.02
            && let Some((i, j)) = feel.muzzle.and_then(inside)
        {
            add(i, j, WARM, 40.0 * feel.flash);
        }
        // Three box-blur passes (radius 2) approximate a soft falloff. Each spreads the
        // light by two quarter cells; beyond that there is none.
        if area.0 < area.2 {
            area = (
                area.0.saturating_sub(6),
                area.1.saturating_sub(6),
                (area.2 + 6).min(lw),
                (area.3 + 6).min(lh),
            );
            blur(&mut c.light, &mut c.blur, (lw, lh), area);
        }
    }
    // Repaint the chunks whose cells changed, and those lit now or last frame. (Texels
    // take light from the next quarter cell too, and display blocks can overlap a chunk.)
    let n = block as usize;
    for ci in 0..c.dirty.len() {
        let (cx, cy) = (ci % s.chunks_w, ci / s.chunks_w);
        let is_lit = area.0 < area.2
            && cx * q < area.2 + MARGIN
            && area.0 < (cx + 1) * q + MARGIN
            && cy * q < area.3 + MARGIN
            && area.1 < (cy + 1) * q + MARGIN;
        c.dirty[ci] |= is_lit || c.lit_prev[ci];
        c.lit_prev[ci] = is_lit;
    }
    for ci in (0..c.dirty.len()).filter(|&ci| c.dirty[ci]) {
        let (cx, cy) = (ci % s.chunks_w, ci / s.chunks_w);
        // Whole display blocks that overlap the chunk.
        let (i0, j0) = (cx * CHUNK / n * n, cy * CHUNK / n * n);
        let i1 = ((cx + 1) * CHUNK).next_multiple_of(n).min(w);
        let j1 = ((cy + 1) * CHUNK).next_multiple_of(n).min(h);
        for j in j0..j1 {
            for i in i0..i1 {
                let k = j * w + i;
                let (b, e) = (c.base[k], c.emis[k]);
                c.out[k] = if lighting {
                    let a = light_at(&c.ambient, lw, lh, i, j);
                    let mut l = [a; 3];
                    if c.lit_prev[ci] {
                        let x = light_at(&c.light, lw, lh, i, j);
                        l = [a + x[0], a + x[1], a + x[2]];
                    }
                    let v = lit(b, l);
                    [v[0] + e[0], v[1] + e[1], v[2] + e[2]]
                } else {
                    b
                };
            }
        }
        // Display pixel size: average n x n cells into one block (visual only).
        if n > 1 {
            for bj in (j0..j1).step_by(n) {
                for bi in (i0..i1).step_by(n) {
                    let mut sum = [0.0; 3];
                    let mut cnt = 0.0;
                    for j in bj..(bj + n).min(h) {
                        for v in &c.out[j * w + bi..j * w + (bi + n).min(w)] {
                            sum = [sum[0] + v[0], sum[1] + v[1], sum[2] + v[2]];
                            cnt += 1.0;
                        }
                    }
                    let a = scale(sum, 1.0 / cnt);
                    for j in bj..(bj + n).min(h) {
                        c.out[j * w + bi..j * w + (bi + n).min(w)].fill(a);
                    }
                }
            }
        }
        // Rows top down, as the texture has them.
        let mut bytes = Vec::with_capacity((i1 - i0) * (j1 - j0) * 8);
        let (texels, half) = &mut c.texels;
        for j in (j0..j1).rev() {
            texels.clear();
            for v in &c.out[j * w + i0..j * w + i1] {
                texels.extend([v[0], v[1], v[2], 1.0]);
            }
            // (A row at a time: converting single values checks the CPU's features on
            // each call.)
            half.resize(texels.len(), f16::ZERO);
            half.convert_from_f32_slice(texels);
            bytes.extend(half.iter().flat_map(|v| v.to_le_bytes()));
        }
        times.sent += bytes.len();
        patches.0.push(Patch {
            image: c.image.id(),
            x: i0 as u32,
            y: (h - j1) as u32,
            w: (i1 - i0) as u32,
            h: (j1 - j0) as u32,
            bytes,
        });
    }
    times.paint_ms = start.elapsed().as_secs_f64() * 1e3;
}

/// Stress in a body's cells, MPa. The sim keeps no stress field in bodies; this is what
/// follows from the force a plate pushes it with: highest where it touches, falling to
/// nothing at the far end as there is less and less mass left to slow down.
struct BodyLoad {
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

/// Surface colour and glow of one body cell.
fn body_cell_colors(look: &Look, view: View, load: Option<&BodyLoad>, c: &ShellCell) -> (C3, C3) {
    match view {
        View::Stress => {
            let mpa = load.map_or(0.0, |l| l.at(c));
            return (look.stress(c.mat, mpa), [0.0; 3]);
        }
        View::Temperature => return (look.temperature(c.mat, c.temp), [0.0; 3]),
        View::Normal | View::Armor => {}
    }
    let pal = look.mat(c.mat);
    let mut rgb = texture(pal, c.ka as usize & 0xFFFF, c.kb as usize & 0xFFFF);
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
) {
    let start = Instant::now();
    let s = &player.scene;
    let view = settings.view;
    let look = Look::new(&pal, &range.data);
    let cell = s.cell_mm;
    let n = canvas.block.max(1) as i32;
    let px = cell * n as f32;
    let mut shapes = Shapes::default();
    let mut poly = |corners: [Vec2; 4], color: C3, alpha: f32| {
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
    // Subtle, stable shade per drawn block (visual only) so a moving body reads as
    // pixels rather than a smooth slab.
    let shade = |a: i32, b: i32| match view {
        View::Normal | View::Armor => {
            1.0 + 0.07 * hash(a as usize & 0xFFFF, (b as usize & 0xFFFF) ^ 0x5A5A)
        }
        _ => 1.0,
    };
    let add = |a: &mut C3, b: C3, k: f32| *a = [a[0] + b[0] * k, a[1] + b[1] * k, a[2] + b[2] * k];
    for b in &s.bodies {
        let load = match view {
            View::Stress => BodyLoad::of(b),
            _ => None,
        };
        let cell_colors = |ci: usize| body_cell_colors(&look, view, load.as_ref(), &b.cells[ci]);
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
                poly(square(p), c, (cover / full).min(1.0));
            }
        } else {
            // The live cells' seamless quad mesh (bent, worn and hot as they are now),
            // n x n cells per quad.
            for q in b.block_quads(cell as f64, n) {
                let (mut surface, mut glow) = ([0.0f32; 3], [0.0f32; 3]);
                for &ci in &q.members {
                    let (a, e) = cell_colors(ci);
                    add(&mut surface, a, 1.0);
                    add(&mut glow, e, 1.0);
                }
                let cnt = q.members.len() as f32;
                let corners = q.corners.map(v2);
                let mid = (corners[0] + corners[2]) * 0.5;
                let c = shown(surface, glow, shade(q.key.0, q.key.1) / cnt, mid);
                poly(corners, c, (cnt / full).min(1.0));
            }
        }
    }
    // Debris: one world pixel each, on the grid.
    for (d, (x, y)) in s.debris() {
        let p = ((Vec2::new(x, y) / px).floor() + Vec2::splat(0.5)) * px;
        let c = match view {
            // (Free particles carry no load.)
            View::Stress => look.stress(d.mat, 0.0),
            View::Temperature => look.temperature(d.mat, d.temp()),
            View::Normal => spall_color(&look, d.mat, d.temp(), canvas.light_on(p)),
            View::Armor => look.mat(d.mat).light,
        };
        poly(square(p), c, d.alpha());
    }
    shapes.show(&mut meshes, &mesh.0);
    times.mesh_ms = start.elapsed().as_secs_f64() * 1e3;
}

/// Integer upscale camera: a whole number of physical pixels per cell, snapped.
pub fn camera(
    windows: Query<&Window>,
    range: Res<Range>,
    player: Res<Player>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    buttons: Res<ButtonInput<MouseButton>>,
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
    let fit = ((pw / ((ww + 340.0) / cell)).min(ph / (wh / cell)))
        .floor()
        .max(1.0) as u32;
    cam.fit_ppc = fit;
    cam.scale_factor = sf;
    // Some ground below the range, as far as there is room.
    let spare = (ph * cell / fit as f32 - wh).max(0.0) * 0.5;
    cam.home = Vec2::new((ww - 340.0) * 0.5, wh * 0.5 - spare.min(30.0));
    let focus = player.replay.as_ref().and_then(|r| r.focus);
    let mut shell = player.scene.bodies.iter().filter(|b| b.primary);
    let shell = shell.next().map(|b| v2(b.com_world()));
    cam.look(cell, focus, shell.filter(|_| settings.follow));
    let (ppc, mut center) = (cam.ppc, cam.at);
    if feel.shake > 0.05 {
        let t = feel.shake;
        center += Vec2::new(
            hash((t * 1e4) as usize, 3) * t,
            hash(7, (t * 1e4) as usize) * t,
        );
    }
    let mm_per_px = cell / ppc as f32;
    let snapped = (center / mm_per_px).round() * mm_per_px;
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

    /// Whatever the camera would do by itself, it leaves the player's zoom and place alone until
    /// it is sent home.
    #[test]
    fn the_players_view_stays_until_home() {
        let impact = Some(Vec2::new(900.0, 450.0));
        let shell = Some(Vec2::new(300.0, 450.0));
        let mut cam = CamState {
            fit_ppc: 3,
            home: Vec2::new(630.0, 440.0),
            ..default()
        };
        cam.look(4.0, None, None);
        assert_eq!((cam.ppc, cam.at), (3, cam.home));
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (6, impact.unwrap()));
        // Zooming keeps the point under the cursor where it is.
        cam.look(4.0, None, None);
        let about = Vec2::new(100.0, 800.0);
        let seen = (about - cam.at) * cam.ppc as f32;
        cam.zoom_to(7, about, 4.0);
        assert!(((about - cam.at) * 7.0 - seen).length() < 1e-2);
        let (zoomed, at) = (cam.ppc, cam.at);
        for (fit, replay) in [(3, None), (3, impact), (9, None), (1, impact)] {
            (cam.fit_ppc, cam.home) = (fit, Vec2::splat(fit as f32));
            cam.look(4.0, replay, None);
            assert_eq!((cam.ppc, cam.at), (zoomed, at));
        }
        // (The shell may be followed at that zoom, but not once the player has moved on.)
        cam.look(4.0, None, shell);
        assert_eq!((cam.ppc, Some(cam.at)), (zoomed, shell));
        cam.pan(Vec2::new(70.0, -14.0), 4.0);
        let at = cam.at;
        assert_eq!(at, shell.unwrap() + Vec2::new(-40.0, -8.0));
        cam.look(4.0, impact, shell);
        assert_eq!((cam.ppc, cam.at), (zoomed, at));
        // Finer cells: the same view.
        cam.look(2.0, None, None);
        assert_eq!((cam.ppc, cam.at), (4, at));
        // Zoomed out as far as it was at first is still the player's view.
        cam.zoom_to(1, at, 4.0);
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (1, at));
        cam.automatic();
        cam.look(4.0, impact, None);
        assert_eq!((cam.ppc, cam.at), (6, impact.unwrap()));
        // A pan alone also holds the zoom it was made at.
        cam.pan(Vec2::X, 4.0);
        let at = cam.at;
        cam.fit_ppc = 2;
        cam.look(4.0, None, None);
        assert_eq!((cam.ppc, cam.at), (6, at));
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

    #[test]
    fn it_is_dim_behind_a_plate_except_behind_a_hole() {
        let (lw, lh) = (60, 60);
        let mut solid = vec![0.0; lw * lh];
        for j in 0..lh {
            for i in 20..24 {
                solid[j * lw + i] = if (25..40).contains(&j) { 0.0 } else { 1.0 };
            }
        }
        let a = ambient_light(&solid, (lw, lh));
        let at = |i: usize, j: usize| a[j * lw + i];
        assert!((at(5, 5) - AMBIENT).abs() < 1e-3, "in front");
        assert!((at(50, 5) - INTERIOR).abs() < 1e-3, "behind");
        assert!((at(50, 32) - AMBIENT).abs() < 0.02, "behind the hole");
        // No hard edges.
        for j in 0..lh {
            for i in 1..lw {
                assert!((at(i, j) - at(i - 1, j)).abs() < 0.08);
            }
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
