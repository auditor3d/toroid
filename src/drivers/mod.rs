//! Driver architecture. One module per radio family, ported from
//! CHIRP driver by driver. A driver owns:
//!   - its memory-image codec (parse/encode channels in place, so
//!     bytes it does not model survive untouched), and
//!   - its clone protocol over a byte transport.
//!
//! v0.1: Baofeng UV-5R only. The trait is the seam the next family
//! (UV-82, BF-F8HP, ...) plugs into.

pub mod uv5r;

use crate::channel::Channel;
use crate::Result;

/// Byte transport for clone protocols. The real one is a termios
/// serial port (crate::serial); tests use a mock radio.
pub trait Transport {
    fn write_all(&mut self, data: &[u8]) -> Result<()>;
    /// Read exactly `buf.len()` bytes or fail on timeout/EOF.
    fn read_exact(&mut self, buf: &mut [u8]) -> Result<()>;
    /// Discard any pending input (stale-byte guard before ident).
    fn flush_input(&mut self) {}
}

/// Progress callback: (bytes_done, bytes_total, what).
pub type Progress<'a> = &'a mut dyn FnMut(usize, usize, &str);

/// A clone-mode radio driver.
pub trait Driver {
    fn vendor(&self) -> &'static str;
    fn model(&self) -> &'static str;
    fn channel_count(&self) -> usize;
    fn baud_rate(&self) -> u32;

    /// Parse one channel out of a memory image.
    fn get_channel(&self, image: &[u8], number: usize) -> Result<Channel>;
    /// Encode one channel into a memory image in place. Must touch
    /// only that channel's bytes; everything else in the image —
    /// settings, aux block, unmodeled bits — survives untouched.
    fn set_channel(&self, image: &mut [u8], channel: &Channel) -> Result<()>;
    /// Human-readable problems with an image (empty = clean).
    /// Warnings, not hard failures, unless the image is unusable.
    fn validate_image(&self, image: &[u8]) -> Vec<String>;

    /// Download a full memory image from the radio.
    fn download(&self, pipe: &mut dyn Transport, progress: Progress) -> Result<Vec<u8>>;
    /// Upload a memory image to the radio. Implementations must run
    /// the model's identity/firmware safety checks before writing a
    /// single block, and refuse rather than guess.
    fn upload(&self, pipe: &mut dyn Transport, image: &[u8], progress: Progress) -> Result<()>;
}

/// The drivers toroid ships. First entry is the default.
pub fn all_drivers() -> Vec<Box<dyn Driver>> {
    vec![Box::new(uv5r::Uv5r::default())]
}

pub fn driver_by_model(model: &str) -> Option<Box<dyn Driver>> {
    all_drivers()
        .into_iter()
        .find(|d| d.model().eq_ignore_ascii_case(model))
}
