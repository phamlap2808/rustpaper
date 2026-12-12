//! Thumbnail generation and caching (F10), plus the offscreen rendering
//! primitives reused by the F15 lock-screen picture: shader frames are
//! rendered offscreen (`render_shader_offscreen`) and video first frames are
//! extracted with `AVAssetImageGenerator`.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context};

use crate::config::Layout;
use crate::library;
use crate::wallpaper::{Kind, ScaleMode};

/// Maximum thumbnail width in pixels (F10: images ≤300 px wide).
const MAX_W: u32 = 300;

/// `~/Library/Application Support/rustpaper/thumbs/`
pub fn thumbs_dir() -> PathBuf {
    crate::config::base_dir().join("thumbs")
}

/// Cache file for `path` based on `(absolute path, mtime)`.
///
/// `None` when the file's mtime cannot be read (broken/missing file).
pub fn cache_path_for(path: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(path).ok()?;
    let mtime = meta.modified().ok()?;
    Some(thumbs_dir().join(library::cache_key(path, mtime)))
}

/// True when a fresh thumbnail already exists for `path`.
pub fn is_cached(path: &Path) -> bool {
    cache_path_for(path).is_some_and(|p| p.exists())
}

/// Dispatch thumbnail generation for `path` into `dest` according to `kind`.
///
/// Image and shader generation is pure CPU/GPU work safe on a worker thread.
/// Video generation uses `AVAssetImageGenerator` and MUST run on the main
/// thread (AppKit/AVFoundation); callers are responsible for that.
pub fn generate(kind: Kind, path: &Path, dest: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(thumbs_dir())
        .with_context(|| format!("failed to create {}", thumbs_dir().display()))?;
    match kind {
        Kind::Image => generate_image(path, dest),
        Kind::Shader => generate_shader(path, dest),
        Kind::Video => generate_video(path, dest),
    }
}

/// Image thumbnail: decode, downscale to ≤[`MAX_W`] px wide (aspect
/// preserved), save as PNG. Safe on any thread.
fn generate_image(src: &Path, dest: &Path) -> anyhow::Result<()> {
    let img =
        image::open(src).with_context(|| format!("failed to decode image {}", src.display()))?;
    let thumb = downscale(img);
    thumb
        .save_with_format(dest, image::ImageFormat::Png)
        .with_context(|| format!("failed to save thumbnail {}", dest.display()))?;
    Ok(())
}

/// Downscale `img` so its width is at most [`MAX_W`], preserving aspect.
fn downscale(img: image::DynamicImage) -> image::DynamicImage {
    if img.width() <= MAX_W {
        return img;
    }
    let h = ((img.height() as f32) * (MAX_W as f32 / img.width() as f32)).round() as u32;
    image::imageops::resize(&img, MAX_W, h.max(1), image::imageops::FilterType::Triangle).into()
}

/// Shader thumbnail: render one frame at `time = 1.0` offscreen with a
/// dedicated wgpu device (no surface, no AppKit), read the pixels back and
/// save as PNG. Safe on a worker thread.
fn generate_shader(src: &Path, dest: &Path) -> anyhow::Result<()> {
    let source = std::fs::read_to_string(src)
        .with_context(|| format!("failed to read shader {}", src.display()))?;
    let (width, height) = (MAX_W, (MAX_W as f32 * 9.0 / 16.0).round() as u32);
    let rgba = render_shader_offscreen(&source, width, height, 1.0)?;
    let img = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("shader readback size mismatch"))?;
    image::DynamicImage::ImageRgba8(img)
        .save_with_format(dest, image::ImageFormat::Png)
        .with_context(|| format!("failed to save thumbnail {}", dest.display()))?;
    Ok(())
}

/// Render `source` (a fullscreen-triangle WGSL shader with `time: f32` and
/// `resolution: vec2<f32>` uniforms) to an RGBA8 buffer of `width`×`height`
/// at the given `time`. Creates its own offscreen wgpu device.
fn render_shader_offscreen(
    source: &str,
    width: u32,
    height: u32,
    time: f32,
) -> anyhow::Result<Vec<u8>> {
    use std::borrow::Cow;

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
    .context("thumbnail: failed to request a wgpu adapter")?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
            .context("thumbnail: failed to request a wgpu device")?;

    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(Cow::from(source)),
    });
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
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
    let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: None,
        bind_group_layouts: &[Some(&layout)],
        immediate_size: 0,
    });
    // Uniform layout (WGSL std): time: f32 @0, pad @4, resolution: vec2<f32> @8.
    let uniform = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: 16,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut data = [0u8; 16];
    data[0..4].copy_from_slice(&time.to_ne_bytes());
    data[8..12].copy_from_slice(&(width as f32).to_ne_bytes());
    data[12..16].copy_from_slice(&(height as f32).to_ne_bytes());
    queue.write_buffer(&uniform, 0, &data);
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: wgpu::BindingResource::Buffer(uniform.as_entire_buffer_binding()),
        }],
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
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

    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());

    let mut encoder =
        device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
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
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, Some(&bind_group), &[]);
        pass.draw(0..3, 0..1);
    }

    // Read the texture back through a staging buffer. Rows are padded to
    // wgpu's 256-byte copy alignment; the padding is stripped below. The
    // buffer is created UNMAPPED: wgpu rejects a submit whose command buffer
    // writes to a buffer that is still mapped, so it is mapped for reading
    // only after the copy has been submitted.
    let bytes_per_row = (width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: (bytes_per_row * height) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &staging,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    queue.submit(std::iter::once(encoder.finish()));

    // Map the staging buffer for reading; the completion callback reports the
    // result over a channel, and `poll` drives the device until it fires.
    let (tx, rx) = std::sync::mpsc::channel();
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
    // SAFE: blocking this worker thread until the device is idle; the offscreen
    // readback involves no AppKit objects.
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    match rx.recv() {
        Ok(Ok(())) => {}
        Ok(Err(e)) => return Err(anyhow!("staging buffer map failed: {e:?}")),
        Err(e) => return Err(anyhow!("staging map channel closed: {e}")),
    }
    let mapped = staging
        .get_mapped_range(..)
        .map_err(|e| anyhow!("staging read failed: {e:?}"))?;
    let mut rgba = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        let row = &mapped[(y * bytes_per_row) as usize..][..(width * 4) as usize];
        rgba.extend_from_slice(row);
    }
    drop(mapped);
    staging.unmap();
    Ok(rgba)
}

/// Video thumbnail: first frame downscaled to ≤[`MAX_W`] px wide (F10).
fn generate_video(src: &Path, dest: &Path) -> anyhow::Result<()> {
    let (width, height, rgba) = video_first_frame_rgba(src)?;
    let img = image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("video frame buffer size mismatch"))?;
    let thumb = downscale(image::DynamicImage::ImageRgba8(img));
    thumb
        .save_with_format(dest, image::ImageFormat::Png)
        .with_context(|| format!("failed to save thumbnail {}", dest.display()))?;
    Ok(())
}

/// Extract a video's first frame with `AVAssetImageGenerator`, rasterize the
/// `CGImage` through a `CGBitmapContext`, flip to top-down and return it as
/// `(width, height, RGBA bytes)` at the frame's native resolution (F10
/// thumbnails, F15 lock screens). MUST run on the main thread
/// (AppKit/AVFoundation + objc2); the caller (the event loop, or the CLI's
/// process main thread) guarantees that.
#[allow(deprecated)]
fn video_first_frame_rgba(src: &Path) -> anyhow::Result<(u32, u32, Vec<u8>)> {
    use objc2::AnyThread;
    use objc2_av_foundation::{AVAsset, AVAssetImageGenerator};
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{
        CGBitmapContextCreate, CGColorSpaceCreateDeviceRGB, CGContextDrawImage, CGImageGetHeight,
        CGImageGetWidth,
    };
    use objc2_core_media::CMTime;
    use objc2_foundation::{NSString, NSURL};

    let url = NSURL::fileURLWithPath(&NSString::from_str(&src.to_string_lossy()));
    // SAFETY: `assetWithURL:` creates an asset for a local file URL.
    let asset = unsafe { AVAsset::assetWithURL(&url) };
    // SAFETY: `initWithAsset:` on a freshly allocated generator.
    let generator =
        unsafe { AVAssetImageGenerator::initWithAsset(AVAssetImageGenerator::alloc(), &asset) };
    // SAFETY: setting a valid property on the main thread.
    unsafe { generator.setAppliesPreferredTrackTransform(true) };

    // SAFETY: CMTime at t=0 (value 0, timescale 1) is the first frame. The
    // synchronous copy is used because the async variant needs a block2
    // completion handler; running on the main thread this is safe.
    let zero = unsafe { CMTime::new(0, 1) };
    let mut actual = zero;
    #[allow(deprecated)]
    // SAFETY: `copyCGImageAtTime:actualTime:error:` on the main thread.
    let cg_image =
        unsafe { generator.copyCGImageAtTime_actualTime_error(zero, &mut actual as *mut CMTime) }
            .map_err(|_| anyhow!("AVAssetImageGenerator failed for {}", src.display()))?;

    let width = CGImageGetWidth(Some(&cg_image));
    let height = CGImageGetHeight(Some(&cg_image));
    if width == 0 || height == 0 {
        return Err(anyhow!("video first frame has zero size"));
    }

    // Rasterize the CGImage into an RGBA8 buffer via a CGBitmapContext.
    let bytes_per_row = width * 4;
    let mut buffer = vec![0u8; bytes_per_row * height];
    // The device RGB color space is always available.
    let color_space = CGColorSpaceCreateDeviceRGB()
        .ok_or_else(|| anyhow!("failed to create device RGB color space"))?;
    // kCGImageAlphaPremultipliedLast (1) | kCGBitmapByteOrder32Big (4 << 12)
    // yields straight RGBA8 bytes in memory, which `image` expects.
    let bitmap_info = 1u32 | (4u32 << 12);
    // SAFETY: a bitmap context over `buffer` with matching geometry.
    let context = unsafe {
        CGBitmapContextCreate(
            buffer.as_mut_ptr().cast(),
            width,
            height,
            8,
            bytes_per_row,
            Some(&color_space),
            bitmap_info,
        )
    }
    .ok_or_else(|| anyhow!("failed to create bitmap context"))?;
    let rect = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(width as _, height as _));
    CGContextDrawImage(Some(&context), rect, Some(&cg_image));

    // CGBitmapContext memory is already top-down (row 0 = top of the
    // image), matching the `image` crate: no row flip needed.
    let rgba = buffer;
    Ok((width as u32, height as u32, rgba))
}

// ---------------------------------------------------------------------------
// F15: lock / login screen picture rendering (screen-sized, offscreen).
// ---------------------------------------------------------------------------

/// Render `path` as a lock-screen picture at `width`×`height` pixels and
/// return the PNG bytes (F15). Images apply the wallpaper's current layout
/// (F13) with the same UV convention as the live pipeline; shaders render
/// one frame offscreen at `time = 1.0`; videos use their first frame
/// aspect-filled to the target size.
///
/// The video path uses `AVAssetImageGenerator` and MUST run on the main
/// thread (AppKit/AVFoundation + objc2); image/shader rendering is
/// thread-safe. Callers: the CLI's process main thread, or the winit event
/// loop.
pub fn render_lockscreen_png(
    kind: Kind,
    path: &Path,
    layout: &Layout,
    width: u32,
    height: u32,
) -> anyhow::Result<Vec<u8>> {
    let img = match kind {
        Kind::Image => render_image_lockscreen(path, layout, width, height)?,
        Kind::Shader => render_shader_lockscreen(path, width, height)?,
        Kind::Video => render_video_lockscreen(path, width, height)?,
    };
    let mut png = Vec::new();
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .context("failed to encode the lockscreen PNG")?;
    Ok(png)
}

/// Image lockscreen: rasterize the decoded image through the layout's UVs —
/// the CPU twin of the `fs_main`/`fs_tile` fragment shaders (bilinear
/// sampling, bg outside [0,1], `fract` repeat for Tile).
fn render_image_lockscreen(
    src: &Path,
    layout: &Layout,
    width: u32,
    height: u32,
) -> anyhow::Result<image::RgbaImage> {
    let img = image::open(src)
        .with_context(|| format!("failed to decode image {}", src.display()))?
        .to_rgba8();
    let (iw, ih) = (img.width() as usize, img.height() as usize);
    let (uv_scale, uv_offset) = crate::wallpaper::layout_uv(
        layout.mode,
        layout.align,
        layout.zoom,
        iw as f32,
        ih as f32,
        width as f32,
        height as f32,
    );
    let [r, g, b] = crate::wallpaper::parse_bg(&layout.bg);
    let bg = image::Rgba([r, g, b, 255]);
    let tile = layout.mode == ScaleMode::Tile;
    let pixels = img.into_raw();
    let mut out = image::RgbaImage::new(width, height);
    for y in 0..height {
        for x in 0..width {
            // Screen UV at the pixel center, top-left origin — the same
            // convention as the live pipeline's vertex shader.
            let u = (x as f32 + 0.5) / width as f32 * uv_scale[0] + uv_offset[0];
            let v = (y as f32 + 0.5) / height as f32 * uv_scale[1] + uv_offset[1];
            let px = if tile {
                // fs_tile: fract() repeat, never bg (F13/AC51).
                sample_bilinear(&pixels, iw, ih, u.fract(), v.fract())
            } else if u < 0.0 || u > 1.0 || v < 0.0 || v > 1.0 {
                bg
            } else {
                sample_bilinear(&pixels, iw, ih, u, v)
            };
            out.put_pixel(x, y, px);
        }
    }
    Ok(out)
}

/// Bilinear sample of an RGBA8 byte buffer at normalized `(u, v)`, clamped
/// to the edges — the live sampler's Linear + ClampToEdge behavior.
fn sample_bilinear(
    src: &[u8],
    img_w: usize,
    img_h: usize,
    u: f32,
    v: f32,
) -> image::Rgba<u8> {
    let x = (u * img_w as f32 - 0.5).clamp(0.0, img_w as f32 - 1.0);
    let y = (v * img_h as f32 - 0.5).clamp(0.0, img_h as f32 - 1.0);
    let (x0, y0) = (x.floor() as usize, y.floor() as usize);
    let (x1, y1) = ((x0 + 1).min(img_w - 1), (y0 + 1).min(img_h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let at = |px: usize, py: usize| [src[(py * img_w + px) * 4], src[(py * img_w + px) * 4 + 1], src[(py * img_w + px) * 4 + 2], src[(py * img_w + px) * 4 + 3]];
    let p00 = at(x0, y0);
    let p10 = at(x1, y0);
    let p01 = at(x0, y1);
    let p11 = at(x1, y1);
    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = p00[c] as f32 + (p10[c] as f32 - p00[c] as f32) * fx;
        let bot = p01[c] as f32 + (p11[c] as f32 - p01[c] as f32) * fx;
        out[c] = (top + (bot - top) * fy).round() as u8;
    }
    image::Rgba(out)
}

/// Shader lockscreen: one frame at `time = 1.0` rendered offscreen at the
/// screen's pixel size through the existing offscreen shader path (F10).
fn render_shader_lockscreen(
    src: &Path,
    width: u32,
    height: u32,
) -> anyhow::Result<image::RgbaImage> {
    let source = std::fs::read_to_string(src)
        .with_context(|| format!("failed to read shader {}", src.display()))?;
    let rgba = render_shader_offscreen(&source, width, height, 1.0)?;
    image::RgbaImage::from_raw(width, height, rgba)
        .ok_or_else(|| anyhow!("shader readback size mismatch"))
}

/// Video lockscreen: the first frame aspect-filled (cover, centered crop —
/// the live `ResizeAspectFill` framing) to the screen's pixel size.
fn render_video_lockscreen(
    src: &Path,
    width: u32,
    height: u32,
) -> anyhow::Result<image::RgbaImage> {
    let (fw, fh, rgba) = video_first_frame_rgba(src)?;
    let frame = image::RgbaImage::from_raw(fw, fh, rgba)
        .ok_or_else(|| anyhow!("video frame buffer size mismatch"))?;
    let scale = (width as f32 / fw as f32).max(height as f32 / fh as f32);
    let drawn_w = (fw as f32 * scale).round().max(width as f32) as u32;
    let drawn_h = (fh as f32 * scale).round().max(height as f32) as u32;
    let resized = image::imageops::resize(
        &image::DynamicImage::ImageRgba8(frame),
        drawn_w,
        drawn_h,
        image::imageops::FilterType::Triangle,
    );
    let x0 = (resized.width() - width) / 2;
    let y0 = (resized.height() - height) / 2;
    Ok(image::imageops::crop_imm(&resized, x0, y0, width, height).to_image())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_path_matches_library_cache_key() {
        // A real temp file: cache_path_for must agree with library::cache_key.
        let dir = std::env::temp_dir().join(format!("rp-thumb-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("a.wgsl");
        std::fs::write(&src, b"// shader").unwrap();
        let meta = std::fs::metadata(&src).unwrap();
        let expected = thumbs_dir().join(library::cache_key(&src, meta.modified().unwrap()));
        assert_eq!(cache_path_for(&src).as_deref(), Some(expected.as_path()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn cache_path_is_none_for_missing_file() {
        assert!(cache_path_for(Path::new("/tmp/definitely_missing_rp.xyzzy")).is_none());
    }
}
