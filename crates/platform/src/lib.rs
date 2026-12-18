//! Platform glue: getting frames of the game's client area, the overlay window that draws
//! over it, and global hotkeys. Everything here deals in plain image buffers.
//!
//! Each platform provides the same three types with the same methods:
//!
//! - [`Capture`]: `start(max_fps)`, `latest()`, `state()`, `describe()`;
//! - [`OverlayWindow`]: `open()`, `size()`, `show(image)`, `clear()`, `is_shown()`, `poll()`,
//!   `describe()`; its coordinates are the captured frames' (the game's client area);
//! - [`Hotkeys`]: `open(&overlay, keys)`, `poll()`.
//!
//! Linux: the game runs under gamescope (PipeWire capture, an overlay window on gamescope's
//! Xwayland, key grabs there). Windows: Windows.Graphics.Capture on the game's window, a
//! layered click-through window over its client area, `RegisterHotKey`.

use std::fmt;
use std::time::Instant;

use image::RgbaImage;

#[cfg(target_os = "linux")]
pub mod gamescope;
#[cfg(target_os = "linux")]
pub mod hotkeys;
#[cfg(target_os = "linux")]
pub mod overlay;
#[cfg(windows)]
pub mod win;

#[cfg(target_os = "linux")]
pub use gamescope::GamescopeCapture as Capture;
#[cfg(target_os = "linux")]
pub use hotkeys::Hotkeys;
#[cfg(target_os = "linux")]
pub use overlay::GamescopeOverlay as OverlayWindow;
#[cfg(windows)]
pub use win::{capture::Capture, hotkeys::Hotkeys, overlay::OverlayWindow};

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
    /// The stream ended (the game quit) or failed. Start a new capture to retry.
    Lost(String),
}

/// A function key, F1–F12: the only keys offered as hotkeys, since the game never sees a
/// hotkey while UmaOverGlued runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FKey(u8);

impl FKey {
    pub const ALL: [FKey; 12] = [
        FKey(1),
        FKey(2),
        FKey(3),
        FKey(4),
        FKey(5),
        FKey(6),
        FKey(7),
        FKey(8),
        FKey(9),
        FKey(10),
        FKey(11),
        FKey(12),
    ];

    /// `n` in 1..=12.
    pub fn new(n: u8) -> Option<Self> {
        (1..=12).contains(&n).then_some(Self(n))
    }

    /// "F8" (case-insensitive) → F8.
    pub fn parse(s: &str) -> Option<Self> {
        let n = s.strip_prefix(['F', 'f'])?.parse().ok()?;
        Self::new(n)
    }

    /// 1–12.
    pub fn number(self) -> u8 {
        self.0
    }
}

impl fmt::Display for FKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "F{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_function_keys() {
        assert_eq!(FKey::parse("F8"), FKey::new(8));
        assert_eq!(FKey::parse("f12"), FKey::new(12));
        assert_eq!(FKey::parse("F13"), None);
        assert_eq!(FKey::parse("F0"), None);
        assert_eq!(FKey::parse("8"), None);
        assert_eq!(FKey::new(9).unwrap().to_string(), "F9");
        assert_eq!(FKey::ALL[7], FKey::new(8).unwrap());
    }
}
