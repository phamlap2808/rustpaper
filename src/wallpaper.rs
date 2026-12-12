//! Wallpaper kind detection and layout math (pure functions + tests).

use std::path::Path;

use serde::Serialize;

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

/// Scale mode of a wallpaper's layout (F13). The serde strings are exactly
/// `fill | fit | stretch | center | tile`; `fill` (the v1/v2 aspect-fill
/// behavior) is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize)]
pub enum ScaleMode {
    #[default]
    #[serde(rename = "fill")]
    Fill,
    #[serde(rename = "fit")]
    Fit,
    #[serde(rename = "stretch")]
    Stretch,
    #[serde(rename = "center")]
    Center,
    #[serde(rename = "tile")]
    Tile,
}

impl ScaleMode {
    /// Lenient config parse: unknown/invalid strings fall back to the
    /// default (`fill`) instead of erroring (F13/AC49).
    pub fn from_config_str(s: &str) -> Self {
        match s {
            "fill" => Self::Fill,
            "fit" => Self::Fit,
            "stretch" => Self::Stretch,
            "center" => Self::Center,
            "tile" => Self::Tile,
            other => {
                log::warn!("unknown scale mode {other:?}, using fill");
                Self::Fill
            }
        }
    }
}

/// 3×3 alignment anchor of a wallpaper's layout (F13); used by `fill`,
/// `fit` and `center`, ignored by `stretch`/`tile`. Default `center`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize)]
pub enum Align {
    #[serde(rename = "top_left")]
    TopLeft,
    #[serde(rename = "top")]
    Top,
    #[serde(rename = "top_right")]
    TopRight,
    #[serde(rename = "left")]
    Left,
    #[default]
    #[serde(rename = "center")]
    Center,
    #[serde(rename = "right")]
    Right,
    #[serde(rename = "bottom_left")]
    BottomLeft,
    #[serde(rename = "bottom")]
    Bottom,
    #[serde(rename = "bottom_right")]
    BottomRight,
}

impl Align {
    /// Lenient config parse: unknown/invalid strings fall back to the
    /// default (`center`) instead of erroring (F13/AC49).
    pub fn from_config_str(s: &str) -> Self {
        match s {
            "top_left" => Self::TopLeft,
            "top" => Self::Top,
            "top_right" => Self::TopRight,
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "bottom_left" => Self::BottomLeft,
            "bottom" => Self::Bottom,
            "bottom_right" => Self::BottomRight,
            other => {
                log::warn!("unknown alignment {other:?}, using center");
                Self::Center
            }
        }
    }

    /// Normalized anchor position: `(0,0)` = left/top, `(1,1)` = right/bottom,
    /// `(0.5,0.5)` = center.
    pub fn anchor(self) -> (f32, f32) {
        let x = match self {
            Align::TopLeft | Align::Left | Align::BottomLeft => 0.0,
            Align::Top | Align::Center | Align::Bottom => 0.5,
            Align::TopRight | Align::Right | Align::BottomRight => 1.0,
        };
        let y = match self {
            Align::TopLeft | Align::Top | Align::TopRight => 0.0,
            Align::Left | Align::Center | Align::Right => 0.5,
            Align::BottomLeft | Align::Bottom | Align::BottomRight => 1.0,
        };
        (x, y)
    }

    /// Label for the 3×3 alignment grid in the library window (F14).
    pub fn label(self) -> &'static str {
        match self {
            Align::TopLeft => "Top left",
            Align::Top => "Top",
            Align::TopRight => "Top right",
            Align::Left => "Left",
            Align::Center => "Center",
            Align::Right => "Right",
            Align::BottomLeft => "Bottom left",
            Align::Bottom => "Bottom",
            Align::BottomRight => "Bottom right",
        }
    }
}

/// Pure layout math (F13): maps screen UVs onto texture UVs via
/// `texture_uv = screen_uv * uv_scale + uv_offset` — the same convention
/// `create_image_bind_group` has always used (AC45).
///
/// - `fill`: cover (max-ratio scale), cropped per `align`.
/// - `fit`: contain (min-ratio scale); bars outside `[0,1]` get the bg color.
/// - `stretch`: whole window onto whole image, aspect ignored.
/// - `center`: 1:1 pixels (scale 1.0), cropped or padded per `align`.
/// - `tile`: image repeated at 1:1 pixels (`uv_scale = win/img > 1`).
///
/// `zoom` (clamped to 1.0–3.0) multiplies the scale AFTER the mode and is
/// ignored by `stretch`/`tile`; `align` is ignored by `stretch`/`tile`.
pub fn layout_uv(
    mode: ScaleMode,
    align: Align,
    zoom: f32,
    img_w: f32,
    img_h: f32,
    win_w: f32,
    win_h: f32,
) -> ([f32; 2], [f32; 2]) {
    match mode {
        ScaleMode::Stretch => ([1.0, 1.0], [0.0, 0.0]),
        ScaleMode::Tile => ([win_w / img_w, win_h / img_h], [0.0, 0.0]),
        ScaleMode::Fill | ScaleMode::Fit | ScaleMode::Center => {
            let base = match mode {
                ScaleMode::Fill => aspect_fill(img_w, img_h, win_w, win_h).scale,
                ScaleMode::Fit => (win_w / img_w).min(win_h / img_h),
                _ => 1.0, // Center: 1:1 pixels, no scaling
            };
            let scale = base * zoom.clamp(1.0, 3.0);
            let drawn_w = img_w * scale;
            let drawn_h = img_h * scale;
            let (ax, ay) = align.anchor();
            // Position of the drawn image's top-left corner inside the window.
            let left = (win_w - drawn_w) * ax;
            let top = (win_h - drawn_h) * ay;
            let uv_scale = [win_w / drawn_w, win_h / drawn_h];
            let uv_offset = [-left / drawn_w, -top / drawn_h];
            (uv_scale, uv_offset)
        }
    }
}

/// Parse a `"#rrggbb"` background color into RGB bytes; anything invalid
/// falls back to black (F13).
pub fn parse_bg(hex: &str) -> [u8; 3] {
    let h = hex.strip_prefix('#').unwrap_or(hex);
    if h.len() != 6 {
        return [0, 0, 0];
    }
    match u32::from_str_radix(h, 16) {
        Ok(v) => [(v >> 16) as u8, (v >> 8) as u8, v as u8],
        Err(_) => [0, 0, 0],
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
        assert!(
            (af.scale - expected_scale).abs() < 1e-4,
            "scale = {}",
            af.scale
        );
        assert!(
            af.scale > 1000.0 / 1920.0,
            "must be height-driven, not width-driven"
        );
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
        assert!(
            af.scale > 1080.0 / 1000.0,
            "must be width-driven, not height-driven"
        );
        assert_eq!(af.offset_x, 0.0, "no horizontal crop when width-driven");
        assert!(
            (af.offset_y - 420.0).abs() < 1e-3,
            "vertical centering crop, got {}",
            af.offset_y
        );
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
            let source = std::fs::read_to_string(path)
                .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
            match naga::front::wgsl::parse_str(&source) {
                Ok(_) => {}
                Err(e) => panic!("naga parse failed for {}: {e:?}", path.display()),
            }
        }
    }

    /// AC46a: fill + center reproduces the AC3 aspect-fill behavior through
    /// `layout_uv` (the v1 default path).
    #[test]
    fn layout_fill_center_matches_aspect_fill() {
        // 1920×1080 image in a 1000×1000 window: height-driven scale,
        // horizontal centering (side crop).
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        let af = aspect_fill(1920.0, 1080.0, 1000.0, 1000.0);
        let drawn_w = 1920.0 * af.scale;
        assert!((uv_scale[0] - 1000.0 / drawn_w).abs() < 1e-4);
        assert!(
            (uv_scale[1] - 1.0).abs() < 1e-4,
            "height-driven: full height used"
        );
        assert!(uv_offset[1].abs() < 1e-4, "no vertical crop");
        // Horizontal centering: the visible u range is centered on 0.5.
        assert!((uv_offset[0] + uv_scale[0] / 2.0 - 0.5).abs() < 1e-4);
        assert!(uv_offset[0] > 0.0, "side crop offset");

        // 1000×1000 image in a 1920×1080 window: width-driven, vertical
        // centering (top/bottom crop).
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            1.0,
            1000.0,
            1000.0,
            1920.0,
            1080.0,
        );
        assert!(
            (uv_scale[0] - 1.0).abs() < 1e-4,
            "width-driven: full width used"
        );
        assert!(uv_offset[0].abs() < 1e-4, "no horizontal crop");
        assert!((uv_offset[1] + uv_scale[1] / 2.0 - 0.5).abs() < 1e-4);
        assert!(uv_offset[1] > 0.0, "vertical centering crop");
    }

    /// AC46b: fit letterboxes — the whole image is visible and the bars
    /// outside [0,1] get the bg color in the shader.
    #[test]
    fn layout_fit_letterboxes() {
        // 1920×1080 image in a 1000×1000 window: min-ratio (width) scale.
        // Drawn size 1000×562.5 → the v axis spans 1.78 texture units.
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fit,
            Align::Center,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        assert!((uv_scale[0] - 1.0).abs() < 1e-4, "width fits exactly");
        assert!(uv_scale[1] > 1.0, "vertical bars: uv range exceeds [0,1]");
        // The image's texture-v span [0,1] maps inside the window (bars at
        // the edges), centered on 0.5.
        let v0 = -uv_offset[1] / uv_scale[1];
        let v1 = (1.0 - uv_offset[1]) / uv_scale[1];
        assert!(v0 > 0.0 && v1 < 1.0, "image band inside window: {v0}..{v1}");
        assert!(
            (v0 - (1.0 - v1)).abs() < 1e-4,
            "bars symmetric (center align)"
        );
    }

    /// AC46c: stretch maps the whole window onto the whole image regardless
    /// of aspect ratio; align/zoom are ignored.
    #[test]
    fn layout_stretch_fills_window() {
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Stretch,
            Align::TopRight,
            2.5,
            1920.0,
            1080.0,
            800.0,
            1200.0,
        );
        assert_eq!(uv_scale, [1.0, 1.0]);
        assert_eq!(uv_offset, [0.0, 0.0]);
    }

    /// AC46d: center = 1:1 pixels — a small image is padded (not scaled
    /// up), a large image is cropped, per alignment.
    #[test]
    fn layout_center_is_one_to_one() {
        // 100×100 image in a 1000×1000 window: drawn at 100×100 px, so the
        // texture uv spans 10 units per screen unit; the image occupies the
        // centered 0.45..0.55 band and everything outside is bg padding.
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Center,
            Align::Center,
            1.0,
            100.0,
            100.0,
            1000.0,
            1000.0,
        );
        assert!((uv_scale[0] - 10.0).abs() < 1e-3);
        assert!((uv_offset[0] + 4.5).abs() < 1e-3);
        let u0 = -uv_offset[0] / uv_scale[0];
        let u1 = (1.0 - uv_offset[0]) / uv_scale[0];
        assert!((u0 - 0.45).abs() < 1e-3 && (u1 - 0.55).abs() < 1e-3);

        // 2000×2000 image in a 1000×1000 window: cropped to the center half.
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Center,
            Align::Center,
            1.0,
            2000.0,
            2000.0,
            1000.0,
            1000.0,
        );
        assert!((uv_scale[0] - 0.5).abs() < 1e-3);
        assert!((uv_offset[0] - 0.25).abs() < 1e-3, "center crop");
    }

    /// AC46e: tile repeats at 1:1 pixels — a 100×100 image in a 1000×1000
    /// window repeats 10×10 (uv scale > 1, offset 0); align/zoom ignored.
    #[test]
    fn layout_tile_repeats() {
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Tile,
            Align::BottomRight,
            3.0,
            100.0,
            100.0,
            1000.0,
            1000.0,
        );
        assert!(uv_scale[0] > 1.0 && uv_scale[1] > 1.0, "repeats");
        assert!((uv_scale[0] - 10.0).abs() < 1e-3 && (uv_scale[1] - 10.0).abs() < 1e-3);
        assert_eq!(uv_offset, [0.0, 0.0]);
    }

    /// AC46f: non-center alignment asserted for fill, fit and center.
    #[test]
    fn layout_align_non_center() {
        // fill: TopLeft shows the top-left of the image (offset 0,0).
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fill,
            Align::TopLeft,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        assert_eq!(uv_offset, [0.0, 0.0]);
        assert!(uv_scale[0] < 1.0, "horizontal crop remains");

        // fill: BottomRight ends exactly at the right/bottom edge.
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fill,
            Align::BottomRight,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        assert!(
            (uv_offset[0] + uv_scale[0] - 1.0).abs() < 1e-3,
            "right edge"
        );
        assert!(
            (uv_offset[1] + uv_scale[1] - 1.0).abs() < 1e-3,
            "bottom edge"
        );

        // fit: Bottom anchors the image band to the bottom (bar on top only).
        let (uv_scale, uv_offset) = layout_uv(
            ScaleMode::Fit,
            Align::Bottom,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        let v1 = (1.0 - uv_offset[1]) / uv_scale[1];
        assert!((v1 - 1.0).abs() < 1e-3, "image bottom at window bottom");
        let v0 = -uv_offset[1] / uv_scale[1];
        assert!(v0 > 0.0, "bar above the image");

        // center: TopLeft shows the top-left quadrant of a 2000×2000 image.
        let (_, uv_offset) = layout_uv(
            ScaleMode::Center,
            Align::TopLeft,
            1.0,
            2000.0,
            2000.0,
            1000.0,
            1000.0,
        );
        assert_eq!(uv_offset, [0.0, 0.0]);
    }

    /// AC46g: zoom multiplies the scale AFTER the mode (more crop at 200%
    /// for fill) and is clamped to 1.0–3.0.
    #[test]
    fn layout_zoom_scales_after_mode() {
        let (s1, o1) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            1.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        let (s2, o2) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            2.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        // 200%: drawn image is 2× → uv scale halves → more crop.
        assert!((s2[0] - s1[0] / 2.0).abs() < 1e-4);
        assert!((s2[1] - s1[1] / 2.0).abs() < 1e-4);
        // Still centered: the visible range midpoint stays 0.5.
        assert!((o1[0] + s1[0] / 2.0 - 0.5).abs() < 1e-4);
        assert!((o2[0] + s2[0] / 2.0 - 0.5).abs() < 1e-4);
        assert!((o2[1] + s2[1] / 2.0 - 0.5).abs() < 1e-4);
        // Zoom above 3.0 clamps to 3.0.
        let (s9, _) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            9.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        let (s3, _) = layout_uv(
            ScaleMode::Fill,
            Align::Center,
            3.0,
            1920.0,
            1080.0,
            1000.0,
            1000.0,
        );
        assert!((s9[0] - s3[0]).abs() < 1e-6 && (s9[1] - s3[1]).abs() < 1e-6);
    }
}
