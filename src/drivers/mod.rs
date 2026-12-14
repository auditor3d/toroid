//! Driver architecture. One module per radio family, ported from
//! CHIRP driver by driver. A driver owns:
//!   - its memory-image codec (parse/encode channels in place, so
//!     bytes it does not model survive untouched), and
//!   - its clone protocol over a byte transport.
//!
//! Families: Baofeng UV-5R (v0.1, hardware-verified) and the
//! Xindalong / Quansheng UV-K5 family (v0.2-dev, new).

pub mod uv5r;
pub mod uvk5;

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
    /// Short selector id used by `--radio` and the GUI ("uv5r").
    fn id(&self) -> &'static str;
    fn vendor(&self) -> &'static str;
    fn model(&self) -> &'static str;
    /// How the radio is presented in UI/CLI headings. Defaults to
    /// "Vendor Model"; the UV-K5 driver names the clone family.
    fn display_name(&self) -> String {
        format!("{} {}", self.vendor(), self.model())
    }
    fn channel_count(&self) -> usize;
    /// First channel number (UV-5R: 0, UV-K5: 1, as in CHIRP).
    fn first_channel(&self) -> usize {
        0
    }
    fn baud_rate(&self) -> u32;
    fn max_name_len(&self) -> usize {
        7
    }
    fn modes(&self) -> &'static [&'static str] {
        &["FM", "NFM"]
    }
    fn power_levels(&self) -> &'static [&'static str] {
        &["High", "Low"]
    }
    /// CHIRP CSV Power column value (watts) for a level.
    fn power_watts(&self, power: crate::channel::Power) -> &'static str {
        use crate::channel::Power::*;
        match power {
            High => "4.0W",
            Medium => "3.0W",
            Low => "1.0W",
        }
    }
    /// Whether the grid's SKIP column applies (UV-K5 uses scan
    /// lists in the inspector instead).
    fn has_skip(&self) -> bool {
        true
    }

    /// Parse one channel out of a memory image.
    fn get_channel(&self, image: &[u8], number: usize) -> Result<Channel>;
    /// Encode one channel into a memory image in place. Must touch
    /// only that channel's bytes; everything else in the image —
    /// settings, aux block, unmodeled bits — survives untouched.
    fn set_channel(&self, image: &mut [u8], channel: &Channel) -> Result<()>;
    /// Human-readable problems with an image (empty = clean).
    /// Warnings, not hard failures, unless the image is unusable.
    fn validate_image(&self, image: &[u8]) -> Vec<String>;
    /// Firmware identity recorded in / readable from an image file
    /// ("" when the image does not carry one).
    fn image_firmware(&self, _image: &[u8]) -> String {
        String::new()
    }

    /// Download a full memory image from the radio.
    fn download(&self, pipe: &mut dyn Transport, progress: Progress) -> Result<Vec<u8>>;
    /// Download plus the firmware string the radio reported, when
    /// the protocol has one (UV-K5 hello). The caller records it in
    /// the image file's CHIRP metadata trailer so a later upload
    /// can verify it is writing back to the same firmware.
    fn download_with_firmware(
        &self,
        pipe: &mut dyn Transport,
        progress: Progress,
    ) -> Result<(Vec<u8>, String)> {
        Ok((self.download(pipe, progress)?, String::new()))
    }
    /// Upload a memory image to the radio. Implementations must run
    /// the model's identity/firmware safety checks before writing a
    /// single block, and refuse rather than guess.
    fn upload(&self, pipe: &mut dyn Transport, image: &[u8], progress: Progress) -> Result<()>;

    /// Toroid's backup-verify step: given the image about to be
    /// uploaded and a fresh backup download from the target radio,
    /// decide whether they belong together. Err = abort, write
    /// nothing. `backup_path` is named in error messages.
    fn verify_backup(&self, image: &[u8], backup: &[u8], backup_path: &str) -> Result<()>;
}

/// The drivers toroid ships. First entry is the default.
pub fn all_drivers() -> Vec<Box<dyn Driver>> {
    vec![
        Box::new(uv5r::Uv5r::default()),
        Box::new(uvk5::Uvk5::default()),
    ]
}

/// Look a driver up by selector id ("uvk5"), model ("UV-K5"), or a
/// couple of friendly aliases.
pub fn driver_by_id(id: &str) -> Option<Box<dyn Driver>> {
    let want = id.trim().to_ascii_lowercase();
    let want = match want.as_str() {
        "uv-5r" | "baofeng" => "uv5r",
        "uv-k5" | "k5" | "quansheng" | "xindalong" => "uvk5",
        other => other,
    };
    all_drivers().into_iter().find(|d| d.id() == want)
}

pub fn driver_by_model(model: &str) -> Option<Box<dyn Driver>> {
    driver_by_id(model)
}

// ---------- CHIRP .img metadata trailer ----------
//
// CHIRP image files are the raw EEPROM dump followed by
//   00 FF "chirp" EE "img" 00 01 <base64 JSON>
// (chirp_common.CloneModeRadio.MAGIC). The JSON records vendor,
// model, variant, and driver metadata — for the UV-K5 that is the
// firmware string from the hello handshake, which exists nowhere
// in the EEPROM itself. toroid preserves an existing trailer
// byte-for-byte (edits happen in place in the raw region) and
// writes one on UV-K5 download, exactly as CHIRP does.

pub const METADATA_MAGIC: &[u8] = b"\x00\xffchirp\xeeimg\x00\x01";

/// Split an image file into (raw EEPROM length, metadata JSON).
/// No trailer -> (full length, None).
pub fn split_metadata(image: &[u8]) -> (usize, Option<String>) {
    if let Some(idx) = image
        .windows(METADATA_MAGIC.len())
        .position(|w| w == METADATA_MAGIC)
    {
        let encoded = &image[idx + METADATA_MAGIC.len()..];
        let json = base64_decode(encoded)
            .and_then(|bytes| String::from_utf8(bytes).ok());
        (idx, json)
    } else {
        (image.len(), None)
    }
}

/// One string field out of an image's metadata JSON, if present.
pub fn metadata_field(image: &[u8], field: &str) -> Option<String> {
    let (_, json) = split_metadata(image);
    let json = json?;
    let parsed = crate::json::parse(&json)?;
    parsed.get(field)?.as_str().map(|s| s.to_string())
}

/// Build a metadata trailer (magic + base64 JSON) from fields.
pub fn make_metadata_trailer(fields: &[(&str, &str)]) -> Vec<u8> {
    let obj = crate::json::Json::Obj(
        fields
            .iter()
            .map(|(k, v)| (k.to_string(), crate::json::Json::Str(v.to_string())))
            .collect(),
    );
    let mut out = METADATA_MAGIC.to_vec();
    out.extend_from_slice(base64_encode(obj.serialize().as_bytes()).as_bytes());
    out
}

const B64: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let b = [
            chunk[0] as u32,
            *chunk.get(1).unwrap_or(&0) as u32,
            *chunk.get(2).unwrap_or(&0) as u32,
        ];
        let n = (b[0] << 16) | (b[1] << 8) | b[2];
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn base64_decode(data: &[u8]) -> Option<Vec<u8>> {
    let mut vals = Vec::new();
    for &c in data {
        if c == b'=' || c.is_ascii_whitespace() {
            continue;
        }
        vals.push(B64.iter().position(|&x| x == c)? as u32);
    }
    let mut out = Vec::new();
    for chunk in vals.chunks(4) {
        if chunk.len() < 2 {
            return None;
        }
        let mut n = 0u32;
        for (i, v) in chunk.iter().enumerate() {
            n |= v << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}
