//! Platform glue: getting frames of the game's client area (and, in phase 4, the overlay
//! window). Everything here hands plain image buffers to `uma_vision`.

#[cfg(target_os = "linux")]
pub mod gamescope;

use std::time::Instant;

use image::RgbaImage;

/// One captured frame of the game's client area.
#[derive(Debug)]
pub struct Frame {
    pub image: RgbaImage,
    /// Counts up by one per frame the source copied, so a reader can tell a new frame from
    /// the one it already has.
    pub seq: u64,
    /// When the frame was copied.
    pub at: Instant,
}

/// Where a capture source is at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureState {
    /// Connected; no frame yet.
    Connecting,
    Streaming {
        width: u32,
        height: u32,
    },
    /// The stream ended (the game or gamescope quit) or failed. Start a new capture to retry.
    Lost(String),
}
