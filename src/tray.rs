//! Menu-bar tray icon and menu (F3).
//!
//! Menu callbacks run on the main thread; they are forwarded into the winit
//! event loop as [`UserEvent::Menu`], so the state the render loop reads is
//! mutated on that same main thread.

use std::path::Path;
use std::sync::Arc;

use anyhow::{bail, Context};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
use winit::event_loop::EventLoopProxy;

use crate::config;
use crate::UserEvent;

/// Forward muda menu events into the winit event loop.
pub fn install_menu_event_handler(proxy: &EventLoopProxy<UserEvent>) {
    let proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let _ = proxy.send_event(UserEvent::Menu(event.id.0.clone()));
    })));
}

/// Build the tray icon with its initial menu (F3).
pub fn create_tray(
    library: &Path,
    active: &Path,
    paused: bool,
    fps: u32,
) -> anyhow::Result<TrayIcon> {
    let menu = build_menu(library, active, paused, fps)?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_icon(build_icon()?)
        .with_tooltip("rustpaper")
        .build()
        .context("failed to build the tray icon")?;
    Ok(tray)
}

/// Replace the tray menu (after the active wallpaper, pause state or FPS
/// changed) so the checkmark and toggle labels stay current.
pub fn refresh_tray(
    tray: &TrayIcon,
    library: &Path,
    active: &Path,
    paused: bool,
    fps: u32,
) -> anyhow::Result<()> {
    let menu = build_menu(library, active, paused, fps)?;
    tray.set_menu(Some(Box::new(menu)));
    Ok(())
}

/// Menu items, in F3 order:
/// 1. separator-delimited list of every library wallpaper with a supported
///    extension, sorted by name; title = file name; checkmark on the active one
/// 2. `Open Wallpapers Folder`
/// 3. `Pause` / `Resume` toggle
/// 4. `FPS: 30` / `FPS: 60` toggle (shows the current value)
/// 5. `Quit`
fn build_menu(library: &Path, active: &Path, paused: bool, fps: u32) -> anyhow::Result<Menu> {
    let menu = Menu::new();
    for (_kind, path) in config::list_wallpapers(library)? {
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();
        let item = CheckMenuItem::with_id(
            format!("wp::{}", path.display()),
            name,
            true,
            path == active,
            None,
        );
        menu.append(&item)?;
    }
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id(
        "open_folder",
        "Open Wallpapers Folder",
        true,
        None,
    ))?;
    // F8: opens the egui library window (inserted after "Open Wallpapers
    // Folder"; the v1 items and their order are unchanged).
    menu.append(&MenuItem::with_id(
        "open_library",
        "Open Library…",
        true,
        None,
    ))?;
    // F15: sets the currently applied wallpaper as the desktop (lock/login
    // screen) picture on every screen.
    menu.append(&MenuItem::with_id(
        "set_lockscreen",
        "Set Current as Lock Screen",
        true,
        None,
    ))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id(
        "toggle_pause",
        if paused { "Resume" } else { "Pause" },
        true,
        None,
    ))?;
    menu.append(&MenuItem::with_id(
        "toggle_fps",
        format!("FPS: {fps}"),
        true,
        None,
    ))?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&MenuItem::with_id("quit", "Quit", true, None))?;
    Ok(menu)
}

/// A simple generated tray icon (no external image assets).
fn build_icon() -> anyhow::Result<Icon> {
    let size: u32 = 22;
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let r = (x * 255 / (size - 1)) as u8;
            let g = (y * 255 / (size - 1)) as u8;
            rgba.extend_from_slice(&[r, g, 200, 255]);
        }
    }
    Icon::from_rgba(rgba, size, size).map_err(|e| anyhow::anyhow!("bad tray icon: {e:?}"))
}

/// Open the library folder in Finder (F3 item 2). Main thread only.
pub fn open_wallpapers_folder(library: &Path) -> anyhow::Result<()> {
    use objc2_app_kit::NSWorkspace;
    use objc2_foundation::{NSString, NSURL};

    let path = NSString::from_str(library.to_string_lossy().as_ref());
    let url = NSURL::fileURLWithPath(&path);
    let opened = NSWorkspace::sharedWorkspace().openURL(&url);
    if !opened {
        bail!("NSWorkspace failed to open {}", library.display());
    }
    Ok(())
}
