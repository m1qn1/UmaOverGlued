//! A 3×5 bitmap font for banners and debug labels (no font files needed).

use crate::scene::Canvas;

/// Rows top to bottom, 3 bits each (bit 2 = left column).
fn glyph(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        '0' => [7, 5, 5, 5, 7],
        '1' => [2, 6, 2, 2, 7],
        '2' => [7, 1, 7, 4, 7],
        '3' => [7, 1, 3, 1, 7],
        '4' => [5, 5, 7, 1, 1],
        '5' => [7, 4, 7, 1, 7],
        '6' => [7, 4, 7, 5, 7],
        '7' => [7, 1, 2, 2, 2],
        '8' => [7, 5, 7, 5, 7],
        '9' => [7, 5, 7, 1, 7],
        'A' => [2, 5, 7, 5, 5],
        'B' => [6, 5, 6, 5, 6],
        'C' => [3, 4, 4, 4, 3],
        'D' => [6, 5, 5, 5, 6],
        'E' => [7, 4, 6, 4, 7],
        'F' => [7, 4, 6, 4, 4],
        'G' => [3, 4, 5, 5, 3],
        'H' => [5, 5, 7, 5, 5],
        'I' => [7, 2, 2, 2, 7],
        'J' => [1, 1, 1, 5, 2],
        'K' => [5, 5, 6, 5, 5],
        'L' => [4, 4, 4, 4, 7],
        'M' => [5, 7, 7, 5, 5],
        'N' => [6, 5, 5, 5, 5],
        'O' => [2, 5, 5, 5, 2],
        'P' => [6, 5, 6, 4, 4],
        'Q' => [2, 5, 5, 6, 3],
        'R' => [6, 5, 6, 5, 5],
        'S' => [3, 4, 2, 1, 6],
        'T' => [7, 2, 2, 2, 2],
        'U' => [5, 5, 5, 5, 7],
        'V' => [5, 5, 5, 5, 2],
        'W' => [5, 5, 7, 7, 5],
        'X' => [5, 5, 2, 5, 5],
        'Y' => [5, 5, 2, 2, 2],
        'Z' => [7, 1, 2, 4, 7],
        '#' => [5, 7, 5, 7, 5],
        ',' => [0, 0, 0, 2, 4],
        '.' => [0, 0, 0, 0, 2],
        ':' => [0, 2, 0, 2, 0],
        '-' => [0, 0, 7, 0, 0],
        '+' => [0, 2, 7, 2, 0],
        '=' => [0, 7, 0, 7, 0],
        '/' => [1, 1, 2, 4, 4],
        '?' => [7, 1, 2, 0, 2],
        '!' => [2, 2, 2, 0, 2],
        '%' => [5, 1, 2, 4, 5],
        '(' => [1, 2, 2, 2, 1],
        ')' => [4, 2, 2, 2, 4],
        '~' => [0, 3, 6, 0, 0],
        _ => [0; 5],
    }
}

/// Width in px of `text` at `scale`, backing box included.
pub fn label_width(text: &str, scale: u32) -> i32 {
    (text.chars().count() as u32 * 4 * scale + scale) as i32
}

/// Height in px of a label at `scale`, backing box included.
pub fn label_height(scale: u32) -> i32 {
    7 * scale as i32
}

/// Draws `text` with its top-left at (x, y) on a dark backing box.
pub fn draw_label(c: &mut impl Canvas, x: i32, y: i32, text: &str, color: [u8; 3], scale: u32) {
    let s = scale as i32;
    for dy in 0..label_height(scale) {
        for dx in 0..label_width(text, scale) {
            c.blend(x + dx, y + dy, [0, 0, 0], 0.7);
        }
    }
    for (i, ch) in text.chars().enumerate() {
        for (ry, bits) in glyph(ch).iter().enumerate() {
            for rx in 0..3 {
                if bits & (4 >> rx) == 0 {
                    continue;
                }
                for sy in 0..s {
                    for sx in 0..s {
                        let px = x + s + (i as i32 * 4 + rx) * s + sx;
                        let py = y + s + ry as i32 * s + sy;
                        c.blend(px, py, color, 1.0);
                    }
                }
            }
        }
    }
}
