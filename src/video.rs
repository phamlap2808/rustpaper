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
    AVAsset, AVLayerVideoGravityResizeAspectFill, AVPlayerItem, AVPlayerLayer, AVPlayerLooper,
    AVQueuePlayer,
};
use objc2_foundation::{NSURL, NSString};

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
    /// `AVPlayerLayer` to `ns_view`'s layer. Main thread only.
    pub fn new(ns_view: &NSView, path: &Path) -> anyhow::Result<Self> {
        // SAFE: winit event loop callbacks always run on the main thread.
        let mtm = MainThreadMarker::new().expect("winit event loop runs on the main thread");

        // The content view must be layer-backed to host an AVPlayerLayer.
        ns_view.setWantsLayer(true);

        let url = NSURL::fileURLWithPath(&NSString::from_str(
            path.to_string_lossy().as_ref(),
        ));
        // SAFETY: `assetWithURL:` creates an asset for a local file URL.
        let asset = unsafe { AVAsset::assetWithURL(&url) };
        let item =
            unsafe { AVPlayerItem::playerItemWithAsset(&asset, mtm) };

        let player = unsafe { AVQueuePlayer::new(mtm) };
        // SAFETY: the looper keeps `item` enqueued and looping in `player`.
        let looper =
            unsafe { AVPlayerLooper::playerLooperWithPlayer_templateItem(&player, &item) };

        // SAFETY: `playerLayerWithPlayer:` creates a layer bound to the player.
        let layer = unsafe { AVPlayerLayer::playerLayerWithPlayer(Some(&player)) };
        // Aspect-fill so the video covers the whole screen (F2).
        // SAFE: the AVFoundation video-gravity constant is always non-null.
        let gravity = unsafe { AVLayerVideoGravityResizeAspectFill.unwrap() };
        // SAFETY: setting a valid video gravity on a fresh layer.
        unsafe { layer.setVideoGravity(gravity) };

        let view_layer = ns_view
            .layer()
            .context("content view has no layer after setWantsLayer(true)")?;
        resize_layer(&layer, &view_layer);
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

/// Size the player layer to the content view's layer bounds.
///
/// The `CGRect` is copied straight out of the view's layer (never constructed
/// here) so no CoreGraphics types need to be named.
fn resize_layer(layer: &AVPlayerLayer, view_layer: &objc2_quartz_core::CALayer) {
    layer.setBounds(view_layer.bounds());
}