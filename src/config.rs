//! Library folder, first-run seeding, and config persistence (F4).

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

use crate::wallpaper::{self, Kind};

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

/// Persisted app state. Field names are exactly `wallpaper`, `fps`, `paused`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Config {
    pub wallpaper: PathBuf,
    pub fps: u32,
    pub paused: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wallpaper: PathBuf::from("plasma.wgsl"),
            fps: 30,
            paused: false,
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
        };
        let json = serde_json::to_string(&config).unwrap();
        assert!(json.contains("\"wallpaper\""), "field name: {json}");
        assert!(json.contains("\"fps\""), "field name: {json}");
        assert!(json.contains("\"paused\""), "field name: {json}");
        let back: Config = serde_json::from_str(&json).unwrap();
        assert_eq!(back, config);
    }

    #[test]
    fn config_defaults() {
        let config = Config::default();
        assert_eq!(config.fps, 30);
        assert!(!config.paused);
        assert_eq!(config.wallpaper, PathBuf::from("plasma.wgsl"));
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