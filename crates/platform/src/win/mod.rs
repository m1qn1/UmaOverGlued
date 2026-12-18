//! Windows: Windows.Graphics.Capture (or `PrintWindow`) on the game's window, a layered
//! click-through window over its client area, and `RegisterHotKey`.
//!
//! The process is per-monitor DPI aware (v2), so every coordinate here is in physical
//! pixels: the captured frames, the client rectangle and the overlay all line up whatever
//! the display scaling is.
//!
//! The game must run windowed or borderless; with exclusive fullscreen nothing can be drawn
//! over it.

pub mod capture;
#[doc(hidden)]
pub mod fake_game;
pub mod hotkeys;
pub mod overlay;

use std::sync::Once;

use windows::Win32::Foundation::{CloseHandle, HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetClassNameW, GetClientRect, GetWindowTextW, GetWindowThreadProcessId, IsIconic,
    IsWindow, IsWindowVisible,
};
use windows::core::BOOL;

/// The game's window title.
pub const GAME_TITLE: &str = "Umamusume";
/// Unity's player window class.
pub const GAME_CLASS: &str = "UnityWndClass";
/// The game's executable (Steam release).
pub const GAME_EXE: &str = "UmamusumePrettyDerby.exe";

/// Makes the process per-monitor DPI aware (v2). Harmless when it already is (winit does
/// the same when the control window opens).
pub fn set_dpi_aware() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

/// A top-level window handle, sendable between threads (a window handle is just an id;
/// every call on it here is thread-safe).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameWindow(pub isize);

unsafe impl Send for GameWindow {}
unsafe impl Sync for GameWindow {}

impl GameWindow {
    pub fn hwnd(self) -> HWND {
        HWND(self.0 as *mut _)
    }

    /// Whether the window still exists.
    pub fn exists(self) -> bool {
        unsafe { IsWindow(Some(self.hwnd())).as_bool() }
    }

    pub fn is_minimized(self) -> bool {
        unsafe { IsIconic(self.hwnd()).as_bool() }
    }

    /// The client area in screen coordinates: (x, y, width, height). `None` when the window
    /// is gone or has no client area (minimized).
    pub fn client_rect(self) -> Option<(i32, i32, u32, u32)> {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd(), &mut r) }.ok()?;
        let mut origin = POINT { x: 0, y: 0 };
        if !unsafe { ClientToScreen(self.hwnd(), &mut origin) }.as_bool() {
            return None;
        }
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        (w > 0 && h > 0).then_some((origin.x, origin.y, w as u32, h as u32))
    }

    /// Where the client area sits inside what Windows.Graphics.Capture captures of the
    /// window (its visible frame, without the invisible resize borders): (x, y, w, h).
    pub fn client_in_frame(self) -> Option<(u32, u32, u32, u32)> {
        let (cx, cy, w, h) = self.client_rect()?;
        let mut frame = RECT::default();
        unsafe {
            DwmGetWindowAttribute(
                self.hwnd(),
                DWMWA_EXTENDED_FRAME_BOUNDS,
                &mut frame as *mut RECT as *mut _,
                std::mem::size_of::<RECT>() as u32,
            )
        }
        .ok()?;
        let (x, y) = (cx - frame.left, cy - frame.top);
        (x >= 0 && y >= 0).then_some((x as u32, y as u32, w, h))
    }

    pub fn title(self) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetWindowTextW(self.hwnd(), &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    pub fn class(self) -> String {
        let mut buf = [0u16; 256];
        let n = unsafe { GetClassNameW(self.hwnd(), &mut buf) };
        String::from_utf16_lossy(&buf[..n.max(0) as usize])
    }

    /// The file name of the window's process executable, if it can be read.
    pub fn exe_name(self) -> Option<String> {
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(self.hwnd(), Some(&mut pid)) };
        if pid == 0 {
            return None;
        }
        let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        unsafe {
            let _ = CloseHandle(process);
        }
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(path.rsplit(['\\', '/']).next().unwrap_or(&path).to_string())
    }

    pub fn describe(self) -> String {
        format!("\"{}\" ({:#x})", self.title(), self.0)
    }
}

/// Whether a window with this title, class and executable is the game: the title must be
/// the game's, and either the class is Unity's or the executable is the game's.
pub fn is_game(title: &str, class: &str, exe: Option<&str>) -> bool {
    title == GAME_TITLE
        && (class == GAME_CLASS || exe.is_some_and(|e| e.eq_ignore_ascii_case(GAME_EXE)))
}

/// The game's main window: a visible top-level window that [`is_game`].
pub fn find_game_window() -> Result<GameWindow, String> {
    unsafe extern "system" fn each(hwnd: HWND, found: LPARAM) -> BOOL {
        let found = unsafe { &mut *(found.0 as *mut Vec<GameWindow>) };
        if unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(GameWindow(hwnd.0 as isize));
        }
        true.into()
    }
    let mut windows: Vec<GameWindow> = Vec::new();
    unsafe { EnumWindows(Some(each), LPARAM(&mut windows as *mut _ as isize)) }
        .map_err(|e| format!("can't list windows: {e}"))?;
    windows
        .into_iter()
        .find(|w| {
            let title = w.title();
            // Cheap check first: only look up the process for windows with the title.
            title == GAME_TITLE && is_game(&title, &w.class(), w.exe_name().as_deref())
        })
        .ok_or_else(|| format!("no \"{GAME_TITLE}\" window (is the game running?)"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_the_game() {
        assert!(is_game("Umamusume", "UnityWndClass", None));
        assert!(is_game(
            "Umamusume",
            "Other",
            Some("umamusumeprettyderby.exe")
        ));
        assert!(!is_game(
            "Umamusume",
            "Chrome_WidgetWin_1",
            Some("chrome.exe")
        ));
        assert!(!is_game("Umamusume - Wiki", "UnityWndClass", None));
    }
}
