//! Frames of the game's client area.
//!
//! **Windows.Graphics.Capture** (Windows 10 1903+) captures the game's window itself, so
//! nothing on top of it (the overlay, other windows, the cursor) ends up in the frames, and
//! it works for Direct3D windows and while the window is covered. Its frames are the
//! window's visible frame; the client area is cut out on the GPU.
//!
//! Where it isn't available (Wine, old Windows) or `UOG_CAPTURE=gdi` is set, a thread calls
//! `PrintWindow` with `PW_RENDERFULLCONTENT` at the frame rate instead. That also captures
//! only the game's window, but costs more per frame.

use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use image::RgbaImage;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BOX, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
    D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::IDXGIDevice;
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HBITMAP, HDC, ReleaseDC,
    SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::System::WinRT::Direct3D11::{
    CreateDirect3D11DeviceFromDXGIDevice, IDirect3DDxgiInterfaceAccess,
};
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::core::{IInspectable, Interface};

use super::{GameWindow, find_game_window, set_dpi_aware};
use crate::{CaptureState, Frame};

/// Turns a Windows error into a message saying what failed.
fn e(what: &'static str) -> impl Fn(windows::core::Error) -> String {
    move |err| format!("{what}: {err}")
}

/// `PrintWindow` flags: client area only, and render Direct3D / DWM content.
const PW_CLIENTONLY: u32 = 1;
const PW_RENDERFULLCONTENT: u32 = 2;

#[derive(Debug)]
struct Shared {
    latest: Option<Arc<Frame>>,
    state: CaptureState,
    seq: u64,
    last_copy: Option<Instant>,
}

impl Shared {
    fn new() -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            latest: None,
            state: CaptureState::Connecting,
            seq: 0,
            last_copy: None,
        }))
    }

    /// Whether a frame may be copied now (at most one per `min_interval`).
    fn due(&self, min_interval: Duration) -> bool {
        self.last_copy.is_none_or(|t| t.elapsed() >= min_interval)
    }

    fn publish(&mut self, image: RgbaImage) {
        let (width, height) = image.dimensions();
        self.seq += 1;
        let now = Instant::now();
        self.last_copy = Some(now);
        self.latest = Some(Arc::new(Frame {
            image,
            seq: self.seq,
            at: now,
        }));
        if !matches!(self.state, CaptureState::Lost(_)) {
            self.state = CaptureState::Streaming { width, height };
        }
    }

    fn lose(&mut self, why: String) {
        if !matches!(self.state, CaptureState::Lost(_)) {
            self.state = CaptureState::Lost(why);
        }
    }
}

/// How frames are captured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    /// Windows.Graphics.Capture where available, else `PrintWindow`.
    Auto,
    Wgc,
    Gdi,
}

enum Backend {
    Wgc {
        session: GraphicsCaptureSession,
        pool: Direct3D11CaptureFramePool,
    },
    Gdi {
        quit: Arc<Mutex<bool>>,
        thread: Option<JoinHandle<()>>,
    },
}

/// A running capture of the game's window.
pub struct Capture {
    window: GameWindow,
    shared: Arc<Mutex<Shared>>,
    backend: Backend,
}

impl Capture {
    /// Finds the game's window and starts capturing it, copying at most `max_fps` frames
    /// per second. Fails when the game isn't running.
    pub fn start(max_fps: f32) -> Result<Self, String> {
        let method = match std::env::var("UOG_CAPTURE") {
            Ok(v) if v.eq_ignore_ascii_case("gdi") => Method::Gdi,
            _ => Method::Auto,
        };
        Self::start_with(max_fps, method)
    }

    /// Like `start`, with a given capture method.
    pub fn start_with(max_fps: f32, method: Method) -> Result<Self, String> {
        set_dpi_aware();
        let window = find_game_window()?;
        let min_interval = Duration::from_secs_f32(1.0 / max_fps.max(0.1));
        match method {
            Method::Gdi => Ok(Self::start_gdi(window, min_interval)),
            Method::Wgc => Self::start_wgc(window, min_interval),
            Method::Auto if wgc_supported() => Self::start_wgc(window, min_interval)
                // Fall back to GDI; `describe` says which one runs.
                .or_else(|_| Ok(Self::start_gdi(window, min_interval))),
            Method::Auto => Ok(Self::start_gdi(window, min_interval)),
        }
    }

    pub fn describe(&self) -> String {
        let how = match self.backend {
            Backend::Wgc { .. } => "Windows.Graphics.Capture",
            Backend::Gdi { .. } => "PrintWindow",
        };
        format!("{how} on the game's window {}", self.window.describe())
    }

    /// Whether this capture uses Windows.Graphics.Capture (else `PrintWindow`).
    pub fn is_wgc(&self) -> bool {
        matches!(self.backend, Backend::Wgc { .. })
    }

    /// The newest frame, if any arrived yet.
    pub fn latest(&self) -> Option<Arc<Frame>> {
        self.shared.lock().unwrap().latest.clone()
    }

    pub fn state(&self) -> CaptureState {
        let mut s = self.shared.lock().unwrap();
        if !self.window.exists() {
            s.lose("the game's window closed".into());
        }
        s.state.clone()
    }

    fn start_wgc(window: GameWindow, min_interval: Duration) -> Result<Self, String> {
        let (device, context) = d3d_device()?;
        let dxgi: IDXGIDevice = device.cast().map_err(e("IDXGIDevice"))?;
        let inspectable: IInspectable = unsafe { CreateDirect3D11DeviceFromDXGIDevice(&dxgi) }
            .map_err(e("CreateDirect3D11DeviceFromDXGIDevice"))?;
        let rt_device: IDirect3DDevice = inspectable.cast().map_err(e("IDirect3DDevice"))?;
        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .map_err(e("capture interop"))?;
        let item: GraphicsCaptureItem = unsafe { interop.CreateForWindow(window.hwnd()) }
            .map_err(e("capture item for the game's window"))?;
        let size = item.Size().map_err(e("item size"))?;
        let format = DirectXPixelFormat::B8G8R8A8UIntNormalized;
        let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&rt_device, format, 2, size)
            .map_err(e("frame pool"))?;
        let session = pool
            .CreateCaptureSession(&item)
            .map_err(e("capture session"))?;
        // Both are newer than the capture API itself; without them the cursor may show
        // in frames (the motion check ignores a still cursor) and Windows draws a yellow
        // border around the game.
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);

        let shared = Shared::new();
        let copier = Arc::new(Mutex::new(Copier {
            device,
            context,
            staging: None,
            pool_size: size,
            rt_device,
        }));
        let handler_shared = shared.clone();
        pool.FrameArrived(&TypedEventHandler::new(
            move |pool: windows::core::Ref<Direct3D11CaptureFramePool>, _| {
                let Some(pool) = pool.as_ref() else {
                    return Ok(());
                };
                // Always take the frame (the pool has only two buffers); copy only when due.
                let frame = pool.TryGetNextFrame()?;
                if !handler_shared.lock().unwrap().due(min_interval) {
                    return Ok(());
                }
                let mut copier = copier.lock().unwrap();
                match copier.copy(pool, &frame, window) {
                    Ok(Some(image)) => handler_shared.lock().unwrap().publish(image),
                    Ok(None) => {}
                    Err(e) => handler_shared.lock().unwrap().lose(e),
                }
                Ok(())
            },
        ))
        .map_err(e("FrameArrived"))?;
        let closed_shared = shared.clone();
        item.Closed(&TypedEventHandler::new(
            move |_: windows::core::Ref<GraphicsCaptureItem>,
                  _: windows::core::Ref<IInspectable>| {
                closed_shared
                    .lock()
                    .unwrap()
                    .lose("the game's window closed".into());
                Ok(())
            },
        ))
        .map_err(e("Closed"))?;
        session.StartCapture().map_err(e("StartCapture"))?;
        Ok(Self {
            window,
            shared,
            backend: Backend::Wgc { session, pool },
        })
    }

    fn start_gdi(window: GameWindow, min_interval: Duration) -> Self {
        let shared = Shared::new();
        let quit = Arc::new(Mutex::new(false));
        let thread = {
            let shared = shared.clone();
            let quit = quit.clone();
            std::thread::Builder::new()
                .name("gdi-capture".into())
                .spawn(move || {
                    while !*quit.lock().unwrap() {
                        let t0 = Instant::now();
                        if !window.exists() {
                            shared
                                .lock()
                                .unwrap()
                                .lose("the game's window closed".into());
                            return;
                        }
                        // Minimized: no client area, nothing to copy.
                        if let Some(image) = print_window(window) {
                            shared.lock().unwrap().publish(image);
                        }
                        std::thread::sleep(min_interval.saturating_sub(t0.elapsed()));
                    }
                })
                .ok()
        };
        Self {
            window,
            shared,
            backend: Backend::Gdi { quit, thread },
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        match &mut self.backend {
            Backend::Wgc { session, pool } => {
                let _ = session.Close();
                let _ = pool.Close();
            }
            Backend::Gdi { quit, thread } => {
                *quit.lock().unwrap() = true;
                if let Some(t) = thread.take() {
                    let _ = t.join();
                }
            }
        }
    }
}

/// Whether Windows.Graphics.Capture can be used (Windows 10 1903+, not Wine).
pub fn wgc_supported() -> bool {
    GraphicsCaptureSession::IsSupported().unwrap_or(false)
}

/// A hardware Direct3D 11 device, or WARP (software) where there's no GPU.
fn d3d_device() -> Result<(ID3D11Device, ID3D11DeviceContext), String> {
    let mut last = String::new();
    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        match create_device(driver) {
            Ok(d) => return Ok(d),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("no Direct3D 11 device: {last}"))
}

fn create_device(
    driver: D3D_DRIVER_TYPE,
) -> windows::core::Result<(ID3D11Device, ID3D11DeviceContext)> {
    let mut device = None;
    let mut context = None;
    unsafe {
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
    }
    Ok((device.unwrap(), context.unwrap()))
}

/// Copies captured frames to the CPU. Used from the frame pool's handler threads, one at a
/// time (behind a mutex), so the immediate context is never used concurrently.
struct Copier {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    /// CPU-readable texture of the client area's size.
    staging: Option<(ID3D11Texture2D, u32, u32)>,
    pool_size: SizeInt32,
    rt_device: IDirect3DDevice,
}

// The Direct3D objects are only used under the mutex; D3D11 devices are thread-safe and the
// immediate context is never used from two threads at once.
unsafe impl Send for Copier {}

impl Copier {
    /// The client area of `frame`, or `None` when there's nothing to copy (the window is
    /// minimized, or the pool was just resized).
    fn copy(
        &mut self,
        pool: &Direct3D11CaptureFramePool,
        frame: &windows::Graphics::Capture::Direct3D11CaptureFrame,
        window: GameWindow,
    ) -> Result<Option<RgbaImage>, String> {
        let content = frame.ContentSize().map_err(e("ContentSize"))?;
        if content != self.pool_size {
            // The window was resized: new buffers of the new size from the next frame on.
            self.pool_size = content;
            pool.Recreate(
                &self.rt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                content,
            )
            .map_err(e("Recreate"))?;
            return Ok(None);
        }
        let Some((x, y, w, h)) = window.client_in_frame() else {
            return Ok(None);
        };
        // The client area must lie inside the captured content.
        if x + w > content.Width as u32 || y + h > content.Height as u32 {
            return Ok(None);
        }
        let surface = frame.Surface().map_err(e("Surface"))?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast().map_err(e("surface access"))?;
        let texture: ID3D11Texture2D =
            unsafe { access.GetInterface() }.map_err(e("surface texture"))?;
        let staging = self.staging(w, h)?;
        let region = D3D11_BOX {
            left: x,
            top: y,
            front: 0,
            right: x + w,
            bottom: y + h,
            back: 1,
        };
        unsafe {
            self.context
                .CopySubresourceRegion(&staging, 0, 0, 0, 0, &texture, 0, Some(&region));
        }
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .map_err(e("Map"))?;
        }
        let pitch = mapped.RowPitch as usize;
        let src =
            unsafe { std::slice::from_raw_parts(mapped.pData as *const u8, pitch * h as usize) };
        let image = bgra_to_rgba(src, pitch, w, h);
        unsafe { self.context.Unmap(&staging, 0) };
        Ok(Some(image))
    }

    fn staging(&mut self, w: u32, h: u32) -> Result<ID3D11Texture2D, String> {
        if let Some((t, sw, sh)) = &self.staging
            && (*sw, *sh) == (w, h)
        {
            return Ok(t.clone());
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut texture = None;
        unsafe { self.device.CreateTexture2D(&desc, None, Some(&mut texture)) }
            .map_err(|e| format!("staging texture: {e}"))?;
        let texture = texture.ok_or("no staging texture")?;
        self.staging = Some((texture.clone(), w, h));
        Ok(texture)
    }
}

/// Rows of B G R A/X bytes (`pitch` apart) → an opaque RGBA image.
fn bgra_to_rgba(src: &[u8], pitch: usize, w: u32, h: u32) -> RgbaImage {
    let mut out = Vec::with_capacity(w as usize * h as usize * 4);
    for row in src.chunks(pitch).take(h as usize) {
        for px in row[..w as usize * 4].as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    RgbaImage::from_raw(w, h, out).expect("buffer of the image's size")
}

/// The client area through `PrintWindow`; `None` when minimized or on failure.
fn print_window(window: GameWindow) -> Option<RgbaImage> {
    let (_, _, w, h) = window.client_rect()?;
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bitmap = CreateCompatibleBitmap(screen, w as i32, h as i32);
        let old = SelectObject(dc, bitmap.into());
        let ok = PrintWindow(
            window.hwnd(),
            dc,
            PRINT_WINDOW_FLAGS(PW_CLIENTONLY | PW_RENDERFULLCONTENT),
        )
        .as_bool();
        let image = ok.then(|| read_bitmap(dc, bitmap, w, h)).flatten();
        SelectObject(dc, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        image
    }
}

/// A 32-bit top-down copy of `bitmap`.
unsafe fn read_bitmap(dc: HDC, bitmap: HBITMAP, w: u32, h: u32) -> Option<RgbaImage> {
    let mut info = BITMAPINFO {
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
    let mut buf = vec![0u8; w as usize * h as usize * 4];
    let rows = unsafe {
        GetDIBits(
            dc,
            bitmap,
            0,
            h,
            Some(buf.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        )
    };
    (rows == h as i32).then(|| bgra_to_rgba(&buf, w as usize * 4, w, h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_bgra_rows_with_padding() {
        // 2×2, pitch 12 (4 bytes of padding per row).
        let src = [
            1, 2, 3, 0, 4, 5, 6, 0, 9, 9, 9, 9, //
            7, 8, 9, 0, 10, 11, 12, 0, 9, 9, 9, 9,
        ];
        let img = bgra_to_rgba(&src, 12, 2, 2);
        assert_eq!(img.get_pixel(0, 0).0, [3, 2, 1, 255]);
        assert_eq!(img.get_pixel(1, 1).0, [12, 11, 10, 255]);
    }
}
