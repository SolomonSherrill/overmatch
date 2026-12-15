//! Pixel rendering: the cell grid is painted on the CPU into a low-resolution HDR
//! texture (one texel per cell), lit at quarter resolution, and drawn as a sprite that
//! the camera upscales by an integer factor with nearest filtering. Moving bodies and
//! debris are a per-frame vertex-coloured mesh drawn at screen resolution.
//!
//! Only chunks whose state changed (version bump), hot chunks, and (in the stress
//! view) chunks with live waves are recoloured each frame.

use crate::palette::{Ground, MatCols, Palettes};
use crate::state::*;
use bevy::asset::RenderAssetUsages;
use bevy::camera::ScalingMode;
use bevy::image::ImageSampler;
use bevy::mesh::{Indices, PrimitiveTopology};
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
use bevy::sprite::Anchor;
use bevy::sprite_render::AlphaMode2d;
use half::f16;
use overmatch_core::grid::CHUNK;
use overmatch_core::shell::ShellCell;
use overmatch_core::{AIR, Body, BodyKind, GameData, Grid, Sim};

type C3 = [f32; 3];

const AMBIENT: f32 = 0.9;
const WARM: C3 = [1.0, 0.55, 0.25];

/// Palette colours the painter needs this frame (linear).
pub struct Look {
    pub mats: Vec<MatCols>,
    pub bg: C3,
    pub bg_line: C3,
}

impl Look {
    pub fn new(pal: &Palettes, data: &GameData) -> Self {
        let p = pal.cur();
        Look {
            mats: pal.mat_cols(data),
            bg: p.background.lin(),
            bg_line: p.grid_line.lin(),
        }
    }
    #[inline]
    fn mat(&self, m: overmatch_core::MatId) -> &MatCols {
        &self.mats[(m as usize).min(self.mats.len() - 1)]
    }
}
#[inline]
fn srgb(v: f32) -> f32 {
    v.max(0.0).powf(2.2)
}
#[inline]
fn mix(a: C3, b: C3, t: f32) -> C3 {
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
fn hash(i: usize, j: usize) -> f32 {
    let mut h = (i as u32).wrapping_mul(0x9E37_79B1) ^ (j as u32).wrapping_mul(0x85EB_CA77);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    (h & 0xFFFF) as f32 / 32767.5 - 1.0
}

/// Hard-stepped ramp: `stops` are sRGB colours, `level` 0..stops.len().
fn ramp(stops: &[[f32; 3]], level: usize) -> C3 {
    let c = stops[level.min(stops.len() - 1)];
    [srgb(c[0]), srgb(c[1]), srgb(c[2])]
}

const STRESS_THR: [f32; 9] = [2.0, 10.0, 30.0, 80.0, 150.0, 300.0, 600.0, 1200.0, 2500.0];
const COMP: [[f32; 3]; 9] = [
    [0.30, 0.10, 0.10],
    [0.45, 0.12, 0.10],
    [0.60, 0.15, 0.10],
    [0.75, 0.22, 0.10],
    [0.88, 0.35, 0.12],
    [0.96, 0.52, 0.18],
    [1.00, 0.70, 0.30],
    [1.00, 0.85, 0.50],
    [1.00, 0.97, 0.80],
];
const TENS: [[f32; 3]; 9] = [
    [0.10, 0.14, 0.30],
    [0.10, 0.18, 0.45],
    [0.10, 0.25, 0.60],
    [0.12, 0.35, 0.75],
    [0.15, 0.48, 0.86],
    [0.22, 0.62, 0.94],
    [0.38, 0.76, 1.00],
    [0.60, 0.88, 1.00],
    [0.85, 0.97, 1.00],
];
const TEMP_THR: [f32; 9] = [
    305.0, 340.0, 400.0, 500.0, 620.0, 780.0, 950.0, 1150.0, 1400.0,
];
const HEAT: [[f32; 3]; 9] = [
    [0.18, 0.08, 0.28],
    [0.32, 0.08, 0.36],
    [0.50, 0.08, 0.30],
    [0.68, 0.12, 0.18],
    [0.84, 0.25, 0.08],
    [0.95, 0.45, 0.05],
    [1.00, 0.65, 0.10],
    [1.00, 0.85, 0.35],
    [1.00, 1.00, 0.85],
];
const ARMOR_THR: [f32; 9] = [15.0, 30.0, 50.0, 75.0, 100.0, 140.0, 190.0, 250.0, 330.0];
const ARMOR: [[f32; 3]; 10] = [
    [0.15, 0.40, 0.30],
    [0.20, 0.55, 0.30],
    [0.40, 0.68, 0.25],
    [0.62, 0.76, 0.22],
    [0.85, 0.80, 0.20],
    [0.95, 0.65, 0.18],
    [0.96, 0.48, 0.16],
    [0.92, 0.30, 0.18],
    [0.85, 0.20, 0.35],
    [0.75, 0.25, 0.65],
];
const DIM: C3 = [0.025, 0.028, 0.032];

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

#[derive(Resource)]
pub struct Canvas {
    pub image: Handle<Image>,
    pub sprite: Entity,
    pub w: usize,
    pub h: usize,
    pub cell: f32,
    base: Vec<C3>,
    emis: Vec<C3>,
    versions: Vec<u32>,
    live_prev: Vec<bool>,
    key: Option<(View, (u64, u64), bool, u32, i32)>,
    light: Vec<C3>,
    had_light: bool,
    out: Vec<C3>,
    pub block: u32,
}

#[derive(Resource)]
pub struct BodyMesh(pub Handle<Mesh>);

#[derive(Resource)]
pub struct CamState {
    pub user_ppc: Option<u32>,
    pub center: Option<Vec2>,
    pub ppc: u32,
    pub fit_ppc: u32,
    pub scale_factor: f32,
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
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.sampler = ImageSampler::nearest();
    img
}

pub fn setup(
    mut commands: Commands,
    range: Res<Range>,
    mut images: ResMut<Assets<Image>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<ColorMaterial>>,
) {
    commands.spawn((
        Camera2d,
        Camera {
            clear_color: ClearColorConfig::Custom(Color::srgb(0.008, 0.01, 0.012)),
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
    let g = &range.sim.grid;
    let image = images.add(new_image(g.w, g.h));
    let cell = g.cell_mm;
    let sprite = commands
        .spawn((
            Sprite {
                image: image.clone(),
                custom_size: Some(Vec2::new(g.w as f32 * cell, g.h as f32 * cell)),
                ..default()
            },
            Anchor::BOTTOM_LEFT,
            Transform::from_xyz(0.0, 0.0, 0.0),
        ))
        .id();
    commands.insert_resource(Canvas {
        image,
        sprite,
        w: g.w,
        h: g.h,
        cell,
        base: vec![[0.0; 3]; g.w * g.h],
        emis: vec![[0.0; 3]; g.w * g.h],
        versions: vec![u32::MAX; g.chunk_version.len()],
        live_prev: vec![true; g.chunk_version.len()],
        key: None,
        light: Vec::new(),
        had_light: true,
        out: vec![[0.0; 3]; g.w * g.h],
        block: 1,
    });
    // Ground below the window.
    commands.spawn((
        Sprite {
            color: Color::srgb(0.045, 0.04, 0.035),
            custom_size: Some(Vec2::new(4000.0, 300.0)),
            ..default()
        },
        Anchor::TOP_CENTER,
        Transform::from_xyz(800.0, 0.0, -1.0),
        Ground,
    ));
    let mut mesh = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0f32; 3]; 3]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[0.0f32; 4]; 3]);
    mesh.insert_indices(Indices::U32(vec![0, 1, 2]));
    let mh = meshes.add(mesh);
    commands.spawn((
        Mesh2d(mh.clone()),
        MeshMaterial2d(materials.add(ColorMaterial {
            color: Color::WHITE,
            alpha_mode: AlphaMode2d::Blend,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, 5.0),
    ));
    commands.insert_resource(BodyMesh(mh));
    commands.insert_resource(CamState {
        user_ppc: None,
        center: None,
        ppc: 4,
        fit_ppc: 4,
        scale_factor: 1.0,
    });
}

fn cell_colors(
    look: &Look,
    sim: &Sim,
    view: View,
    eff: &[f32],
    k: usize,
    i: usize,
    j: usize,
) -> (C3, C3) {
    let g = &sim.grid;
    let m = g.mat[k];
    if m == AIR {
        let cell = g.cell_mm;
        let line = ((i as f32 * cell) % 100.0) < cell || ((j as f32 * cell) % 100.0) < cell;
        return (if line { look.bg_line } else { look.bg }, [0.0; 3]);
    }
    let cov = g.cover[k].clamp(0.35, 1.0);
    match view {
        View::Normal => {
            let pal = look.mat(m);
            let (base, dark, light) = (pal.base, pal.dark, pal.light);
            let n = hash(i, j);
            let mut c = if n < 0.0 {
                mix(base, dark, -n * pal.noise)
            } else {
                mix(base, light, n * pal.noise)
            };
            let (nx, ny) = (g.nx[k], g.ny[k]);
            if nx != 0.0 || ny != 0.0 {
                let l = -0.55 * nx + 0.83 * ny;
                c = if l > 0.0 {
                    mix(c, light, l * 0.55)
                } else {
                    mix(c, dark, -l * 0.6)
                };
            }
            // Damage darkens a cell: remaining integrity, scaled down further by how
            // much of it the shell has already eaten.
            let integ =
                (g.integ[k] - g.crush[k]).clamp(0.0, 1.0) * (1.0 - g.eat[k].clamp(0.0, 1.0));
            if integ < 0.999 {
                let crack = if hash(j * 7 + 3, i * 13 + 1) > 0.2 {
                    0.25
                } else {
                    0.5
                };
                c = mix(scale(dark, crack), c, 0.3 + 0.7 * integ);
            }
            (mix(look.bg, c, cov), glow(g.temp[k]))
        }
        View::Stress => {
            let p = g.p[k];
            let lv = level(&STRESS_THR, p.abs());
            let c = if lv == 0 {
                scale(look.mat(m).dark, 0.5)
            } else if p > 0.0 {
                ramp(&COMP, lv - 1)
            } else {
                ramp(&TENS, lv - 1)
            };
            (mix(look.bg, c, cov), [0.0; 3])
        }
        View::Temperature => {
            let t = g.temp[k];
            let lv = level(&TEMP_THR, t);
            let c = if lv == 0 {
                scale(look.mat(m).dark, 0.5)
            } else {
                ramp(&HEAT, lv - 1)
            };
            (mix(look.bg, c, cov), [0.0; 3])
        }
        View::Armor => {
            let o = g.owner[k] as usize;
            let c = match eff.get(o.wrapping_sub(1)) {
                Some(&e) if o > 0 => ramp(&ARMOR, level(&ARMOR_THR, e)),
                _ => DIM,
            };
            let n = hash(i, j) * 0.06;
            (
                mix(
                    look.bg,
                    [c[0] * (1.0 + n), c[1] * (1.0 + n), c[2] * (1.0 + n)],
                    cov,
                ),
                [0.0; 3],
            )
        }
    }
}

/// Effective thickness of each plate of `sim` along direction `dir`.
pub fn plate_eff(sim: &Sim, dir: overmatch_core::V2) -> Vec<f32> {
    sim.plates
        .iter()
        .map(|p| {
            let c = p.front_normal().dot(dir).abs().max(0.03);
            (p.thickness_mm / c) as f32
        })
        .collect()
}

pub fn displayed<'a>(range: &'a Range, replay: &'a Replay) -> &'a Sim {
    replay.sim.as_ref().unwrap_or(&range.sim)
}

/// The quarter-resolution light map at cell (i, j), interpolated between texel
/// centres so light falls off smoothly instead of in 4x4 blocks.
#[inline]
fn light_at(light: &[C3], lw: usize, lh: usize, i: usize, j: usize) -> C3 {
    let u = ((i as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (lw - 1) as f32);
    let v = ((j as f32 + 0.5) / 4.0 - 0.5).clamp(0.0, (lh - 1) as f32);
    let (i0, j0) = (u.floor() as usize, v.floor() as usize);
    let (i1, j1) = ((i0 + 1).min(lw - 1), (j0 + 1).min(lh - 1));
    let (fx, fy) = (u - i0 as f32, v - j0 as f32);
    let top = mix(light[j0 * lw + i0], light[j0 * lw + i1], fx);
    let bot = mix(light[j1 * lw + i0], light[j1 * lw + i1], fx);
    mix(top, bot, fy)
}

#[allow(clippy::too_many_arguments)]
pub fn paint(
    range: Res<Range>,
    pal: Res<Palettes>,
    replay: Res<Replay>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    cam: Res<CamState>,
    mut canvas: ResMut<Canvas>,
    mut images: ResMut<Assets<Image>>,
    mut sprites: Query<&mut Sprite>,
) {
    let sim = displayed(&range, &replay);
    let g: &Grid = &sim.grid;
    let look = Look::new(&pal, &range.data);
    if g.w != canvas.w || g.h != canvas.h || g.cell_mm != canvas.cell {
        let image = images.add(new_image(g.w, g.h));
        if let Ok(mut s) = sprites.get_mut(canvas.sprite) {
            s.image = image.clone();
            s.custom_size = Some(Vec2::new(g.w as f32 * g.cell_mm, g.h as f32 * g.cell_mm));
        }
        let n = g.w * g.h;
        let c = &mut *canvas;
        c.image = image;
        c.w = g.w;
        c.h = g.h;
        c.cell = g.cell_mm;
        c.base = vec![[0.0; 3]; n];
        c.emis = vec![[0.0; 3]; n];
        c.out = vec![[0.0; 3]; n];
        c.versions = vec![u32::MAX; g.chunk_version.len()];
        c.live_prev = vec![true; g.chunk_version.len()];
        c.key = None;
    }
    let block = match settings.pixel_size {
        PixelSize::Fixed(n) => n,
        PixelSize::Auto => ((cam.ppc as f32 / 6.0).round() as u32).clamp(1, 4),
    };
    let dir = range.shot_dir();
    let dir_key = (dir.y.atan2(dir.x) * 2000.0) as i32;
    let key = (
        settings.view,
        (range.generation, pal.generation),
        replay.active(),
        block,
        if settings.view == View::Armor {
            dir_key
        } else {
            0
        },
    );
    let force = canvas.key != Some(key);
    canvas.key = Some(key);
    canvas.block = block;
    let eff = plate_eff(sim, dir);
    let c = &mut *canvas;
    let mut changed = force;
    for cy in 0..g.chunks_h {
        for cx in 0..g.chunks_w {
            let ci = cy * g.chunks_w + cx;
            let live = g.chunk_hot[ci] || (settings.view == View::Stress && g.chunk_active[ci]);
            if !(force || g.chunk_version[ci] != c.versions[ci] || live || c.live_prev[ci]) {
                continue;
            }
            changed = true;
            c.versions[ci] = g.chunk_version[ci];
            c.live_prev[ci] = live;
            for j in cy * CHUNK..((cy + 1) * CHUNK).min(g.h) {
                for i in cx * CHUNK..((cx + 1) * CHUNK).min(g.w) {
                    let k = j * g.w + i;
                    let (b, e) = cell_colors(&look, sim, settings.view, &eff, k, i, j);
                    c.base[k] = b;
                    c.emis[k] = e;
                }
            }
        }
    }
    // Lights: hot cells (plate and bodies), hot debris, muzzle flash. Quarter
    // resolution, box-blurred.
    let lighting = settings.view == View::Normal;
    let hot_debris = sim.debris.iter().any(|d| d.alive && d.temp > GLOW_MIN_K);
    let live_bodies = || sim.bodies.iter().filter(|b| b.alive && !b.exited);
    let hot_body = live_bodies().any(|b| b.cells.iter().any(|c| c.alive && c.temp > GLOW_MIN_K));
    let any_light =
        lighting && (g.chunk_hot.iter().any(|&h| h) || hot_debris || hot_body || feel.flash > 0.02);
    if !changed && !any_light && !c.had_light {
        return;
    }
    let (w, h) = (g.w, g.h);
    let (lw, lh) = (w.div_ceil(4), h.div_ceil(4));
    c.light.clear();
    c.light.resize(lw * lh, [0.0; 3]);
    if any_light {
        for j in 0..h {
            for i in 0..w {
                let e = c.emis[j * w + i];
                if e[0] > 0.0 {
                    let l = &mut c.light[(j / 4) * lw + i / 4];
                    for q in 0..3 {
                        l[q] += e[q] * 0.08;
                    }
                }
            }
        }
        let cell = g.cell_mm;
        // A hot shell lights its surroundings like hot plate cells do.
        for b in live_bodies() {
            for sc in b.cells.iter().filter(|sc| sc.alive && sc.temp > GLOW_MIN_K) {
                let p = b.cell_world(sc);
                let (i, j) = ((p.x as f32 / cell) as isize, (p.y as f32 / cell) as isize);
                if i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h {
                    let e = glow(sc.temp);
                    let l = &mut c.light[(j as usize / 4) * lw + i as usize / 4];
                    for q in 0..3 {
                        l[q] += e[q] * 0.08;
                    }
                }
            }
        }
        for d in sim.debris.iter().filter(|d| d.alive && d.temp > GLOW_MIN_K) {
            let (i, j) = ((d.x / cell) as isize, (d.y / cell) as isize);
            if i >= 0 && j >= 0 && (i as usize) < w && (j as usize) < h {
                let e = glow(d.temp);
                let l = &mut c.light[(j as usize / 4) * lw + i as usize / 4];
                for q in 0..3 {
                    l[q] += e[q] * 0.3 * d.fade;
                }
            }
        }
        if feel.flash > 0.02
            && let Some((_, p)) = sim.last_fire
        {
            let (i, j) = (
                (p.x as f32 / cell) as usize / 4,
                (p.y as f32 / cell) as usize / 4,
            );
            if i < lw && j < lh {
                let l = &mut c.light[j * lw + i];
                for q in 0..3 {
                    l[q] += WARM[q] * 40.0 * feel.flash;
                }
            }
        }
        // Three box-blur passes (radius 2) approximate a soft falloff.
        let mut tmp = vec![[0.0f32; 3]; lw * lh];
        for _ in 0..3 {
            for j in 0..lh {
                for i in 0..lw {
                    let mut s = [0.0; 3];
                    for di in -2i32..=2 {
                        let ii = (i as i32 + di).clamp(0, lw as i32 - 1) as usize;
                        let v = c.light[j * lw + ii];
                        s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
                    }
                    tmp[j * lw + i] = scale(s, 0.2);
                }
            }
            for j in 0..lh {
                for i in 0..lw {
                    let mut s = [0.0; 3];
                    for dj in -2i32..=2 {
                        let jj = (j as i32 + dj).clamp(0, lh as i32 - 1) as usize;
                        let v = tmp[jj * lw + i];
                        s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
                    }
                    c.light[j * lw + i] = scale(s, 0.2 * 1.6);
                }
            }
        }
    }
    c.had_light = any_light;
    for j in 0..h {
        for i in 0..w {
            let k = j * w + i;
            let b = c.base[k];
            let e = c.emis[k];
            c.out[k] = if lighting {
                let l = light_at(&c.light, lw, lh, i, j);
                [
                    b[0] * (AMBIENT + l[0]) + e[0],
                    b[1] * (AMBIENT + l[1]) + e[1],
                    b[2] * (AMBIENT + l[2]) + e[2],
                ]
            } else {
                b
            };
        }
    }
    // Display pixel size: average n x n cells into one block (visual only).
    let n = block as usize;
    if n > 1 {
        for bj in (0..h).step_by(n) {
            for bi in (0..w).step_by(n) {
                let mut s = [0.0; 3];
                let mut cnt = 0.0;
                for j in bj..(bj + n).min(h) {
                    for i in bi..(bi + n).min(w) {
                        let v = c.out[j * w + i];
                        s = [s[0] + v[0], s[1] + v[1], s[2] + v[2]];
                        cnt += 1.0;
                    }
                }
                let a = scale(s, 1.0 / cnt);
                for j in bj..(bj + n).min(h) {
                    for i in bi..(bi + n).min(w) {
                        c.out[j * w + i] = a;
                    }
                }
            }
        }
    }
    let Some(mut img) = images.get_mut(&c.image) else {
        return;
    };
    let Some(bytes) = img.data.as_mut() else {
        return;
    };
    for j in 0..h {
        let row = h - 1 - j;
        for i in 0..w {
            let v = c.out[j * w + i];
            let o = (row * w + i) * 8;
            bytes[o..o + 2].copy_from_slice(&f16::from_f32(v[0]).to_le_bytes());
            bytes[o + 2..o + 4].copy_from_slice(&f16::from_f32(v[1]).to_le_bytes());
            bytes[o + 4..o + 6].copy_from_slice(&f16::from_f32(v[2]).to_le_bytes());
            bytes[o + 6..o + 8].copy_from_slice(&f16::from_f32(1.0).to_le_bytes());
        }
    }
}

/// Colour of one body cell (linear, glow added).
fn body_cell_color(look: &Look, b: &Body, c: &ShellCell) -> C3 {
    let pal = look.mat(c.mat);
    let n = hash(c.ka as usize & 0xFFFF, c.kb as usize & 0xFFFF);
    let mut rgb = if n < 0.0 {
        mix(pal.base, pal.dark, -n * pal.noise)
    } else {
        mix(pal.base, pal.light, n * pal.noise)
    };
    if b.kind == BodyKind::Shell {
        rgb = mix(rgb, pal.light, 0.15);
    }
    let integ = c.integ.clamp(0.0, 1.0);
    rgb = mix(scale(pal.dark, 0.4), rgb, 0.4 + 0.6 * integ);
    let g = glow(c.temp);
    [rgb[0] + g[0], rgb[1] + g[1], rgb[2] + g[2]]
}

/// A body's cell lattice in world space: lattice point (ka, kb) sits at
/// origin + ea * (ka - ka_ref) + eb * (kb - kb_ref).
struct LatticeFrame {
    origin: Vec2,
    ka_ref: i32,
    kb_ref: i32,
    ea: Vec2,
    eb: Vec2,
}

impl LatticeFrame {
    fn at(&self, ka: f32, kb: f32) -> Vec2 {
        self.origin + self.ea * (ka - self.ka_ref as f32) + self.eb * (kb - self.kb_ref as f32)
    }
}

/// The lattice frame of body `b`, measured from its live cell `r`.
fn lattice_frame(b: &Body, r: usize, cell: f32) -> LatticeFrame {
    let rc = &b.cells[r];
    let wr = v2(b.cell_world(rc));
    let rot = Vec2::new(b.angle.cos() as f32, b.angle.sin() as f32);
    // World step per lattice index along ka and kb (each one cell long).
    let step = |other: Option<&ShellCell>, along_a: bool| -> Vec2 {
        match other {
            Some(q) => {
                let dk = if along_a { q.ka - rc.ka } else { q.kb - rc.kb } as f32;
                (v2(b.cell_world(q)) - wr) / dk
            }
            None if along_a => rot * cell,
            None => rot.perp() * cell,
        }
    };
    let live = || b.cells.iter().filter(|q| q.alive);
    LatticeFrame {
        origin: wr,
        ka_ref: rc.ka,
        kb_ref: rc.kb,
        ea: step(live().find(|q| q.ka != rc.ka && q.kb == rc.kb), true),
        eb: step(live().find(|q| q.kb != rc.kb && q.ka == rc.ka), false),
    }
}

/// The grid cells a body covers, each with the body cell that covers it. Inverse
/// mapping: every grid cell whose centre lies inside one of the body's lattice cells
/// gets that cell. (Snapping each body cell's centre to its nearest grid cell instead
/// leaves holes and doubles wherever the body is rotated: about 2% of the cells at 10
/// degrees, drawn as dark dots.)
pub fn body_raster(b: &Body, cell: f32) -> Vec<(i32, i32, usize)> {
    let alive: Vec<usize> = (0..b.cells.len()).filter(|&i| b.cells[i].alive).collect();
    let Some(&r) = alive.first() else {
        return Vec::new();
    };
    let (ka0, ka1) = alive.iter().fold((i32::MAX, i32::MIN), |(lo, hi), &i| {
        (lo.min(b.cells[i].ka), hi.max(b.cells[i].ka))
    });
    let (kb0, kb1) = alive.iter().fold((i32::MAX, i32::MIN), |(lo, hi), &i| {
        (lo.min(b.cells[i].kb), hi.max(b.cells[i].kb))
    });
    let na = (ka1 - ka0 + 1) as usize;
    let mut lut = vec![usize::MAX; na * (kb1 - kb0 + 1) as usize];
    for &i in &alive {
        let c = &b.cells[i];
        lut[(c.kb - kb0) as usize * na + (c.ka - ka0) as usize] = i;
    }
    let rc = &b.cells[r];
    let LatticeFrame {
        origin: wr, ea, eb, ..
    } = lattice_frame(b, r, cell);
    let (la2, lb2) = (ea.length_squared(), eb.length_squared());
    // Bounding box in grid cells.
    let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
    for &i in &alive {
        let p = v2(b.cell_world(&b.cells[i]));
        lo = lo.min(p);
        hi = hi.max(p);
    }
    let (i0, j0) = (
        ((lo.x - cell) / cell).floor() as i32,
        ((lo.y - cell) / cell).floor() as i32,
    );
    let (i1, j1) = (
        ((hi.x + cell) / cell).ceil() as i32,
        ((hi.y + cell) / cell).ceil() as i32,
    );
    let mut out = Vec::new();
    for j in j0..=j1 {
        for i in i0..=i1 {
            let p = Vec2::new((i as f32 + 0.5) * cell, (j as f32 + 0.5) * cell) - wr;
            let ka = rc.ka + (p.dot(ea) / la2).round() as i32;
            let kb = rc.kb + (p.dot(eb) / lb2).round() as i32;
            if ka < ka0 || ka > ka1 || kb < kb0 || kb > kb1 {
                continue;
            }
            let ci = lut[(kb - kb0) as usize * na + (ka - ka0) as usize];
            if ci != usize::MAX {
                out.push((i, j, ci));
            }
        }
    }
    out
}

/// Rebuild the body/debris mesh. Everything shares the canvas's pixel grid: one world
/// pixel is one cell times the display pixel size. Bodies are drawn as rotated
/// squares of that size (or rasterized onto the grid when the snap toggle is on), and
/// debris as squares of that size on the grid.
#[allow(clippy::too_many_arguments)]
pub fn bodies(
    range: Res<Range>,
    pal: Res<Palettes>,
    replay: Res<Replay>,
    settings: Res<Settings>,
    canvas: Res<Canvas>,
    mesh: Res<BodyMesh>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let sim = displayed(&range, &replay);
    let look = Look::new(&pal, &range.data);
    let cell = sim.cell_mm as f32;
    let n = canvas.block.max(1) as i32;
    let px = cell * n as f32;
    let mut pos: Vec<[f32; 3]> = Vec::new();
    let mut col: Vec<[f32; 4]> = Vec::new();
    let mut idx: Vec<u32> = Vec::new();
    let mut quad = |c: Vec2, half: f32, rot: Vec2, color: [f32; 4]| {
        let base = pos.len() as u32;
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let l = Vec2::new(sx * half, sy * half);
            let p = c + Vec2::new(l.x * rot.x - l.y * rot.y, l.x * rot.y + l.y * rot.x);
            pos.push([p.x, p.y, 0.0]);
            col.push(color);
        }
        idx.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    // Average colours into blocks; a block only partly covered is drawn that much
    // see-through (the plate's blocks mix with the background the same way).
    let mut blocks: std::collections::BTreeMap<(i32, i32), (C3, f32)> = Default::default();
    fn add(
        blocks: &mut std::collections::BTreeMap<(i32, i32), (C3, f32)>,
        key: (i32, i32),
        rgb: C3,
    ) {
        let e = blocks.entry(key).or_insert(([0.0; 3], 0.0));
        e.0 = [e.0[0] + rgb[0], e.0[1] + rgb[1], e.0[2] + rgb[2]];
        e.1 += 1.0;
    }
    let full = (n * n) as f32;
    for b in sim.bodies.iter().filter(|b| b.alive && !b.exited) {
        if settings.snap_chunks {
            for (i, j, ci) in body_raster(b, cell) {
                add(
                    &mut blocks,
                    (i.div_euclid(n), j.div_euclid(n)),
                    body_cell_color(&look, b, &b.cells[ci]),
                );
            }
            for ((bi, bj), (s, cnt)) in std::mem::take(&mut blocks) {
                let p = Vec2::new((bi as f32 + 0.5) * px, (bj as f32 + 0.5) * px);
                let a = (cnt / full).min(1.0);
                quad(
                    p,
                    px * 0.5,
                    Vec2::X,
                    [s[0] / cnt, s[1] / cnt, s[2] / cnt, a],
                );
            }
        } else {
            let Some(r) = b.cells.iter().position(|c| c.alive) else {
                continue;
            };
            let f = lattice_frame(b, r, cell);
            for c in b.cells.iter().filter(|c| c.alive) {
                add(
                    &mut blocks,
                    (c.ka.div_euclid(n), c.kb.div_euclid(n)),
                    body_cell_color(&look, b, c),
                );
            }
            let rot = f.ea.normalize_or(Vec2::X);
            for ((ga, gb), (s, cnt)) in std::mem::take(&mut blocks) {
                // Centre of the n x n group of lattice points.
                let mid = (n - 1) as f32 * 0.5;
                let p = f.at((ga * n) as f32 + mid, (gb * n) as f32 + mid);
                let a = (cnt / full).min(1.0);
                quad(p, px * 0.5, rot, [s[0] / cnt, s[1] / cnt, s[2] / cnt, a]);
            }
        }
    }
    // Debris: one world pixel each, on the grid.
    for d in sim.debris.iter().filter(|d| d.alive) {
        let p = ((Vec2::new(d.x, d.y) / px).floor() + Vec2::splat(0.5)) * px;
        let pal = look.mat(d.mat);
        let g = glow(d.temp);
        let rgb = if g[0] > 0.0 { g } else { pal.light };
        let a = if d.out_of_slice {
            d.fade.clamp(0.0, 1.0) * 0.8
        } else {
            1.0
        };
        quad(p, px * 0.5, Vec2::X, [rgb[0], rgb[1], rgb[2], a]);
    }
    if idx.is_empty() {
        pos = vec![[0.0; 3]; 3];
        col = vec![[0.0; 4]; 3];
        idx = vec![0, 1, 2];
    }
    if let Some(mut m) = meshes.get_mut(&mesh.0) {
        m.insert_attribute(Mesh::ATTRIBUTE_POSITION, pos);
        m.insert_attribute(Mesh::ATTRIBUTE_COLOR, col);
        m.insert_indices(Indices::U32(idx));
    }
}

/// Integer upscale camera: a whole number of physical pixels per cell, snapped.
pub fn camera(
    windows: Query<&Window>,
    range: Res<Range>,
    replay: Res<Replay>,
    settings: Res<Settings>,
    feel: Res<Feel>,
    mut cam: ResMut<CamState>,
    q: Single<(&mut Transform, &mut Projection), With<Camera2d>>,
) {
    let Ok(win) = windows.single() else { return };
    let sf = win.scale_factor();
    let (pw, ph) = (win.physical_width() as f32, win.physical_height() as f32);
    let cell = range.cell_mm() as f32;
    let ww = range.params.window_w_mm;
    let wh = range.params.window_h_mm;
    let fit = ((pw / ((ww + 340.0) / cell)).min(ph * 0.82 / (wh / cell)))
        .floor()
        .max(1.0) as u32;
    cam.fit_ppc = fit;
    cam.scale_factor = sf;
    let default_center = Vec2::new((ww - 340.0) * 0.5, wh * 0.5 - 30.0);
    let (ppc, mut center) = if replay.active() && cam.user_ppc.is_none() {
        // Impact camera: 4-8 screen pixels per cell around the impact.
        let ppc = fit.max(6);
        let focus = replay.focus.unwrap_or(default_center);
        (ppc, focus)
    } else {
        let ppc = cam.user_ppc.unwrap_or(fit);
        let mut c = cam.center.unwrap_or(default_center);
        if settings.follow && ppc > fit {
            let sim = displayed(&range, &replay);
            if let Some(b) = sim
                .bodies
                .iter()
                .find(|b| b.primary && b.alive && !b.exited)
            {
                c = v2(b.com_world());
            }
        }
        (ppc, c)
    };
    cam.ppc = ppc;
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

    /// A rotated shell drawn on the grid covers its outline with no holes and no
    /// doubles, at any angle.
    #[test]
    fn rotated_body_rasterizes_without_holes() {
        let data = GameData::embedded();
        let def = data.shell("ap").unwrap().clone();
        let cell = 4.0f64;
        for deg in [0.0f64, 3.0, 10.0, 20.0, 33.0, 45.0, 77.0] {
            let b = Body::new(
                &def,
                &data,
                cell,
                overmatch_core::V2::new(500.3, 300.7),
                overmatch_core::V2::new(700.0, 0.0),
                deg.to_radians(),
            );
            let px = body_raster(&b, cell as f32);
            let mut seen = std::collections::HashSet::new();
            for &(i, j, _) in &px {
                assert!(seen.insert((i, j)), "{deg} deg: grid cell drawn twice");
            }
            // Every grid cell well inside the outline is drawn.
            let alive: Vec<_> = b.cells.iter().filter(|c| c.alive).collect();
            let mut holes = 0;
            for c in &alive {
                let interior = [
                    (1, 0),
                    (-1, 0),
                    (0, 1),
                    (0, -1),
                    (1, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                ]
                .iter()
                .all(|&(da, db)| alive.iter().any(|q| q.ka == c.ka + da && q.kb == c.kb + db));
                if !interior {
                    continue;
                }
                let p = b.cell_world(c);
                let (i, j) = ((p.x / cell).floor() as i32, (p.y / cell).floor() as i32);
                if !seen.contains(&(i, j)) {
                    holes += 1;
                }
            }
            assert_eq!(holes, 0, "{deg} deg: holes inside the shell");
            // Same area as the shell (within its outline's rounding).
            let ratio = px.len() as f64 / alive.len() as f64;
            assert!(
                (0.93..1.07).contains(&ratio),
                "{deg} deg: {ratio:.3} of the cell count"
            );
        }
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
}
