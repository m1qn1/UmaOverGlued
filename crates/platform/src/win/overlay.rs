//! The overlay window over the game's client area.
//!
//! A layered, topmost, click-through popup (`WS_EX_LAYERED | WS_EX_TRANSPARENT |
//! WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`), painted with
//! `UpdateLayeredWindow` from a premultiplied 32-bit bitmap. It never takes focus or clicks,
//! and has no taskbar button.
//!
//! `poll` keeps it on the game's client area as the window moves or resizes. Since it's
//! topmost, it would also cover other windows in front of the game, so it only shows while
//! the game is the foreground window and not minimized.
//!
//! The window belongs to the thread that opens it: `poll` must be called from that thread,
//! regularly (it handles the window's messages).

use std::marker::PhantomData;

use image::RgbaImage;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
    CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, HBITMAP,
    HDC, HGDIOBJ, ReleaseDC, SelectObject,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetForegroundWindow,
    HWND_TOPMOST, MSG, PM_REMOVE, PeekMessageW, RegisterClassExW, SW_HIDE, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOSIZE, SetWindowPos, ShowWindow, TranslateMessage, ULW_ALPHA,
    UpdateLayeredWindow, WNDCLASSEXW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::w;

use super::{GameWindow, find_game_window, set_dpi_aware};

pub struct OverlayWindow {
    hwnd: HWND,
    game: GameWindow,
    /// The game's client area on screen: (x, y, width, height).
    rect: (i32, i32, u32, u32),
    /// The image on the window (premultiplied RGBA, `rect`'s size), if any.
    current: Option<RgbaImage>,
    /// Whether the window is on screen now.
    visible: bool,
    /// Show only while the game is the foreground window (off in tests).
    follow_foreground: bool,
    /// Windows belong to the thread that made them.
    _not_send: PhantomData<*const ()>,
}

fn err(what: &str, e: windows::core::Error) -> String {
    format!("{what}: {e}")
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

impl OverlayWindow {
    /// Finds the game's window and opens the overlay over its client area (hidden until
    /// something is shown).
    pub fn open() -> Result<Self, String> {
        set_dpi_aware();
        let game = find_game_window()?;
        let rect = game
            .client_rect()
            .ok_or("the game's window has no client area (minimized?)")?;
        let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| err("module", e))?;
        let class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: w!("UmaOverGluedOverlay"),
            ..Default::default()
        };
        // Fails harmlessly when the class is already registered (a second overlay).
        unsafe { RegisterClassExW(&class) };
        let (x, y, w, h) = rect;
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED
                    | WS_EX_TRANSPARENT
                    | WS_EX_TOPMOST
                    | WS_EX_NOACTIVATE
                    | WS_EX_TOOLWINDOW,
                w!("UmaOverGluedOverlay"),
                w!("UmaOverGlued"),
                WS_POPUP,
                x,
                y,
                w as i32,
                h as i32,
                None,
                None,
                Some(instance.into()),
                None,
            )
        }
        .map_err(|e| err("can't create the overlay window", e))?;
        Ok(Self {
            hwnd,
            game,
            rect,
            current: None,
            visible: false,
            follow_foreground: true,
            _not_send: PhantomData,
        })
    }

    pub fn describe(&self) -> String {
        format!("a window over {}", self.game.describe())
    }

    /// The overlay's size: the game's client area, the same as the captured frames.
    pub fn size(&self) -> (u32, u32) {
        (self.rect.2, self.rect.3)
    }

    /// Whether to show only while the game is in front (the default). Tests turn it off,
    /// since a test process can't always bring a window to the front.
    pub fn set_follow_foreground(&mut self, on: bool) {
        self.follow_foreground = on;
        self.update_visibility();
    }

    /// The overlay's window.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The game's window the overlay follows.
    pub fn game(&self) -> GameWindow {
        self.game
    }

    /// Shows `image` (premultiplied RGBA, the overlay's size) in place of what was there.
    pub fn show(&mut self, image: RgbaImage) -> Result<(), String> {
        if image.dimensions() != self.size() {
            return Err(format!(
                "overlay image is {}×{}, the overlay {}×{}",
                image.width(),
                image.height(),
                self.rect.2,
                self.rect.3
            ));
        }
        if image.pixels().all(|p| p.0[3] == 0) {
            return self.clear();
        }
        self.paint(&image)?;
        self.current = Some(image);
        self.update_visibility();
        Ok(())
    }

    /// Removes everything drawn.
    pub fn clear(&mut self) -> Result<(), String> {
        self.current = None;
        self.update_visibility();
        Ok(())
    }

    /// Whether anything is drawn.
    pub fn is_shown(&self) -> bool {
        self.current.is_some()
    }

    /// Handles the window's messages and follows the game's window: moves with it, drops
    /// the image when its size changes (the caller draws a new one), hides while the game
    /// isn't in front. Fails when the game's window is gone.
    pub fn poll(&mut self) -> Result<(), String> {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, Some(self.hwnd), 0, 0, PM_REMOVE) }.as_bool() {
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !self.game.exists() {
            return Err("the game's window closed".into());
        }
        if let Some(rect) = self.game.client_rect()
            && rect != self.rect
        {
            let resized = (rect.2, rect.3) != (self.rect.2, self.rect.3);
            self.rect = rect;
            if resized {
                self.current = None;
            } else {
                unsafe {
                    let _ = SetWindowPos(
                        self.hwnd,
                        Some(HWND_TOPMOST),
                        rect.0,
                        rect.1,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
        self.update_visibility();
        Ok(())
    }

    /// Shows the window when there's something to show and the game is in front, else
    /// hides it.
    fn update_visibility(&mut self) {
        let foreground = unsafe { GetForegroundWindow() };
        let want = self.current.is_some()
            && !self.game.is_minimized()
            && (!self.follow_foreground || foreground == self.game.hwnd());
        if want != self.visible {
            unsafe {
                let _ = ShowWindow(self.hwnd, if want { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
            self.visible = want;
        }
    }

    /// Puts `image` on the layered window, at the game's client area.
    fn paint(&self, image: &RgbaImage) -> Result<(), String> {
        let (x, y, w, h) = self.rect;
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let result = dib(dc, image).and_then(|bitmap| {
                let old = SelectObject(dc, HGDIOBJ(bitmap.0));
                let blend = BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                };
                let r = UpdateLayeredWindow(
                    self.hwnd,
                    Some(screen),
                    Some(&POINT { x, y }),
                    Some(&SIZE {
                        cx: w as i32,
                        cy: h as i32,
                    }),
                    Some(dc),
                    Some(&POINT { x: 0, y: 0 }),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                )
                .map_err(|e| err("UpdateLayeredWindow", e));
                SelectObject(dc, old);
                let _ = DeleteObject(HGDIOBJ(bitmap.0));
                r
            });
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            result
        }
    }
}

/// A top-down 32-bit DIB holding `image` as premultiplied B G R A.
unsafe fn dib(dc: HDC, image: &RgbaImage) -> Result<HBITMAP, String> {
    let (w, h) = image.dimensions();
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w as i32,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = std::ptr::null_mut();
    let bitmap = unsafe { CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) }
        .map_err(|e| err("CreateDIBSection", e))?;
    let dst = unsafe { std::slice::from_raw_parts_mut(bits as *mut u8, (w * h * 4) as usize) };
    for (d, s) in dst.as_chunks_mut::<4>().0.iter_mut().zip(image.pixels()) {
        let [r, g, b, a] = s.0;
        d.copy_from_slice(&[b, g, r, a]);
    }
    Ok(bitmap)
}

impl Drop for OverlayWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}
