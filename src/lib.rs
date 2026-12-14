//! toroid — Jon Graeter's radio programming bench.
//!
//! Rust core, original Quickshell UI, drivers ported one radio family
//! at a time from CHIRP (GPL-3.0-or-later; see NOTICE). v0.1 shipped
//! the Baofeng UV-5R driver (hardware-verified); v0.2-dev adds the
//! Xindalong / Quansheng UV-K5 family. Channel editing over a
//! clone-mode memory image, CHIRP-compatible CSV, and clone
//! protocols with a backup-before-upload safety model.

pub mod access;
pub mod channel;
pub mod csv;
pub mod drivers;
pub mod json;
pub mod serial;

/// The app's name. Branding lives here and in the UI/desktop files;
/// keep it that way so a rename stays cheap.
pub const NAME: &str = "toroid";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Error type used across the core. Plain strings on purpose: every
/// message is written for the person holding the radio.
pub type Result<T> = std::result::Result<T, String>;

pub fn err<T>(msg: impl Into<String>) -> Result<T> {
    Err(msg.into())
}
