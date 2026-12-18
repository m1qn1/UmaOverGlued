//! A stand-in for the game's window, for tests and trying the app without the game: a
//! window with the game's title and class that shows still images (a test pattern, or
//! recorded frames of the veteran list).
//!
//! Right arrow / space shows the next image, left arrow the previous one. Clicks in the
//! window are recorded, so a test can check they went through the overlay.

use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use image::RgbaImage;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BeginPaint, DIB_RGB_COLORS, EndPaint, HDC,
    InvalidateRect, PAINTSTRUCT, SetDIBitsToDevice,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_LEFT, VK_RIGHT, VK_SPACE};
use windows::Win32::UI::WindowsAndMessaging::{
    AdjustWindowRectEx, CREATESTRUCTW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW,
    DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW, MSG, PostMessageW,
    PostQuitMessage, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, TranslateMessage,
    WINDOW_EX_STYLE, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_KEYDOWN, WM_LBUTTONDOWN, WM_NCCREATE,
    WM_NCDESTROY, WM_PAINT, WM_PRINTCLIENT, WNDCLASSEXW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};
use windows::core::{HSTRING, PCWSTR};

use super::{GAME_CLASS, GAME_TITLE, GameWindow, set_dpi_aware};

struct State {
    /// B G R A rows, one per image.
    images: Vec<(u32, u32, Vec<u8>)>,
    index: usize,
    clicks: Vec<(i32, i32)>,
}

pub struct FakeGame {
    window: GameWindow,
    state: Arc<Mutex<State>>,
    thread: Option<JoinHandle<()>>,
}

impl FakeGame {
    /// Opens the window with a client area of `client` size, showing `images[0]`.
    pub fn open(images: Vec<RgbaImage>, client: (u32, u32)) -> Result<Self, String> {
        set_dpi_aware();
        if images.is_empty() {
            return Err("no images to show".into());
        }
        let state = Arc::new(Mutex::new(State {
            images: images.iter().map(to_bgra).collect(),
            index: 0,
            clicks: Vec::new(),
        }));
        let (tx, rx) = channel();
        let thread_state = state.clone();
        let thread = std::thread::Builder::new()
            .name("fake-game".into())
            .spawn(move || {
                match create(thread_state, client) {
                    Ok(w) => {
                        let _ = tx.send(Ok(w));
                    }
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        return;
                    }
                }
                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        let window = rx.recv().map_err(|e| e.to_string())??;
        Ok(Self {
            window,
            state,
            thread: Some(thread),
        })
    }

    pub fn window(&self) -> GameWindow {
        self.window
    }

    /// Shows image `i` (wraps around).
    pub fn show(&self, i: usize) {
        {
            let mut s = self.state.lock().unwrap();
            s.index = i % s.images.len();
        }
        unsafe {
            let _ = InvalidateRect(Some(self.window.hwnd()), None, false);
        }
    }

    pub fn index(&self) -> usize {
        self.state.lock().unwrap().index
    }

    pub fn len(&self) -> usize {
        self.state.lock().unwrap().images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Client coordinates of the clicks so far.
    pub fn clicks(&self) -> Vec<(i32, i32)> {
        self.state.lock().unwrap().clicks.clone()
    }

    /// Tries to bring the window to the front (Windows may refuse).
    pub fn bring_to_front(&self) -> bool {
        unsafe { SetForegroundWindow(self.window.hwnd()) }.as_bool()
    }

    /// Whether the window is still open (the user may close it).
    pub fn is_open(&self) -> bool {
        self.window.exists()
    }

    /// Waits until the user closes the window.
    pub fn wait(mut self) {
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for FakeGame {
    fn drop(&mut self) {
        if let Some(t) = self.thread.take() {
            unsafe {
                let _ = PostMessageW(Some(self.window.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            let _ = t.join();
        }
    }
}

fn to_bgra(img: &RgbaImage) -> (u32, u32, Vec<u8>) {
    let mut out = Vec::with_capacity(img.as_raw().len());
    for p in img.pixels() {
        let [r, g, b, _] = p.0;
        out.extend_from_slice(&[b, g, r, 255]);
    }
    (img.width(), img.height(), out)
}

fn create(state: Arc<Mutex<State>>, (w, h): (u32, u32)) -> Result<GameWindow, String> {
    let instance = unsafe { GetModuleHandleW(None) }.map_err(|e| e.to_string())?;
    let class_name = HSTRING::from(GAME_CLASS);
    let class = WNDCLASSEXW {
        cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(wndproc),
        hInstance: instance.into(),
        lpszClassName: PCWSTR(class_name.as_ptr()),
        ..Default::default()
    };
    unsafe { RegisterClassExW(&class) };
    let mut rect = RECT {
        left: 0,
        top: 0,
        right: w as i32,
        bottom: h as i32,
    };
    unsafe { AdjustWindowRectEx(&mut rect, WS_OVERLAPPEDWINDOW, false, WINDOW_EX_STYLE(0)) }
        .map_err(|e| e.to_string())?;
    let raw = Arc::into_raw(state);
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            &HSTRING::from(GAME_TITLE),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            rect.right - rect.left,
            rect.bottom - rect.top,
            None,
            None,
            Some(instance.into()),
            Some(raw as *const _),
        )
    };
    match hwnd {
        Ok(hwnd) => Ok(GameWindow(hwnd.0 as isize)),
        Err(e) => {
            // WM_NCDESTROY may not have run; the window never took the state.
            drop(unsafe { Arc::from_raw(raw) });
            Err(format!("can't create the fake game window: {e}"))
        }
    }
}

unsafe fn state_of(hwnd: HWND) -> Option<&'static Mutex<State>> {
    let p = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const Mutex<State>;
    (!p.is_null()).then(|| unsafe { &*p })
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_NCCREATE => {
                let cs = &*(lp.0 as *const CREATESTRUCTW);
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            }
            WM_NCDESTROY => {
                let p = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const Mutex<State>;
                if !p.is_null() {
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Arc::from_raw(p));
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                paint(hwnd, dc);
                let _ = EndPaint(hwnd, &ps);
                return LRESULT(0);
            }
            WM_PRINTCLIENT => {
                paint(hwnd, HDC(wp.0 as *mut _));
                return LRESULT(0);
            }
            WM_LBUTTONDOWN => {
                let (x, y) = (
                    (lp.0 & 0xFFFF) as i16 as i32,
                    ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
                );
                if let Some(s) = state_of(hwnd) {
                    s.lock().unwrap().clicks.push((x, y));
                }
            }
            WM_KEYDOWN => {
                let step: Option<isize> = match wp.0 as u16 {
                    k if k == VK_RIGHT.0 || k == VK_SPACE.0 => Some(1),
                    k if k == VK_LEFT.0 => Some(-1),
                    _ => None,
                };
                if let (Some(step), Some(s)) = (step, state_of(hwnd)) {
                    let mut s = s.lock().unwrap();
                    let n = s.images.len() as isize;
                    s.index = (s.index as isize + step).rem_euclid(n) as usize;
                    drop(s);
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            WM_DESTROY => PostQuitMessage(0),
            _ => {}
        }
        DefWindowProcW(hwnd, msg, wp, lp)
    }
}

unsafe fn paint(hwnd: HWND, dc: HDC) {
    let Some(state) = (unsafe { state_of(hwnd) }) else {
        return;
    };
    let s = state.lock().unwrap();
    let (w, h, bits) = &s.images[s.index];
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: *w as i32,
            biHeight: -(*h as i32),
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        SetDIBitsToDevice(
            dc,
            0,
            0,
            *w,
            *h,
            0,
            0,
            0,
            *h,
            bits.as_ptr() as *const _,
            &info,
            DIB_RGB_COLORS,
        );
    }
}

/// A deterministic test picture: smooth gradients with a grid, so a shifted or scaled
/// capture shows up as a mismatch.
pub fn test_pattern(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_fn(w, h, |x, y| {
        if x % 64 == 0 || y % 64 == 0 {
            image::Rgba([20, 20, 20, 255])
        } else {
            image::Rgba([
                (x * 255 / w) as u8,
                (y * 255 / h) as u8,
                ((x + y) % 256) as u8,
                255,
            ])
        }
    })
}
