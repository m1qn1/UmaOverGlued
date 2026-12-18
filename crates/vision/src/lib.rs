//! Reads the game's veteran list from a single frame: which screen it is, how far the list
//! is scrolled, the rank score in each cell, and which dump veteran each cell shows.
//!
//! Works on plain image buffers in the 1280×720 reference space; the platform crate
//! captures frames and the app draws the result. `scene` says what to draw.

pub mod align;
pub mod analyze;
pub mod calibrate;
pub mod font;
pub mod gray;
pub mod layout;
pub mod motion;
pub mod ocr;
pub mod registered;
pub mod scene;
pub mod screen;
pub mod scroll;
pub mod templates;
