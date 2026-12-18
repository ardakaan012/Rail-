//! rail-ui: user interface for the Rail engine. Today: a software canvas over a
//! `0x00RRGGBB` image (rectangles, translucent panels, a 3x5 bitmap font)
//! and allocation-free `TextBuf`, plus immediate-mode widgets (`widgets`)
//! used by the editor and in-game tools.
#![forbid(unsafe_code)]

pub mod canvas;
pub mod widgets;

pub use canvas::{glyph, Canvas, TextBuf};
pub use widgets::{Rect, Ui, UiInput};
