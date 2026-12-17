//! A float grayscale buffer and the few operations the vision code needs.

use image::{RgbImage, RgbaImage, imageops};

use crate::layout::{REF_H, REF_W};

/// Luminance in 0–255, row-major.
#[derive(Debug, Clone, PartialEq)]
pub struct Gray {
    pub w: usize,
    pub h: usize,
    pub data: Vec<f32>,
}

impl Gray {
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            w,
            h,
            data: vec![0.0; w * h],
        }
    }

    pub fn from_rgb(img: &RgbImage) -> Self {
        let (w, h) = (img.width() as usize, img.height() as usize);
        let data = img
            .pixels()
            .map(|p| 0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32)
            .collect();
        Self { w, h, data }
    }

    /// Pixel at (x, y); 0 outside.
    pub fn at(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x as usize >= self.w || y as usize >= self.h {
            return 0.0;
        }
        self.data[y as usize * self.w + x as usize]
    }

    pub fn set(&mut self, x: usize, y: usize, v: f32) {
        self.data[y * self.w + x] = v;
    }

    /// Copy of the `w`×`h` area at (x, y); pixels outside the image are 0.
    pub fn crop(&self, x: i32, y: i32, w: usize, h: usize) -> Gray {
        let mut out = Gray::new(w, h);
        for dy in 0..h {
            for dx in 0..w {
                out.set(dx, dy, self.at(x + dx as i32, y + dy as i32));
            }
        }
        out
    }

    /// Normalized cross-correlation of `tpl` placed at (x, y), in −1..1. A flat patch gives 0.
    pub fn ncc(&self, tpl: &Gray, x: i32, y: i32) -> f32 {
        let n = (tpl.w * tpl.h) as f32;
        let (mut si, mut st, mut sii, mut stt, mut sit) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
        for ty in 0..tpl.h {
            for tx in 0..tpl.w {
                let i = self.at(x + tx as i32, y + ty as i32) as f64;
                let t = tpl.data[ty * tpl.w + tx] as f64;
                si += i;
                st += t;
                sii += i * i;
                stt += t * t;
                sit += i * t;
            }
        }
        let n = n as f64;
        let cov = sit - si * st / n;
        let vi = sii - si * si / n;
        let vt = stt - st * st / n;
        if vi <= 1e-6 || vt <= 1e-6 {
            return 0.0;
        }
        (cov / (vi * vt).sqrt()) as f32
    }

    /// Best NCC of `tpl` with its top-left anywhere in `x0..=x1` × `y0..=y1`.
    pub fn best_ncc(
        &self,
        tpl: &Gray,
        (x0, x1): (i32, i32),
        (y0, y1): (i32, i32),
    ) -> (f32, i32, i32) {
        let mut best = (f32::MIN, x0, y0);
        for y in y0..=y1 {
            for x in x0..=x1 {
                let s = self.ncc(tpl, x, y);
                if s > best.0 {
                    best = (s, x, y);
                }
            }
        }
        best
    }

    pub fn to_luma8(&self) -> image::GrayImage {
        image::GrayImage::from_fn(self.w as u32, self.h as u32, |x, y| {
            image::Luma([self.data[y as usize * self.w + x as usize].clamp(0.0, 255.0) as u8])
        })
    }

    pub fn from_luma8(img: &image::GrayImage) -> Self {
        Self {
            w: img.width() as usize,
            h: img.height() as usize,
            data: img.pixels().map(|p| p[0] as f32).collect(),
        }
    }
}

/// Scales a client-area capture to the 1280×720 reference space. Other aspect ratios are
/// rejected: the layout constants only hold for 16:9.
pub fn to_reference(img: &RgbaImage) -> Result<RgbImage, String> {
    let (w, h) = img.dimensions();
    if w * 9 != h * 16 {
        return Err(format!(
            "{w}×{h} is not 16:9; pass the game's client area (1280×720 or another 16:9 size)"
        ));
    }
    let rgb = image::DynamicImage::ImageRgba8(img.clone()).to_rgb8();
    if (w, h) == (REF_W, REF_H) {
        return Ok(rgb);
    }
    Ok(imageops::resize(
        &rgb,
        REF_W,
        REF_H,
        imageops::FilterType::Triangle,
    ))
}
