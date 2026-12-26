//! Drawing a scene into a target.

use crate::display::{
    Damage, ImageInterpolation, PixelRect, Scene, ScrollChanges, VideoFrames, duplicate_scroll_ids,
};
use crate::gpu::quad::{Draw, Run};
use crate::gpu::retention::share_budget;
use crate::gpu::{
    Blur, Channels, Effects, GlyphMode, GlyphPlacements, GpuContext, GpuTimer, LazyQuadPipeline,
    MASK_SAMPLES, MaskKey, Member, MipPipeline, PathMasks, Plan, QuadBatch, SharedAtlas, Source,
    TARGET_FORMAT, Target, TextureCache, TexturePool, TileCache, TileOptions, VideoTextures,
    build_plan_ahead, build_plan_framed, clear_color,
};
use crate::gpu::{Kind, QuadInstance, ReaderSpec};
use elg_geometry::Rect;
use elg_text::{FontLibrary, GlyphCache, GlyphKey, Waker};
use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::{Arc, OnceLock};

/// How many bytes of intermediate images a window may keep for reuse, beyond what the frame being
/// drawn needs.
const INTERMEDIATE_BUDGET: u64 = 64 << 20;

/// What a call to [`Renderer::render`] could not draw.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RenderReport {
    /// Commands the renderer does not draw yet.
    pub unsupported: usize,
}

/// Which texture a stretch of instances samples.
#[derive(Debug, Clone, PartialEq, Eq)]
enum RunKey {
    Image(u64, ImageInterpolation),
    Mask(MaskKey),
    Atlas,
    Video(u64, u64),
    Layer(u32),
    Shadow(u32),
    InnerShadow(u32),
}

/// What the frame's earlier passes made, by layer: the layer's image (blurred if it is), the blurred
/// alpha for its drop shadow, and for its inner shadow the blurred inverse alpha with the raw image.
#[derive(Default)]
struct Done {
    layers: HashMap<u32, wgpu::BindGroup>,
    shadows: HashMap<u32, wgpu::BindGroup>,
    inner: HashMap<u32, (wgpu::BindGroup, wgpu::BindGroup)>,
}

/// How many texture-view bind groups `Renderer` caches across frames (glyph atlas, pooled layers,
/// snapshots, and shadow masks).
const CACHED_VIEW_GROUPS: usize = 32;

/// Maximum bytes of cached blurred offscreen layers kept across frames.
const BLUR_LAYER_CACHE_BUDGET: u64 = 16 << 20;

/// Frames an unused cached blurred layer stays alive before returning to `TexturePool`.
const BLUR_LAYER_IDLE_FRAMES: u64 = 60;

/// A cached blurred offscreen layer reused across damage rects and frames while its geometry and
/// blur parameters remain unchanged.
struct CachedBlurLayer {
    size: (u32, u32),
    blur: crate::gpu::BlurSpec,
    instances: Vec<QuadInstance>,
    stops: Vec<[f32; 4]>,
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

fn hash_blur_layer(
    size: (u32, u32),
    blur: crate::gpu::BlurSpec,
    instances: &[QuadInstance],
    stops: &[[f32; 4]],
) -> u64 {
    use std::hash::{Hash, Hasher};

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    size.hash(&mut hasher);
    blur.sigma.to_bits().hash(&mut hasher);
    blur.clamp_edges.hash(&mut hasher);
    bytemuck::cast_slice::<QuadInstance, u8>(instances).hash(&mut hasher);
    bytemuck::cast_slice::<[f32; 4], u8>(stops).hash(&mut hasher);
    hasher.finish()
}

/// Draws scenes. Pipelines are created when a frame first needs them.
#[derive(Default)]
pub struct Renderer {
    quads: Arc<LazyQuadPipeline>,
    /// Device generation that `quads` belongs to when shared across windows.
    quads_generation: u64,
    mips: OnceLock<MipPipeline>,
    textures: TextureCache,
    masks: PathMasks,
    tiles: TileCache,
    videos: VideoTextures,
    /// The frames of video sources to draw from, when the caller has taken them; otherwise each
    /// call takes its own.
    video_frames: Option<VideoFrames>,
    /// Whether kept tiles are still good in the next frame; the caller then says what changed.
    keep_tiles: bool,
    /// Set to draw scroll views directly instead of from tiles.
    direct_scrolls: bool,
    blur: Blur,
    /// Pool of transient layer, blur, and snapshot textures reused across frames.
    pool: TexturePool,
    /// Cached static blurred offscreen layers keyed by content hash.
    blurred_layers: crate::gpu::retention::FrameBudgetCache<u64, CachedBlurLayer>,
    /// Cached bind groups for the glyph atlas and pooled transient texture views, stamped with
    /// the last frame used so evicted views are dropped promptly.
    view_groups: crate::gpu::helpers::ViewBindGroupCache,
    /// The glyph atlas this renderer draws text from, which the renderers of other windows can draw from too.
    glyphs: Member,
    frame: u64,
    /// The device generation everything above was made for.
    generation: u64,
}

impl Renderer {
    /// A renderer with no pipelines yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Gives the renderer the fonts glyph runs refer to. Call it again when fonts are added. They are the
    /// fonts of every renderer that shares its atlas.
    pub fn set_fonts(&mut self, fonts: Arc<FontLibrary>) {
        // The atlas's workers hold the old library; the next frame makes it again from this one.
        self.glyphs.atlas().set_fonts(fonts);
    }

    /// Chooses whether frames wait for glyph fields (the default) or draw without the ones not
    /// made yet. See [`GlyphMode`].
    pub fn set_glyph_mode(&mut self, mode: GlyphMode) {
        self.glyphs.atlas().set_mode(mode);
    }

    /// Sets the directory glyph fields are kept in between runs, or none.
    pub fn set_glyph_cache(&mut self, cache: Option<GlyphCache>) {
        self.glyphs.atlas().set_cache(cache);
    }

    /// Sets what is called, from a worker thread, when a glyph field is made. It should only wake
    /// the thread that draws, which then draws a frame.
    pub fn set_glyph_waker(&mut self, waker: Option<Waker>) {
        self.glyphs.atlas().set_waker(waker);
    }

    /// Gives the glyph atlas page other sides than the usual 512 to 2048, for tests of a page that
    /// fills up.
    pub fn set_glyph_page_limits(&mut self, initial: u32, max: u32) {
        self.glyphs.atlas().set_page_limits(initial, max);
    }

    /// Draws text from `atlas`, which other renderers draw from too, instead of one of its own: a window's text
    /// is made once for every window of the device.
    pub fn share_glyph_atlas(&mut self, atlas: &SharedAtlas) {
        self.glyphs = atlas.join();
    }

    /// Reuses `quads` across windows on the same device so opening tool or popup windows does not
    /// recompile quad shaders and allocate new pipeline states and scratch buffers.
    pub fn share_quad_pipeline(&mut self, quads: &Arc<LazyQuadPipeline>, generation: u64) {
        self.quads = Arc::clone(quads);
        self.quads_generation = generation;
    }

    /// Whether glyph fields are still being made or have been put on the page since text was last
    /// drawn again, so a frame is worth drawing.
    pub fn glyphs_pending(&self) -> bool {
        self.glyphs.is_pending() || self.glyphs.has_arrived()
    }

    /// Whether glyph fields are still being made or have not been put on the page yet.
    pub fn glyphs_in_flight(&self) -> bool {
        self.glyphs.is_pending()
    }

    /// Whether glyphs were put on the page that no frame has drawn the text of yet.
    pub fn glyphs_arrived(&self) -> bool {
        self.glyphs.has_arrived()
    }

    /// Puts the glyph fields that are done on the atlas and returns the glyphs that arrived since
    /// the last call, so the text that waited for them can be drawn again.
    pub fn poll_glyphs(&mut self, context: &GpuContext) -> HashSet<GlyphKey> {
        self.follow_device(context);

        self.glyphs.poll(context)
    }

    /// The glyph atlas this renderer draws text from, made or not.
    pub fn glyph_atlas(&self) -> &SharedAtlas {
        self.glyphs.atlas()
    }

    /// Monotonic epoch of the glyph atlas's fonts and cache settings.
    pub(crate) fn glyph_epoch(&self) -> u64 {
        self.glyphs.epoch()
    }

    /// The glyph atlas, once a frame with text has made it.
    pub fn atlas(&self) -> Option<&SharedAtlas> {
        self.glyphs.atlas().is_made().then(|| self.glyphs.atlas())
    }

    /// Puts the scene's glyphs on the atlas page and returns where they are. A scene with no
    /// glyphs, or a renderer with no fonts, makes no atlas.
    fn prepare_glyphs(&mut self, context: &GpuContext, scene: &Scene) -> GlyphPlacements {
        elg_core::elg_zone!("prepare glyphs");

        if !has_glyphs(&scene.commands) {
            return GlyphPlacements::new();
        }

        self.glyphs.prepare(context, scene)
    }

    /// Whether the quad pipeline exists yet.
    pub fn has_quad_pipeline(&self) -> bool {
        self.quads.is_created()
    }

    /// The images that have textures on the GPU.
    pub fn textures(&self) -> &TextureCache {
        &self.textures
    }

    /// The path masks that have been drawn.
    pub fn masks(&self) -> &PathMasks {
        &self.masks
    }

    /// Groups consecutive instances that sample the same texture, recording any uploads/masks into
    /// `encoder`. Updates `Kind::Path` instance UVs to match bucketed mask dimensions.
    fn runs(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        batch: &mut QuadBatch,
        done: &Done,
    ) -> Vec<Run> {
        // Bound once for every glyph quad of the pass (reused from cache while atlas view stays valid).
        let atlas_group = self.glyphs.view().map(|view| self.bind(context, &view));
        let pipeline = self.quads.get(context);
        let mips = self
            .mips
            .get_or_init(|| MipPipeline::new(context, &pipeline.image_layout));
        // Fewer effects draw paths without multisampling.
        let samples = if context.effects() == Effects::Full {
            MASK_SAMPLES
        } else {
            1
        };

        let mut runs: Vec<Run> = Vec::new();
        let mut current: Option<RunKey> = None;
        for (index, source) in batch.sources.iter().enumerate() {
            let key = source.as_ref().map(|s| match s {
                Source::Image(image, interpolation) => RunKey::Image(image.id(), *interpolation),
                Source::Mask(mask) => RunKey::Mask(mask.key(samples)),
                Source::Atlas => RunKey::Atlas,
                Source::Video(frame) => RunKey::Video(frame.source, frame.frame_id),
                Source::Layer(id) => RunKey::Layer(*id),
                Source::LayerShadow(id) => RunKey::Shadow(*id),
                Source::LayerInnerShadow(id) => RunKey::InnerShadow(*id),
            });
            let index = index as u32;
            // Rect, BoxShadow, and InnerShadow never sample group(0), so they merge into any
            // preceding run that does not override group(2) (avoiding draw-call splits between
            // alternating rects and glyph runs).
            if key.is_none()
                && let Some(run) = runs.last_mut()
                && run.second.is_none()
            {
                run.instances.end = index + 1;
                continue;
            }
            if let Some(run) = runs.last_mut()
                && key == current
            {
                if let Some(Source::Mask(mask)) = source
                    && let Some((_, uv_max)) = self.masks.bind_group_into(
                        context,
                        encoder,
                        mask,
                        samples,
                        &pipeline.image_layout,
                        &pipeline.sampler,
                    )
                {
                    batch.instances[index as usize].shape = [0.0, 0.0, uv_max[0], uv_max[1]];
                }
                run.instances.end = index + 1;
                continue;
            }
            let mut second = None;
            let group = match source {
                Some(Source::Image(image, interpolation)) => self.textures.bind_group_into(
                    context,
                    encoder,
                    image,
                    *interpolation,
                    crate::gpu::images::ImageBindings {
                        layout: &pipeline.image_layout,
                        linear: &pipeline.sampler,
                        nearest: &pipeline.nearest_sampler,
                    },
                    mips,
                ),
                Some(Source::Mask(mask)) => self
                    .masks
                    .bind_group_into(
                        context,
                        encoder,
                        mask,
                        samples,
                        &pipeline.image_layout,
                        &pipeline.sampler,
                    )
                    .map(|(group, uv_max)| {
                        batch.instances[index as usize].shape = [0.0, 0.0, uv_max[0], uv_max[1]];
                        group
                    }),
                Some(Source::Atlas) => atlas_group.clone(),
                Some(Source::Video(frame)) => self.videos.bind_group_into(
                    context,
                    encoder,
                    frame,
                    &pipeline.image_layout,
                    &pipeline.sampler,
                ),
                Some(Source::Layer(id)) => done.layers.get(id).cloned(),
                Some(Source::LayerShadow(id)) => done.shadows.get(id).cloned(),
                Some(Source::LayerInnerShadow(id)) => done.inner.get(id).map(|(blurred, raw)| {
                    second = Some(raw.clone());
                    blurred.clone()
                }),
                // Pre-bind the glyph atlas on a leading source-less run so subsequent glyphs merge
                // into this same draw call.
                None => atlas_group.clone(),
            };
            // A texture that cannot be made leaves the blank one bound, which is transparent, so
            // its instances draw nothing.
            runs.push(Run {
                instances: index..index + 1,
                image: group,
                second,
            });
            current = if key.is_none() && atlas_group.is_some() {
                Some(RunKey::Atlas)
            } else {
                key
            };
        }
        runs
    }

    /// A bind group for sampling `view` with the quad pipeline's sampler, cached per texture view
    /// so steady-state frames do not recreate DX12/Vulkan bind groups every pass.
    fn bind(&mut self, context: &GpuContext, view: &wgpu::TextureView) -> wgpu::BindGroup {
        let frame = self.frame;
        let quads = &self.quads;

        self.view_groups
            .get_or_insert(view, frame, CACHED_VIEW_GROUPS, || {
                let quad = quads.get(context);
                context
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("image"),
                        layout: &quad.image_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&quad.sampler),
                            },
                        ],
                    })
            })
    }

    /// Copies `region` of `texture` into a pooled texture and, for a backdrop, blurs it inside
    /// `encoder`.
    fn snapshot(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        spec: ReaderSpec,
        keep: &mut Vec<(wgpu::Texture, wgpu::TextureView)>,
    ) -> wgpu::BindGroup {
        let size = (spec.region.width as u32, spec.region.height as u32);
        let (copy, view) = self.pool.acquire(
            context,
            "snapshot",
            size.0,
            size.1,
            TARGET_FORMAT,
            wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        );
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: spec.region.x as u32,
                    y: spec.region.y as u32,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyTextureInfo {
                texture: &copy,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
        );
        if spec.sigma <= 0.0 {
            let group = self.bind(context, &view);
            keep.push((copy, view));
            return group;
        }
        // What lies past the window's edge repeats it, so the edges do not darken.
        let layout = self.quads.get(context).image_layout.clone();
        let blurred_view = self.blur.blur_into(
            context,
            encoder,
            &mut self.pool,
            keep,
            &layout,
            &view,
            size,
            spec.sigma,
            Channels::Color,
            true,
        );
        keep.push((copy, view));
        self.bind(context, &blurred_view)
    }

    /// Clears `rect` of the image to `color` and nothing outside it: the previous frame's pixels
    /// there are zeroed through the masking blend, then the colour is drawn over them.
    fn clear_region(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        rect: [u32; 4],
        color: [f32; 4],
    ) {
        let area = [
            rect[0] as f32,
            rect[1] as f32,
            rect[2] as f32,
            rect[3] as f32,
        ];
        let quad = |color: [f32; 4]| QuadInstance {
            rect: area,
            color,
            clip_rect: area,
            clip_scissor: area,
            ..QuadInstance::new(Kind::Rect)
        };
        let mut draw = |instance: &QuadInstance, masking| {
            let draw = Draw {
                instances: std::slice::from_ref(instance),
                stops: &[],
                runs: &[Run {
                    instances: 0..1,
                    image: None,
                    second: None,
                }],
                second: None,
                masking,
                scissor: Some(rect),
            };
            self.quads
                .get(context)
                .draw_into(context, encoder, view, size, None, &draw);
        };
        draw(&quad([0.0; 4]), true);
        draw(&quad(color), false);
    }

    /// Draws one pass's instances into `texture` inside `encoder`. An instance that reads what the
    /// pass drew so far starts a new part of the pass, after the region it reads has been copied
    /// out.
    #[allow(clippy::too_many_arguments)]
    fn render_pass(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        texture: &wgpu::Texture,
        view: &wgpu::TextureView,
        size: (u32, u32),
        clear: [f32; 4],
        region: Option<[u32; 4]>,
        batch: &mut QuadBatch,
        done: &Done,
        keep: &mut Vec<(wgpu::Texture, wgpu::TextureView)>,
    ) {
        if let Some(rect) = region {
            self.clear_region(context, encoder, view, size, rect, clear);
        }
        let runs = self.runs(context, encoder, batch, done);
        let count = batch.instances.len();
        let mut start = 0;
        while start < count || start == 0 {
            let reader = batch.readers.get(start).copied().flatten();
            let end = (start + 1..count)
                .find(|&i| batch.readers.get(i).is_some_and(Option::is_some))
                .unwrap_or(count);
            // A first instance that reads the image finds it cleared, not blank.
            if start == 0 && reader.is_some() && region.is_none() {
                let empty = Draw {
                    instances: &[],
                    stops: &[],
                    runs: &[],
                    second: None,
                    masking: false,
                    scissor: None,
                };
                self.quads.get(context).draw_into(
                    context,
                    encoder,
                    view,
                    size,
                    Some(clear),
                    &empty,
                );
            }
            let second = reader.map(|spec| self.snapshot(context, encoder, texture, spec, keep));
            // The runs that fall in this part, numbered from its first instance.
            let part: Vec<Run> = runs
                .iter()
                .filter(|run| run.instances.start < end as u32 && run.instances.end > start as u32)
                .map(|run| Run {
                    instances: run.instances.start.max(start as u32) - start as u32
                        ..run.instances.end.min(end as u32) - start as u32,
                    image: run.image.clone(),
                    second: run.second.clone(),
                })
                .collect();
            let draw = Draw {
                instances: &batch.instances[start..end],
                stops: &batch.stops,
                runs: &part,
                second: second.as_ref(),
                masking: false,
                scissor: region,
            };
            // The first part clears the image; the rest draw over it.
            let load = if start == 0 && reader.is_none() && region.is_none() {
                Some(clear)
            } else {
                None
            };
            self.quads
                .get(context)
                .draw_into(context, encoder, view, size, load, &draw);
            if end >= count {
                break;
            }
            start = end;
        }
    }

    /// Keeps only what `mask`'s alpha leaves of `image`, by drawing the mask over it with the
    /// masking blend.
    fn apply_mask(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
        mask: &wgpu::BindGroup,
    ) {
        let everything = [0.0, 0.0, size.0 as f32, size.1 as f32];
        let quad = QuadInstance {
            rect: everything,
            shape: everything,
            color: [0.0, 0.0, 0.0, 1.0],
            params: [0.0, Kind::Layer as u32 as f32, 0.0, 1.0],
            clip_rect: everything,
            clip_scissor: everything,
            ..QuadInstance::default()
        };
        let runs = [Run {
            instances: 0..1,
            image: Some(mask.clone()),
            second: None,
        }];
        let draw = Draw {
            instances: &[quad],
            stops: &[],
            runs: &runs,
            second: None,
            masking: true,
            scissor: None,
        };
        self.quads
            .get(context)
            .draw_into(context, encoder, view, size, None, &draw);
    }

    /// Draws all of `scene` into `target`, clearing it to the scene's background first.
    pub fn render(&mut self, context: &GpuContext, scene: &Scene, target: &Target) -> RenderReport {
        self.render_with_timer(context, scene, target, None)
    }

    /// Like [`render`](Self::render), recording optional GPU timestamps into the same frame
    /// encoder.
    pub(crate) fn render_with_timer(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        target: &Target,
        mut timer: Option<&mut GpuTimer>,
    ) -> RenderReport {
        self.begin_frame(context);

        let glyphs = self.prepare_glyphs(context, scene);
        let videos = self.frames_of(scene);
        let mut plan = self.plan(
            context,
            scene,
            &glyphs,
            &videos,
            (target.width, target.height),
            None,
        );
        let mut encoder = context
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        if let Some(t) = timer.as_deref_mut() {
            t.begin_in(&mut encoder);
        }
        let mut keep = Vec::new();
        let report = self.run_plan(
            context,
            &mut encoder,
            scene,
            &mut plan,
            target,
            None,
            &mut keep,
        );
        let timed = timer.as_deref_mut().is_some_and(|t| t.end_in(&mut encoder));
        {
            elg_core::elg_zone!("gpu submit: frame");

            context.submit([encoder.finish()]);
        }
        if self.quads.is_created() {
            self.quads.get(context).end_submission();
        }
        self.masks.end_submission();
        self.blur.end_submission();
        context.checkpoint(format_args!("a frame"));
        if timed && let Some(t) = timer {
            t.finish_submitted(context);
        }
        for (texture, view) in keep {
            self.pool.release(texture, view, self.frame);
        }
        self.end_frame(context);
        report
    }

    /// The plan for `scene`, with its scroll views drawn from tiles.
    fn plan(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        glyphs: &GlyphPlacements,
        videos: &VideoFrames,
        pixels: (u32, u32),
        region: Option<Rect>,
    ) -> Plan {
        elg_core::elg_zone!("plan");

        let direct = duplicate_scroll_ids(scene);
        let tiles = (!self.direct_scrolls).then_some(TileOptions {
            lookup: &mut self.tiles,
            direct: &direct,
        });

        build_plan_framed(
            scene,
            context.effects(),
            glyphs,
            region,
            tiles,
            Some(videos),
            Some(pixels),
        )
    }

    /// The frames of the video sources `scene` draws: those the caller took, or the newest now.
    fn frames_of(&self, scene: &Scene) -> VideoFrames {
        self.video_frames
            .clone()
            .unwrap_or_else(|| VideoFrames::of(scene))
    }

    /// Gives the renderer the frames of the video sources to draw from, taken once for a frame of
    /// the window so that everything drawn for it shows the same pictures. With none, each call
    /// takes the newest frames.
    pub fn set_video_frames(&mut self, frames: Option<VideoFrames>) {
        self.video_frames = frames;
    }

    /// Chooses whether tiles drawn for one frame are used by the next. Off (the default), every
    /// frame draws its tiles again; on, the caller must say what changed with
    /// [`release_tiles`](Self::release_tiles) before each frame.
    pub fn keep_tiles(&mut self, keep: bool) {
        self.keep_tiles = keep;
    }

    /// Draws up to `most` of the tiles one tile outside what `scene`'s scroll views show, where
    /// their content reaches, for the frames that scroll to them. Draws nothing of `target`.
    /// Returns how many were drawn; none unless tiles are kept from frame to frame.
    pub fn draw_tiles_ahead(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        target: &Target,
        most: usize,
    ) -> usize {
        if !self.keep_tiles || self.direct_scrolls {
            return 0;
        }

        // The frame last drawn stays the frame whose images are needed, so what it shows is not
        // idle while the tiles ahead are drawn.
        self.resume_frame(context);

        let glyphs = self.prepare_glyphs(context, scene);
        let videos = self.frames_of(scene);
        let direct = duplicate_scroll_ids(scene);
        let options = TileOptions {
            lookup: &mut self.tiles,
            direct: &direct,
        };
        let mut plan = build_plan_ahead(
            scene,
            context.effects(),
            &glyphs,
            options,
            most,
            Some(&videos),
            Some((target.width, target.height)),
        );
        let count = plan.tiles.len();

        if count > 0 {
            let mut encoder =
                context
                    .device
                    .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                        label: Some("tiles ahead"),
                    });
            let mut keep = Vec::new();
            self.run_plan(
                context,
                &mut encoder,
                scene,
                &mut plan,
                target,
                None,
                &mut keep,
            );
            {
                elg_core::elg_zone!("gpu submit: tiles ahead");

                context.submit([encoder.finish()]);
            }
            if self.quads.is_created() {
                self.quads.get(context).end_submission();
            }
            self.masks.end_submission();
            self.blur.end_submission();
            context.checkpoint(format_args!("tiles ahead"));
            for (texture, view) in keep {
                self.pool.release(texture, view, self.frame);
            }
        }

        self.end_frame(context);

        count
    }

    /// Makes scroll views draw their content directly instead of from tiles, for comparing the two.
    pub fn draw_scrolls_directly(&mut self, direct: bool) {
        self.direct_scrolls = direct;
    }

    /// Releases the tiles whose content changed, and those of scroll views that are gone.
    pub fn release_tiles(&mut self, changes: &ScrollChanges) {
        self.tiles.release_changed(changes);
    }

    /// Releases every tile.
    pub fn release_all_tiles(&mut self) {
        self.tiles.release_all();
    }

    /// The tiles that are kept.
    pub fn tiles(&self) -> &TileCache {
        &self.tiles
    }

    /// Drops everything made on a device that has since been replaced. The fonts stay: they are
    /// data, and the glyphs the next frame draws are made again for the new device's atlas.
    fn follow_device(&mut self, context: &GpuContext) {
        if self.generation == context.generation() {
            return;
        }

        // The atlas is the device's, and is made again for the new one by whoever asks it for glyphs next.
        let glyphs = std::mem::take(&mut self.glyphs);
        let shared_quads =
            (self.quads_generation == context.generation()).then(|| Arc::clone(&self.quads));
        let keep_tiles = self.keep_tiles;
        let video_frames = self.video_frames.take();
        let direct_scrolls = self.direct_scrolls;
        let frame = self.frame;

        *self = Self::new();
        self.glyphs = glyphs;
        if let Some(quads) = shared_quads {
            self.quads = quads;
            self.quads_generation = context.generation();
        }
        self.keep_tiles = keep_tiles;
        self.video_frames = video_frames;
        self.direct_scrolls = direct_scrolls;
        self.frame = frame;
        self.generation = context.generation();
    }

    /// Goes on with the frame last begun, at a later time, instead of starting another.
    fn resume_frame(&mut self, context: &GpuContext) {
        self.follow_device(context);

        let now = elg_core::seconds_now();

        self.textures.begin_frame(self.frame, now);
        self.masks.begin_frame(self.frame, now);
        self.tiles.begin_frame(self.frame, now);
        self.videos.begin_frame(self.frame, now);
    }

    fn begin_frame(&mut self, context: &GpuContext) {
        elg_core::elg_zone!("begin frame");

        self.follow_device(context);
        self.frame += 1;
        let now = elg_core::seconds_now();
        self.textures.begin_frame(self.frame, now);
        self.masks.begin_frame(self.frame, now);
        self.tiles.begin_frame(self.frame, now);
        self.videos.begin_frame(self.frame, now);

        if !self.keep_tiles {
            self.tiles.release_all();
        }
    }

    /// Releases what no frame has used for too long, or that is over budget, leaving what this
    /// frame drew with.
    fn end_frame(&mut self, context: &GpuContext) {
        elg_core::elg_zone!("end frame (budgets, pipeline cache)");

        self.textures.end_frame();
        self.videos.end_frame();
        self.masks.end_frame_scratch();
        self.evict_blurred_layers();
        self.pool.end_frame(self.frame);
        self.blur.end_frame(self.frame);
        // Drop cached bind groups whose texture views were not used recently so evicted pooled
        // textures and resized targets are released promptly.
        self.view_groups.retain_recent(self.frame, 4);

        // Path masks and tiles are the window's intermediate images kept for reuse, and share one
        // budget.
        share_budget(&mut [&mut self.masks, &mut self.tiles], INTERMEDIATE_BUDGET);

        // Reclaim completed transient GPU resources even when timestamp queries are unavailable.
        let _ = context.device.poll(wgpu::PollType::Poll);

        // Pipelines made this frame go to disk, from this thread and not the UI's.
        context.save_pipeline_cache();
    }

    /// Draws only the `damage` of `scene` into `target`, which holds the previous frame; everything
    /// else keeps its pixels. Each rectangle is drawn with layers, masks and paths made for it alone.
    pub fn render_damage(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        target: &Target,
        damage: &Damage,
    ) -> RenderReport {
        self.render_damage_with_timer(context, scene, target, damage, None)
    }

    /// Like [`render_damage`](Self::render_damage), recording optional GPU timestamps into the
    /// same frame encoder.
    pub(crate) fn render_damage_with_timer(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        target: &Target,
        damage: &Damage,
        timer: Option<&mut GpuTimer>,
    ) -> RenderReport {
        self.render_damage_with_flat(context, scene, target, damage, None, timer)
    }

    /// Like [`render_damage_with_timer`](Self::render_damage_with_timer), optionally reusing an
    /// already-flattened scene to order damage rectangles for readers without re-flattening.
    pub(crate) fn render_damage_with_flat(
        &mut self,
        context: &GpuContext,
        scene: &Scene,
        target: &Target,
        damage: &Damage,
        flat: Option<&crate::display::FlatScene<'_>>,
        mut timer: Option<&mut GpuTimer>,
    ) -> RenderReport {
        self.begin_frame(context);

        let glyphs = self.prepare_glyphs(context, scene);
        let videos = self.frames_of(scene);
        let mut encoder = context
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame damage"),
            });
        if let Some(t) = timer.as_deref_mut() {
            t.begin_in(&mut encoder);
        }
        let mut keep = Vec::new();
        let mut report = RenderReport::default();
        let ordered = match flat {
            Some(flat) => order_for_readers_flat(scene, flat, damage),
            None => order_for_readers(scene, damage),
        };
        for rect in &ordered {
            let x0 = rect.x.max(0) as u64;
            let y0 = rect.y.max(0) as u64;
            let x1 = (i64::from(rect.x) + i64::from(rect.width)).clamp(0, i64::from(target.width))
                as u64;
            let y1 = (i64::from(rect.y) + i64::from(rect.height)).clamp(0, i64::from(target.height))
                as u64;
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            let scissor = [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32];
            let area = Rect::new(
                scissor[0] as f32,
                scissor[1] as f32,
                scissor[2] as f32,
                scissor[3] as f32,
            );
            let mut plan = self.plan(
                context,
                scene,
                &glyphs,
                &videos,
                (target.width, target.height),
                Some(area),
            );
            let part = self.run_plan(
                context,
                &mut encoder,
                scene,
                &mut plan,
                target,
                Some(scissor),
                &mut keep,
            );
            report.unsupported += part.unsupported;
        }
        let timed = timer.as_deref_mut().is_some_and(|t| t.end_in(&mut encoder));
        {
            elg_core::elg_zone!("gpu submit: frame damage");

            context.submit([encoder.finish()]);
        }
        if self.quads.is_created() {
            self.quads.get(context).end_submission();
        }
        self.masks.end_submission();
        self.blur.end_submission();
        context.checkpoint(format_args!("a damaged frame"));
        if timed && let Some(t) = timer {
            t.finish_submitted(context);
        }
        for (texture, view) in keep {
            self.pool.release(texture, view, self.frame);
        }
        self.end_frame(context);
        report
    }

    fn evict_blurred_layers(&mut self) {
        let current = self.frame;
        let pool = &mut self.pool;
        self.blurred_layers.evict(
            current,
            BLUR_LAYER_IDLE_FRAMES,
            BLUR_LAYER_CACHE_BUDGET,
            |entry| pool.release(entry.texture, entry.view, current),
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_plan(
        &mut self,
        context: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        scene: &Scene,
        plan: &mut Plan,
        target: &Target,
        region: Option<[u32; 4]>,
        keep: &mut Vec<(wgpu::Texture, wgpu::TextureView)>,
    ) -> RenderReport {
        elg_core::elg_zone!("run plan");

        let mut done = Done::default();

        // The tiles kept from before are composited as they are.
        for tile in plan.tiles.iter().filter(|tile| !tile.drawn) {
            if let Some(group) = self.tiles.take_group(&tile.key) {
                done.layers.insert(tile.layer, group);
            }
        }

        let layer_usage = wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::TEXTURE_BINDING;
        let mut unsupported = 0;
        for pass in &mut plan.passes {
            unsupported += pass.batch.unsupported;
            let Some(id) = pass.layer else {
                let clear = clear_color(scene.background);
                self.render_pass(
                    context,
                    encoder,
                    &target.texture,
                    &target.view,
                    (target.width, target.height),
                    clear,
                    region,
                    &mut pass.batch,
                    &done,
                    keep,
                );
                continue;
            };
            let limit = context.device.limits().max_texture_dimension_2d;
            if pass.size.0 > limit || pass.size.1 > limit {
                elg_core::log_error(&format!(
                    "a layer of {}x{} pixels is too large to draw",
                    pass.size.0, pass.size.1
                ));
                continue;
            }
            let drawn_tile = plan.tiles.iter().find(|t| t.drawn && t.layer == id);

            // Cache static self-contained blurred layers across damage rects and frames so
            // ambient blurred backdrops (like a glow behind animated content) are blurred once
            // instead of on every damage rect of every frame.
            let blur_cache_key = pass
                .blur
                .filter(|_| {
                    drawn_tile.is_none()
                        && pass.mask.is_none()
                        && pass.shadow_blur.is_none()
                        && pass.inner_shadow_blur.is_none()
                        && pass.batch.sources.iter().all(Option::is_none)
                        && pass.batch.readers.iter().all(Option::is_none)
                })
                .map(|blur| {
                    (
                        blur,
                        hash_blur_layer(pass.size, blur, &pass.batch.instances, &pass.batch.stops),
                    )
                });

            if let Some((blur, key)) = blur_cache_key
                && let Some(cached) = self.blurred_layers.get_if(&key, self.frame, |cached| {
                    cached.size == pass.size
                        && cached.blur == blur
                        && cached.instances == pass.batch.instances
                        && cached.stops == pass.batch.stops
                })
            {
                done.layers.insert(id, cached.group.clone());
                continue;
            }

            let (layer_texture, layer_view) = if drawn_tile.is_some() {
                let target = Target::offscreen(context, pass.size.0, pass.size.1);
                (target.texture, target.view)
            } else {
                self.pool.acquire(
                    context,
                    "layer target",
                    pass.size.0,
                    pass.size.1,
                    TARGET_FORMAT,
                    layer_usage,
                )
            };
            let layer_size = (pass.size.0.max(1), pass.size.1.max(1));
            self.render_pass(
                context,
                encoder,
                &layer_texture,
                &layer_view,
                layer_size,
                [0.0; 4],
                None,
                &mut pass.batch,
                &done,
                keep,
            );
            if let Some(mask) = pass.mask.and_then(|id| done.layers.get(&id)).cloned() {
                self.apply_mask(context, encoder, &layer_view, layer_size, &mask);
            }
            let layout = self.quads.get(context).image_layout.clone();
            // A blurred layer is sampled from its blurred image instead.
            let blurred = pass.blur.map(|b| {
                self.blur.blur_into(
                    context,
                    encoder,
                    &mut self.pool,
                    keep,
                    &layout,
                    &layer_view,
                    layer_size,
                    b.sigma,
                    Channels::Color,
                    b.clamp_edges,
                )
            });

            if let (Some((blur, key)), Some(_)) = (blur_cache_key, &blurred)
                && let Some((blur_tex, blur_view)) = keep.pop()
            {
                let quad = self.quads.get(context);
                let group = context
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("cached blurred layer"),
                        layout: &quad.image_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&blur_view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&quad.sampler),
                            },
                        ],
                    });
                let bytes = u64::from(blur_tex.width()) * u64::from(blur_tex.height()) * 8;
                if let Some(prev) = self.blurred_layers.insert(
                    key,
                    CachedBlurLayer {
                        size: pass.size,
                        blur,
                        instances: pass.batch.instances.clone(),
                        stops: pass.batch.stops.clone(),
                        texture: blur_tex,
                        view: blur_view,
                        group: group.clone(),
                    },
                    self.frame,
                    bytes,
                ) {
                    keep.push((prev.texture, prev.view));
                }
                done.layers.insert(id, group);
                keep.push((layer_texture, layer_view));
                continue;
            }

            let group = self.bind(context, blurred.as_ref().unwrap_or(&layer_view));
            done.layers.insert(id, group.clone());

            // A tile that was drawn is kept for the frames that follow.
            if let Some(tile) = drawn_tile {
                let image = Target {
                    texture: layer_texture,
                    view: layer_view,
                    width: layer_size.0,
                    height: layer_size.1,
                };
                self.tiles.insert(tile.key, image, group, tile.ahead);

                continue;
            }

            if let Some(sigma) = pass.shadow_blur {
                let alpha = self.blur.blur_into(
                    context,
                    encoder,
                    &mut self.pool,
                    keep,
                    &layout,
                    &layer_view,
                    layer_size,
                    sigma,
                    Channels::Alpha,
                    false,
                );
                done.shadows.insert(id, self.bind(context, &alpha));
            }
            if let Some(sigma) = pass.inner_shadow_blur {
                let inverse = self.blur.blur_into(
                    context,
                    encoder,
                    &mut self.pool,
                    keep,
                    &layout,
                    &layer_view,
                    layer_size,
                    sigma,
                    Channels::InverseAlpha,
                    false,
                );
                done.inner.insert(
                    id,
                    (
                        self.bind(context, &inverse),
                        self.bind(context, &layer_view),
                    ),
                );
            }
            keep.push((layer_texture, layer_view));
        }
        RenderReport { unsupported }
    }
}

/// The damage rectangles in an order that lets every effect reading other pixels see them current.
///
/// A backdrop blur or blend mode draws in one rectangle and reads from others; those must be drawn
/// first. Rectangles that read each other cannot be ordered and are merged into their bounding box.
fn order_for_readers(scene: &Scene, damage: &Damage) -> Vec<PixelRect> {
    if damage.rects.len() <= 1 {
        return damage.rects.clone();
    }
    let flat = crate::display::FlatScene::of(scene);
    order_for_readers_flat(scene, &flat, damage)
}

fn order_for_readers_flat(
    scene: &Scene,
    flat: &crate::display::FlatScene<'_>,
    damage: &Damage,
) -> Vec<PixelRect> {
    if damage.rects.len() <= 1 {
        return damage.rects.clone();
    }
    let scale = scene.scale;
    let pixels = |r: Rect| {
        let (x0, y0) = (
            (r.min_x() * scale).floor() as i64,
            (r.min_y() * scale).floor() as i64,
        );
        let (x1, y1) = (
            (r.max_x() * scale).ceil() as i64,
            (r.max_y() * scale).ceil() as i64,
        );
        (x0, y0, x1, y1)
    };
    let overlap = |a: (i64, i64, i64, i64), b: (i64, i64, i64, i64)| {
        a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
    };
    let edges = |p: &PixelRect| {
        (
            i64::from(p.x),
            i64::from(p.y),
            i64::from(p.x) + i64::from(p.width),
            i64::from(p.y) + i64::from(p.height),
        )
    };
    let readers: Vec<_> = flat.items.iter().filter_map(|item| item.reader).collect();
    let mut rects = damage.rects.clone();
    loop {
        // after[i] holds the rectangles that must be drawn before rectangle i.
        let after: Vec<Vec<usize>> = rects
            .iter()
            .enumerate()
            .map(|(i, rect)| {
                let mut before = Vec::new();
                for reader in &readers {
                    if !overlap(pixels(reader.draws), edges(rect)) {
                        continue;
                    }
                    for (j, other) in rects.iter().enumerate() {
                        if j != i
                            && overlap(pixels(reader.reads), edges(other))
                            && !before.contains(&j)
                        {
                            before.push(j);
                        }
                    }
                }
                before
            })
            .collect();
        let mut order = Vec::new();
        let mut placed = vec![false; rects.len()];
        while let Some(next) =
            (0..rects.len()).find(|&i| !placed[i] && after[i].iter().all(|&j| placed[j]))
        {
            placed[next] = true;
            order.push(rects[next]);
        }
        if order.len() == rects.len() {
            return order;
        }
        // Whatever could not be placed waits on each other: draw it as one rectangle.
        let stuck: Vec<PixelRect> = (0..rects.len())
            .filter(|&i| !placed[i])
            .map(|i| rects[i])
            .collect();
        let merged = stuck.iter().skip(1).fold(stuck[0], |all, r| all.union(*r));
        rects = order.into_iter().chain(std::iter::once(merged)).collect();
    }
}

/// Whether any command in the tree draws glyphs.
fn has_glyphs(commands: &[crate::display::Command]) -> bool {
    crate::display::any_command(commands, &mut |command| {
        matches!(command, crate::display::Command::Glyphs(_))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{Command, RectCommand};
    use elg_geometry::{CornerRadii, Size};
    use elg_paint::{BackdropFill, Color, ShapeStyle};

    fn rect(x: f32, w: f32, fill: ShapeStyle) -> Command {
        Command::Rect(RectCommand {
            rect: Rect::new(x, 0.0, w, 20.0),
            radii: CornerRadii::default(),
            fill,
            border: Color::CLEAR,
            border_width: 0.0,
        })
    }

    fn scene(commands: Vec<Command>) -> Scene {
        Scene {
            size: Size::new(400.0, 20.0),
            scale: 1.0,
            background: Color::WHITE,
            commands,
        }
    }

    fn px(x: i32, width: u32) -> PixelRect {
        PixelRect {
            x,
            y: 0,
            width,
            height: 20,
        }
    }

    fn glass(x: f32) -> Command {
        rect(
            x,
            20.0,
            ShapeStyle::Backdrop(BackdropFill {
                blur: 40.0,
                ..Default::default()
            }),
        )
    }

    #[test]
    fn a_rectangle_a_reader_reads_is_drawn_before_the_rectangle_holding_the_reader() {
        let s = scene(vec![glass(190.0)]);
        let (left, panel) = (px(150, 10), px(190, 20));
        for rects in [vec![left, panel], vec![panel, left]] {
            assert_eq!(order_for_readers(&s, &Damage { rects }), vec![left, panel]);
        }
    }

    #[test]
    fn rectangles_with_nothing_to_read_keep_their_order() {
        let s = scene(vec![]);
        let rects = vec![px(200, 10), px(0, 10)];
        assert_eq!(
            order_for_readers(
                &s,
                &Damage {
                    rects: rects.clone()
                }
            ),
            rects
        );
    }

    #[test]
    fn readers_that_read_each_other_are_merged() {
        let s = scene(vec![glass(100.0), glass(150.0)]);
        let ordered = order_for_readers(
            &s,
            &Damage {
                rects: vec![px(100, 20), px(150, 20)],
            },
        );
        assert_eq!(ordered, vec![px(100, 70)]);
    }
}
