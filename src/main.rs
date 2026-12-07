//! rustpaper — macOS live wallpapers drawn behind desktop icons on every
//! monitor, controlled from a menu-bar tray icon.
//!
//! CLI (parsed by hand, F7):
//! - `rustpaper --list` — print `<kind>\t<absolute path>` per library wallpaper
//! - `rustpaper --wallpaper <path>` — start with that wallpaper
//! - `rustpaper` — start with the restored/default config

mod config;
mod gpu;
mod tray;
mod video;
mod wallpaper;
mod window;

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::Context;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
use winit::window::WindowId;

use crate::config::Config;
use crate::gpu::Gpu;
use crate::wallpaper::Kind;
use crate::window::WallpaperWindow;

/// Events delivered into the winit event loop from the main thread.
#[derive(Debug)]
enum UserEvent {
    /// A tray menu item was clicked (menu item id).
    Menu(String),
    /// `NSApplicationDidChangeScreenParametersNotification` fired (F6).
    ScreenParametersChanged,
}

/// Global proxy used by the ObjC screen-parameter observer (window.rs).
/// Set once in `run` before the event loop starts.
static SCREEN_PROXY: OnceLock<EventLoopProxy<UserEvent>> = OnceLock::new();

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

    let owned_args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = owned_args.iter().map(String::as_str).collect();
    let library = config::library_dir();
    // First-run seeding happens before any CLI mode (F4/AC13).
    config::seed_library(&library).context("failed to seed the wallpaper library")?;

    match args.as_slice() {
        [] => run(None),
        ["--list"] => {
            for (kind, path) in config::list_wallpapers(&library)? {
                println!("{}\t{}", kind.as_str(), path.display());
            }
            Ok(())
        }
        ["--wallpaper", path] => {
            let candidate = Path::new(path);
            if !candidate.exists() {
                eprintln!("error: wallpaper path does not exist: {path}");
                std::process::exit(2);
            }
            if !candidate.is_file() {
                eprintln!("error: wallpaper path is not a regular file: {path}");
                std::process::exit(2);
            }
            if wallpaper::kind_for_path(candidate).is_none() {
                eprintln!("error: unsupported wallpaper extension: {path}");
                std::process::exit(2);
            }
            let abs = candidate
                .canonicalize()
                .with_context(|| format!("failed to resolve {path}"))?;
            run(Some(abs))
        }
        _ => {
            eprintln!("error: unsupported arguments: {args:?}");
            eprintln!("usage: rustpaper [--list | --wallpaper <path>]");
            std::process::exit(2);
        }
    }
}

fn run(initial_wallpaper: Option<PathBuf>) -> anyhow::Result<()> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    // No Dock icon (AC18).
    builder.with_activation_policy(ActivationPolicy::Accessory);
    let event_loop = builder.build().context("failed to build the event loop")?;
    let proxy = event_loop.create_proxy();
    // The ObjC screen observer forwards notifications through this proxy.
    let _ = SCREEN_PROXY.set(proxy.clone());

    let mut app = App::new(initial_wallpaper);
    tray::install_menu_event_handler(&proxy);

    event_loop.run_app(&mut app)?;
    Ok(())
}

struct App {
    library: PathBuf,
    config: Config,
    /// CLI `--wallpaper` value, persisted once the wallpaper is applied (F7).
    pending_persist: bool,
    kind: Option<Kind>,
    active_path: Option<PathBuf>,
    windows: Vec<WallpaperWindow>,
    gpu: Option<Gpu>,
    tray: Option<tray_icon::TrayIcon>,
    /// Keeps the ObjC screen observer alive (NSNotificationCenter holds weak refs).
    screen_observer: Option<Retained<AnyObject>>,
    start: Instant,
    next_frame: Instant,
    started: bool,
}

impl App {
    fn new(initial_wallpaper: Option<PathBuf>) -> Self {
        let library = config::library_dir();
        let mut config = config::load(&library);
        let pending_persist = initial_wallpaper.is_some();
        if let Some(path) = initial_wallpaper {
            config.wallpaper = path;
        }
        let active_path = Some(config::resolve_wallpaper(&config.wallpaper, &library));
        Self {
            library,
            config,
            pending_persist,
            kind: None,
            active_path,
            windows: Vec::new(),
            gpu: None,
            tray: None,
            screen_observer: None,
            start: Instant::now(),
            next_frame: Instant::now(),
            started: false,
        }
    }

    /// Create windows + resources for the active wallpaper (F1/F2/F6).
    fn setup(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        self.tear_down();
        let path = self.active_path.clone().context("no active wallpaper")?;
        let kind = wallpaper::kind_for_path(&path).context("active wallpaper has no kind")?;
        self.kind = Some(kind);

        if matches!(kind, Kind::Image | Kind::Shader) && self.gpu.is_none() {
            self.gpu = Some(Gpu::new().context("failed to initialize wgpu")?);
        }

        // wgpu requires a display handle for surface creation; the event
        // loop's AppKit display handle is valid for the process lifetime.
        let raw_display = raw_window_handle::HasDisplayHandle::display_handle(event_loop)
            .context("failed to get the display handle")?
            .as_raw();
        self.windows =
            window::create_windows(event_loop, kind, &path, self.gpu.as_mut(), raw_display)?;

        if self.tray.is_none() {
            self.tray = Some(
                tray::create_tray(&self.library, &path, self.config.paused, self.config.fps)
                    .context("failed to create the tray icon")?,
            );
        } else {
            self.refresh_tray();
        }

        if self.screen_observer.is_none() {
            self.screen_observer = Some(window::register_screen_observer()?);
        }

        // F2: image wallpapers are rendered exactly once — at startup and
        // whenever a window changes size (WindowEvent::Resized).
        if kind == Kind::Image {
            self.render_images();
        }

        // F7: the CLI wallpaper is only written to config once applied.
        if self.pending_persist {
            config::save(&self.config).context("failed to save config")?;
            self.pending_persist = false;
        }

        log::info!("active wallpaper: {}", path.display());
        log::info!(
            "config: fps={} paused={}",
            self.config.fps,
            self.config.paused
        );
        self.next_frame = Instant::now();
        Ok(())
    }

    /// Drop all per-window and GPU resources (F6 teardown half).
    fn tear_down(&mut self) {
        for mut w in self.windows.drain(..) {
            w.release_resources();
            drop(w);
        }
        self.gpu = None;
    }

    fn refresh_tray(&self) {
        if let (Some(tray), Some(path)) = (&self.tray, &self.active_path) {
            if let Err(e) =
                tray::refresh_tray(tray, &self.library, path, self.config.paused, self.config.fps)
            {
                log::warn!("failed to refresh the tray menu: {e:#}");
            }
        }
    }

    /// Pause/resume video playback according to config + occlusion (F5).
    fn poll_video(&mut self) {
        if self.kind != Some(Kind::Video) {
            return;
        }
        let want = !self.config.paused;
        for w in self.windows.iter_mut() {
            let occluded = w.is_occluded();
            let Some(video) = w.video.as_mut() else {
                continue;
            };
            video.set_playing(want && !occluded);
        }
    }

    /// Render one shader frame to every visible window (F5).
    fn render_shaders(&mut self, time: f32) {
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        for w in self.windows.iter_mut() {
            if w.is_occluded() {
                continue;
            }
            let size = w.window.inner_size();
            if size.width == 0 || size.height == 0 {
                continue;
            }
            let Some(surface) = w.surface.as_ref() else {
                continue;
            };
            if let Err(e) = gpu.render_shader(surface, size.width, size.height, time) {
                log::warn!("shader render failed: {e:#}");
            }
        }
    }

    /// Render one image frame to every window (startup and resize; F2 renders
    /// images once, with zero per-frame work otherwise).
    fn render_images(&mut self) {
        let Some(gpu) = self.gpu.as_mut() else {
            return;
        };
        for w in self.windows.iter_mut() {
            let size = w.window.inner_size();
            if size.width == 0 || size.height == 0 {
                continue;
            }
            let (Some(surface), Some(image_gpu)) = (w.surface.as_ref(), w.image_gpu.as_ref())
            else {
                continue;
            };
            if let Err(e) = gpu.render_image(surface, image_gpu) {
                log::warn!("image render failed: {e:#}");
            }
        }
    }

    fn handle_menu(&mut self, event_loop: &ActiveEventLoop, id: &str) {
        match id {
            "quit" => {
                event_loop.exit();
            }
            "open_folder" => {
                if let Err(e) = tray::open_wallpapers_folder(&self.library) {
                    log::warn!("failed to open the wallpapers folder: {e:#}");
                }
            }
            "toggle_pause" => {
                self.config.paused = !self.config.paused;
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                log::info!("paused = {}", self.config.paused);
                self.refresh_tray();
                self.poll_video();
            }
            "toggle_fps" => {
                self.config.fps = if self.config.fps == 30 { 60 } else { 30 };
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                log::info!("fps = {}", self.config.fps);
                self.refresh_tray();
            }
            _ => {
                if let Some(path) = id.strip_prefix("wp::") {
                    let path = PathBuf::from(path);
                    if !path.is_file() || wallpaper::kind_for_path(&path).is_none() {
                        log::warn!(
                            "ignoring wallpaper click for missing/unsupported file: {}",
                            path.display()
                        );
                        return;
                    }
                    self.config.wallpaper = path.clone();
                    if let Err(e) = config::save(&self.config) {
                        log::warn!("failed to save config: {e:#}");
                    }
                    self.active_path = Some(path);
                    log::info!("switched wallpaper");
                    if let Err(e) = self.setup(event_loop) {
                        log::error!("wallpaper switch failed: {e:#}");
                    }
                    self.refresh_tray();
                }
            }
        }
    }
}

impl ApplicationHandler<UserEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.started {
            return;
        }
        self.started = true;
        if let Err(e) = self.setup(event_loop) {
            log::error!("setup failed: {e:#}");
            event_loop.exit();
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            UserEvent::Menu(id) => self.handle_menu(event_loop, &id),
            UserEvent::ScreenParametersChanged => {
                log::info!("screen parameters changed; rebuilding wallpaper windows");
                if let Err(e) = self.setup(event_loop) {
                    log::error!("window rebuild failed: {e:#}");
                }
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::Resized(size) => {
                let width = size.width.max(1);
                let height = size.height.max(1);
                let Some(idx) = self.windows.iter().position(|w| w.window.id() == window_id)
                else {
                    return;
                };
                match self.kind {
                    Some(Kind::Image) => {
                        if let (Some(gpu), Some(w)) =
                            (self.gpu.as_mut(), self.windows.get_mut(idx))
                        {
                            if let Some(surface) = w.surface.as_ref() {
                                if let Err(e) = gpu.configure_surface(surface, width, height) {
                                    log::warn!("surface reconfigure failed: {e:#}");
                                }
                                if let Ok(image_gpu) = gpu.create_image_bind_group(width, height)
                                {
                                    w.image_gpu = Some(image_gpu);
                                }
                            }
                        }
                        // Images render once per size change (F2).
                        self.render_images();
                    }
                    Some(Kind::Shader) => {
                        if let (Some(gpu), Some(w)) =
                            (self.gpu.as_mut(), self.windows.get_mut(idx))
                        {
                            if let Some(surface) = w.surface.as_ref() {
                                if let Err(e) = gpu.configure_surface(surface, width, height) {
                                    log::warn!("surface reconfigure failed: {e:#}");
                                }
                            }
                        }
                        // Render ASAP on the next frame tick.
                        self.next_frame = Instant::now();
                    }
                    Some(Kind::Video) => {
                        if let Some(w) = self.windows.get_mut(idx) {
                            if let Some(video) = w.video.as_mut() {
                                if let Ok(ns_view) = window::ns_view_of(&w.window) {
                                    video.resize(ns_view);
                                }
                            }
                        }
                    }
                    None => {}
                }
            }
            WindowEvent::CloseRequested => {
                // Wallpaper windows are borderless and ignore mouse events,
                // so this should never happen; if something closes one, tear
                // the app down.
                self.windows.retain(|w| w.window.id() != window_id);
                if self.windows.is_empty() {
                    event_loop.exit();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        match self.kind {
            Some(Kind::Shader) => {
                if self.config.paused {
                    // No rendering while paused (F5); menu events still wake us.
                    event_loop.set_control_flow(ControlFlow::Wait);
                    return;
                }
                let now = Instant::now();
                if now >= self.next_frame {
                    let time = now.duration_since(self.start).as_secs_f32();
                    self.render_shaders(time);
                    let interval = Duration::from_secs_f64(1.0 / f64::from(self.config.fps));
                    self.next_frame = now + interval;
                }
                // Frame pacing via the event loop timer: power-friendly, no
                // busy loop (F5).
                let wait = self
                    .next_frame
                    .saturating_duration_since(Instant::now())
                    .max(Duration::from_millis(1));
                event_loop.set_control_flow(ControlFlow::wait_duration(wait));
            }
            Some(Kind::Video) => {
                // Poll occlusion/pause state half a second after each tick
                // (F5); video decoding itself is native and needs no frames.
                self.poll_video();
                event_loop.set_control_flow(ControlFlow::wait_duration(Duration::from_millis(500)));
            }
            _ => {
                // Image wallpapers render once (F2); nothing to do per frame.
                event_loop.set_control_flow(ControlFlow::Wait);
            }
        }
    }
}