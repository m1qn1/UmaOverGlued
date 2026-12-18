//! Global hotkeys with `RegisterHotKey`.
//!
//! A registered key goes to us instead of the focused window (the game never sees it), so
//! only function keys are offered. `MOD_NOREPEAT` drops auto-repeat: holding a key toggles
//! once. The keys belong to the thread that registers them; `poll` must be called from it.

use std::marker::PhantomData;

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_F1,
};
use windows::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY};

use super::overlay::OverlayWindow;
use crate::FKey;

/// Hotkey ids: 1 + the key's index in `keys`.
pub struct Hotkeys {
    keys: Vec<FKey>,
    _not_send: PhantomData<*const ()>,
}

/// The virtual-key code of a function key.
pub fn vk(key: FKey) -> u32 {
    VK_F1.0 as u32 + key.number() as u32 - 1
}

impl Hotkeys {
    /// Registers `keys` for this thread. The overlay isn't needed on Windows; it's taken
    /// so the API matches Linux's (where keys are grabbed on the overlay's display).
    pub fn open(_overlay: &OverlayWindow, keys: &[FKey]) -> Result<Self, String> {
        Self::register(keys)
    }

    pub fn register(keys: &[FKey]) -> Result<Self, String> {
        let mut done = Self {
            keys: Vec::new(),
            _not_send: PhantomData,
        };
        for (i, &key) in keys.iter().enumerate() {
            unsafe {
                RegisterHotKey(
                    None,
                    i as i32 + 1,
                    HOT_KEY_MODIFIERS(MOD_NOREPEAT.0),
                    vk(key),
                )
            }
            .map_err(|e| format!("can't register {key} (another app has it?): {e}"))?;
            // Registered keys are unregistered on drop, also when a later one fails.
            done.keys.push(key);
        }
        Ok(done)
    }

    /// Keys pressed since the last call, in order.
    pub fn poll(&mut self) -> Result<Vec<FKey>, String> {
        let mut pressed = Vec::new();
        let mut msg = MSG::default();
        // HWND -1: only messages posted to the thread itself, which is where hotkeys
        // registered without a window go.
        let thread_only = HWND(-1isize as *mut _);
        while unsafe { PeekMessageW(&mut msg, Some(thread_only), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) }
            .as_bool()
        {
            if let Some(&key) = msg.wParam.0.checked_sub(1).and_then(|i| self.keys.get(i)) {
                pressed.push(key);
            }
        }
        Ok(pressed)
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        for i in 0..self.keys.len() {
            unsafe {
                let _ = UnregisterHotKey(None, i as i32 + 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn virtual_keys() {
        assert_eq!(vk(FKey::new(1).unwrap()), 0x70);
        assert_eq!(vk(FKey::new(8).unwrap()), 0x77);
        assert_eq!(vk(FKey::new(12).unwrap()), 0x7B);
    }
}
