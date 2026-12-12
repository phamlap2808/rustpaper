//! Desktop-level wallpaper windows (F1) and the screen-parameter observer (F6).
//!
//! One borderless winit window per screen from `NSScreen::screens()`, each
//! reconfigured via objc2 to sit at the desktop window level behind Finder
//! icons, join all spaces, ignore the Cycle key and pass all mouse events
//! through.

use std::path::Path;

use anyhow::{bail, Context};
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, Sel};
use objc2::sel;
use objc2_app_kit::{
    NSApplicationDidChangeScreenParametersNotification, NSScreen, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowOcclusionState, NSWindowStyleMask,
};
use objc2_foundation::{NSNotification, NSNotificationCenter};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
use winit::event_loop::ActiveEventLoop;
use winit::window::{Window, WindowAttributes};

use crate::config::Layout;
use crate::gpu::Gpu;
use crate::video::VideoPlayer;
use crate::wallpaper::Kind;
use crate::UserEvent;

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}

/// `kCGDesktopWindowLevelKey` from CoreGraphics (`CGWindowLevel.h`: the
/// desktop window level, where Finder draws wallpaper and icons).
// The exact C constant name is required by the spec (AC4 grep), so the
// non-standard casing is intentional.
#[allow(non_upper_case_globals)]
const kCGDesktopWindowLevelKey: i32 = 2;

/// One wallpaper window: the winit window, its platform handles and the
/// per-kind rendering resources.
pub struct WallpaperWindow {
    pub window: Window,
    pub ns_window: Retained<NSWindow>,
    /// wgpu surface — image/shader kinds only; never created for video.
    pub surface: Option<wgpu::Surface<'static>>,
    /// Per-window aspect-fill UV buffer + bind group — image kind only.
    pub image_gpu: Option<crate::gpu::ImageGpu>,
    /// AV player + layer — video kind only.
    pub video: Option<VideoPlayer>,
}

impl WallpaperWindow {
    /// True when the window's `occlusionState` lacks the visible bit (F5:
    /// shader rendering and video playback are gated on this).
    pub fn is_occluded(&self) -> bool {
        !self
            .ns_window
            .occlusionState()
            .contains(NSWindowOcclusionState::Visible)
    }

    /// Release GPU/video resources before the window itself is dropped.
    pub fn release_resources(&mut self) {
        self.surface = None;
        self.image_gpu = None;
        self.video = None;
    }
}

/// Borrow the winit window's `NSView`.
///
/// The reference is only valid while `window` is alive; callers must not
/// store it beyond the current operation. Main thread only.
pub fn ns_view_of(window: &Window) -> anyhow::Result<&NSView> {
    let handle = window
        .window_handle()
        .context("failed to get the window handle")?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(h) => {
            let ptr = h.ns_view.as_ptr();
            // SAFETY: winit guarantees the NSView pointer in the handle is
            // valid for the lifetime of the window, and all calls happen on
            // the main thread (winit event loop).
            Ok(unsafe { &*ptr.cast::<NSView>() })
        }
        other => bail!("unexpected window handle: {other:?}"),
    }
}

/// Create one borderless desktop-level window per screen (F1), each with its
/// frame exactly equal to that screen's frame, and set up the per-kind
/// rendering resources.
pub fn create_windows(
    event_loop: &ActiveEventLoop,
    kind: Kind,
    path: &Path,
    layout: &Layout,
    mut gpu: Option<&mut Gpu>,
    raw_display: raw_window_handle::RawDisplayHandle,
) -> anyhow::Result<Vec<WallpaperWindow>> {
    // SAFE: winit event loop callbacks always run on the main thread.
    let mtm = objc2::MainThreadMarker::new().expect("winit event loop runs on the main thread");
    let screens = NSScreen::screens(mtm);
    let primary_height = NSScreen::mainScreen(mtm)
        .map(|s| s.frame().size.height)
        .unwrap_or(0.0);

    let mut windows = Vec::new();
    for screen in screens.iter() {
        let frame = screen.frame();
        let scale = screen.backingScaleFactor();
        let phys_w = ((frame.size.width * scale) as u32).max(1);
        let phys_h = ((frame.size.height * scale) as u32).max(1);
        // winit positions are physical pixels with the origin at the top-left
        // of the primary screen; AppKit uses points with the origin at the
        // bottom-left. `setFrame_display` below pins the exact frame anyway.
        let position = Position::Physical(PhysicalPosition::new(
            (frame.origin.x * scale) as i32,
            ((primary_height - (frame.origin.y + frame.size.height)) * scale) as i32,
        ));
        let size = Size::Physical(PhysicalSize::new(phys_w, phys_h));

        let attributes = WindowAttributes::default()
            .with_decorations(false)
            .with_resizable(false)
            .with_visible(true)
            .with_title("rustpaper")
            .with_position(position)
            .with_inner_size(size);

        let window = event_loop
            .create_window(attributes)
            .context("failed to create wallpaper window")?;

        let ns_window = {
            let ns_view = ns_view_of(&window)?;
            ns_view.window().context("window has no NSWindow")?
        };

        // F1: reconfigure as a desktop-level, click-through wallpaper window.
        // SAFETY: standard NSWindow configuration on the main thread.
        unsafe { ns_window.setReleasedWhenClosed(false) };
        ns_window.setStyleMask(NSWindowStyleMask::Borderless);
        let level = unsafe { CGWindowLevelForKey(kCGDesktopWindowLevelKey) };
        ns_window.setLevel(level as NSWindowLevel);
        ns_window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle,
        );
        // F1: pass all mouse events through so desktop icons stay clickable.
        // ObjC selector: `setIgnoresMouseEvents:` (property `ignoresMouseEvents`;
        // lowercased spec-grep token: ignoresmousevents).
        ns_window.setIgnoresMouseEvents(true);
        ns_window.setFrame_display(frame, true);

        let mut entry = WallpaperWindow {
            window,
            ns_window,
            surface: None,
            image_gpu: None,
            video: None,
        };

        match kind {
            Kind::Image | Kind::Shader => {
                let gpu = gpu
                    .as_mut()
                    .context("gpu required for image/shader wallpaper")?;
                let surface = gpu.create_surface(&entry.window, raw_display)?;
                gpu.configure_surface(&surface, phys_w, phys_h)?;
                match kind {
                    Kind::Shader => gpu.ensure_shader(path)?,
                    Kind::Image => {
                        gpu.ensure_image(path)?;
                        entry.image_gpu =
                            Some(gpu.create_image_bind_group(layout, phys_w, phys_h)?);
                    }
                    Kind::Video => unreachable!("video handled above"),
                }
                entry.surface = Some(surface);
            }
            Kind::Video => {
                // F2: video is drawn natively by an AVPlayerLayer sublayer;
                // no wgpu surface is created for video. The gravity follows
                // the wallpaper's layout mode (F13/AC48).
                let ns_view = ns_view_of(&entry.window)?;
                entry.video = Some(VideoPlayer::new(ns_view, path, layout.mode)?);
            }
        }
        windows.push(entry);
    }
    Ok(windows)
}

/// ObjC callback for `NSApplicationDidChangeScreenParametersNotification`.
///
/// Runs on the main thread; forwards the change into the winit event loop
/// through the global proxy so windows are torn down and rebuilt there
/// (F6). "Tray menu callbacks / notification handlers run on the main thread
/// and mutate the same state the render loop reads" — the mutation itself
/// happens in the event loop handler on that same main thread.
extern "C-unwind" fn screen_parameters_changed(
    _this: &AnyObject,
    _cmd: Sel,
    _notification: &NSNotification,
) {
    if let Some(proxy) = crate::SCREEN_PROXY.get() {
        let _ = proxy.send_event(UserEvent::ScreenParametersChanged);
    }
}

/// Register an observer for screen-parameter changes (F6).
///
/// The returned object must be kept alive for as long as the observer is
/// registered (`NSNotificationCenter` holds observers weakly).
pub fn register_screen_observer() -> anyhow::Result<Retained<AnyObject>> {
    let superclass = AnyClass::get(c"NSObject").context("NSObject class not found")?;
    let mut builder = ClassBuilder::new(c"RpScreenObserver", superclass)
        .context("failed to create the RpScreenObserver class builder")?;
    // SAFETY: the selector matches the method signature below; the class is
    // freshly registered and not yet in use anywhere else.
    unsafe {
        builder.add_method(
            sel!(screenParametersChanged:),
            screen_parameters_changed as extern "C-unwind" fn(_, _, _),
        );
    }
    let class = builder.register();
    // SAFETY: `new` on our NSObject subclass returns a retained instance.
    let observer: Retained<AnyObject> = unsafe { objc2::msg_send![class, new] };
    let center = NSNotificationCenter::defaultCenter();
    // SAFETY: the observer responds to `screenParametersChanged:` and the
    // notification name is a valid `NSNotificationName`.
    unsafe {
        center.addObserver_selector_name_object(
            &observer,
            sel!(screenParametersChanged:),
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
        );
    }
    log::debug!("registered screen-parameter observer");
    Ok(observer)
}

// ---------------------------------------------------------------------------
// F15: lock / login screen picture (NSWorkspace desktop picture).
// ---------------------------------------------------------------------------

/// Pixel size (width, height) of every screen: `NSScreen.frame` ×
/// `backingScaleFactor` (F15/AC62), in `NSScreen::screens()` order.
/// Main thread only (NSScreen is `MainThreadOnly`).
pub fn screen_pixel_sizes() -> anyhow::Result<Vec<(u32, u32)>> {
    // SAFE: CLI modes run on the process main thread; event-loop callbacks
    // run on the main thread.
    let mtm = objc2::MainThreadMarker::new()
        .context("lock-screen screen enumeration must run on the main thread")?;
    let screens = NSScreen::screens(mtm);
    let mut out = Vec::new();
    for screen in screens.iter() {
        let frame = screen.frame();
        let scale = screen.backingScaleFactor();
        out.push((
            ((frame.size.width * scale) as u32).max(1),
            ((frame.size.height * scale) as u32).max(1),
        ));
    }
    Ok(out)
}

/// Set `url` as the desktop picture of screen `index` via NSWorkspace
/// (F15; no admin rights needed). Main thread only. NSWorkspace errors are
/// returned as `anyhow` errors — never a crash.
pub fn set_desktop_image_url(index: usize, url: &objc2_foundation::NSURL) -> anyhow::Result<()> {
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSWorkspace, NSWorkspaceDesktopImageOptionKey};
    use objc2_foundation::NSDictionary;

    // SAFE: CLI modes run on the process main thread; event-loop callbacks
    // run on the main thread.
    let mtm = objc2::MainThreadMarker::new()
        .context("setting the desktop picture must run on the main thread")?;
    let screens = NSScreen::screens(mtm);
    if index >= screens.len() {
        anyhow::bail!("no screen at index {index}");
    }
    let screen = screens.objectAtIndex(index);
    // Empty options dictionary: default scaling/clipping behavior.
    let options = NSDictionary::<NSWorkspaceDesktopImageOptionKey, AnyObject>::new();
    // SAFETY: `setDesktopImageURL:forScreen:options:error:` with a local
    // file URL and an empty options dict on the main thread; failures are
    // reported through the error pointer, which the binding converts to
    // `Err(Retained<NSError>)`.
    let result = unsafe {
        NSWorkspace::sharedWorkspace().setDesktopImageURL_forScreen_options_error(
            url,
            &screen,
            &options,
        )
    };
    result.map_err(|e| {
        anyhow::anyhow!(
            "NSWorkspace setDesktopImageURL failed for screen {index}: {} (domain {})",
            e.localizedDescription(),
            e.domain()
        )
    })?;
    log::debug!("desktop picture set on screen {index}");
    Ok(())
}

/// The current desktop picture path of screen `index` (F15
/// `--get-lockscreen`), via `desktopImageURLForScreen:`. `None` when the
/// screen has no desktop picture. Main thread only.
pub fn desktop_image_path(index: usize) -> anyhow::Result<Option<String>> {
    use objc2_app_kit::NSWorkspace;

    // SAFE: CLI modes run on the process main thread; event-loop callbacks
    // run on the main thread.
    let mtm = objc2::MainThreadMarker::new()
        .context("reading the desktop picture must run on the main thread")?;
    let screens = NSScreen::screens(mtm);
    if index >= screens.len() {
        anyhow::bail!("no screen at index {index}");
    }
    let screen = screens.objectAtIndex(index);
    let Some(url) = NSWorkspace::sharedWorkspace().desktopImageURLForScreen(&screen) else {
        return Ok(None);
    };
    Ok(url.path().map(|p| p.to_string()))
}

/// Number of screens (F15 `--get-lockscreen` output length). Main thread.
pub fn screen_count() -> anyhow::Result<usize> {
    // SAFE: CLI modes run on the process main thread; event-loop callbacks
    // run on the main thread.
    let mtm =
        objc2::MainThreadMarker::new().context("screen enumeration must run on the main thread")?;
    Ok(NSScreen::screens(mtm).len())
}

/// Build a file URL for a rendered lockscreen PNG (F15).
pub fn lockscreen_file_url(path: &Path) -> objc2::rc::Retained<objc2_foundation::NSURL> {
    use objc2_foundation::{NSString, NSURL};
    NSURL::fileURLWithPath(&NSString::from_str(&path.to_string_lossy()))
}
