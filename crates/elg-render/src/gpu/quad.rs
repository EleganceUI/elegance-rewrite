//! The quad pipeline: one instanced, shader-drawn primitive for rectangles, shadows, glyphs,
//! images and layers, in painter's order.

use crate::gpu::helpers::StagingVertexBuffer;
use crate::gpu::{GpuContext, TARGET_FORMAT};
use bytemuck::{Pod, Zeroable};
use std::sync::{Mutex, OnceLock};

/// What the shader draws for an instance (`params.y`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    /// A rounded rectangle with fill and border.
    Rect = 0,
    Glyph = 1,
    /// A layer's image.
    Layer = 2,
    /// A layer's blurred alpha, tinted: its drop shadow.
    LayerShadow = 3,
    BoxShadow = 4,
    /// A filled path, through its coverage mask.
    Path = 5,
    Image = 6,
    InnerShadow = 7,
    /// A layer's inner shadow: its blurred inverse alpha where the layer's content is.
    LayerInnerShadow = 8,
}

/// How a rectangle is filled (`params.z`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Paint {
    Solid = 0,
    Linear = 1,
    Radial = 2,
    Elliptical = 3,
    Angular = 4,
    Backdrop = 5,
}

/// One primitive, 160 bytes, laid out as the shader's instance inputs: ten vectors of four floats.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Pod, Zeroable)]
pub struct QuadInstance {
    /// x, y, width, height in pixels.
    pub rect: [f32; 4],
    /// Corner radii (top-left, top-right, bottom-right, bottom-left), or texture coordinates.
    pub shape: [f32; 4],
    /// Linear premultiplied colour.
    pub color: [f32; 4],
    /// Linear premultiplied border colour, or per-kind values.
    pub border_color: [f32; 4],
    /// x: border width or similar; y: kind; z: paint; w: first gradient stop.
    pub params: [f32; 4],
    /// The paint's geometry.
    pub gradient: [f32; 4],
    /// The innermost clip's rectangle.
    pub clip_rect: [f32; 4],
    /// The innermost clip's corner radii.
    pub clip_radii: [f32; 4],
    /// x: stop count; y: shadow sigma; zw: per-kind.
    pub extra: [f32; 4],
    /// The rectangle of the enclosing clips.
    pub clip_scissor: [f32; 4],
}

impl QuadInstance {
    /// An instance of `kind` with everything else zero.
    pub fn new(kind: Kind) -> Self {
        Self {
            params: [0.0, kind as u32 as f32, 0.0, 0.0],
            ..Self::default()
        }
    }

    /// Selects the paint and where its stops start.
    pub fn with_paint(mut self, paint: Paint, first_stop: u32, stop_count: u32) -> Self {
        self.params[2] = paint as u32 as f32;
        self.params[3] = first_stop as f32;
        self.extra[0] = stop_count as f32;
        self
    }
}

const _: () = assert!(std::mem::size_of::<QuadInstance>() == 160);

/// What one pass draws: the instances, the gradient stop table they index, and which image each
/// stretch of them samples.
#[derive(Clone, Copy)]
pub struct Draw<'a> {
    /// The instances, in painter's order.
    pub instances: &'a [QuadInstance],
    /// The gradient stops.
    pub stops: &'a [[f32; 4]],
    /// Stretches of instances that share an image.
    pub runs: &'a [Run],
    /// The second image (group 2): a snapshot of what the pass drew before, for the instances
    /// that read it. A blank texel when there is none.
    pub second: Option<&'a wgpu::BindGroup>,
    /// Draw by keeping only the destination's share the source's alpha leaves, to mask it.
    pub masking: bool,
    /// Limits drawing to this rectangle of the target, in pixels: x, y, width, height.
    pub scissor: Option<[u32; 4]>,
}

/// A stretch of instances drawn with the same image bound, or none.
pub struct Run {
    /// Which instances.
    pub instances: std::ops::Range<u32>,
    /// The image's texture and sampler.
    pub image: Option<wgpu::BindGroup>,
    /// A second image for just this run, instead of the pass's.
    pub second: Option<wgpu::BindGroup>,
}

/// How many entries of the stop table are in a row of its texture (`STOPS_WIDTH` of the shader).
const STOPS_WIDTH: u32 = 1024;

/// The stop table as a texture of `STOPS_WIDTH` entries to a row, the rows after the last entry
/// zero. A texture and not a storage buffer, so that the adapters that have none (WebGL) draw too.
fn stops_texture(context: &GpuContext, stops: &[[f32; 4]]) -> wgpu::TextureView {
    let rows = (stops.len() as u32).div_ceil(STOPS_WIDTH).max(1);
    let mut data = stops.to_vec();

    data.resize((rows * STOPS_WIDTH) as usize, [0.0; 4]);

    let size = wgpu::Extent3d {
        width: STOPS_WIDTH,
        height: rows,
        depth_or_array_layers: 1,
    };
    let texture = context.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("stops"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });

    context.queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(&data),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(STOPS_WIDTH * 16),
            rows_per_image: Some(rows),
        },
        size,
    );

    texture.create_view(&wgpu::TextureViewDescriptor::default())
}

/// Maximum distinct target sizes whose frame uniform buffer + blank-stops bind group are kept
/// alive for reuse across passes.
const CACHED_FRAME_SIZES: usize = 8;

/// Minimum reusable vertex instance buffer capacity in bytes (16 KiB ≈ 100 quad instances).
const MIN_INSTANCE_BUFFER_BYTES: u64 = 16 * 1024;

/// Reusable per-pipeline GPU buffers and bind groups so steady-state frames avoid per-pass
/// `create_buffer` / `create_bind_group` churn in DX12/Vulkan drivers.
#[derive(Default)]
struct QuadScratch {
    generation: u64,
    /// Growing `VERTEX | COPY_DST` buffer written at disjoint offsets across passes in one
    /// submission and reset to offset 0 once submitted.
    instances: StagingVertexBuffer,
    /// Cached `(size, uniform buffer, blank-stops bind group)` entries by pass target dimensions.
    frames: Vec<((u32, u32), wgpu::Buffer, wgpu::BindGroup)>,
}

/// Lazy shader module and blend-mode pipelines for one focused quad shader variant.
#[derive(Default)]
struct VariantPipelines {
    module: OnceLock<wgpu::ShaderModule>,
    over: OnceLock<wgpu::RenderPipeline>,
    mask: OnceLock<wgpu::RenderPipeline>,
}

impl VariantPipelines {
    fn pipeline(
        &self,
        context: &GpuContext,
        layout: &wgpu::PipelineLayout,
        label: &'static str,
        source: &'static str,
        masking: bool,
    ) -> &wgpu::RenderPipeline {
        let slot = if masking { &self.mask } else { &self.over };
        slot.get_or_init(|| {
            let _zone = elg_core::profile::Zone::new(label);
            let module = self.module.get_or_init(|| {
                context
                    .device
                    .create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some(label),
                        source: wgpu::ShaderSource::Wgsl(source.into()),
                    })
            });
            let blend = if masking { MASK_BLEND } else { OVER_BLEND };
            create_quad_pipeline(context, layout, module, label, blend)
        })
    }
}

/// The pipeline, created lazily per shader variant as frames need them.
///
/// Splitting the instanced quad renderer into focused shaders that share one `PipelineLayout`
/// (`basic`, `paint`, `blend`, `shadow`, each supporting both normal and mask blending) avoids
/// compiling one monolithic uber-shader in FXC/DX12, cutting first-frame shader compilation from
/// seconds to tens of milliseconds.
pub struct QuadPipeline {
    basic: VariantPipelines,
    paint: VariantPipelines,
    blend: VariantPipelines,
    shadow: VariantPipelines,
    layout: wgpu::PipelineLayout,
    /// Layout of group 0 and group 2: a texture and a sampler.
    pub image_layout: wgpu::BindGroupLayout,
    /// Layout of group 1: gradient stops and the frame uniform.
    pub frame_layout: wgpu::BindGroupLayout,
    image: wgpu::BindGroup,
    /// A cached 1x1 blank stops texture view reused whenever a pass has no gradient stops.
    blank_stops: wgpu::TextureView,
    /// The trilinear sampler images are drawn with.
    pub sampler: wgpu::Sampler,
    /// The nearest-neighbour sampler for crisp pixel-art and sprite images, clamped to mip 0.
    pub nearest_sampler: wgpu::Sampler,
    scratch: Mutex<QuadScratch>,
}

fn image_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("quad image"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

fn quad_vertex_attributes() -> [wgpu::VertexAttribute; 10] {
    std::array::from_fn(|i| wgpu::VertexAttribute {
        format: wgpu::VertexFormat::Float32x4,
        offset: (i * 16) as u64,
        shader_location: i as u32,
    })
}

fn create_quad_pipeline(
    context: &GpuContext,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    label: &'static str,
    blend: wgpu::BlendState,
) -> wgpu::RenderPipeline {
    let attributes = quad_vertex_attributes();
    context.note_pipeline_made();
    context
        .device
        .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(label),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<QuadInstance>() as u64,
                    step_mode: wgpu::VertexStepMode::Instance,
                    attributes: &attributes,
                })],
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: TARGET_FORMAT,
                    blend: Some(blend),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: context.pipeline_cache(),
        })
}

const OVER_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

const MASK_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::SrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::SrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum QuadVariant {
    Basic,
    Paint,
    Blend,
    Shadow,
}

/// Chooses the smallest focused shader variant that can draw `inst`.
fn instance_variant(inst: &QuadInstance) -> QuadVariant {
    let kind = inst.params[1];
    let paint = inst.params[2];
    if kind == Kind::Rect as u32 as f32 || kind == Kind::Path as u32 as f32 {
        if paint == Paint::Solid as u32 as f32 {
            QuadVariant::Basic
        } else {
            QuadVariant::Paint
        }
    } else if kind == Kind::Layer as u32 as f32 {
        if inst.params[0] > 0.0 || inst.params[2] > 0.0 {
            QuadVariant::Blend
        } else {
            QuadVariant::Basic
        }
    } else if kind == Kind::BoxShadow as u32 as f32
        || kind == Kind::InnerShadow as u32 as f32
        || kind == Kind::LayerInnerShadow as u32 as f32
    {
        QuadVariant::Shadow
    } else {
        QuadVariant::Basic
    }
}

impl QuadPipeline {
    pub(crate) fn new(context: &GpuContext) -> Self {
        let device = &context.device;
        let image_layout = image_layout(device);
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("quad frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("quad"),
            bind_group_layouts: &[
                Some(&image_layout),
                Some(&frame_layout),
                Some(&image_layout),
            ],
            immediate_size: 0,
        });
        // Groups 0 and 2 hold a transparent texel until a primitive needs a real image.
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("quad blank"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let view = texture.create_view(&Default::default());
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let nearest_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("quad nearest"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 0.0,
            ..Default::default()
        });
        let image = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("quad blank"),
            layout: &image_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        let blank_stops_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("quad blank stops"),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let blank_stops = blank_stops_texture.create_view(&Default::default());
        Self {
            basic: VariantPipelines::default(),
            paint: VariantPipelines::default(),
            blend: VariantPipelines::default(),
            shadow: VariantPipelines::default(),
            layout,
            image_layout,
            frame_layout,
            sampler,
            nearest_sampler,
            image,
            blank_stops,
            scratch: Mutex::new(QuadScratch {
                generation: context.generation(),
                ..QuadScratch::default()
            }),
        }
    }

    fn pipeline_for(
        &self,
        context: &GpuContext,
        variant: QuadVariant,
        masking: bool,
    ) -> &wgpu::RenderPipeline {
        match variant {
            QuadVariant::Basic => self.basic.pipeline(
                context,
                &self.layout,
                if masking {
                    "pipeline quad basic mask"
                } else {
                    "pipeline quad basic"
                },
                concat!(
                    include_str!("../../shaders/quad_common.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_basic.wgsl"),
                ),
                masking,
            ),
            QuadVariant::Paint => self.paint.pipeline(
                context,
                &self.layout,
                if masking {
                    "pipeline quad paint mask"
                } else {
                    "pipeline quad paint"
                },
                concat!(
                    include_str!("../../shaders/quad_common.wgsl"),
                    "\n",
                    include_str!("../../shaders/common_srgb.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_stops.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_paint.wgsl"),
                ),
                masking,
            ),
            QuadVariant::Blend => self.blend.pipeline(
                context,
                &self.layout,
                if masking {
                    "pipeline quad blend mask"
                } else {
                    "pipeline quad blend"
                },
                concat!(
                    include_str!("../../shaders/quad_common.wgsl"),
                    "\n",
                    include_str!("../../shaders/common_srgb.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_stops.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_blend.wgsl"),
                ),
                masking,
            ),
            QuadVariant::Shadow => self.shadow.pipeline(
                context,
                &self.layout,
                if masking {
                    "pipeline quad shadow mask"
                } else {
                    "pipeline quad shadow"
                },
                concat!(
                    include_str!("../../shaders/quad_common.wgsl"),
                    "\n",
                    include_str!("../../shaders/common_erf.wgsl"),
                    "\n",
                    include_str!("../../shaders/quad_shadow.wgsl"),
                ),
                masking,
            ),
        }
    }

    /// Forces creation of all lazy pipelines (used when pre-compiling all shaders).
    pub(crate) fn make_every_pipeline(&self, context: &GpuContext) {
        for variant in [
            QuadVariant::Basic,
            QuadVariant::Paint,
            QuadVariant::Blend,
            QuadVariant::Shadow,
        ] {
            let _ = self.pipeline_for(context, variant, false);
            let _ = self.pipeline_for(context, variant, true);
        }
    }

    /// Resets the per-submission instance buffer write cursor after the frame's command buffer has
    /// been submitted so the next frame reuses the same GPU buffer from offset 0.
    pub(crate) fn end_submission(&self) {
        let mut scratch = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        scratch.instances.end_submission();
    }

    /// Uploads `instances` into a disjoint slice of the reusable vertex buffer for the current
    /// submission, growing the buffer when needed.
    fn stage_instances(
        &self,
        context: &GpuContext,
        instances: &[QuadInstance],
    ) -> (wgpu::Buffer, u64, u64) {
        let bytes = bytemuck::cast_slice(instances);
        let len = bytes.len() as u64;

        let mut scratch = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        if scratch.generation != context.generation() {
            *scratch = QuadScratch {
                generation: context.generation(),
                ..QuadScratch::default()
            };
        }

        let (buffer, offset) =
            scratch
                .instances
                .reserve(context, "quads", MIN_INSTANCE_BUFFER_BYTES, len);
        drop(scratch);

        context.queue.write_buffer(&buffer, offset, bytes);

        (buffer, offset, len)
    }

    /// Returns a cached frame uniform buffer + blank-stops bind group for `size`, or creates a
    /// bind group pairing the cached uniform buffer with `stops`.
    fn frame_group(
        &self,
        context: &GpuContext,
        size: (u32, u32),
        stops: &[[f32; 4]],
    ) -> wgpu::BindGroup {
        let mut scratch = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        if scratch.generation != context.generation() {
            *scratch = QuadScratch {
                generation: context.generation(),
                ..QuadScratch::default()
            };
        }

        let (frame_buffer, blank_group) =
            if let Some(pos) = scratch.frames.iter().position(|(s, _, _)| *s == size) {
                // Move recently used size to the back.
                let last = scratch.frames.len() - 1;
                scratch.frames.swap(pos, last);
                let (_, buf, group) = &scratch.frames[last];
                (buf.clone(), group.clone())
            } else {
                let frame = [size.0 as f32, size.1 as f32, 0.0, 0.0];
                let buf = super::buffer_with_contents(
                    &context.device,
                    &wgpu::util::BufferInitDescriptor {
                        label: Some("frame"),
                        contents: bytemuck::bytes_of(&frame),
                        usage: wgpu::BufferUsages::UNIFORM,
                    },
                );
                let group = context
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("quad frame"),
                        layout: &self.frame_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&self.blank_stops),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: buf.as_entire_binding(),
                            },
                        ],
                    });
                if scratch.frames.len() >= CACHED_FRAME_SIZES {
                    scratch.frames.remove(0);
                }
                scratch.frames.push((size, buf.clone(), group.clone()));
                (buf, group)
            };
        drop(scratch);

        if stops.is_empty() {
            return blank_group;
        }

        let stops_view = stops_texture(context, stops);
        context
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("quad frame"),
                layout: &self.frame_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&stops_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: frame_buffer.as_entire_binding(),
                    },
                ],
            })
    }

    /// Records a quad pass into `encoder`, clearing `target` to `clear` (linear, premultiplied)
    /// when given, or keeping what is there.
    pub(crate) fn draw_into(
        &self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        clear: Option<[f32; 4]>,
        draw: &Draw<'_>,
    ) {
        let Draw {
            instances,
            stops,
            runs,
            second,
            masking,
            scissor,
        } = *draw;
        let load = match clear {
            Some([r, g, b, a]) => wgpu::LoadOp::Clear(wgpu::Color {
                r: r.into(),
                g: g.into(),
                b: b.into(),
                a: a.into(),
            }),
            None => wgpu::LoadOp::Load,
        };

        if instances.is_empty() {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("quads"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some([x, y, w, h]) = scissor {
                pass.set_scissor_rect(x, y, w, h);
            }
            return;
        }

        let frame_group = self.frame_group(context, size, stops);
        let (instance_buffer, instance_offset, instance_len) =
            self.stage_instances(context, instances);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("quads"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        if let Some([x, y, w, h]) = scissor {
            pass.set_scissor_rect(x, y, w, h);
        }
        pass.set_bind_group(1, &frame_group, &[]);
        let default_second = second.unwrap_or(&self.image);
        pass.set_bind_group(2, default_second, &[]);
        pass.set_vertex_buffer(
            0,
            instance_buffer.slice(instance_offset..instance_offset + instance_len),
        );
        let mut second_overridden = false;
        let mut active: Option<QuadVariant> = None;
        for run in runs {
            pass.set_bind_group(0, run.image.as_ref().unwrap_or(&self.image), &[]);
            if let Some(override_second) = run.second.as_ref() {
                pass.set_bind_group(2, override_second, &[]);
                second_overridden = true;
            } else if second_overridden {
                pass.set_bind_group(2, default_second, &[]);
                second_overridden = false;
            }
            let mut start = run.instances.start;
            while start < run.instances.end {
                let variant = instance_variant(&instances[start as usize]);
                let mut end = start + 1;
                while end < run.instances.end
                    && instance_variant(&instances[end as usize]) == variant
                {
                    end += 1;
                }
                if active != Some(variant) {
                    pass.set_pipeline(self.pipeline_for(context, variant, masking));
                    active = Some(variant);
                }
                pass.draw(0..4, start..end);
                start = end;
            }
        }
    }

    /// Draws `instances` in order into `target`, after clearing it to `clear` (linear, premultiplied)
    /// when given, or keeping what is there. `stops` is the gradient stop table the instances index.
    pub fn draw(
        &self,
        context: &GpuContext,
        target: &wgpu::TextureView,
        size: (u32, u32),
        clear: Option<[f32; 4]>,
        draw: &Draw<'_>,
    ) {
        let mut encoder = context
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("quads"),
            });
        self.draw_into(context, &mut encoder, target, size, clear, draw);
        {
            elg_core::elg_zone!("gpu submit: quads");

            context.submit([encoder.finish()]);
        }
        self.end_submission();
        context.checkpoint(format_args!("a quad pass"));
    }
}

/// Holds the quad pipeline, creating it on first use (no pipeline exists until a frame needs one).
#[derive(Default)]
pub struct LazyQuadPipeline(OnceLock<QuadPipeline>);

impl LazyQuadPipeline {
    /// The pipeline, creating it if this is the first call.
    pub fn get(&self, context: &GpuContext) -> &QuadPipeline {
        self.0.get_or_init(|| QuadPipeline::new(context))
    }

    /// Whether the pipeline has been created yet.
    pub fn is_created(&self) -> bool {
        self.0.get().is_some()
    }
}
