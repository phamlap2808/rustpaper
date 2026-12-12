//! The library window (F8–F12): an egui browser for the wallpaper library,
//! integrated into the existing winit event loop (no eframe). The window is
//! created lazily and rendered on demand only (AC36): egui repaints when
//! input arrives or when [`egui::Context::request_repaint`] was called, never
//! in a continuous loop.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Context;
use raw_window_handle::{HasWindowHandle, RawDisplayHandle};
use winit::dpi::{LogicalSize, Size};
use winit::event::WindowEvent;
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes, WindowId};

use crate::config::{self, Layout};
use crate::library::{self, KindFilter};
use crate::thumbnails;
use crate::wallpaper::{Align, Kind, ScaleMode};

/// Actions the library window asks the `App` to perform. Collected during a
/// frame and drained by the event loop after rendering.
#[derive(Debug)]
pub enum UiIntent {
    /// Apply the wallpaper at this path (F9 "Apply").
    Apply(PathBuf),
    /// Toggle paused (F9 bottom bar).
    TogglePause,
    /// Set the shader frame rate (F9 bottom bar).
    SetFps(u32),
    /// Open the library folder in Finder (F9 bottom bar).
    OpenFolder,
    /// Open the native import picker (F9 "Import…").
    Import,
    /// Re-read the library folder (F12 "Refresh").
    Refresh,
    /// Import a dropped file (F11 drag-and-drop).
    ImportDropped(PathBuf),
    /// Change a wallpaper's layout (F14 "Layout" section).
    SetLayout(PathBuf, Layout),
    /// Set the selected wallpaper as the desktop (lock/login screen)
    /// picture on every screen (F15 "Set as Lock Screen").
    SetLockScreen(PathBuf),
    /// Toggle "Keep lock screen in sync" (F15 checkbox).
    SetLockSync(bool),
}

/// State and resources for the library window.
pub struct LibraryUi {
    pub window: Window,
    egui_ctx: egui::Context,
    egui_state: egui_winit::State,
    // Dedicated wgpu stack (independent of the wallpaper `Gpu`, which only
    // exists for image/shader wallpapers). The Instance must outlive the
    // Surface created from it, so both are retained but never read again.
    #[allow(dead_code)]
    instance: wgpu::Instance,
    #[allow(dead_code)]
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
    surface: wgpu::Surface<'static>,
    renderer: egui_wgpu::Renderer,
    format: wgpu::TextureFormat,
    /// Pixel size the surface was last configured for. `render()` keeps the
    /// surface in lockstep with `inner_size()`, which on macOS can change
    /// (e.g. 900 -> 1800 at 2x) when the Retina backing store initializes
    /// without emitting a `Resized` event.
    configured_size: (u32, u32),
    // Library browser state.
    library: PathBuf,
    items: Vec<(Kind, PathBuf)>,
    search: String,
    kind_filter: KindFilter,
    /// The selected wallpaper (path-based so it survives grid filtering).
    selected: Option<PathBuf>,
    /// Mirrored playback/config state so the bottom bar matches the tray (F12).
    paused: bool,
    fps: u32,
    /// The active wallpaper path, used to highlight its card (F9).
    active: Option<PathBuf>,
    /// Mirrored per-wallpaper layouts from the App (F14), keyed by path
    /// string exactly as in `config.json`.
    layouts: HashMap<String, Layout>,
    /// Mirrored "Keep lock screen in sync" flag from the App (F15).
    lock_sync: bool,
    /// Last lock-screen error from the App (F15), shown as a red label.
    lock_error: Option<String>,
    /// Decoded thumbnail textures keyed by source path.
    textures: HashMap<PathBuf, egui::TextureHandle>,
    /// Intents produced this frame, drained by the event loop.
    intents: Vec<UiIntent>,
}

impl LibraryUi {
    /// Create the library window plus its egui/wgpu stack. Main thread only.
    pub fn new(
        event_loop: &ActiveEventLoop,
        raw_display: RawDisplayHandle,
    ) -> anyhow::Result<Self> {
        let attributes = WindowAttributes::default()
            .with_title("rustpaper")
            .with_resizable(true)
            // F8: minimum 900x600 (logical points — QA's window check and the
            // user-perceived size are in points, not physical pixels).
            .with_min_inner_size(Size::Logical(LogicalSize::new(900.0, 600.0)))
            .with_inner_size(Size::Logical(LogicalSize::new(1000.0, 700.0)))
            .with_visible(true);
        let window = event_loop
            .create_window(attributes)
            .context("failed to create the library window")?;

        let egui_ctx = egui::Context::default();
        // SAFE: `ActiveEventLoop` implements `HasDisplayHandle` and outlives
        // this `State` (the event loop owns the app for the whole run).
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            event_loop,
            None,
            None,
            None,
        );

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
        .context("library window: failed to request a wgpu adapter")?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .context("library window: failed to request a wgpu device")?;

        let surface = create_surface(&instance, &window, raw_display)?;
        let format = surface_format(&surface, &adapter);
        let renderer =
            egui_wgpu::Renderer::new(&device, format, egui_wgpu::RendererOptions::default());

        let library = config::library_dir();
        let items = config::list_wallpapers(&library).unwrap_or_default();

        Ok(Self {
            window,
            egui_ctx,
            egui_state,
            instance,
            adapter,
            device,
            queue,
            surface,
            renderer,
            format,
            configured_size: (0, 0),
            library,
            items,
            search: String::new(),
            kind_filter: KindFilter::All,
            selected: None,
            paused: false,
            fps: 30,
            active: None,
            layouts: HashMap::new(),
            lock_sync: false,
            lock_error: None,
            textures: HashMap::new(),
            intents: Vec::new(),
        })
    }

    /// Mirror the persisted layouts from the App so the Layout section
    /// shows the current values (F14).
    pub fn set_layouts(&mut self, layouts: &HashMap<String, Layout>) {
        self.layouts = layouts.clone();
    }

    /// Mirror the lock-screen sync flag and error from the App (F15).
    pub fn set_lock_state(&mut self, lock_sync: bool, error: Option<String>) {
        self.lock_sync = lock_sync;
        self.lock_error = error;
    }

    /// Mirror playback/config state from the `App` so the bottom bar and the
    /// tray stay in sync (F12).
    pub fn set_playback(&mut self, paused: bool, fps: u32) {
        self.paused = paused;
        self.fps = fps;
    }

    /// Set the active wallpaper path used to highlight its card (F9/F12).
    pub fn set_active(&mut self, path: Option<PathBuf>) {
        self.active = path;
    }

    /// Load (and cache) the egui texture for `path`'s thumbnail, if one has
    /// been generated yet. Returns `None` while the thumbnail is missing or
    /// broken, so the grid can show a placeholder instead (F10).
    fn thumbnail_handle(&mut self, path: &Path) -> Option<egui::TextureHandle> {
        let cache = thumbnails::cache_path_for(path)?;
        if let Some(handle) = self.textures.get(&cache) {
            return Some(handle.clone());
        }
        if !cache.exists() {
            return None;
        }
        let rgba = image::open(&cache).ok()?.to_rgba8();
        let size = [rgba.width() as usize, rgba.height() as usize];
        let raw = rgba.into_raw();
        let handle = self.egui_ctx.load_texture(
            cache.to_string_lossy().to_string(),
            egui::ColorImage::from_rgba_unmultiplied(size, &raw),
            egui::TextureOptions::LINEAR,
        );
        self.textures.insert(cache, handle.clone());
        Some(handle)
    }

    /// Re-read the library folder (F12 "Refresh"); clears the selection if the
    /// selected file left the library.
    pub fn refresh_items(&mut self) {
        self.items = config::list_wallpapers(&self.library).unwrap_or_default();
        if let Some(sel) = &self.selected {
            if !self.items.iter().any(|(_, p)| p == sel) {
                self.selected = None;
            }
        }
    }

    pub fn window_id(&self) -> WindowId {
        self.window.id()
    }

    /// Show the window, switch the Dock icon on (Regular) and schedule a paint
    /// (F8 / AC43).
    pub fn show(&mut self) {
        self.window.set_visible(true);
        self.window.focus_window();
        // F8/AC43: Dock icon appears while the library window is visible.
        set_dock_policy(true);
        self.configure_surface();
        self.egui_ctx.request_repaint();
        self.window.request_redraw();
    }

    /// Hide the window and switch the Dock icon off (Accessory) (F8 / AC43).
    pub fn hide(&mut self) {
        self.window.set_visible(false);
        set_dock_policy(false);
    }

    /// Whether the library window is currently visible on screen.
    #[allow(dead_code)]
    pub fn is_visible(&self) -> bool {
        self.window.is_visible().unwrap_or(false)
    }

    /// Request a single repaint (on-demand redraw, AC36). Used to reflect
    /// tray/import/refresh changes within one frame (F12).
    pub fn repaint(&mut self) {
        self.egui_ctx.request_repaint();
        self.window.request_redraw();
    }

    /// (Re)configure the egui surface to the window's current pixel size.
    fn configure_surface(&mut self) {
        let size = self.window.inner_size();
        let width = size.width.max(1);
        let height = size.height.max(1);
        self.configured_size = (width, height);
        self.surface.configure(
            &self.device,
            &wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format: self.format,
                color_space: wgpu::SurfaceColorSpace::Auto,
                width,
                height,
                present_mode: wgpu::PresentMode::Fifo,
                desired_maximum_frame_latency: 2,
                alpha_mode: wgpu::CompositeAlphaMode::Auto,
                view_formats: Vec::new(),
            },
        );
    }

    /// Route one window event. Returns `true` when fully handled here.
    pub fn handle_event(&mut self, event: &WindowEvent) {
        match event {
            // F8: closing hides the window; the app keeps running in the tray.
            WindowEvent::CloseRequested => {
                self.hide();
                return;
            }
            // F11: dropping a file imports it like the "Import…" button.
            WindowEvent::DroppedFile(path) => {
                self.intents.push(UiIntent::ImportDropped(path.clone()));
                self.window.request_redraw();
                return;
            }
            // F11: a dragged file hovers the window; the drop itself arrives
            // as DroppedFile, so hovering only needs acknowledging.
            WindowEvent::HoveredFile(_) | WindowEvent::HoveredFileCancelled => {
                return;
            }
            WindowEvent::RedrawRequested => {
                self.render();
                // Honour egui's own repaint requests (e.g. thumbnails still
                // loading) without spinning when idle (AC36).
                if self.egui_ctx.requested_repaint_last_pass() {
                    self.window.request_redraw();
                }
                return;
            }
            WindowEvent::Resized(_) => {
                self.configure_surface();
            }
            _ => {}
        }
        let response = self.egui_state.on_window_event(&self.window, event);
        if response.repaint {
            self.window.request_redraw();
        }
    }

    /// Drain and return the intents produced since the last call.
    pub fn drain_intents(&mut self) -> Vec<UiIntent> {
        std::mem::take(&mut self.intents)
    }

    /// Run one egui frame and present it to the library window's surface.
    fn render(&mut self) {
        let size = self.window.inner_size();
        if size.width == 0 || size.height == 0 {
            return;
        }
        // Keep the surface in lockstep with the window size. On macOS the
        // Retina backing store can change `inner_size()` (e.g. 900 -> 1800 at
        // 2x) without emitting a `Resized` event; a stale surface would make
        // egui's clip rects exceed the render target (wgpu scissor validation
        // panic -> abort). Reconfigure whenever the sizes disagree.
        if (size.width, size.height) != self.configured_size {
            self.configure_surface();
        }
        // `egui::Context` is a cheap clone; cloning avoids borrowing
        // `self.egui_ctx` while the UI closure mutably borrows `self`.
        let ctx = self.egui_ctx.clone();
        let input = self.egui_state.take_egui_input(&self.window);
        let full_output = ctx.run_ui(input, |ui| self.draw_ui(ui));
        self.egui_state
            .handle_platform_output(&self.window, full_output.platform_output);
        let pixels_per_point = full_output.pixels_per_point;
        let clipped = ctx.tessellate(full_output.shapes, pixels_per_point);

        // Upload texture deltas (font atlas, thumbnails) BEFORE acquiring the
        // surface texture: egui emits each delta exactly once, so dropping a
        // frame here would lose the font atlas forever ("Missing texture").
        for (&id, deltas) in &full_output.textures_delta.set {
            for delta in deltas {
                self.renderer
                    .update_texture(&self.device, &self.queue, id, delta);
            }
        }

        let surface_texture = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(st)
            | wgpu::CurrentSurfaceTexture::Suboptimal(st) => st,
            // Occluded/outdated: skip; egui redraws on demand (AC36).
            _ => return,
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width, size.height],
            pixels_per_point,
        };
        let user_cmds = self.renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &clipped,
            &screen,
        );
        let target_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let render_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &target_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.12,
                        g: 0.12,
                        b: 0.14,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        self.renderer
            .render(&mut render_pass.forget_lifetime(), &clipped, &screen);

        let mut cmds = user_cmds;
        cmds.push(encoder.finish());
        self.queue.submit(cmds);
        self.queue.present(surface_texture);

        // Free discarded textures after submit (they may still be in flight).
        for &id in &full_output.textures_delta.free {
            self.renderer.free_texture(&id);
        }
    }

    /// Build the window UI (F9): top bar (search + kind tabs), bottom bar
    /// (playback + actions), right panel (selection details + Apply) and the
    /// responsive thumbnail grid.
    fn draw_ui(&mut self, ui: &mut egui::Ui) {
        // ---- Top bar: search + kind filter tabs (F9) ----
        egui::Panel::top("top_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label("Search");
                ui.add(egui::TextEdit::singleline(&mut self.search).desired_width(220.0));
                ui.separator();
                for filter in [
                    KindFilter::All,
                    KindFilter::Image,
                    KindFilter::Shader,
                    KindFilter::Video,
                ] {
                    let active = self.kind_filter == filter;
                    if ui.selectable_label(active, filter.label()).clicked() {
                        self.kind_filter = filter;
                    }
                }
            });
        });

        // ---- Bottom bar: playback + actions (F9/F12) ----
        egui::Panel::bottom("bottom_bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                let pause_label = if self.paused { "Resume" } else { "Pause" };
                if ui.button(pause_label).clicked() {
                    self.intents.push(UiIntent::TogglePause);
                }
                ui.separator();
                ui.label("FPS");
                if ui.selectable_label(self.fps == 30, "30").clicked() {
                    self.intents.push(UiIntent::SetFps(30));
                }
                if ui.selectable_label(self.fps == 60, "60").clicked() {
                    self.intents.push(UiIntent::SetFps(60));
                }
                ui.separator();
                if ui.button("Open Folder").clicked() {
                    self.intents.push(UiIntent::OpenFolder);
                }
                if ui.button("Import…").clicked() {
                    self.intents.push(UiIntent::Import);
                }
                if ui.button("Refresh").clicked() {
                    self.intents.push(UiIntent::Refresh);
                }
            });
        });

        // ---- Filtered items (owned, so no borrow of self leaks in) ----
        let filtered = library::filter_items(&self.items, &self.search, self.kind_filter);

        // ---- Right panel: details for the selection (F9) ----
        if let Some(sel) = self.selected.clone() {
            egui::Panel::right("right_panel")
                .exact_size(320.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        self.draw_right_panel(ui, &sel);
                    });
                });
        }

        // ---- Center: responsive thumbnail grid (F9/F10) ----
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::both().show(ui, |ui| {
                let cols = ((ui.available_width() + 10.0) / 160.0).floor().max(1.0) as usize;
                egui::Grid::new("library_grid")
                    .num_columns(cols)
                    .spacing([10.0, 10.0])
                    .show(ui, |ui| {
                        for (i, (kind, path)) in filtered.iter().enumerate() {
                            self.draw_card(ui, kind, path);
                            if (i + 1) % cols == 0 {
                                ui.end_row();
                            }
                        }
                    });
            });
        });
    }

    /// One thumbnail card: preview (or placeholder), file name and kind; the
    /// active/selected card is highlighted; clicking selects it (F9).
    fn draw_card(&mut self, ui: &mut egui::Ui, kind: &Kind, path: &Path) {
        let is_active = self.active.as_deref() == Some(path);
        let is_selected = self.selected.as_deref() == Some(path);
        let (rect, resp) = ui.allocate_at_least(egui::vec2(150.0, 128.0), egui::Sense::click());
        let fill = if is_active {
            egui::Color32::from_rgb(56, 92, 148)
        } else if is_selected {
            egui::Color32::from_rgb(52, 62, 84)
        } else {
            egui::Color32::from_rgb(38, 38, 44)
        };
        let stroke = if is_active || is_selected {
            egui::Stroke::new(2.0, egui::Color32::from_rgb(130, 170, 230))
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_rgb(60, 60, 68))
        };
        ui.painter().rect(
            rect,
            egui::CornerRadius::same(6),
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );
        let thumb = egui::Rect::from_min_size(
            egui::pos2(rect.min.x + 6.0, rect.min.y + 6.0),
            egui::vec2(rect.width() - 12.0, 78.0),
        );
        // Paint everything (no ui.put): inside an egui::Grid every allocated
        // widget becomes its own cell, which scrambled the columns.
        let painter = ui.painter_at(rect.shrink(4.0));
        let visuals = ui.visuals();
        match self.thumbnail_handle(path) {
            Some(handle) => {
                painter.image(
                    handle.id(),
                    thumb,
                    egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    egui::Color32::WHITE,
                );
            }
            None => {
                painter.text(
                    thumb.center(),
                    egui::Align2::CENTER_CENTER,
                    "no preview",
                    egui::FontId::proportional(12.0),
                    visuals.weak_text_color(),
                );
            }
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        painter.text(
            egui::pos2(rect.min.x + 6.0, rect.min.y + 88.0),
            egui::Align2::LEFT_TOP,
            name,
            egui::FontId::proportional(13.0),
            visuals.strong_text_color(),
        );
        painter.text(
            egui::pos2(rect.min.x + 6.0, rect.min.y + 108.0),
            egui::Align2::LEFT_TOP,
            kind.as_str(),
            egui::FontId::proportional(11.0),
            visuals.weak_text_color(),
        );
        if resp.clicked() {
            self.selected = Some(path.to_path_buf());
        }
    }

    /// Right-panel details for the selected wallpaper + Apply (F9).
    fn draw_right_panel(&mut self, ui: &mut egui::Ui, sel: &Path) {
        if let Some(handle) = self.thumbnail_handle(sel) {
            ui.add(egui::Image::from_texture(&handle).max_size(egui::vec2(296.0, 180.0)));
        }
        ui.separator();
        let name = sel
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        ui.add(egui::Label::new(egui::RichText::new(name.as_str()).strong()).wrap());
        if let Some((kind, _)) = self.items.iter().find(|(_, p)| p == sel) {
            ui.label(format!("Kind: {}", kind.as_str()));
        }
        if let Ok(meta) = std::fs::metadata(sel) {
            ui.label(format!("Size: {:.1} MB", meta.len() as f64 / 1_048_576.0));
        }
        // Resolution when known (header-only read; image/video).
        if let Ok(reader) = image::ImageReader::open(sel) {
            if let Ok(decoded) = reader.with_guessed_format() {
                if let Ok((w, h)) = decoded.into_dimensions() {
                    ui.label(format!("Resolution: {w}×{h}"));
                }
            }
        }
        // ---- Layout section (F14), between metadata and Apply.
        // Images: mode + alignment + zoom + bg + Reset. Videos: only the
        // mode selector is enabled (Fill/Fit/Stretch); Center/Tile, the
        // alignment grid, zoom and bg are DISABLED, not hidden. Shaders:
        // no Layout section at all.
        let kind = self.items.iter().find(|(_, p)| p == sel).map(|(k, _)| *k);
        if let Some(Kind::Image) | Some(Kind::Video) = kind {
            let is_image = kind == Some(Kind::Image);
            let key = sel.to_string_lossy().into_owned();
            let mut layout = self.layouts.get(&key).cloned().unwrap_or_default();
            let mut dirty = false;
            ui.add_space(6.0);
            ui.separator();
            ui.label(egui::RichText::new("Layout").strong());

            // Mode selector: Fill/Fit/Stretch/Center/Tile for images; for
            // videos only Fill/Fit/Stretch are selectable.
            const MODES: [(ScaleMode, &str); 5] = [
                (ScaleMode::Fill, "Fill"),
                (ScaleMode::Fit, "Fit"),
                (ScaleMode::Stretch, "Stretch"),
                (ScaleMode::Center, "Center"),
                (ScaleMode::Tile, "Tile"),
            ];
            let current = MODES.iter().find(|(m, _)| *m == layout.mode).map_or("", |(_, l)| l);
            ui.horizontal(|ui| {
                ui.label("Scale mode");
                egui::ComboBox::from_id_salt("mode_select")
                    .selected_text(current)
                    .show_ui(ui, |ui| {
                        for (mode, label) in MODES {
                            let enabled = is_image
                                || matches!(mode, ScaleMode::Fill | ScaleMode::Fit | ScaleMode::Stretch);
                            ui.add_enabled_ui(enabled, |ui| {
                                if ui.selectable_label(layout.mode == mode, label).clicked() {
                                    layout.mode = mode;
                                    dirty = true;
                                }
                            });
                        }
                    });
            });

            // Position dropdown (images only; disabled for videos).
            ui.add_enabled_ui(is_image, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Position");
                    egui::ComboBox::from_id_salt("align_select")
                        .selected_text(layout.align.label())
                        .show_ui(ui, |ui| {
                            for align in [
                                Align::TopLeft,
                                Align::Top,
                                Align::TopRight,
                                Align::Left,
                                Align::Center,
                                Align::Right,
                                Align::BottomLeft,
                                Align::Bottom,
                                Align::BottomRight,
                            ] {
                                if ui
                                    .selectable_label(layout.align == align, align.label())
                                    .clicked()
                                {
                                    layout.align = align;
                                    dirty = true;
                                }
                            }
                        });
                });
            });

            // Zoom slider 100–300 % (images only; disabled for videos).
            let mut zoom_pct = layout.zoom * 100.0;
            ui.add_enabled_ui(is_image, |ui| {
                let resp = ui.add(
                    egui::Slider::new(&mut zoom_pct, 100.0..=300.0)
                        .integer()
                        .suffix("%")
                        .text("Zoom"),
                );
                if resp.changed() {
                    layout.zoom = (zoom_pct / 100.0).clamp(1.0, 3.0);
                    dirty = true;
                }
            });

            // Background color picker (images only; disabled for videos).
            let mut bg = {
                let [r, g, b] = crate::wallpaper::parse_bg(&layout.bg);
                egui::Color32::from_rgb(r, g, b)
            };
            ui.add_enabled_ui(is_image, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Background color");
                    if ui.color_edit_button_srgba(&mut bg).changed() {
                        let [r, g, b, _] = bg.to_array();
                        layout.bg = format!("#{:02x}{:02x}{:02x}", r, g, b);
                        dirty = true;
                    }
                });
            });

            // Reset: back to fill/center/100 %/#000000.
            if ui.button("Reset layout").clicked() {
                layout = Layout::default();
                dirty = true;
            }

            if dirty {
                self.intents
                    .push(UiIntent::SetLayout(sel.to_path_buf(), layout));
            }
        }
        // ---- F15: lock screen section — for EVERY kind (shaders included;
        // unlike the Layout section above), between the metadata/Layout
        // section and the Apply button.
        ui.add_space(6.0);
        ui.separator();
        if ui.button("Set as Lock Screen").clicked() {
            self.intents.push(UiIntent::SetLockScreen(sel.to_path_buf()));
        }
        let mut lock_sync = self.lock_sync;
        if ui.checkbox(&mut lock_sync, "Keep lock screen in sync").changed() {
            self.lock_sync = lock_sync;
            self.intents.push(UiIntent::SetLockSync(lock_sync));
        }
        // NSWorkspace errors are shown here as a red label (F15) — never a
        // crash.
        if let Some(error) = &self.lock_error {
            ui.colored_label(egui::Color32::RED, error.as_str());
        }
        ui.add_space(6.0);
        if ui.add(egui::Button::new("Apply")).clicked() {
            self.intents.push(UiIntent::Apply(sel.to_path_buf()));
        }
    }
}

/// Switch the Dock icon policy: `Regular` while the library window is visible,
/// `Accessory` when hidden (F8 / AC43).
fn set_dock_policy(regular: bool) {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy};
    // SAFE: winit delivers all event-loop callbacks on the main thread.
    let mtm = MainThreadMarker::new().expect("event loop runs on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    let policy = if regular {
        NSApplicationActivationPolicy::Regular
    } else {
        NSApplicationActivationPolicy::Accessory
    };
    app.setActivationPolicy(policy);
}

/// Create a wgpu surface for `window` (same pattern as the wallpaper `Gpu`).
fn create_surface(
    instance: &wgpu::Instance,
    window: &Window,
    raw_display: RawDisplayHandle,
) -> anyhow::Result<wgpu::Surface<'static>> {
    let window_handle = window
        .window_handle()
        .map_err(|e| anyhow::anyhow!("window handle error: {e}"))?;
    // SAFETY: the window (and its NSView) outlive the surface, and the AppKit
    // display handle stays valid for the lifetime of the process.
    let target = wgpu::SurfaceTargetUnsafe::RawHandle {
        raw_display_handle: Some(raw_display),
        raw_window_handle: window_handle.as_raw(),
    };
    unsafe { instance.create_surface_unsafe(target) }
        .map_err(|e| anyhow::anyhow!("create surface failed: {e:?}"))
}

/// Pick a surface format egui can render to (sRGB-preferred).
fn surface_format(surface: &wgpu::Surface, adapter: &wgpu::Adapter) -> wgpu::TextureFormat {
    let caps = surface.get_capabilities(adapter);
    [
        wgpu::TextureFormat::Bgra8UnormSrgb,
        wgpu::TextureFormat::Rgba8UnormSrgb,
    ]
    .into_iter()
    .find(|f| caps.formats.contains(f))
    .or_else(|| caps.formats.first().copied())
    // SAFE: a Metal surface always reports at least one format.
    .expect("surface reports no formats")
}
