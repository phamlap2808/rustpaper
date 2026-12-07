//! wgpu rendering for image and shader wallpapers (F2).
//!
//! The video wallpaper kind never touches this module: no wgpu surface is
//! created for video (see `src/video.rs`).

use std::borrow::Cow;
use std::path::Path;

use anyhow::Context;
use raw_window_handle::{HasWindowHandle, RawDisplayHandle};

/// WGSL for the image wallpaper pipeline: fullscreen triangle sampling the
/// decoded image with aspect-fill UVs baked into a per-window uniform buffer.
const IMAGE_WGSL: &str = r#"
struct ImageUniforms {
    uv_scale: vec2<f32>,
    uv_offset: vec2<f32>,
}

@group(0) @binding(0) var<uniform> uniforms: ImageUniforms;
@group(0) @binding(1) var image_tex: texture_2d<f32>;
@group(0) @binding(2) var image_sampler: sampler;

struct VSOut {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> VSOut {
    let positions = array<vec2<f32>, 3>(
        vec2<f32>(-1.0, -1.0),
        vec2<f32>(3.0, -1.0),
        vec2<f32>(-1.0, 3.0),
    );
    let p = positions[index];
    var out: VSOut;
    out.position = vec4<f32>(p, 0.0, 1.0);
    // v flipped so texture row 0 lands at the top of the screen.
    out.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
    return out;
}

@fragment
fn fs_main(in: VSOut) -> @location(0) vec4<f32> {
    let uv = in.uv * uniforms.uv_scale + uniforms.uv_offset;
    return textureSample(image_tex, image_sampler, uv);
}
"#;

/// Per-window image resources: aspect-fill UV buffer + bind group.
pub struct ImageGpu {
    #[allow(dead_code)]
    uv_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

/// Shared GPU state: device/queue plus the pipelines and resources for the
/// image and shader wallpaper kinds.
pub struct Gpu {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// Surface format, decided at the first `configure_surface`.
    format: Option<wgpu::TextureFormat>,
    // Shader wallpaper.
    shader_pipeline: Option<wgpu::RenderPipeline>,
    shader_uniform_buffer: Option<wgpu::Buffer>,
    shader_bind_group: Option<wgpu::BindGroup>,
    // Image wallpaper.
    image_pipeline: Option<wgpu::RenderPipeline>,
    image_bind_group_layout: Option<wgpu::BindGroupLayout>,
    image_texture: Option<wgpu::Texture>,
    image_view: Option<wgpu::TextureView>,
    image_sampler: Option<wgpu::Sampler>,
    image_size: Option<(u32, u32)>,
}

impl Gpu {
    /// Create the wgpu instance, adapter and device (main thread; the async
    /// requests are driven with `pollster::block_on`).
    pub fn new() -> anyhow::Result<Self> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::METAL,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .context("failed to request a wgpu adapter")?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .context("failed to request a wgpu device")?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            format: None,
            shader_pipeline: None,
            shader_uniform_buffer: None,
            shader_bind_group: None,
            image_pipeline: None,
            image_bind_group_layout: None,
            image_texture: None,
            image_view: None,
            image_sampler: None,
            image_size: None,
        })
    }

    /// Create a surface for a winit window.
    ///
    /// `raw_display` is the event loop's display handle (winit's
    /// `ActiveEventLoop` implements `HasDisplayHandle`); wgpu requires a
    /// display handle for surface creation even on Metal, where the backend
    /// itself ignores it.
    ///
    /// SAFETY: the returned `Surface<'static>` outlives the borrow because
    /// the window outlives the surface: surfaces are released before windows
    /// during teardown, and no window is dropped while its surface lives.
    pub fn create_surface(
        &self,
        window: &winit::window::Window,
        raw_display: RawDisplayHandle,
    ) -> anyhow::Result<wgpu::Surface<'static>> {
        let window_handle = window
            .window_handle()
            .map_err(|e| anyhow::anyhow!("window handle error: {e}"))?;
        // SAFETY: the window (and its NSView) outlive the surface — surfaces
        // are released before windows during teardown — and the AppKit
        // display handle stays valid for the lifetime of the process.
        let target = wgpu::SurfaceTargetUnsafe::RawHandle {
            raw_display_handle: Some(raw_display),
            raw_window_handle: window_handle.as_raw(),
        };
        let surface = unsafe { self.instance.create_surface_unsafe(target) }
            .map_err(|e| anyhow::anyhow!("create surface failed: {e:?}"))?;
        Ok(surface)
    }

    /// Configure a surface for the given drawable size, deciding the surface
    /// format/present mode from the adapter capabilities on first use.
    pub fn configure_surface(
        &mut self,
        surface: &wgpu::Surface,
        width: u32,
        height: u32,
    ) -> anyhow::Result<()> {
        let caps = surface.get_capabilities(&self.adapter);
        if self.format.is_none() {
            self.format = Some(
                [wgpu::TextureFormat::Bgra8UnormSrgb, wgpu::TextureFormat::Rgba8UnormSrgb]
                    .into_iter()
                    .find(|f| caps.formats.contains(f))
                    .or_else(|| caps.formats.first().copied())
                    .context("surface reports no formats")?,
            );
        }
        let format = self.format.context("format not set")?;
        let present_mode = [
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Fifo,
        ]
        .into_iter()
        .find(|m| caps.present_modes.contains(m))
        .or_else(|| caps.present_modes.first().copied())
        .context("surface reports no present modes")?;
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Auto) {
            wgpu::CompositeAlphaMode::Auto
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .context("surface reports no alpha modes")?
        };
        surface.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                present_mode,
                desired_maximum_frame_latency: 2,
                alpha_mode,
                view_formats: Vec::new(),
            },
        );
        Ok(())
    }

    /// Compile the shader wallpaper WGSL (no-op if already set up).
    ///
    /// The bundled `.wgsl` files declare a uniform struct with exactly
    /// `time: f32` and `resolution: vec2<f32>` (F2).
    pub fn ensure_shader(&mut self, path: &Path) -> anyhow::Result<()> {
        if self.shader_pipeline.is_some() {
            return Ok(());
        }
        let format = self.format.context("configure a surface before setting up shaders")?;
        let source = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read shader {}", path.display()))?;
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::from(source)),
        });
        let bind_group_layout =
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    }],
                });
        let pipeline_layout =
            self.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&bind_group_layout)],
                    immediate_size: 0,
                });
        // Uniform layout (WGSL std): time: f32 @0, pad @4, resolution: vec2<f32> @8.
        let uniform_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &bind_group_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(
                    uniform_buffer.as_entire_buffer_binding(),
                ),
            }],
        });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: 1,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        self.shader_pipeline = Some(pipeline);
        self.shader_uniform_buffer = Some(uniform_buffer);
        self.shader_bind_group = Some(bind_group);
        log::debug!("shader pipeline ready from {}", path.display());
        Ok(())
    }

    /// Decode an image wallpaper and upload it as a texture (no-op if already
    /// set up), then build the image pipeline.
    pub fn ensure_image(&mut self, path: &Path) -> anyhow::Result<()> {
        if self.image_texture.is_some() {
            return Ok(());
        }
        let format = self.format.context("configure a surface before loading images")?;
        let img = image::open(path)
            .with_context(|| format!("failed to decode image {}", path.display()))?;
        let rgba = img.to_rgba8();
        let (width, height) = (rgba.width(), rgba.height());
        let pixels = rgba.into_raw();

        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });

        // Upload with rows padded to wgpu's 256-byte row alignment.
        let row_bytes = (width as usize) * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT as usize;
        let padded = row_bytes.div_ceil(align) * align;
        let mut upload = vec![0u8; padded * (height as usize)];
        for y in 0..height as usize {
            upload[y * padded..y * padded + row_bytes]
                .copy_from_slice(&pixels[y * row_bytes..(y + 1) * row_bytes]);
        }
        self.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &upload,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded as u32),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );

        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: None,
            format: None,
            dimension: None,
            usage: None,
            aspect: wgpu::TextureAspect::All,
            base_mip_level: 0,
            mip_level_count: None,
            base_array_layer: 0,
            array_layer_count: None,
            swizzle: Default::default(),
        });
        self.image_sampler = Some(self.device.create_sampler(&wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: None,
            anisotropy_clamp: 1,
            border_color: None,
        }));
        self.image_texture = Some(texture);
        self.image_view = Some(view);
        self.image_size = Some((width, height));
        self.setup_image_pipeline(format)?;
        log::debug!("image wallpaper loaded: {} ({}x{})", path.display(), width, height);
        Ok(())
    }

    fn setup_image_pipeline(&mut self, format: wgpu::TextureFormat) -> anyhow::Result<()> {
        let module = self.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(Cow::from(IMAGE_WGSL)),
        });
        let bind_group_layout =
            self.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &[
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::D2,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                    ],
                });
        let pipeline_layout =
            self.device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &[Some(&bind_group_layout)],
                    immediate_size: 0,
                });
        let pipeline = self
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    strip_index_format: None,
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: None,
                    unclipped_depth: false,
                    polygon_mode: wgpu::PolygonMode::Fill,
                    conservative: false,
                },
                depth_stencil: None,
                multisample: wgpu::MultisampleState {
                    count: 1,
                    mask: !0,
                    alpha_to_coverage_enabled: false,
                },
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            });
        self.image_pipeline = Some(pipeline);
        self.image_bind_group_layout = Some(bind_group_layout);
        Ok(())
    }

    /// Build the per-window image bind group with aspect-fill UVs for the
    /// given window size (F2: `scale = max(win_w/img_w, win_h/img_h)`,
    /// centered crop).
    pub fn create_image_bind_group(&self, win_w: u32, win_h: u32) -> anyhow::Result<ImageGpu> {
        let (img_w, img_h) = self.image_size.context("image not loaded")?;
        let layout = self
            .image_bind_group_layout
            .as_ref()
            .context("image pipeline not set up")?;
        let texture_view = self.image_view.as_ref().context("image not loaded")?;
        let sampler = self.image_sampler.as_ref().context("image not loaded")?;

        let af = crate::wallpaper::aspect_fill(
            img_w as f32,
            img_h as f32,
            win_w as f32,
            win_h as f32,
        );
        let drawn_w = img_w as f32 * af.scale;
        let drawn_h = img_h as f32 * af.scale;
        // screen_uv * uv_scale + uv_offset maps screen space onto the
        // centered crop of the image in texture space.
        let uv_scale = [win_w as f32 / drawn_w, win_h as f32 / drawn_h];
        let uv_offset = [af.offset_x / drawn_w, af.offset_y / drawn_h];
        let mut data = [0u8; 16];
        data[0..4].copy_from_slice(&uv_scale[0].to_ne_bytes());
        data[4..8].copy_from_slice(&uv_scale[1].to_ne_bytes());
        data[8..12].copy_from_slice(&uv_offset[0].to_ne_bytes());
        data[12..16].copy_from_slice(&uv_offset[1].to_ne_bytes());

        let uv_buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.queue.write_buffer(&uv_buffer, 0, &data);
        let bind_group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::Buffer(uv_buffer.as_entire_buffer_binding()),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        });
        Ok(ImageGpu {
            uv_buffer,
            bind_group,
        })
    }

    /// Render one shader frame: write `time`/`resolution` uniforms, draw the
    /// fullscreen triangle, present.
    pub fn render_shader(
        &self,
        surface: &wgpu::Surface,
        width: u32,
        height: u32,
        time: f32,
    ) -> anyhow::Result<()> {
        let pipeline = self.shader_pipeline.as_ref().context("shader pipeline missing")?;
        let bind_group = self.shader_bind_group.as_ref().context("shader bind group missing")?;
        let uniform_buffer = self
            .shader_uniform_buffer
            .as_ref()
            .context("shader uniform buffer missing")?;
        let mut data = [0u8; 16];
        data[0..4].copy_from_slice(&time.to_ne_bytes());
        data[8..12].copy_from_slice(&(width as f32).to_ne_bytes());
        data[12..16].copy_from_slice(&(height as f32).to_ne_bytes());
        self.queue.write_buffer(uniform_buffer, 0, &data);
        self.draw(surface, pipeline, &[Some(bind_group)])
    }

    /// Render one image frame (aspect-fill UVs are baked into the bind group).
    pub fn render_image(
        &self,
        surface: &wgpu::Surface,
        image: &ImageGpu,
    ) -> anyhow::Result<()> {
        let pipeline = self.image_pipeline.as_ref().context("image pipeline missing")?;
        self.draw(surface, pipeline, &[Some(&image.bind_group)])
    }

    /// Shared draw: get the current texture, render the fullscreen triangle,
    /// present. Occluded/unavailable surfaces skip the frame quietly.
    fn draw(
        &self,
        surface: &wgpu::Surface,
        pipeline: &wgpu::RenderPipeline,
        bind_groups: &[Option<&wgpu::BindGroup>],
    ) -> anyhow::Result<()> {
        let surface_texture = match surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(st) | wgpu::CurrentSurfaceTexture::Suboptimal(st) => st,
            wgpu::CurrentSurfaceTexture::Occluded => {
                log::debug!("surface occluded; skipping frame");
                return Ok(());
            }
            other => {
                log::warn!("surface texture unavailable: {other:?}");
                return Ok(());
            }
        };
        let view = surface_texture.texture.create_view(&wgpu::TextureViewDescriptor {
            label: None,
            format: None,
            dimension: None,
            usage: None,
            aspect: wgpu::TextureAspect::All,
            base_mip_level: 0,
            mip_level_count: None,
            base_array_layer: 0,
            array_layer_count: None,
            swizzle: Default::default(),
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipeline);
            for (index, group) in bind_groups.iter().enumerate() {
                if let Some(group) = *group {
                    pass.set_bind_group(index as u32, Some(group), &[]);
                }
            }
            pass.draw(0..3, 0..1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
        self.queue.present(surface_texture);
        Ok(())
    }
}