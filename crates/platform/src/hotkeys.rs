//! Hotkeys while the game has focus, under gamescope.
//!
//! The game's window is on gamescope's Xwayland, and gamescope sends it the keyboard; no
//! host-side app sees those keys. So the hotkeys are passive key grabs on the root window of
//! **that** Xwayland (the display the overlay is on): the X server hands a grabbed key to us
//! instead of the game, whatever window has focus there. The game never sees these keys, so
//! only keys the game doesn't use should be grabbed (function keys).
//!
//! Grabs use `AnyModifier`, so a key works with Num Lock or Caps Lock on. Auto-repeat is
//! filtered out: holding a key toggles once.

use std::collections::{HashMap, HashSet};
use std::fmt;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, Keycode, ModMask, Timestamp, Window};
use x11rb::rust_connection::RustConnection;

/// A function key, F1–F12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FKey(u8);

impl FKey {
    /// `n` in 1..=12.
    pub fn new(n: u8) -> Option<Self> {
        (1..=12).contains(&n).then_some(Self(n))
    }

    /// "F8" (case-insensitive) → F8.
    pub fn parse(s: &str) -> Option<Self> {
        let n = s.strip_prefix(['F', 'f'])?.parse().ok()?;
        Self::new(n)
    }

    /// X keysym (XK_F1 = 0xFFBE).
    fn keysym(self) -> u32 {
        0xFFBE + self.0 as u32 - 1
    }
}

impl fmt::Display for FKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "F{}", self.0)
    }
}

fn err(e: impl fmt::Display) -> String {
    format!("X11: {e}")
}

pub struct Hotkeys {
    conn: RustConnection,
    root: Window,
    keys: HashMap<Keycode, FKey>,
    held: HashSet<Keycode>,
    /// When each key was last released: an auto-repeat press comes with the same time.
    released_at: HashMap<Keycode, Timestamp>,
}

impl Hotkeys {
    /// Grabs `keys` on X display `display` (gamescope's Xwayland, like `:2`).
    pub fn open(display: &str, keys: &[FKey]) -> Result<Self, String> {
        let (conn, screen_num) = x11rb::connect(Some(display))
            .map_err(|e| format!("can't connect to X display {display}: {e}"))?;
        let root = conn.setup().roots[screen_num].root;
        let (min, max) = (conn.setup().min_keycode, conn.setup().max_keycode);
        let map = conn
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(err)?
            .reply()
            .map_err(err)?;
        let per = map.keysyms_per_keycode.max(1) as usize;
        let mut codes = HashMap::new();
        for &key in keys {
            let code = map
                .keysyms
                .chunks(per)
                .position(|syms| syms.contains(&key.keysym()))
                .map(|i| min + i as u8)
                .ok_or_else(|| format!("X display {display} has no key for {key}"))?;
            conn.grab_key(
                false,
                root,
                ModMask::ANY,
                code,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
            )
            .map_err(err)?
            .check()
            .map_err(|e| format!("can't grab {key} on {display} (another app has it?): {e}"))?;
            codes.insert(code, key);
        }
        conn.flush().map_err(err)?;
        Ok(Self {
            conn,
            root,
            keys: codes,
            held: HashSet::new(),
            released_at: HashMap::new(),
        })
    }

    /// Keys pressed since the last call, in order. Fails when the display is gone.
    pub fn poll(&mut self) -> Result<Vec<FKey>, String> {
        let mut pressed = Vec::new();
        while let Some(event) = self.conn.poll_for_event().map_err(err)? {
            match event {
                Event::KeyPress(e) => {
                    let Some(&key) = self.keys.get(&e.detail) else {
                        continue;
                    };
                    let repeat = self.held.contains(&e.detail)
                        || self.released_at.get(&e.detail) == Some(&e.time);
                    self.held.insert(e.detail);
                    if !repeat {
                        pressed.push(key);
                    }
                }
                Event::KeyRelease(e) => {
                    self.held.remove(&e.detail);
                    self.released_at.insert(e.detail, e.time);
                }
                Event::Error(e) => return Err(format!("X11 error: {e:?}")),
                _ => {}
            }
        }
        Ok(pressed)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        for &code in self.keys.keys() {
            let _ = self.conn.ungrab_key(code, self.root, ModMask::ANY);
        }
        let _ = self.conn.flush();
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
        assert_eq!(FKey::new(8).unwrap().keysym(), 0xFFC5);
        assert_eq!(FKey::new(9).unwrap().to_string(), "F9");
    }
}
