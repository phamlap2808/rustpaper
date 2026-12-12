//! Library-folder pure logic (F9–F12): search/kind filtering, thumbnail
//! cache keys, and import copying. Every function here is pure (or does I/O
//! against injected directories) so it is unit-testable (AC39).

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use anyhow::Context;

use crate::wallpaper::Kind;

/// Kind filter for the library grid's top-bar tabs (F9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum KindFilter {
    #[default]
    All,
    Image,
    Shader,
    Video,
}

impl KindFilter {
    /// Tab label shown in the library window (AC29 greps these strings).
    pub fn label(self) -> &'static str {
        match self {
            KindFilter::All => "All",
            KindFilter::Image => "Image",
            KindFilter::Shader => "Shader",
            KindFilter::Video => "Video",
        }
    }

    fn matches(self, kind: Kind) -> bool {
        match self {
            KindFilter::All => true,
            KindFilter::Image => kind == Kind::Image,
            KindFilter::Shader => kind == Kind::Shader,
            KindFilter::Video => kind == Kind::Video,
        }
    }
}

/// Pure search + kind filter (AC39): keep items whose file name contains the
/// (case-insensitive) search substring and whose kind matches the tab.
pub fn filter_items(
    items: &[(Kind, PathBuf)],
    search: &str,
    kind: KindFilter,
) -> Vec<(Kind, PathBuf)> {
    let needle = search.to_ascii_lowercase();
    items
        .iter()
        .filter(|(item_kind, path)| {
            kind.matches(*item_kind)
                && path.file_name().is_some_and(|name| {
                    name.to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&needle)
                })
        })
        .cloned()
        .collect()
}

/// FNV-1a 64-bit hash — stable across runs and processes (unlike the std
/// default hasher), so thumbnail cache keys survive restarts.
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Pure thumbnail cache key (F10/AC39): `(absolute path, mtime)` hashed into
/// a stable cache file name.
pub fn cache_key(path: &Path, mtime: SystemTime) -> String {
    let abs = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let nanos = mtime
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut input = Vec::new();
    input.extend_from_slice(abs.to_string_lossy().as_bytes());
    input.push(0);
    input.extend_from_slice(&nanos.to_be_bytes());
    format!("{:016x}.png", fnv1a(&input))
}

/// `~/Library/Application Support/rustpaper/lockscreen/` (F15).
pub fn lockscreen_dir() -> PathBuf {
    crate::config::base_dir().join("lockscreen")
}

/// Pure F15 output file name: `<screen-index>-<hash>.png` where `<hash>` is
/// an FNV-1a 64-bit hash of the rendered PNG content. Stable for the same
/// (screen, content) pair and different whenever the content changes —
/// macOS caches desktop pictures by URL, so a reused path would not refresh.
pub fn lockscreen_file_name(screen_index: usize, content: &[u8]) -> String {
    format!("{screen_index}-{:016x}.png", fnv1a(content))
}

/// After a successful desktop-picture set for `screen_index`, delete the
/// older `lockscreen/<screen-index>-*.png` files (F15); `keep` is the file
/// name just written. Files belonging to other screens are kept.
pub fn lockscreen_cleanup_old(dir: &Path, screen_index: usize, keep: &str) -> anyhow::Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            return Err(e).with_context(|| format!("failed to read {}", dir.display()));
        }
    };
    for entry in entries {
        let entry = entry.context("failed to read lockscreen entry")?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // Only `<screen-index>-<hash>.png` of THIS screen: splitting on the
        // first '-' keeps screen 1 from touching screen 10's files.
        let stale = name
            .split_once('-')
            .is_some_and(|(idx, rest)| {
                idx == screen_index.to_string() && rest.ends_with(".png") && !rest.contains('-')
            })
            && name != keep;
        if stale {
            std::fs::remove_file(entry.path())
                .with_context(|| format!("failed to remove {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Copy `src` into the library folder (F11 import). Returns the destination
/// path. Name collisions get " (n)" appended before the extension. Files that
/// already live in the library are returned unchanged.
pub fn import_file(src: &Path, library: &Path) -> anyhow::Result<PathBuf> {
    if !src.is_file() {
        anyhow::bail!("not a regular file: {}", src.display());
    }
    if crate::wallpaper::kind_for_path(src).is_none() {
        anyhow::bail!("unsupported wallpaper extension: {}", src.display());
    }
    std::fs::create_dir_all(library)
        .with_context(|| format!("failed to create {}", library.display()))?;
    // Already in the library? Nothing to copy.
    if src.parent() == Some(library) {
        return Ok(src.to_path_buf());
    }
    let name = src
        .file_name()
        .context("file has no file name")?
        .to_string_lossy()
        .into_owned();
    let mut dest = library.join(&name);
    if dest.exists() {
        let stem = Path::new(&name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        let ext = Path::new(&name)
            .extension()
            .map(|e| e.to_string_lossy().into_owned());
        let mut n = 1u32;
        loop {
            let candidate = match &ext {
                Some(e) => format!("{stem} ({n}).{e}"),
                None => format!("{stem} ({n})"),
            };
            dest = library.join(candidate);
            if !dest.exists() {
                break;
            }
            n += 1;
        }
    }
    std::fs::copy(src, &dest)
        .with_context(|| format!("failed to copy {} -> {}", src.display(), dest.display()))?;
    Ok(dest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(kind: Kind, name: &str) -> (Kind, PathBuf) {
        (kind, PathBuf::from(format!("/tmp/library/{name}")))
    }

    #[test]
    fn filter_by_search_substring_case_insensitive() {
        let items = vec![
            item(Kind::Image, "plasma.png"),
            item(Kind::Shader, "Plasma.wgsl"),
            item(Kind::Video, "waves.mp4"),
        ];
        let out = filter_items(&items, "PLAS", KindFilter::All);
        assert_eq!(out.len(), 2, "case-insensitive substring: {out:?}");
        let out = filter_items(&items, "waves", KindFilter::All);
        assert_eq!(out, vec![item(Kind::Video, "waves.mp4")]);
        let out = filter_items(&items, "", KindFilter::All);
        assert_eq!(out.len(), 3, "empty search keeps everything");
        let out = filter_items(&items, "zzz", KindFilter::All);
        assert!(out.is_empty());
    }

    #[test]
    fn filter_by_kind_and_search_combined() {
        let items = vec![
            item(Kind::Image, "a.png"),
            item(Kind::Shader, "a.wgsl"),
            item(Kind::Video, "a.mp4"),
            item(Kind::Shader, "b.wgsl"),
        ];
        let out = filter_items(&items, "", KindFilter::Shader);
        assert_eq!(out.len(), 2);
        let out = filter_items(&items, "a", KindFilter::Video);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, Kind::Video);
    }

    #[test]
    fn cache_key_is_stable_and_mtime_sensitive() {
        let path = Path::new("/tmp/some wallpaper.wgsl");
        let t1 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100);
        let t2 = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(200);
        let k1 = cache_key(path, t1);
        assert_eq!(k1, cache_key(path, t1), "same (path, mtime) -> same key");
        assert_ne!(k1, cache_key(path, t2), "mtime change -> new key");
        assert_ne!(
            k1,
            cache_key(Path::new("/tmp/other.wgsl"), t1),
            "path change -> new key"
        );
        assert!(k1.ends_with(".png"));
        // Spaces and unicode in paths are fine.
        assert!(cache_key(Path::new("/tmp/éà.png"), t1).ends_with(".png"));
    }

    #[test]
    fn import_copies_file_into_destination() {
        let dir = std::env::temp_dir().join(format!("rp-import-test-{}", std::process::id()));
        let src_dir = dir.join("src");
        let library = dir.join("library");
        std::fs::create_dir_all(&src_dir)
            .context("test setup")
            .unwrap();
        std::fs::write(src_dir.join("clip.MOV"), b"fake video").unwrap();
        let dest = import_file(&src_dir.join("clip.MOV"), &library).unwrap();
        assert!(dest.exists(), "destination must exist");
        assert_eq!(dest.parent(), Some(library.as_path()));
        assert_eq!(std::fs::read(&dest).unwrap(), b"fake video");
        // Importing the same source again must not overwrite: " (1)" suffix.
        let dest2 = import_file(&src_dir.join("clip.MOV"), &library).unwrap();
        assert_ne!(dest, dest2, "second import must not overwrite");
        assert!(dest2.to_string_lossy().contains("(1)"));
        assert_eq!(std::fs::read(&dest2).unwrap(), b"fake video");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn import_rejects_unsupported_extensions() {
        let dir = std::env::temp_dir().join(format!("rp-import-bad-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("notes.txt"), b"hi").unwrap();
        assert!(import_file(&dir.join("notes.txt"), &dir.join("lib")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// AC59a: the lockscreen output file name is `<screen-index>-<hash>.png`
    /// — stable for the same (screen, content) pair, different when the
    /// content changes, and it embeds the screen index.
    #[test]
    fn lockscreen_file_name_is_stable_and_content_sensitive() {
        let a1 = lockscreen_file_name(0, b"png-bytes");
        let a2 = lockscreen_file_name(0, b"png-bytes");
        assert_eq!(a1, a2, "same (screen, content) -> same name");
        assert!(a1.starts_with("0-"), "embeds the screen index: {a1}");
        assert!(a1.ends_with(".png"));
        let b1 = lockscreen_file_name(0, b"png-bytes-2");
        assert_ne!(a1, b1, "content change -> new name");
        let s1 = lockscreen_file_name(1, b"png-bytes");
        assert!(s1.starts_with("1-"), "screen index embedded: {s1}");
        assert_ne!(a1, s1);
    }

    /// AC59b: cleanup removes only the given screen's `<i>-*.png` files and
    /// keeps the others (including the just-written one).
    #[test]
    fn lockscreen_cleanup_removes_only_that_screens_files() {
        let dir = std::env::temp_dir().join(format!("rp-lockscreen-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let keep = lockscreen_file_name(0, b"fresh");
        let stale0 = lockscreen_file_name(0, b"old");
        let other1 = lockscreen_file_name(1, b"keep-me");
        let other10 = lockscreen_file_name(10, b"keep-me-too");
        let unrelated = "notes.txt";
        for name in [&keep, &stale0, &other1, &other10] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        std::fs::write(dir.join(unrelated), b"x").unwrap();
        assert_ne!(keep, stale0, "test setup: names must differ");
        lockscreen_cleanup_old(&dir, 0, &keep).unwrap();
        assert!(dir.join(&keep).exists(), "the fresh file is kept");
        assert!(!dir.join(&stale0).exists(), "stale screen-0 file removed");
        assert!(dir.join(&other1).exists(), "screen 1 files kept");
        assert!(dir.join(&other10).exists(), "screen 10 files kept");
        assert!(dir.join(unrelated).exists(), "unrelated files kept");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
