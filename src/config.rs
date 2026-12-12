//! Library folder, first-run seeding, and config persistence (F4).

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::wallpaper::{self, Align, Kind, ScaleMode};

/// Bundled samples, embedded at compile time from `wallpapers/` (F4).
const SAMPLES: &[(&str, &[u8])] = &[
    (
        "plasma.wgsl",
        include_str!("../wallpapers/plasma.wgsl").as_bytes(),
    ),
    (
        "waves.wgsl",
        include_str!("../wallpapers/waves.wgsl").as_bytes(),
    ),
    (
        "starfield.wgsl",
        include_str!("../wallpapers/starfield.wgsl").as_bytes(),
    ),
    ("sample.png", include_bytes!("../wallpapers/sample.png")),
];

/// `~/Library/Application Support/rustpaper/`
pub fn base_dir() -> PathBuf {
    dirs::data_dir()
        .map(|d| d.join("rustpaper"))
        .unwrap_or_else(|| PathBuf::from("rustpaper"))
}

/// `~/Library/Application Support/rustpaper/wallpapers/`
pub fn library_dir() -> PathBuf {
    base_dir().join("wallpapers")
}

/// `~/Library/Application Support/rustpaper/config.json`
pub fn config_path() -> PathBuf {
    base_dir().join("config.json")
}

/// Per-wallpaper layout (F13): how the wallpaper fits the screen, where it is
/// anchored, its zoom and the background color shown outside the image.
/// Persisted in the top-level `layouts` map of config.json, keyed by the
/// wallpaper's absolute path string (AC53 depends on key equality).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Layout {
    pub mode: ScaleMode,
    pub align: Align,
    pub zoom: f32,
    pub bg: String,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            mode: ScaleMode::Fill,
            align: Align::Center,
            zoom: 1.0,
            bg: "#000000".to_string(),
        }
    }
}

/// Lenient deserialization (F13/AC49): every field falls back to its default
/// on missing/invalid values (unknown mode/align strings, wrong JSON types
/// included), so a hand-edited config never fails to load.
impl<'de> Deserialize<'de> for Layout {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Raw {
            #[serde(default)]
            mode: serde_json::Value,
            #[serde(default)]
            align: serde_json::Value,
            #[serde(default)]
            zoom: serde_json::Value,
            #[serde(default)]
            bg: serde_json::Value,
        }
        let raw = Raw::deserialize(deserializer)?;
        Ok(Layout {
            mode: raw
                .mode
                .as_str()
                .map(ScaleMode::from_config_str)
                .unwrap_or_default(),
            align: raw
                .align
                .as_str()
                .map(Align::from_config_str)
                .unwrap_or_default(),
            zoom: raw.zoom.as_f64().map(|z| z as f32).unwrap_or(1.0),
            bg: raw
                .bg
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| "#000000".to_string()),
        })
    }
}

/// Persisted app state. Field names are exactly `wallpaper`, `fps`, `paused`
/// plus the v3 `layouts` map (F13) and the v4 `lock_sync` flag (F15).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub wallpaper: PathBuf,
    pub fps: u32,
    pub paused: bool,
    /// Per-wallpaper layouts keyed by absolute path string (F13). A missing
    /// entry means defaults; v2-era configs without this key still load.
    #[serde(default)]
    pub layouts: HashMap<String, Layout>,
    /// Keep the lock screen picture in sync with Apply (F15/AC58). A
    /// v3-era config without this key loads as `false`.
    #[serde(default)]
    pub lock_sync: bool,
}

impl Config {
    /// The layout stored for `path`, or the defaults when no entry exists
    /// (F13). Key = the path string exactly as stored/used elsewhere.
    pub fn layout_for(&self, path: &Path) -> Layout {
        self.layouts
            .get(path.to_string_lossy().as_ref())
            .cloned()
            .unwrap_or_default()
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wallpaper: PathBuf::from("plasma.wgsl"),
            fps: 30,
            paused: false,
            layouts: HashMap::new(),
            lock_sync: false,
        }
    }
}

/// Copy bundled samples into the library folder once (skip existing files).
pub fn seed_library(library: &Path) -> anyhow::Result<()> {
    fs::create_dir_all(library)
        .with_context(|| format!("failed to create library folder {}", library.display()))?;
    for (name, bytes) in SAMPLES {
        let path = library.join(name);
        if !path.exists() {
            fs::write(&path, bytes)
                .with_context(|| format!("failed to seed {}", path.display()))?;
            log::debug!("seeded {}", path.display());
        }
    }
    Ok(())
}

/// Load config; on any problem fall back to defaults (wallpaper = plasma.wgsl
/// in the library, fps 30, paused false). Never errors (F4).
pub fn load(library: &Path) -> Config {
    let path = config_path();
    let mut config: Config = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text).unwrap_or_else(|e| {
            log::warn!("ignoring invalid config {}: {e}", path.display());
            Config::default()
        }),
        Err(_) => Config::default(),
    };
    if config.fps != 30 && config.fps != 60 {
        log::warn!("invalid fps {}, using 30", config.fps);
        config.fps = 30;
    }
    // A missing/unsupported wallpaper path falls back to the default.
    let resolved = resolve_wallpaper(&config.wallpaper, library);
    config.wallpaper = resolved;
    config
}

/// Resolve a configured wallpaper path: if it exists and has a supported
/// extension use it, otherwise fall back to `plasma.wgsl` in the library.
pub fn resolve_wallpaper(path: &Path, library: &Path) -> PathBuf {
    if path.is_file() && wallpaper::kind_for_path(path).is_some() {
        return path.to_path_buf();
    }
    let fallback = library.join("plasma.wgsl");
    if fallback.is_file() {
        return fallback;
    }
    path.to_path_buf()
}

/// Write config atomically enough: temp file + rename.
pub fn save(config: &Config) -> anyhow::Result<()> {
    let path = config_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let json = serde_json::to_string_pretty(config).context("failed to serialize config")?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json).with_context(|| format!("failed to write {}", tmp.display()))?;
    fs::rename(&tmp, &path)
        .with_context(|| format!("failed to rename {} -> {}", tmp.display(), path.display()))?;
    Ok(())
}

/// List every file in the library with a supported extension, sorted by path,
/// as `(kind, absolute path)` pairs.
pub fn list_wallpapers(library: &Path) -> anyhow::Result<Vec<(Kind, PathBuf)>> {
    let mut out = Vec::new();
    let entries = match fs::read_dir(library) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
        Err(e) => return Err(e).with_context(|| format!("failed to read {}", library.display())),
    };
    for entry in entries {
        let entry = entry.context("failed to read library entry")?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        if let Some(kind) = wallpaper::kind_for_path(&path) {
            let abs = std::fs::canonicalize(&path).unwrap_or(path);
            out.push((kind, abs));
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC3: config JSON round-trip with exact field names.
    #[test]
    fn config_json_round_trip() {
        let config = Config {
            wallpaper: PathBuf::from("/tmp/some wallpaper.wgsl"),
            fps: 60,
            paused: true,
            layouts: HashMap::new(),
            lock_sync: false,
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"wallpaper\""), "field name: {json}");
        assert!(json.contains("\"fps\""), "field name: {json}");
        assert!(json.contains("\"paused\""), "field name: {json}");
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back, config);
    }

    /// AC46h: a v2-era config JSON without the `layouts` key still loads;
    /// layouts default to empty and a missing entry yields the defaults.
    #[test]
    fn layout_config_backward_compat_v2_json() {
        let v2 = r#"{"wallpaper": "/tmp/x.wgsl", "fps": 30, "paused": false}"#;
        let config: Config = serde_json::from_str(v2).unwrap();
        assert!(config.layouts.is_empty(), "layouts default to empty");
        // Missing entry -> fill/center/1.0/#000000.
        let layout = config.layout_for(Path::new("/tmp/anything.png"));
        assert_eq!(layout.mode, ScaleMode::Fill);
        assert_eq!(layout.align, Align::Center);
        assert_eq!(layout.zoom, 1.0);
        assert_eq!(layout.bg, "#000000");
        // Invalid/unknown strings fall back to defaults instead of failing.
        let bad = r#"{
            "wallpaper": "/tmp/x.wgsl", "fps": 30, "paused": false,
            "layouts": {"/tmp/x.png": {"mode": "banana", "align": "middle",
                "zoom": "huge", "bg": 42}}
        }"#;
        let config: Config = serde_json::from_str(bad).unwrap();
        let layout = config.layout_for(Path::new("/tmp/x.png"));
        assert_eq!(layout.mode, ScaleMode::Fill, "unknown mode -> fill");
        assert_eq!(layout.align, Align::Center, "unknown align -> center");
        assert_eq!(layout.zoom, 1.0, "bad zoom -> default");
        assert_eq!(layout.bg, "#000000", "bad bg -> default");
    }

    /// AC46i: layouts round-trip through JSON with the exact field names.
    #[test]
    fn layout_config_round_trip() {
        let mut config = Config::default();
        let path = "/tmp/wall.png";
        config.layouts.insert(
            path.to_string(),
            Layout {
                mode: ScaleMode::Fit,
                align: Align::TopLeft,
                zoom: 2.0,
                bg: "#ff8800".to_string(),
            },
        );
        let json = serde_json::to_string(&config).unwrap();
        for key in ["layouts", "mode", "align", "zoom", "bg"] {
            assert!(json.contains(key), "json missing {key}: {json}");
        }
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back, config);
        assert_eq!(back.layout_for(Path::new(path)).mode, ScaleMode::Fit);
    }

    #[test]
    fn config_defaults() {
        let config = Config::default();
        assert_eq!(config.fps, 30);
        assert!(!config.paused);
        assert_eq!(config.wallpaper, PathBuf::from("plasma.wgsl"));
        assert!(!config.lock_sync, "lock_sync defaults to false (F15)");
    }

    /// AC59c: a v3-era config JSON without `lock_sync` deserializes with
    /// `lock_sync == false`; `lock_sync: true` round-trips with the exact
    /// field name `lock_sync`.
    #[test]
    fn lockscreen_config_backward_compat_and_round_trip() {
        let v3 = r#"{"wallpaper": "/tmp/x.wgsl", "fps": 30, "paused": false, "layouts": {}}"#;
        let config: Config = serde_json::from_str(v3).unwrap();
        assert!(!config.lock_sync, "missing lock_sync -> false");
        let mut on = config.clone();
        on.lock_sync = true;
        let json = serde_json::to_string(&on).unwrap();
        assert!(json.contains("\"lock_sync\""), "field name: {json}");
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back, on);
        assert!(back.lock_sync);
    }

    #[test]
    fn resolve_wallpaper_falls_back_for_bad_paths() {
        // With a library containing plasma.wgsl, any bad path falls back to it.
        let library = std::env::temp_dir().join("rp-test-resolve-lib");
        std::fs::create_dir_all(&library).unwrap();
        std::fs::write(library.join("plasma.wgsl"), b"// test").unwrap();
        // Missing file -> falls back to library plasma.wgsl.
        let resolved = resolve_wallpaper(Path::new("/tmp/does_not_exist.wgsl"), &library);
        assert_eq!(resolved, library.join("plasma.wgsl"));
        // Unsupported extension -> same fallback.
        let resolved = resolve_wallpaper(Path::new("/tmp/whatever.xyzzy"), &library);
        assert_eq!(resolved, library.join("plasma.wgsl"));
        std::fs::remove_dir_all(&library).unwrap();

        // With the fallback itself missing, the original path is kept
        // rather than erroring (F4: never error on a bad wallpaper path).
        let missing_lib = std::path::Path::new("/tmp/rp-test-lib-does-not-exist");
        let resolved = resolve_wallpaper(Path::new("/tmp/does_not_exist.wgsl"), missing_lib);
        assert_eq!(resolved, PathBuf::from("/tmp/does_not_exist.wgsl"));
    }
}
