//! Sends painted parts of the cell texture to the GPU, and nothing else of it. (Changing the
//! `Image` asset would send the whole texture each time.)

use bevy::prelude::*;
use bevy::render::render_asset::RenderAssets;
use bevy::render::render_resource::{
    Extent3d, Origin3d, TexelCopyBufferLayout, TexelCopyTextureInfo, TextureAspect,
};
use bevy::render::renderer::RenderQueue;
use bevy::render::texture::GpuImage;
use bevy::render::{ExtractSchedule, MainWorld, Render, RenderApp, RenderSystems};

/// A rectangle of Rgba16Float texels, rows top down.
pub struct Patch {
    pub image: AssetId<Image>,
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub bytes: Vec<u8>,
}

#[derive(Resource, Default)]
pub struct CanvasPatches(pub Vec<Patch>);

pub struct UploadPlugin;

impl Plugin for UploadPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<CanvasPatches>();
        if let Some(render) = app.get_sub_app_mut(RenderApp) {
            render
                .init_resource::<CanvasPatches>()
                .add_systems(ExtractSchedule, extract)
                .add_systems(Render, write.in_set(RenderSystems::PrepareResources));
        }
    }
}

fn extract(mut main: ResMut<MainWorld>, mut waiting: ResMut<CanvasPatches>) {
    let mut new = main.resource_mut::<CanvasPatches>();
    // A new texture (another resolution) makes what was meant for the old one void.
    if let Some(last) = new.0.last() {
        let image = last.image;
        waiting.0.retain(|p| p.image == image);
        waiting
            .0
            .extend(new.0.drain(..).filter(|p| p.image == image));
    }
}

fn write(
    mut waiting: ResMut<CanvasPatches>,
    images: Res<RenderAssets<GpuImage>>,
    queue: Res<RenderQueue>,
) {
    // (A texture that is not there yet gets its patches once it is.)
    waiting.0.retain(|p| {
        let Some(gpu) = images.get(p.image) else {
            return true;
        };
        queue.write_texture(
            TexelCopyTextureInfo {
                texture: &gpu.texture,
                mip_level: 0,
                origin: Origin3d {
                    x: p.x,
                    y: p.y,
                    z: 0,
                },
                aspect: TextureAspect::All,
            },
            &p.bytes,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(p.w * 8),
                rows_per_image: None,
            },
            Extent3d {
                width: p.w,
                height: p.h,
                depth_or_array_layers: 1,
            },
        );
        false
    });
}
