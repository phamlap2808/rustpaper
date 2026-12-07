//! Wallpaper kind detection and aspect-fill math (pure functions + tests).

use std::path::Path;

/// The three wallpaper kinds rustpaper can render, detected by file extension.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Image,
    Shader,
    Video,
}

impl Kind {
    /// Lowercase name used in `--list` output (`<kind>\t<path>`).
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Image => "image",
            Kind::Shader => "shader",
            Kind::Video => "video",
        }
    }
}

/// Pure extension-based kind detection (case-insensitive).
///
/// Returns `None` for unknown extensions or paths without an extension.
pub fn kind_for_path(path: &Path) -> Option<Kind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" => Some(Kind::Image),
        "wgsl" => Some(Kind::Shader),
        "mp4" | "mov" => Some(Kind::Video),
        _ => None,
    }
}

/// Result of aspect-fill (cover) fitting: the image is scaled uniformly by
/// `scale` so it covers the window, then center-cropped. `offset_x`/`offset_y`
/// are the pixel amounts cropped off each edge of the drawn (oversized) image.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AspectFill {
    pub scale: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Pure aspect-fill math: `scale = max(win_w/img_w, win_h/img_h)`, centered crop.
pub fn aspect_fill(img_w: f32, img_h: f32, win_w: f32, win_h: f32) -> AspectFill {
    let scale = (win_w / img_w).max(win_h / img_h);
    let drawn_w = img_w * scale;
    let drawn_h = img_h * scale;
    AspectFill {
        scale,
        offset_x: (drawn_w - win_w) / 2.0,
        offset_y: (drawn_h - win_h) / 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_detection_supported_extensions() {
        assert_eq!(kind_for_path(Path::new("a.png")), Some(Kind::Image));
        assert_eq!(kind_for_path(Path::new("a.jpg")), Some(Kind::Image));
        assert_eq!(kind_for_path(Path::new("a.jpeg")), Some(Kind::Image));
        assert_eq!(kind_for_path(Path::new("a.wgsl")), Some(Kind::Shader));
        assert_eq!(kind_for_path(Path::new("a.mp4")), Some(Kind::Video));
        assert_eq!(kind_for_path(Path::new("a.mov")), Some(Kind::Video));
    }

    #[test]
    fn kind_detection_is_case_insensitive() {
        assert_eq!(kind_for_path(Path::new("A.PNG")), Some(Kind::Image));
        assert_eq!(kind_for_path(Path::new("A.WGSL")), Some(Kind::Shader));
        assert_eq!(kind_for_path(Path::new("ViDeO.Mp4")), Some(Kind::Video));
        assert_eq!(kind_for_path(Path::new("a.JpEg")), Some(Kind::Image));
    }

    #[test]
    fn kind_detection_unknown_extensions() {
        assert_eq!(kind_for_path(Path::new("a.gif")), None);
        assert_eq!(kind_for_path(Path::new("a.txt")), None);
        assert_eq!(kind_for_path(Path::new("noextension")), None);
        assert_eq!(kind_for_path(Path::new("a.webp")), None);
    }

    #[test]
    fn aspect_fill_wide_image_in_square_window_scales_by_height() {
        // 1920x1080 image in a 1000x1000 window: height-driven scale,
        // horizontal centering (image is wider than the window).
        let af = aspect_fill(1920.0, 1080.0, 1000.0, 1000.0);
        let expected_scale = 1000.0 / 1080.0;
        assert!((af.scale - expected_scale).abs() < 1e-4, "scale = {}", af.scale);
        assert!(af.scale > 1000.0 / 1920.0, "must be height-driven, not width-driven");
        assert_eq!(af.offset_y, 0.0, "no vertical crop when height-driven");
        assert!(af.offset_x > 0.0, "horizontal centering implies side crop");
        // drawn width = 1920 * scale ~ 1777.8 -> crop each side ~388.9
        assert!((af.offset_x - (1920.0 * expected_scale - 1000.0) / 2.0).abs() < 1e-3);
    }

    #[test]
    fn aspect_fill_square_image_in_wide_window_scales_by_width() {
        // 1000x1000 image in a 1920x1080 window: width-driven scale,
        // vertical centering (image is taller than the window).
        let af = aspect_fill(1000.0, 1000.0, 1920.0, 1080.0);
        assert!((af.scale - 1.92).abs() < 1e-4, "scale = {}", af.scale);
        assert!(af.scale > 1080.0 / 1000.0, "must be width-driven, not height-driven");
        assert_eq!(af.offset_x, 0.0, "no horizontal crop when width-driven");
        assert!((af.offset_y - 420.0).abs() < 1e-3, "vertical centering crop, got {}", af.offset_y);
    }

    #[test]
    fn aspect_fill_exact_match_is_identity() {
        let af = aspect_fill(1920.0, 1080.0, 1920.0, 1080.0);
        assert!((af.scale - 1.0).abs() < 1e-6);
        assert_eq!(af.offset_x, 0.0);
        assert_eq!(af.offset_y, 0.0);
    }

    /// AC5: every bundled `wallpapers/*.wgsl` must parse with the naga WGSL
    /// frontend with zero errors.
    #[test]
    fn bundled_shaders_parse_with_naga() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("wallpapers");
        let mut wgsl_paths: Vec<std::path::PathBuf> = Vec::new();
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "wgsl") {
                wgsl_paths.push(path);
            }
        }
        assert!(wgsl_paths.len() >= 3, "expected >= 3 bundled .wgsl shaders");
        for path in &wgsl_paths {
            let source =
                std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
            match naga::front::wgsl::parse_str(&source) {
                Ok(_) => {}
                Err(e) => panic!("naga parse failed for {}: {e:?}", path.display()),
            }
        }
    }
}