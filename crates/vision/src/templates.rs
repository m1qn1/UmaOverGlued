//! Reference images the vision code matches against. They are cut from game frames by
//! `analyze calibrate` and bundled from `data/vision/`.

use std::path::Path;
use std::sync::OnceLock;

use crate::gray::Gray;
use crate::ocr::GlyphSet;
use crate::registered::{BAR_CHARS, BAR_TPL_H};

/// Where each UI template is cut from, in veteran-list coordinates: (x, y, w, h). On the
/// transfer screen the status bar sits `TRANSFER_BAR_DY` higher; the title doesn't move.
pub const TITLE_RECT: (i32, i32, usize, usize) = (104, 6, 80, 18);
pub const SORT_LABEL_RECT: (i32, i32, usize, usize) = (403, 550, 74, 17);
pub const ORDER_RECT: (i32, i32, usize, usize) = (507, 550, 30, 17);
pub const FILTERS_RECT: (i32, i32, usize, usize) = (322, 550, 64, 17);
pub const TRANSFER_BAR_DY: i32 = -47;

#[derive(Debug, Clone, PartialEq)]
pub struct Templates {
    /// Mean score pill, `PILL_W`×`PILL_TPL_H` (finds the pill rows).
    pub pill: Gray,
    pub glyphs: GlyphSet,
    /// The status bar's "Registered N/M" font (`BAR_CHARS`).
    pub bar_glyphs: GlyphSet,
    /// "Veteran Roster" panel title.
    pub title: Gray,
    /// "Date Acquired" sort button label.
    pub sort_date: Gray,
    pub order_desc: Gray,
    pub order_asc: Gray,
    pub filters_off: Gray,
    pub filters_on: Gray,
}

/// File names in a template directory, in `Templates` field order.
pub const FILES: [&str; 9] = [
    "pill.png",
    "glyphs.png",
    "bar_glyphs.png",
    "title.png",
    "sort_date.png",
    "order_desc.png",
    "order_asc.png",
    "filters_off.png",
    "filters_on.png",
];

macro_rules! bundled_bytes {
    ($($f:literal),*) => {
        [$(include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/vision/", $f)) as &[u8]),*]
    };
}

static BUNDLED: [&[u8]; 9] = bundled_bytes!(
    "pill.png",
    "glyphs.png",
    "bar_glyphs.png",
    "title.png",
    "sort_date.png",
    "order_desc.png",
    "order_asc.png",
    "filters_off.png",
    "filters_on.png"
);

impl Templates {
    /// The templates in `data/vision/`, compiled in.
    pub fn bundled() -> &'static Templates {
        static T: OnceLock<Templates> = OnceLock::new();
        T.get_or_init(|| {
            let imgs: Vec<Gray> = BUNDLED
                .iter()
                .map(|b| {
                    let img = image::load_from_memory_with_format(b, image::ImageFormat::Png)
                        .expect("bundled template is a PNG");
                    Gray::from_luma8(&img.to_luma8())
                })
                .collect();
            Self::from_images(imgs).expect("bundled templates are valid")
        })
    }

    pub fn load(dir: &Path) -> Result<Templates, String> {
        let imgs = FILES
            .iter()
            .map(|f| {
                let p = dir.join(f);
                image::open(&p)
                    .map(|i| Gray::from_luma8(&i.to_luma8()))
                    .map_err(|e| format!("{}: {e}", p.display()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::from_images(imgs)
    }

    fn from_images(imgs: Vec<Gray>) -> Result<Templates, String> {
        let [
            pill,
            glyphs,
            bar_glyphs,
            title,
            sort_date,
            order_desc,
            order_asc,
            filters_off,
            filters_on,
        ]: [Gray; 9] = imgs
            .try_into()
            .map_err(|_| "expected 9 templates".to_string())?;
        Ok(Templates {
            pill,
            glyphs: GlyphSet::from_sheet(&glyphs)?,
            bar_glyphs: GlyphSet::from_sheet_of(&bar_glyphs, BAR_CHARS, BAR_TPL_H)?,
            title,
            sort_date,
            order_desc,
            order_asc,
            filters_off,
            filters_on,
        })
    }

    /// Writes the templates to `dir` (as `FILES`).
    pub fn save(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        let imgs = [
            &self.pill,
            &self.glyphs.to_sheet(),
            &self.bar_glyphs.to_sheet(),
            &self.title,
            &self.sort_date,
            &self.order_desc,
            &self.order_asc,
            &self.filters_off,
            &self.filters_on,
        ];
        for (f, g) in FILES.iter().zip(imgs) {
            let p = dir.join(f);
            g.to_luma8()
                .save(&p)
                .map_err(|e| format!("{}: {e}", p.display()))?;
        }
        Ok(())
    }
}
