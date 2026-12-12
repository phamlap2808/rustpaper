//! rustpaper — macOS live wallpapers drawn behind desktop icons on every
//! monitor, controlled from a menu-bar tray icon.
//!
//! CLI (parsed by hand, F7):
//! - `rustpaper --list` — print `<kind>\t<absolute path>` per library wallpaper
//! - `rustpaper --wallpaper <path>` — start with that wallpaper
//! - `rustpaper --set-lockscreen <path>` — render + set the desktop picture
//!   (lock/login screen) on every screen, without starting the event loop
//! - `rustpaper --get-lockscreen` — print each screen's current desktop picture
//! - `rustpaper` — start with the restored/default config

mod config;
mod gpu;
mod library;
mod thumbnails;
mod tray;
mod ui;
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

use crate::config::{Config, Layout};
use crate::gpu::Gpu;
use crate::ui::{LibraryUi, UiIntent};
use crate::wallpaper::Kind;
use crate::window::WallpaperWindow;

/// Events delivered into the winit event loop from the main thread.
#[derive(Debug)]
enum UserEvent {
    /// A tray menu item was clicked (menu item id).
    Menu(String),
    /// `NSApplicationDidChangeScreenParametersNotification` fired (F6).
    ScreenParametersChanged,
    /// Background thumbnail generation finished (F10/AC35): repaint the grid.
    ThumbnailsReady,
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
        [] => run(None, false),
        ["--ui"] => run(None, true),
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
            run(Some(abs), false)
        }
        // F15: render + set the desktop (lock/login screen) picture on every
        // screen, without starting the event loop. Runs on the process main
        // thread (NSWorkspace/NSScreen/AVAssetImageGenerator).
        ["--set-lockscreen", path] => {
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
            let config = config::load(&library);
            let layout = config.layout_for(&abs);
            match set_lockscreen(&abs, &layout) {
                Ok(lines) => {
                    for (index, png) in lines {
                        println!("screen {index}\t{}", png.display());
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("error: {e:#}");
                    std::process::exit(1);
                }
            }
        }
        // F15: print each screen's current desktop picture as
        // `screen <i>\t<path>` (empty path when unset). QA saves/restores
        // with this (§6 v4 block).
        ["--get-lockscreen"] => {
            match window::screen_count() {
                Ok(count) => {
                    for index in 0..count {
                        let path = window::desktop_image_path(index)?
                            .unwrap_or_default();
                        println!("screen {index}\t{path}");
                    }
                    Ok(())
                }
                Err(e) => {
                    eprintln!("error: {e:#}");
                    std::process::exit(1);
                }
            }
        }
        _ => {
            eprintln!("error: unsupported arguments: {args:?}");
            eprintln!(
                "usage: rustpaper [--list | --wallpaper <path> | --ui | --set-lockscreen <path> | --get-lockscreen]"
            );
            std::process::exit(2);
        }
    }
}

/// F15: render `path` as the desktop (lock/login screen) picture on every
/// screen and set it via NSWorkspace. Returns one `(screen index, png path)`
/// per screen for the `screen <i>\t<path>` output lines.
///
/// Main thread only (NSScreen/NSWorkspace/AVAssetImageGenerator): the CLI
/// runs this on the process main thread; in-app callers go through the winit
/// event loop. A failing invocation changes no screen's picture: every
/// render happens before the first `setDesktopImageURL` call.
fn set_lockscreen(path: &Path, layout: &Layout) -> anyhow::Result<Vec<(usize, PathBuf)>> {
    let kind = wallpaper::kind_for_path(path).context("unsupported wallpaper extension")?;
    let sizes = window::screen_pixel_sizes()?;
    if sizes.is_empty() {
        anyhow::bail!("no screens found");
    }
    let dir = library::lockscreen_dir();
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("failed to create {}", dir.display()))?;
    // Phase 1: render every screen. Nothing is set yet, so a failure here
    // leaves all desktop pictures untouched (F15).
    let mut rendered = Vec::with_capacity(sizes.len());
    for (index, (width, height)) in sizes.iter().enumerate() {
        let png = thumbnails::render_lockscreen_png(kind, path, layout, *width, *height)
            .with_context(|| format!("failed to render screen {index}"))?;
        let name = library::lockscreen_file_name(index, &png);
        let dest = dir.join(&name);
        std::fs::write(&dest, &png)
            .with_context(|| format!("failed to write {}", dest.display()))?;
        rendered.push((index, dest, name));
    }
    // Phase 2: set each screen, then delete that screen's older renders
    // (files of other screens are kept).
    let mut out = Vec::with_capacity(rendered.len());
    for (index, dest, name) in rendered {
        let url = window::lockscreen_file_url(&dest);
        window::set_desktop_image_url(index, &url)?;
        // NSWorkspace applies the picture asynchronously (the wallpaper
        // daemon); `desktopImageURLForScreen:` can lag the set by a moment.
        // Wait for the read-back to converge so an immediate `--get-lockscreen`
        // (QA's AC63) reports the new path. A timeout is only a warning: the
        // set itself already succeeded.
        let want = dest.to_string_lossy().into_owned();
        for _ in 0..50 {
            match window::desktop_image_path(index) {
                Ok(Some(got)) if got == want => break,
                _ => std::thread::sleep(Duration::from_millis(100)),
            }
        }
        if window::desktop_image_path(index).ok().flatten().as_deref() != Some(want.as_str()) {
            log::warn!("desktop picture read-back for screen {index} did not converge");
        }
        library::lockscreen_cleanup_old(&dir, index, &name)
            .context("failed to clean up old lockscreen files")?;
        out.push((index, dest));
    }
    Ok(out)
}

fn run(initial_wallpaper: Option<PathBuf>, open_ui: bool) -> anyhow::Result<()> {
    let mut builder = EventLoop::<UserEvent>::with_user_event();
    // No Dock icon at launch (AC18); switches to Regular while the library
    // window is visible (AC43).
    builder.with_activation_policy(ActivationPolicy::Accessory);
    let event_loop = builder.build().context("failed to build the event loop")?;
    let proxy = event_loop.create_proxy();
    // The ObjC screen observer forwards notifications through this proxy.
    let _ = SCREEN_PROXY.set(proxy.clone());

    let mut app = App::new(initial_wallpaper, open_ui, proxy.clone());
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
    /// Open the library window at launch (`--ui`, F8).
    open_ui: bool,
    /// The library window, created lazily (F8).
    library_ui: Option<LibraryUi>,
    /// Last lock-screen (F15) error, shown as a red label in the library
    /// window; `None` after a successful set.
    lock_error: Option<String>,
    /// Proxy used to wake the loop when background thumbnails finish (F10).
    proxy: winit::event_loop::EventLoopProxy<UserEvent>,
}

impl App {
    fn new(
        initial_wallpaper: Option<PathBuf>,
        open_ui: bool,
        proxy: winit::event_loop::EventLoopProxy<UserEvent>,
    ) -> Self {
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
            open_ui,
            library_ui: None,
            lock_error: None,
            proxy,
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
        // F13: the wallpaper's persisted layout frames the first draw.
        let layout = self.config.layout_for(&path);
        self.windows = window::create_windows(
            event_loop,
            kind,
            &path,
            &layout,
            self.gpu.as_mut(),
            raw_display,
        )?;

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
            if let Err(e) = tray::refresh_tray(
                tray,
                &self.library,
                path,
                self.config.paused,
                self.config.fps,
            ) {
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
            "open_library" => {
                if let Err(e) = self.open_library(event_loop) {
                    log::error!("failed to open the library window: {e:#}");
                }
            }
            // F15: tray "Set Current as Lock Screen" — sets the currently
            // applied wallpaper as the desktop picture on every screen.
            "set_lockscreen" => {
                if let Some(path) = self.active_path.clone() {
                    self.apply_lockscreen(&path);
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
                self.sync_library_ui();
            }
            "toggle_fps" => {
                self.config.fps = if self.config.fps == 30 { 60 } else { 30 };
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                log::info!("fps = {}", self.config.fps);
                self.refresh_tray();
                self.sync_library_ui();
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
                    // F15: "Keep lock screen in sync" — every Apply path
                    // also updates the lock screen.
                    if self.config.lock_sync {
                        if let Some(p) = self.active_path.clone() {
                            self.apply_lockscreen(&p);
                        }
                    }
                    self.sync_library_ui();
                }
            }
        }
    }

    /// Open (or re-show) the library window and kick off thumbnail generation
    /// (F8/AC35). Main thread only.
    fn open_library(&mut self, event_loop: &ActiveEventLoop) -> anyhow::Result<()> {
        let raw_display = raw_window_handle::HasDisplayHandle::display_handle(event_loop)
            .context("failed to get the display handle")?
            .as_raw();
        if self.library_ui.is_none() {
            let mut lib = LibraryUi::new(event_loop, raw_display)
                .context("library window creation failed")?;
            lib.set_playback(self.config.paused, self.config.fps);
            lib.set_active(self.active_path.clone());
            lib.set_layouts(&self.config.layouts);
            lib.refresh_items();
            self.library_ui = Some(lib);
        }
        if let Some(lib) = self.library_ui.as_mut() {
            lib.set_playback(self.config.paused, self.config.fps);
            lib.set_active(self.active_path.clone());
            lib.set_layouts(&self.config.layouts);
            lib.set_lock_state(self.config.lock_sync, self.lock_error.clone());
            lib.show();
        }
        self.spawn_thumbnail_generation();
        Ok(())
    }

    /// Mirror config/active state into the library window and request one
    /// repaint so tray and window stay in sync within a frame (F12).
    fn sync_library_ui(&mut self) {
        if let Some(lib) = self.library_ui.as_mut() {
            lib.set_playback(self.config.paused, self.config.fps);
            lib.set_active(self.active_path.clone());
            lib.set_layouts(&self.config.layouts);
            lib.set_lock_state(self.config.lock_sync, self.lock_error.clone());
            lib.repaint();
        }
    }

    /// Handle one action produced by the library window (F9–F12).
    fn handle_ui_intent(&mut self, event_loop: &ActiveEventLoop, intent: UiIntent) {
        match intent {
            UiIntent::Apply(path) => {
                if !path.is_file() || wallpaper::kind_for_path(&path).is_none() {
                    log::warn!(
                        "ignoring apply for missing/unsupported file: {}",
                        path.display()
                    );
                    return;
                }
                self.config.wallpaper = path.clone();
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                self.active_path = Some(path);
                if let Err(e) = self.setup(event_loop) {
                    log::error!("wallpaper switch failed: {e:#}");
                }
                self.refresh_tray();
                // F15: "Keep lock screen in sync" — every Apply path also
                // updates the lock screen.
                if self.config.lock_sync {
                    if let Some(p) = self.active_path.clone() {
                        self.apply_lockscreen(&p);
                    }
                }
                self.sync_library_ui();
            }
            UiIntent::TogglePause => {
                self.config.paused = !self.config.paused;
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                self.refresh_tray();
                self.poll_video();
                self.sync_library_ui();
            }
            UiIntent::SetFps(fps) => {
                self.config.fps = fps;
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                self.refresh_tray();
                self.sync_library_ui();
            }
            UiIntent::OpenFolder => {
                if let Err(e) = tray::open_wallpapers_folder(&self.library) {
                    log::warn!("failed to open the wallpapers folder: {e:#}");
                }
            }
            UiIntent::Import => self.import_dialog(),
            UiIntent::Refresh => {
                if let Some(lib) = self.library_ui.as_mut() {
                    lib.refresh_items();
                }
                self.spawn_thumbnail_generation();
                self.sync_library_ui();
            }
            UiIntent::ImportDropped(path) => self.import_path(path),
            UiIntent::SetLayout(path, layout) => self.set_layout(path, layout),
            // F15: "Set as Lock Screen" for the selected wallpaper.
            UiIntent::SetLockScreen(path) => self.apply_lockscreen(&path),
            // F15: "Keep lock screen in sync" checkbox — persisted to
            // config.json (AC58/AC65).
            UiIntent::SetLockSync(on) => {
                self.config.lock_sync = on;
                if let Err(e) = config::save(&self.config) {
                    log::warn!("failed to save config: {e:#}");
                }
                self.sync_library_ui();
            }
        }
    }

    /// F14: persist a layout change and, when the edited wallpaper is the
    /// ACTIVE one, apply it live with NO re-decode: images rewrite their
    /// UV/bg uniform buffer and re-render once; videos set the
    /// `AVPlayerLayer` video gravity. Config is saved immediately.
    fn set_layout(&mut self, path: PathBuf, layout: Layout) {
        self.config
            .layouts
            .insert(path.to_string_lossy().into_owned(), layout);
        if let Err(e) = config::save(&self.config) {
            log::warn!("failed to save config: {e:#}");
        }
        let is_active = self.active_path.as_deref() == Some(path.as_path());
        if is_active {
            match self.kind {
                Some(Kind::Image) => {
                    if let Some(gpu) = self.gpu.as_mut() {
                        for w in self.windows.iter_mut() {
                            let size = w.window.inner_size();
                            if size.width == 0 || size.height == 0 {
                                continue;
                            }
                            if let Some(image_gpu) = w.image_gpu.as_mut() {
                                // No re-decode / texture re-upload: only the
                                // uniform buffer is rewritten (AC52).
                                if let Err(e) = gpu.update_image_layout(
                                    image_gpu,
                                    &self.config.layout_for(&path),
                                    size.width,
                                    size.height,
                                ) {
                                    log::warn!("image layout update failed: {e:#}");
                                }
                            }
                        }
                    }
                    self.render_images();
                }
                Some(Kind::Video) => {
                    // Main thread (event loop): gravity only, no re-decode.
                    for w in self.windows.iter_mut() {
                        if let Some(video) = w.video.as_mut() {
                            video.set_gravity(self.config.layout_for(&path).mode);
                        }
                    }
                }
                _ => {}
            }
        }
        self.sync_library_ui();
    }

    /// F15: render `path` as the desktop (lock/login screen) picture on
    /// every screen via NSWorkspace. Runs on the main thread (event loop).
    /// Errors are stored for the library window's red label and logged —
    /// never a crash.
    fn apply_lockscreen(&mut self, path: &Path) {
        let layout = self.config.layout_for(path);
        match set_lockscreen(path, &layout) {
            Ok(lines) => {
                self.lock_error = None;
                log::info!(
                    "lock screen set on {} screen(s) from {}",
                    lines.len(),
                    path.display()
                );
            }
            Err(e) => {
                let msg = format!("{e:#}");
                log::error!("lock screen set failed: {msg}");
                self.lock_error = Some(msg);
            }
        }
        self.sync_library_ui();
    }

    /// Generate thumbnails for every library wallpaper that lacks one (F10/
    /// AC35). Image/shader work runs on a background thread; video needs the
    /// main thread (`AVAssetImageGenerator`) so it is generated here.
    fn spawn_thumbnail_generation(&self) {
        let items = match config::list_wallpapers(&self.library) {
            Ok(items) => items,
            Err(e) => {
                log::warn!("failed to list wallpapers for thumbnails: {e:#}");
                return;
            }
        };
        let mut jobs = Vec::new();
        for (kind, path) in items {
            if thumbnails::is_cached(&path) {
                continue;
            }
            if kind == Kind::Video {
                if let Some(dest) = thumbnails::cache_path_for(&path) {
                    if let Err(e) = thumbnails::generate(kind, &path, &dest) {
                        log::warn!("video thumbnail failed for {}: {e:#}", path.display());
                    }
                }
            } else {
                jobs.push((kind, path));
            }
        }
        if jobs.is_empty() {
            return;
        }
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let mut generated = false;
            for (kind, path) in jobs {
                if let Some(dest) = thumbnails::cache_path_for(&path) {
                    match thumbnails::generate(kind, &path, &dest) {
                        Ok(()) => generated = true,
                        Err(e) => {
                            log::warn!("thumbnail failed for {}: {e:#}", path.display());
                        }
                    }
                }
            }
            if generated {
                // Wake the event loop so the grid picks up the new images.
                let _ = proxy.send_event(UserEvent::ThumbnailsReady);
            }
        });
    }

    /// F11 "Import…": native picker filtered to wallpaper extensions.
    fn import_dialog(&mut self) {
        let picked = rfd::FileDialog::new()
            .add_filter("Wallpapers", &["png", "jpg", "jpeg", "wgsl", "mp4", "mov"])
            .set_directory(self.library.clone())
            .pick_file();
        if let Some(path) = picked {
            self.import_path(path);
        }
    }

    /// Copy `src` into the library and refresh the grid + thumbnails (F11).
    fn import_path(&mut self, src: PathBuf) {
        match library::import_file(&src, &self.library) {
            Ok(dest) => {
                log::info!("imported {} -> {}", src.display(), dest.display());
                if let Some(lib) = self.library_ui.as_mut() {
                    lib.refresh_items();
                }
                self.spawn_thumbnail_generation();
                self.sync_library_ui();
            }
            Err(e) => {
                log::warn!("import failed for {}: {e:#}", src.display());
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
            return;
        }
        // F8: `--ui` opens the library window at launch.
        if self.open_ui {
            if let Err(e) = self.open_library(event_loop) {
                log::error!("failed to open the library window: {e:#}");
            }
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
            UserEvent::ThumbnailsReady => {
                // F10/AC35: thumbnails landed on disk; repaint the grid once.
                if let Some(lib) = self.library_ui.as_mut() {
                    lib.repaint();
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
        // F8–F12: the library window's events go to the egui UI; wallpaper
        // windows keep their v1 handling below.
        if self
            .library_ui
            .as_ref()
            .is_some_and(|lib| lib.window_id() == window_id)
        {
            let mut intents = Vec::new();
            if let Some(lib) = self.library_ui.as_mut() {
                lib.handle_event(&event);
                intents = lib.drain_intents();
            }
            for intent in intents {
                self.handle_ui_intent(event_loop, intent);
            }
            return;
        }
        match event {
            WindowEvent::Resized(size) => {
                let width = size.width.max(1);
                let height = size.height.max(1);
                let Some(idx) = self.windows.iter().position(|w| w.window.id() == window_id) else {
                    return;
                };
                match self.kind {
                    Some(Kind::Image) => {
                        // F13: rebuild the bind group with the active
                        // wallpaper's persisted layout (no re-decode).
                        let layout = self
                            .active_path
                            .as_ref()
                            .map(|p| self.config.layout_for(p))
                            .unwrap_or_default();
                        if let (Some(gpu), Some(w)) = (self.gpu.as_mut(), self.windows.get_mut(idx))
                        {
                            if let Some(surface) = w.surface.as_ref() {
                                if let Err(e) = gpu.configure_surface(surface, width, height) {
                                    log::warn!("surface reconfigure failed: {e:#}");
                                }
                                if let Ok(image_gpu) =
                                    gpu.create_image_bind_group(&layout, width, height)
                                {
                                    w.image_gpu = Some(image_gpu);
                                }
                            }
                        }
                        // Images render once per size change (F2).
                        self.render_images();
                    }
                    Some(Kind::Shader) => {
                        if let (Some(gpu), Some(w)) = (self.gpu.as_mut(), self.windows.get_mut(idx))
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
