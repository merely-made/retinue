#![forbid(unsafe_code)]

extern crate alloc;

pub mod framebuffer;
#[cfg(feature = "json")]
pub mod input;
pub mod mirror;
pub mod names;
#[cfg(target_arch = "wasm32")]
mod web;

pub use framebuffer::RgbaFramebuffer;
#[cfg(feature = "png")]
pub use mirror::render_png;
pub use mirror::{Mirror, mono_theme, receipt_theme, render_rgba, theme_from_rgb};
