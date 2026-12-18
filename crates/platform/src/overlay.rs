//! The overlay window under gamescope.
//!
//! The game's window lives on gamescope's nested Xwayland, and gamescope's own window on
//! the host is a Wayland surface whose position X clients can't learn. So the overlay is a
//! window **on gamescope's Xwayland** with the `GAMESCOPE_EXTERNAL_OVERLAY` property, the
//! same way MangoApp draws. gamescope composites it over the game and scales it with
//! the game, so it follows the game's window with no tracking at all. The overlay is in the
//! game's output coordinates (gamescope's `-W`×`-H`, the same space as the captured frames).
//!
//! Checked with gamescope 3.16 (nested on KDE Plasma, Wayland):
//! - the overlay shows on screen over the game, scaled with its window;
//! - it is **not** in gamescope's PipeWire stream, so the boxes never reach the vision
//!   code;
//! - it doesn't take focus (`GAMESCOPE_FOCUSED_WINDOW` stays the game's).
//!
//! The window is override-redirect (no window manager involved), 32-bit ARGB, and has an
//! empty input region, so clicks go through to the game.

use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event;
use x11rb::protocol::shape::{self, ConnectionExt as _};
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ClipOrdering, ColormapAlloc, ConnectionExt as _, CreateGCAux, CreateWindowAux,
    EventMask, ImageFormat, ImageOrder, PropMode, VisualClass, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

use image::RgbaImage;

/// Root property gamescope sets on each of its Xwayland servers (0 = the primary one, where
/// the game runs).
const SERVER_ID_ATOM: &str = "GAMESCOPE_XWAYLAND_SERVER_ID";
const EXTERNAL_OVERLAY_ATOM: &str = "GAMESCOPE_EXTERNAL_OVERLAY";
/// Where X servers listen.
const X11_SOCKETS: &str = "/tmp/.X11-unix";

/// A drawn region: (x, y, width, height).
type Region = (u16, u16, u16, u16);

pub struct GamescopeOverlay {
    conn: RustConnection,
    root: Window,
    win: Window,
    gc: u32,
    width: u16,
    height: u16,
    /// Byte order of 32-bit pixels in images (Xwayland on x86: LSB first, i.e. B G R A).
    lsb_first: bool,
    display: String,
    /// What's on the window now (premultiplied RGBA) and where its content is.
    current: Option<(RgbaImage, Region)>,
}

fn err(e: impl std::fmt::Display) -> String {
    format!("X11: {e}")
}

impl GamescopeOverlay {
    /// Opens the overlay on gamescope's primary Xwayland, found among the local X servers
    /// by gamescope's root property.
    pub fn open() -> Result<Self, String> {
        let display = find_display()?;
        Self::open_on(&display)
    }

    /// Opens the overlay on the given X display (like `:2`).
    pub fn open_on(display: &str) -> Result<Self, String> {
        let (conn, screen_num) = x11rb::connect(Some(display))
            .map_err(|e| format!("can't connect to X display {display}: {e}"))?;
        let screen = conn.setup().roots[screen_num].clone();
        let lsb_first = conn.setup().image_byte_order == ImageOrder::LSB_FIRST;
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| d.visuals.iter())
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .ok_or_else(|| format!("X display {display} has no 32-bit visual"))?
            .visual_id;
        let (width, height) = (screen.width_in_pixels, screen.height_in_pixels);
        let cmap = conn.generate_id().map_err(err)?;
        conn.create_colormap(ColormapAlloc::NONE, cmap, screen.root, visual)
            .map_err(err)?;
        let win = conn.generate_id().map_err(err)?;
        conn.create_window(
            32,
            win,
            screen.root,
            0,
            0,
            width,
            height,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .colormap(cmap)
                .override_redirect(1)
                .event_mask(EventMask::EXPOSURE),
        )
        .map_err(err)?;
        // Hear about the root (gamescope's output) changing size.
        conn.change_window_attributes(
            screen.root,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new()
                .event_mask(EventMask::STRUCTURE_NOTIFY),
        )
        .map_err(err)?;
        let overlay_atom = intern(&conn, EXTERNAL_OVERLAY_ATOM, false)?;
        conn.change_property32(
            PropMode::REPLACE,
            win,
            overlay_atom,
            AtomEnum::CARDINAL,
            &[1],
        )
        .map_err(err)?;
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            b"UmaOverGlued",
        )
        .map_err(err)?;
        conn.change_property8(
            PropMode::REPLACE,
            win,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"uma_over_glued\0UmaOverGlued\0",
        )
        .map_err(err)?;
        // Empty input region: every click goes to the game.
        conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            ClipOrdering::UNSORTED,
            win,
            0,
            0,
            &[],
        )
        .map_err(err)?
        .check()
        .map_err(|e| format!("X display {display}: no SHAPE extension: {e}"))?;
        let gc = conn.generate_id().map_err(err)?;
        conn.create_gc(gc, win, &CreateGCAux::new()).map_err(err)?;
        conn.map_window(win).map_err(err)?;
        conn.flush().map_err(err)?;
        Ok(Self {
            conn,
            root: screen.root,
            win,
            gc,
            width,
            height,
            lsb_first,
            display: display.to_string(),
            current: None,
        })
    }

    /// Where the overlay is, for the log.
    pub fn describe(&self) -> String {
        format!("gamescope's Xwayland {}", self.display)
    }

    /// The X display the overlay is on.
    pub fn display(&self) -> &str {
        &self.display
    }

    /// The overlay's size: gamescope's output size, the same as the captured frames.
    pub fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }

    /// Shows `image` (premultiplied RGBA, the overlay's size) in place of what was there.
    /// A fully transparent image clears the overlay.
    pub fn show(&mut self, image: RgbaImage) -> Result<(), String> {
        if image.dimensions() != self.size() {
            return Err(format!(
                "overlay image is {}×{}, the overlay {}×{}",
                image.width(),
                image.height(),
                self.width,
                self.height
            ));
        }
        let Some(new) = content_region(&image) else {
            return self.clear();
        };
        // Repaint the old content's area too (now transparent where nothing's drawn), in
        // one pass, so nothing flickers through a cleared state.
        let region = match &self.current {
            Some((_, old)) => union(*old, new),
            None => new,
        };
        self.put(&image, region)?;
        self.current = Some((image, new));
        Ok(())
    }

    /// Removes everything drawn.
    pub fn clear(&mut self) -> Result<(), String> {
        if let Some((_, (x, y, w, h))) = self.current.take() {
            self.conn
                .clear_area(false, self.win, x as i16, y as i16, w, h)
                .map_err(err)?;
            self.conn.flush().map_err(err)?;
        }
        Ok(())
    }

    /// Whether anything is drawn.
    pub fn is_shown(&self) -> bool {
        self.current.is_some()
    }

    /// Handles pending X events: redraws after an expose, follows the root's size, and
    /// fails when the connection is gone (gamescope quit). Call it regularly.
    pub fn poll(&mut self) -> Result<(), String> {
        let mut redraw = false;
        while let Some(event) = self
            .conn
            .poll_for_event()
            .map_err(|e| format!("lost the X display {}: {e}", self.display))?
        {
            match event {
                Event::Expose(_) => redraw = true,
                Event::ConfigureNotify(e) if e.window == self.root => {
                    if (e.width, e.height) != (self.width, self.height) {
                        self.width = e.width;
                        self.height = e.height;
                        self.conn
                            .configure_window(
                                self.win,
                                &x11rb::protocol::xproto::ConfigureWindowAux::new()
                                    .width(e.width as u32)
                                    .height(e.height as u32),
                            )
                            .map_err(err)?;
                        // The old image no longer fits; the caller draws a new one.
                        self.current = None;
                        self.conn.flush().map_err(err)?;
                    }
                }
                Event::Error(e) => return Err(format!("X11 error: {e:?}")),
                _ => {}
            }
        }
        if redraw && let Some((image, region)) = self.current.take() {
            self.put(&image, region)?;
            self.current = Some((image, region));
        }
        Ok(())
    }

    /// Uploads `region` of `image`, in strips that fit the server's request size.
    fn put(&self, image: &RgbaImage, (x, y, w, h): Region) -> Result<(), String> {
        let row_bytes = w as usize * 4;
        // PutImage header is 24 bytes; keep well under the limit.
        let max = self.conn.maximum_request_bytes().saturating_sub(64);
        let rows_per = (max / row_bytes).clamp(1, h as usize);
        let mut row = 0usize;
        let mut data = Vec::with_capacity(rows_per * row_bytes);
        while row < h as usize {
            let n = rows_per.min(h as usize - row);
            data.clear();
            for yy in (y as usize + row)..(y as usize + row + n) {
                for xx in x as u32..(x + w) as u32 {
                    let [r, g, b, a] = image.get_pixel(xx, yy as u32).0;
                    if self.lsb_first {
                        data.extend_from_slice(&[b, g, r, a]);
                    } else {
                        data.extend_from_slice(&[a, r, g, b]);
                    }
                }
            }
            self.conn
                .put_image(
                    ImageFormat::Z_PIXMAP,
                    self.win,
                    self.gc,
                    w,
                    n as u16,
                    x as i16,
                    (y as usize + row) as i16,
                    0,
                    32,
                    &data,
                )
                .map_err(err)?;
            row += n;
        }
        self.conn.flush().map_err(err)
    }
}

impl Drop for GamescopeOverlay {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.win);
        let _ = self.conn.flush();
    }
}

/// The bounding box of the non-transparent pixels.
fn content_region(img: &RgbaImage) -> Option<Region> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in img.enumerate_pixels() {
        if p[3] != 0 {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    (x1 > 0).then(|| (x0 as u16, y0 as u16, (x1 - x0) as u16, (y1 - y0) as u16))
}

fn union(a: Region, b: Region) -> Region {
    let x0 = a.0.min(b.0);
    let y0 = a.1.min(b.1);
    let x1 = (a.0 + a.2).max(b.0 + b.2);
    let y1 = (a.1 + a.3).max(b.1 + b.3);
    (x0, y0, x1 - x0, y1 - y0)
}

fn intern(conn: &RustConnection, name: &str, only_if_exists: bool) -> Result<Atom, String> {
    Ok(conn
        .intern_atom(only_if_exists, name.as_bytes())
        .map_err(err)?
        .reply()
        .map_err(err)?
        .atom)
}

/// gamescope's primary Xwayland: the local X server whose root has
/// `GAMESCOPE_XWAYLAND_SERVER_ID` = 0.
pub fn find_display() -> Result<String, String> {
    let entries = std::fs::read_dir(X11_SOCKETS).map_err(|e| format!("{X11_SOCKETS}: {e}"))?;
    let mut numbers: Vec<u32> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.strip_prefix('X')?.parse().ok())
        .collect();
    numbers.sort_unstable();
    for n in numbers {
        let display = format!(":{n}");
        if is_gamescope_primary(&display) {
            return Ok(display);
        }
    }
    Err("no gamescope Xwayland found (is the game running under gamescope?)".into())
}

fn is_gamescope_primary(display: &str) -> bool {
    let Ok((conn, screen_num)) = x11rb::connect(Some(display)) else {
        return false;
    };
    let root = conn.setup().roots[screen_num].root;
    let Ok(atom) = intern(&conn, SERVER_ID_ATOM, true) else {
        return false;
    };
    if atom == x11rb::NONE {
        return false;
    }
    conn.get_property(false, root, atom, AtomEnum::CARDINAL, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32()?.next())
        == Some(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regions() {
        let mut img = RgbaImage::new(20, 10);
        assert_eq!(content_region(&img), None);
        img.put_pixel(3, 4, image::Rgba([0, 0, 0, 1]));
        img.put_pixel(7, 2, image::Rgba([0, 0, 0, 255]));
        assert_eq!(content_region(&img), Some((3, 2, 5, 3)));
        assert_eq!(union((3, 2, 5, 3), (10, 0, 2, 2)), (3, 0, 9, 5));
    }
}
