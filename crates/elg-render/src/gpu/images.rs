//! Raster images on the GPU: uploaded with a full mip chain, premultiplied so filtering never lets
//! a transparent texel tint its neighbours.

use crate::display::{Image, ImageInterpolation};
use crate::gpu::{GpuContext, Limits, Stamp, TARGET_FORMAT, evict};
use elg_paint::{linear_to_srgb, srgb_to_linear};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

struct Cached {
    stamp: Stamp,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    levels: u32,
    mips_generated: bool,
    linear_group: Option<wgpu::BindGroup>,
    nearest_group: Option<wgpu::BindGroup>,
    bytes: u64,
}

/// Textures of the images a scene draws, keyed by image id.
#[derive(Default)]
pub struct TextureCache {
    images: HashMap<u64, Cached>,
    frame: u64,
    now: f64,
}

/// `stored = encode(decode(c) * a)`: the colour premultiplied in linear light but kept sRGB-encoded,
/// so the sRGB texture decodes to premultiplied linear and filters (mips included) as such.
fn premultiply_table() -> &'static [u8] {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = vec![0_u8; 256 * 256];
        for a in 0..256 {
            for c in 0..256 {
                let linear = srgb_to_linear(c as f32 / 255.0) * (a as f32 / 255.0);
                table[a * 256 + c] = (linear_to_srgb(linear) * 255.0 + 0.5) as u8;
            }
        }
        table
    })
}

fn premultiplied(image: &Image) -> Vec<u8> {
    let table = premultiply_table();
    let mut out = Vec::with_capacity(image.rgba.len());
    for px in image.rgba.chunks_exact(4) {
        let a = px[3] as usize;
        out.extend_from_slice(&[
            table[a * 256 + px[0] as usize],
            table[a * 256 + px[1] as usize],
            table[a * 256 + px[2] as usize],
            px[3],
        ]);
    }
    out
}

fn mip_count(width: u32, height: u32) -> u32 {
    32 - width.max(height).max(1).leading_zeros()
}

/// The pipeline that builds each mip level from the one above, with linear filtering.
pub struct MipPipeline {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl MipPipeline {
    /// Creates the pipeline.
    pub fn new(context: &GpuContext, layout: &wgpu::BindGroupLayout) -> Self {
        elg_core::elg_zone!("pipeline mipmap");

        let device = &context.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mipmap"),
            source: wgpu::ShaderSource::Wgsl(include_str!("../../shaders/mipmap.wgsl").into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mipmap"),
            bind_group_layouts: &[Some(layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mipmap"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: context.pipeline_cache(),
        });
        context.note_pipeline_made();

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout: layout.clone(),
            sampler,
        }
    }

    pub(crate) fn generate_into(
        &self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        levels: u32,
    ) {
        let device = &context.device;
        for level in 1..levels {
            let view = |mip: u32| {
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: mip,
                    mip_level_count: Some(1),
                    ..Default::default()
                })
            };
            let (source, target) = (view(level - 1), view(level));
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mipmap"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mipmap"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn make_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    view: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("image"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(view),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// The bind group layout and samplers used to bind cached image textures.
pub(crate) struct ImageBindings<'a> {
    pub layout: &'a wgpu::BindGroupLayout,
    pub linear: &'a wgpu::Sampler,
    pub nearest: &'a wgpu::Sampler,
}

impl TextureCache {
    /// The bind group (texture and sampler) for `image` with the requested `interpolation`,
    /// uploading the texture first and recording mip generation into `encoder` when linear
    /// filtering needs it. `None` when the image is empty or too large.
    pub(crate) fn bind_group_into(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        image: &Arc<Image>,
        interpolation: ImageInterpolation,
        bindings: ImageBindings<'_>,
        mips: &MipPipeline,
    ) -> Option<wgpu::BindGroup> {
        if let Some(cached) = self.images.get_mut(&image.id()) {
            cached.stamp.touch(self.frame, self.now);
            return Some(match interpolation {
                ImageInterpolation::Linear => {
                    if !cached.mips_generated {
                        mips.generate_into(context, encoder, &cached.texture, cached.levels);
                        cached.mips_generated = true;
                    }
                    cached
                        .linear_group
                        .get_or_insert_with(|| {
                            make_bind_group(
                                &context.device,
                                bindings.layout,
                                &cached.view,
                                bindings.linear,
                            )
                        })
                        .clone()
                }
                ImageInterpolation::Nearest => cached
                    .nearest_group
                    .get_or_insert_with(|| {
                        make_bind_group(
                            &context.device,
                            bindings.layout,
                            &cached.view,
                            bindings.nearest,
                        )
                    })
                    .clone(),
            });
        }
        let (width, height) = (image.width, image.height);
        let limit = context.device.limits().max_texture_dimension_2d;
        if width == 0 || height == 0 || width > limit || height > limit {
            elg_core::log_error(&format!(
                "an image of {width}x{height} pixels cannot be drawn"
            ));
            return None;
        }
        let levels = mip_count(width, height);
        let texture = context.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("image"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_DST
                | wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        context.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &premultiplied(image),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: Some(height),
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        let mips_generated = interpolation == ImageInterpolation::Linear;
        if mips_generated {
            mips.generate_into(context, encoder, &texture, levels);
        }
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (linear_group, nearest_group, bind_group) = match interpolation {
            ImageInterpolation::Linear => {
                let group =
                    make_bind_group(&context.device, bindings.layout, &view, bindings.linear);
                (Some(group.clone()), None, group)
            }
            ImageInterpolation::Nearest => {
                let group =
                    make_bind_group(&context.device, bindings.layout, &view, bindings.nearest);
                (None, Some(group.clone()), group)
            }
        };
        let bytes = (0..levels)
            .map(|l| u64::from((width >> l).max(1)) * u64::from((height >> l).max(1)) * 4)
            .sum();
        let stamp = Stamp::new(self.frame, self.now, bytes);
        self.images.insert(
            image.id(),
            Cached {
                stamp,
                texture,
                view,
                levels,
                mips_generated,
                linear_group,
                nearest_group,
                bytes,
            },
        );
        Some(bind_group)
    }

    /// The bind group (texture and sampler) for `image`, uploading it first if needed. `None` when
    /// the image is empty or too large for the device.
    pub fn bind_group(
        &mut self,
        context: &GpuContext,
        image: &Arc<Image>,
        layout: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        mips: &MipPipeline,
    ) -> Option<wgpu::BindGroup> {
        let mut encoder = context
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("mipmaps"),
            });
        let group = self.bind_group_into(
            context,
            &mut encoder,
            image,
            ImageInterpolation::Linear,
            ImageBindings {
                layout,
                linear: sampler,
                nearest: sampler,
            },
            mips,
        );
        {
            elg_core::elg_zone!("gpu submit: image upload");

            context.submit([encoder.finish()]);
        }
        context.checkpoint(format_args!("the mips of an image"));
        group
    }

    /// Starts frame number `frame` at time `now`: images the frame draws are stamped with them.
    pub fn begin_frame(&mut self, frame: u64, now: f64) {
        self.frame = frame;
        self.now = now;
    }

    /// Releases image textures no frame has drawn for 10 seconds, and the least recently used ones
    /// beyond 512 MB, leaving those this frame drew.
    pub fn end_frame(&mut self) -> usize {
        let limits = Limits {
            max_age: 10.0,
            budget: 512 << 20,
        };
        evict(
            &mut self.images,
            |cached| cached.stamp,
            self.frame,
            self.now,
            limits,
        )
    }

    /// How many images have textures.
    pub fn len(&self) -> usize {
        self.images.len()
    }

    /// Whether no image has a texture.
    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// The bytes all cached textures take on the GPU.
    pub fn bytes(&self) -> u64 {
        self.images.values().map(|c| c.bytes).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mip_chains_run_down_to_one_pixel() {
        assert_eq!(
            [
                mip_count(1, 1),
                mip_count(2, 2),
                mip_count(64, 64),
                mip_count(100, 30),
                mip_count(5, 1)
            ],
            [1, 2, 7, 7, 3]
        );
    }

    #[test]
    fn premultiplying_in_linear_light_keeps_opaque_colours_and_removes_transparent_ones() {
        let table = premultiply_table();
        assert_eq!(table[255 * 256 + 200], 200, "opaque pixels are unchanged");
        assert_eq!(table[200], 0, "a transparent pixel keeps no colour");
        // Half alpha white is linear 0.5 premultiplied, which is stored as sRGB 188.
        assert!((i32::from(table[128 * 256 + 255]) - 188).abs() <= 1);
    }
}
