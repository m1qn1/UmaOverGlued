//! Live checks of the Windows backend against a fake game window (same title and class as
//! the game, showing a test pattern): capture, the overlay's pixels on screen, clicks going
//! through it, and hotkeys.
//!
//! They need a desktop session, so they're ignored by default. CI runs them on a Windows
//! runner; locally they also run under Wine (where only the `PrintWindow` capture exists):
//!
//!   cargo test -p uma_platform --test windows_live -- --ignored --test-threads=1
//!
//! With `UOG_REQUIRE_WGC=1`, a missing Windows.Graphics.Capture fails instead of skipping.
#![cfg(windows)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use image::{Rgba, RgbaImage};
use uma_platform::win::capture::{Capture, Method, wgc_supported};
use uma_platform::win::fake_game::{FakeGame, test_pattern};
use uma_platform::win::hotkeys::vk;
use uma_platform::{CaptureState, FKey, Frame, Hotkeys, OverlayWindow};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, HGDIOBJ, ReleaseDC, SRCCOPY,
    SelectObject,
};
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_KEYUP, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEINPUT, SendInput, VIRTUAL_KEY,
};
use windows::Win32::UI::WindowsAndMessaging::SetCursorPos;
use windows::core::{s, w};

/// Under Wine (`ntdll` exports `wine_get_version`). Its layered windows on an X server
/// without a compositor show their premultiplied pixels unblended, so screen checks there
/// accept those.
fn is_wine() -> bool {
    unsafe {
        GetModuleHandleW(w!("ntdll.dll"))
            .ok()
            .and_then(|m| GetProcAddress(m, s!("wine_get_version")))
            .is_some()
    }
}

// The game's 16:9, small enough for a CI runner's 1024x768 screen: Windows shrinks a window
// wider than the screen (1280x720 came out 1028 wide there).
const W: u32 = 960;
const H: u32 = 540;

/// The fake game at W x H, checked to have got that size.
fn open_game(images: Vec<RgbaImage>) -> FakeGame {
    let game = FakeGame::open(images, (W, H)).unwrap();
    let (_, _, w, h) = game.window().client_rect().unwrap();
    assert_eq!(
        (w, h),
        (W, H),
        "the fake game's client area isn't the size asked for (is the screen too small?)"
    );
    game
}

fn wait_for_frame(c: &Capture, after_seq: u64) -> Arc<Frame> {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(f) = c.latest().filter(|f| f.seq > after_seq) {
            return f;
        }
        if let CaptureState::Lost(why) = c.state() {
            panic!("capture lost: {why}");
        }
        assert!(Instant::now() < end, "no frame in 10 s ({:?})", c.state());
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Share of pixels that differ from `want` by more than `tol` in some channel.
fn mismatch(got: &RgbaImage, want: &RgbaImage, tol: u8) -> f64 {
    assert_eq!(got.dimensions(), want.dimensions(), "frame size");
    let bad = got
        .pixels()
        .zip(want.pixels())
        .filter(|(a, b)| (0..3).any(|i| a.0[i].abs_diff(b.0[i]) > tol))
        .count();
    bad as f64 / (got.width() * got.height()) as f64
}

fn check_capture(method: Method) {
    let pattern = test_pattern(W, H);
    let game = open_game(vec![
        pattern.clone(),
        RgbaImage::from_pixel(W, H, Rgba([200, 30, 30, 255])),
    ]);
    std::thread::sleep(Duration::from_millis(300));
    let cap = Capture::start_with(20.0, method).unwrap();
    println!("{}", cap.describe());
    let f = wait_for_frame(&cap, 0);
    let m = mismatch(&f.image, &pattern, 2);
    assert!(
        m < 0.001,
        "{method:?}: {:.3}% of pixels differ from the test pattern",
        m * 100.0
    );
    // A change in the window shows up in later frames.
    game.show(1);
    let end = Instant::now() + Duration::from_secs(5);
    let mut seq = f.seq;
    loop {
        let f = wait_for_frame(&cap, seq);
        seq = f.seq;
        if f.image.get_pixel(W / 2, H / 2).0[..3] == [200, 30, 30] {
            break;
        }
        assert!(
            Instant::now() < end,
            "{method:?}: the new image never showed up"
        );
    }
    drop(game);
    let end = Instant::now() + Duration::from_secs(5);
    while !matches!(cap.state(), CaptureState::Lost(_)) {
        assert!(
            Instant::now() < end,
            "{method:?}: closing the game didn't end the capture"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a desktop session"]
fn capture_print_window() {
    check_capture(Method::Gdi);
}

#[test]
#[ignore = "needs a desktop session"]
fn capture_windows_graphics_capture() {
    if !wgc_supported() {
        assert!(
            std::env::var("UOG_REQUIRE_WGC").is_err(),
            "Windows.Graphics.Capture isn't supported here"
        );
        eprintln!("SKIPPED: no Windows.Graphics.Capture (Wine or old Windows)");
        return;
    }
    check_capture(Method::Wgc);
}

/// The screen's pixels in a rectangle (what the user sees, overlay included).
fn grab_screen(x: i32, y: i32, w: u32, h: u32) -> RgbaImage {
    unsafe {
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w as i32, h as i32);
        let old = SelectObject(dc, HGDIOBJ(bmp.0));
        BitBlt(dc, 0, 0, w as i32, h as i32, Some(screen), x, y, SRCCOPY).unwrap();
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
        let mut buf = vec![0u8; (w * h * 4) as usize];
        GetDIBits(
            dc,
            bmp,
            0,
            h,
            Some(buf.as_mut_ptr() as *mut _),
            &mut info,
            DIB_RGB_COLORS,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(HGDIOBJ(bmp.0));
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        RgbaImage::from_fn(w, h, |px, py| {
            let i = ((py * w + px) * 4) as usize;
            Rgba([buf[i + 2], buf[i + 1], buf[i], 255])
        })
    }
}

fn poll_for(overlay: &mut OverlayWindow, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        overlay.poll().unwrap();
        std::thread::sleep(Duration::from_millis(16));
    }
}

fn click(x: i32, y: i32) {
    unsafe {
        SetCursorPos(x, y).unwrap();
        let input = |flags| INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dwFlags: flags,
                    ..Default::default()
                },
            },
        };
        let inputs = [input(MOUSEEVENTF_LEFTDOWN), input(MOUSEEVENTF_LEFTUP)];
        SendInput(&inputs, std::mem::size_of::<INPUT>() as i32);
    }
}

#[test]
#[ignore = "needs a desktop session"]
fn overlay_draws_over_the_game_and_lets_clicks_through() {
    let pattern = test_pattern(W, H);
    let game = open_game(vec![pattern.clone()]);
    let front = game.bring_to_front();
    std::thread::sleep(Duration::from_millis(300));
    let mut overlay = OverlayWindow::open().unwrap();
    // A test process can't always bring a window to the front.
    overlay.set_follow_foreground(false);
    println!("{} (game in front: {front})", overlay.describe());
    assert_eq!(overlay.size(), (W, H));

    // Half-transparent red box (premultiplied) at x 100..400, y 100..300.
    let (r, g, b, a) = (230u32, 30u32, 40u32, 128u32);
    let fill = Rgba([
        (r * a / 255) as u8,
        (g * a / 255) as u8,
        (b * a / 255) as u8,
        a as u8,
    ]);
    let mut img = RgbaImage::new(W, H);
    for y in 100..300 {
        for x in 100..400 {
            img.put_pixel(x, y, fill);
        }
    }
    overlay.show(img).unwrap();
    poll_for(&mut overlay, Duration::from_millis(500));

    let (cx, cy, _, _) = game.window().client_rect().unwrap();
    let shot = grab_screen(cx, cy, W, H);
    let wine = is_wine();
    for (x, y) in [(150u32, 150u32), (390, 290), (250, 200)] {
        let under = pattern.get_pixel(x, y).0;
        let want: Vec<u8> = (0..3)
            .map(|i| (fill.0[i] as u32 + under[i] as u32 * (255 - a) / 255) as u8)
            .collect();
        let got = &shot.get_pixel(x, y).0[..3];
        let near = |w: &[u8]| got.iter().zip(w).all(|(g, w)| g.abs_diff(*w) <= 4);
        assert!(
            near(&want) || (wine && near(&fill.0[..3])),
            "overlay pixel at ({x}, {y}): got {got:?}, want {want:?} (over {under:?})"
        );
    }
    for (x, y) in [(50u32, 50u32), (600, 400), (900, 500)] {
        let got = &shot.get_pixel(x, y).0[..3];
        let want = &pattern.get_pixel(x, y).0[..3];
        assert!(
            got.iter().zip(want).all(|(g, w)| g.abs_diff(*w) <= 4),
            "outside the box at ({x}, {y}): got {got:?}, want {want:?}"
        );
    }

    // The overlay isn't in what's captured of the game.
    let cap = Capture::start(20.0).unwrap();
    let f = wait_for_frame(&cap, 0);
    let m = mismatch(&f.image, &pattern, 2);
    assert!(
        m < 0.001,
        "{}: the overlay leaked into the capture ({:.3}%)",
        cap.describe(),
        m * 100.0
    );

    // A click on the box reaches the game.
    click(cx + 250, cy + 200);
    poll_for(&mut overlay, Duration::from_millis(500));
    let clicks = game.clicks();
    assert!(
        clicks
            .iter()
            .any(|&(x, y)| (x - 250).abs() <= 1 && (y - 200).abs() <= 1),
        "the click didn't reach the game: {clicks:?}"
    );

    // Clearing removes the box from the screen.
    overlay.clear().unwrap();
    poll_for(&mut overlay, Duration::from_millis(300));
    let shot = grab_screen(cx, cy, W, H);
    let got = &shot.get_pixel(250, 200).0[..3];
    let want = &pattern.get_pixel(250, 200).0[..3];
    assert!(
        got.iter().zip(want).all(|(g, w)| g.abs_diff(*w) <= 4),
        "after clear: got {got:?}, want {want:?}"
    );

    // Closing the game: the overlay notices.
    drop(cap);
    drop(game);
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        overlay.poll().is_err(),
        "the overlay didn't notice the game closing"
    );
}

fn press(key: FKey) {
    let input = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(vk(key) as u16),
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let inputs = [input(Default::default()), input(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
}

#[test]
#[ignore = "needs a desktop session"]
fn hotkeys_arrive() {
    if is_wine() {
        // Seen with Wine 10 on Xvfb (no window manager): keyboard SendInput never returns,
        // with or without a window in front (mouse input works). Real Windows is CI's job.
        eprintln!("SKIPPED under Wine: keyboard SendInput doesn't return there");
        return;
    }
    let f8 = FKey::new(8).unwrap();
    let f9 = FKey::new(9).unwrap();
    let mut keys = Hotkeys::register(&[f8, f9]).unwrap();
    // As in play: the game is in front when the keys are pressed (Wine's SendInput also
    // blocks with no window in front).
    let game = open_game(vec![test_pattern(W, H)]);
    game.bring_to_front();
    std::thread::sleep(Duration::from_millis(300));
    press(f9);
    press(f8);
    let end = Instant::now() + Duration::from_secs(2);
    let mut got = Vec::new();
    while Instant::now() < end && got.len() < 2 {
        got.extend(keys.poll().unwrap());
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(got, vec![f9, f8]);
    // The game didn't get them.
    drop(game);
    // A second registration of the same key fails (another app has it).
    assert!(Hotkeys::register(&[f8]).is_err());
}
