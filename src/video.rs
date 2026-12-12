//! Video wallpaper playback (F2): looping, muted `AVQueuePlayer` +
//! `AVPlayerLooper`, drawn by an `AVPlayerLayer` added as a sublayer of the
//! window content view's layer (native decoding).
//!
//! No wgpu surface is created anywhere in this module.

use std::path::Path;

use anyhow::Context;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use objc2_av_foundation::{
    AVAsset, AVLayerVideoGravity, AVLayerVideoGravityResize, AVLayerVideoGravityResizeAspect,
    AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer, AVPlayerLooper,
    AVQueuePlayer,
};
use objc2_foundation::{NSString, NSURL};

use crate::wallpaper::ScaleMode;

/// Map a layout scale mode to its AVFoundation video gravity
/// (F13/AC48): fill → ResizeAspectFill (the default), fit →
/// ResizeAspect, stretch → Resize. `center`/`tile` are not honored for
/// video (their UI controls are disabled) and fall back to fill.
fn gravity_for_mode(mode: ScaleMode) -> &'static AVLayerVideoGravity {
    // SAFETY: the AVFoundation video-gravity constants are always non-null.
    let gravity = match mode {
        ScaleMode::Fit => unsafe { AVLayerVideoGravityResizeAspect },
        ScaleMode::Stretch => unsafe { AVLayerVideoGravityResize },
        _ => unsafe { AVLayerVideoGravityResizeAspectFill },
    };
    // SAFE: the AVFoundation video-gravity constants are always non-null.
    gravity.unwrap()
}

/// Set the layer's video gravity from the wallpaper's layout mode
/// (F13/AC48). Main thread only.
fn set_layer_gravity(layer: &AVPlayerLayer, mode: ScaleMode) {
    // SAFETY: setting a valid video gravity on an existing layer.
    unsafe { layer.setVideoGravity(gravity_for_mode(mode)) };
}

/// A looping, muted video player attached to one wallpaper window.
pub struct VideoPlayer {
    player: Retained<AVQueuePlayer>,
    /// The looper keeps the template item enqueued and looping; dropping it
    /// would stop the loop, so it must outlive the player.
    #[allow(dead_code)]
    looper: Retained<AVPlayerLooper>,
    layer: Retained<AVPlayerLayer>,
    playing: bool,
}

impl VideoPlayer {
    /// Create a looping, muted player for `path` and attach its
    /// `AVPlayerLayer` to `ns_view`'s layer. The initial video gravity
    /// follows the wallpaper's layout mode (F13/AC48; `fill` is the
    /// default). Main thread only.
    pub fn new(ns_view: &NSView, path: &Path, mode: ScaleMode) -> anyhow::Result<Self> {
        // SAFE: winit event loop callbacks always run on the main thread.
        let mtm = MainThreadMarker::new().expect("winit event loop runs on the main thread");

        // The content view must be layer-backed to host an AVPlayerLayer.
        ns_view.setWantsLayer(true);

        let url = NSURL::fileURLWithPath(&NSString::from_str(path.to_string_lossy().as_ref()));
        // SAFETY: `assetWithURL:` creates an asset for a local file URL.
        let asset = unsafe { AVAsset::assetWithURL(&url) };
        let item = unsafe { AVPlayerItem::playerItemWithAsset(&asset, mtm) };

        let player = unsafe { AVQueuePlayer::new(mtm) };
        // SAFETY: the looper keeps `item` enqueued and looping in `player`.
        let looper = unsafe { AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item) };

        // SAFETY: `playerLayerWithPlayer:` creates a layer bound to the player.
        let layer = unsafe { AVPlayerLayer::playerLayerWithPlayer(Some(&player)) };
        // Gravity from the layout mode; the default `fill` covers the whole
        // screen like v2 (F2/F13).
        set_layer_gravity(&layer, mode);

        let view_layer = ns_view
            .layer()
            .context("content view has no layer after setWantsLayer(true)")?;
        resize_layer(&layer, &view_layer);
        // Follow the content view's size from now on (screen/Retina changes).
        layer.setAutoresizingMask(
            objc2_quartz_core::CAAutoresizingMask::LayerWidthSizable
                | objc2_quartz_core::CAAutoresizingMask::LayerHeightSizable,
        );
        view_layer.addSublayer(&layer);

        // Muted, silent playback (F2).
        // SAFETY: muting/volume/playing on the main thread.
        unsafe {
            player.setMuted(true);
            player.setVolume(0.0);
            player.play();
        }

        log::debug!("video wallpaper playing: {}", path.display());
        Ok(Self {
            player,
            looper,
            layer,
            playing: true,
        })
    }

    /// Update the layer frame after a window resize. Main thread only.
    pub fn resize(&self, ns_view: &NSView) {
        if let Some(view_layer) = ns_view.layer() {
            resize_layer(&self.layer, &view_layer);
        }
    }

    /// Change the video gravity live from a new layout mode (F14/AC52).
    /// Main thread only; the video is never re-decoded and the layer frame
    /// (set via `setFrame` + autoresizing) is untouched.
    pub fn set_gravity(&self, mode: ScaleMode) {
        set_layer_gravity(&self.layer, mode);
    }

    /// Start/stop playback; no-op when already in the wanted state.
    /// Main thread only.
    pub fn set_playing(&mut self, play: bool) {
        if play == self.playing {
            return;
        }
        // SAFETY: AVPlayer play/pause from the main thread only.
        unsafe {
            if play {
                self.player.play();
            } else {
                self.player.pause();
            }
        }
        self.playing = play;
    }
}

/// Make the player layer cover the content view's layer exactly.
///
/// `setFrame` (not `setBounds`): bounds alone keeps position (0,0) with the
/// default 0.5 anchor, so the video was centered on the corner and only a
/// quarter of it showed.
fn resize_layer(layer: &AVPlayerLayer, view_layer: &objc2_quartz_core::CALayer) {
    layer.setFrame(view_layer.bounds());
}
