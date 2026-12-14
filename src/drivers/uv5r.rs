//! Baofeng UV-5R driver — a Rust port of CHIRP's `chirp/drivers/uv5r.py`
//! (BaofengUV5R class and its clone helpers), GPL-3.0-or-later.
//! Original CHIRP driver: Copyright 2012 Dan Smith <dsmith@danplanet.com>
//! and contributors. See NOTICE.
//!
//! Memory map (image file offsets; the 8-byte ident comes first):
//!   0x0000  ident (8 bytes, ends 0xDD)
//!   0x0008  memory[128], 16 bytes each
//!   0x0B08  pttid codes / ANI / settings / VFOs (not modeled in v0.1,
//!           preserved byte-for-byte)
//!   0x1008  names[128], 16 bytes each (7-char name + 9 unknown)
//!   0x1808  aux block in file (radio 0x1EC0..0x2000): power-on msg,
//!           firmware tag at file 0x1838, squelch, band limits
//! Full download = 0x1948 bytes. Old images may be 0x1808 (no aux).
//!
//! Channel struct (16 bytes), bitfields MSB-first as CHIRP's bitwise:
//!   lbcd rxfreq[4], lbcd txfreq[4], ul16 rxtone, ul16 txtone,
//!   u8 unused1:3, isuhf:1, scode:4,
//!   u8 unknown1:7, txtoneicon:1,
//!   u8 mailicon:3, unknown2:3, lowpower:2,
//!   u8 unknown3:1, wide:1, unknown4:2, bcl:1, scan:1, pttid:2

use super::{Driver, Progress, Transport};
use crate::channel::{Channel, Duplex, Mode, Power, ToneMode, DTCS_CODES};
use crate::{err, Result};
use std::time::Duration;

pub const CHANNELS: usize = 128;
pub const MEM_BASE: usize = 0x0008;
pub const NAME_BASE: usize = 0x1008;
pub const MAIN_END: usize = 0x1808;
pub const FULL_SIZE: usize = 0x1948;
pub const FW_TAG: (usize, usize) = (0x1838, 0x1846);

const VHF: (u64, u64) = (130_000_000, 176_000_000);
const BAND_220: (u64, u64) = (220_000_000, 260_000_000);
const UHF: (u64, u64) = (400_000_000, 520_000_000);

/// CHIRP UV5R_CHARSET: uppercase, digits, space, punctuation.
pub const CHARSET: &str =
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ 1234567890!@#$%^&*()+-=[]:\";'<>?,./";

/// Ident magics we send (CHIRP UV5R_MODEL_291 / UV5R_MODEL_ORIG).
const MAGIC_291: &[u8] = &[0x50, 0xBB, 0xFF, 0x20, 0x12, 0x07, 0x25];
const MAGIC_ORIG: &[u8] = &[0x50, 0xBB, 0xFF, 0x01, 0x25, 0x98, 0x4D];

/// Radios that answer a UV-5R-like ident but are not UV-5Rs
/// (CHIRP IDENT_BLACKLIST). Refuse with directions, never write.
const IDENT_BLACKLIST: &[(&[u8], &str)] = &[
    (
        &[0x50, 0x0D, 0x0C, 0x20, 0x16, 0x03, 0x28],
        "Radio identifies as BTECH UV-5X3",
    ),
    (
        &[0x50, 0xBB, 0xFF, 0x20, 0x12, 0x06, 0x25],
        "Radio identifies as Radioddity UV-5G",
    ),
];

/// Firmware basetypes a UV-5R image may carry (CHIRP BASETYPE_UV5R).
const BASETYPES: &[&[u8]] = &[
    b"BFS", b"BFB", b"N5R-2", b"N5R2", b"N5RV", b"BTS", b"D5R2", b"B5R2",
];

#[derive(Debug, Clone)]
pub struct Uv5r {
    /// Delay between ident magic bytes (CHIRP: 10 ms).
    pub byte_delay: Duration,
    /// Delay after each block ack/send (CHIRP: 50 ms).
    pub block_delay: Duration,
    /// Pause between failed ident attempts (CHIRP: 2 s).
    pub retry_delay: Duration,
}

impl Default for Uv5r {
    fn default() -> Self {
        Uv5r {
            byte_delay: Duration::from_millis(10),
            block_delay: Duration::from_millis(50),
            retry_delay: Duration::from_secs(2),
        }
    }
}

impl Uv5r {
    /// Zero-delay variant for mock-transport tests.
    pub fn fast() -> Self {
        Uv5r {
            byte_delay: Duration::ZERO,
            block_delay: Duration::ZERO,
            retry_delay: Duration::ZERO,
        }
    }
}

// ---------- image helpers ----------

pub fn firmware_tag(image: &[u8]) -> Option<&[u8]> {
    image.get(FW_TAG.0..FW_TAG.1)
}

/// Firmware tag as printable text, trimmed (e.g. "Ver  BFB231").
pub fn firmware_string(image: &[u8]) -> String {
    match firmware_tag(image) {
        Some(tag) => tag
            .iter()
            .filter(|b| (0x20..0x7F).contains(*b))
            .map(|b| *b as char)
            .collect::<String>()
            .trim()
            .to_string(),
        None => String::new(),
    }
}

/// CHIRP _is_orig: firmware BFBnnn with nnn < 291 is an "original"
/// radio; aux-block rules differ. Err when BFB is present but the
/// version digits do not parse (CHIRP raises there too).
pub fn is_orig_firmware(tag: &[u8]) -> Result<bool> {
    if let Some(pos) = find_subslice(tag, b"BFB") {
        let digits = tag.get(pos + 3..pos + 6).unwrap_or(&[]);
        let text = std::str::from_utf8(digits).unwrap_or("");
        match text.parse::<u32>() {
            Ok(v) => Ok(v < 291),
            Err(_) => err(format!(
                "Unable to parse version string {:?}",
                String::from_utf8_lossy(tag)
            )),
        }
    } else {
        Ok(false)
    }
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|w| w == needle)
}

fn lbcd_decode(bytes: &[u8]) -> Result<u64> {
    // Little-endian BCD: byte pairs reversed, each byte two digits.
    let mut value: u64 = 0;
    for i in (0..4).rev() {
        let b = bytes[i];
        let (hi, lo) = (b >> 4, b & 0x0F);
        if hi > 9 || lo > 9 {
            return err(format!("invalid BCD frequency bytes {:02x?}", bytes));
        }
        value = value * 100 + (hi as u64) * 10 + lo as u64;
    }
    Ok(value)
}

fn lbcd_encode(value: u64) -> [u8; 4] {
    let mut out = [0u8; 4];
    let mut v = value;
    for byte in out.iter_mut() {
        let pair = (v % 100) as u8;
        *byte = ((pair / 10) << 4) | (pair % 10);
        v /= 100;
    }
    out
}

enum Tone {
    None,
    Ctcss(u32), // tenths of Hz
    Dtcs(u16, bool), // code, reversed polarity
}

/// CHIRP tone word: 0/0xFFFF none; >= 0x0258 CTCSS (value/10 Hz);
/// below that a DTCS index (+1 normal, +0x6A reversed).
fn tone_decode(word: u16) -> Result<Tone> {
    if word == 0 || word == 0xFFFF {
        Ok(Tone::None)
    } else if word >= 0x0258 {
        Ok(Tone::Ctcss(word as u32))
    } else {
        let (index, reversed) = if word > 0x69 {
            ((word - 0x6A) as usize, true)
        } else {
            ((word - 1) as usize, false)
        };
        match DTCS_CODES.get(index) {
            Some(code) => Ok(Tone::Dtcs(*code, reversed)),
            None => err(format!("invalid DTCS tone word 0x{:04x}", word)),
        }
    }
}

fn tone_encode(tone: &Tone) -> Result<u16> {
    match tone {
        Tone::None => Ok(0),
        Tone::Ctcss(x10) => {
            if *x10 < 0x0258 || *x10 > 0xFFFF {
                err(format!("CTCSS tone {}.{} Hz out of range", x10 / 10, x10 % 10))
            } else {
                Ok(*x10 as u16)
            }
        }
        Tone::Dtcs(code, reversed) => match DTCS_CODES.iter().position(|c| c == code) {
            Some(index) => Ok(index as u16 + 1 + if *reversed { 0x69 } else { 0 }),
            None => err(format!("DTCS code {} is not a valid code", code)),
        },
    }
}

fn channel_offset(number: usize) -> (usize, usize) {
    (MEM_BASE + number * 16, NAME_BASE + number * 16)
}

impl Uv5r {
    fn bands(&self, image: &[u8]) -> Vec<(u64, u64)> {
        // 220 MHz variant: ident byte 3 == 0x02 (CHIRP vhf_220_radio).
        if image.get(3) == Some(&0x02)
            && firmware_tag(image)
                .map(|t| is_orig_firmware(t).unwrap_or(true))
                .unwrap_or(true)
                == false
        {
            vec![VHF, BAND_220]
        } else {
            vec![VHF, UHF]
        }
    }

    pub fn freq_in_band(&self, image: &[u8], hz: u64) -> bool {
        self.bands(image).iter().any(|(lo, hi)| hz >= *lo && hz <= *hi)
    }
}

impl Driver for Uv5r {
    fn id(&self) -> &'static str {
        "uv5r"
    }
    fn vendor(&self) -> &'static str {
        "Baofeng"
    }
    fn model(&self) -> &'static str {
        "UV-5R"
    }
    fn channel_count(&self) -> usize {
        CHANNELS
    }
    fn baud_rate(&self) -> u32 {
        9600
    }

    fn get_channel(&self, image: &[u8], number: usize) -> Result<Channel> {
        if number >= CHANNELS {
            return err(format!("channel {} out of range 0-127", number));
        }
        let (mem_off, name_off) = channel_offset(number);
        let mem = image
            .get(mem_off..mem_off + 16)
            .ok_or("image too short for channel data")?;
        let nam = image
            .get(name_off..name_off + 16)
            .ok_or("image too short for channel names")?;

        let mut ch = Channel::empty(number);
        if mem[0] == 0xFF {
            return Ok(ch);
        }
        ch.empty = false;
        ch.freq_hz = lbcd_decode(&mem[0..4])? * 10;

        let tx_raw = &mem[4..8];
        if tx_raw == [0xFF; 4] || tx_raw == [0x00; 4] {
            ch.duplex = Duplex::Off;
            ch.offset_hz = 0;
        } else {
            let tx_hz = lbcd_decode(tx_raw)? * 10;
            if tx_hz == ch.freq_hz {
                ch.duplex = Duplex::Simplex;
                ch.offset_hz = 0;
            } else if ch.freq_hz.abs_diff(tx_hz) > 70_000_000 {
                ch.duplex = Duplex::Split;
                ch.offset_hz = tx_hz;
            } else if tx_hz < ch.freq_hz {
                ch.duplex = Duplex::Minus;
                ch.offset_hz = ch.freq_hz - tx_hz;
            } else {
                ch.duplex = Duplex::Plus;
                ch.offset_hz = tx_hz - ch.freq_hz;
            }
        }

        // Name: 0xFF mid-name reads as space (CHIRP), trailing trimmed.
        let mut name = String::new();
        for b in &nam[0..7] {
            if *b == 0xFF {
                name.push(' ');
            } else {
                name.push(*b as char);
            }
        }
        ch.name = name.trim_end().to_string();

        let rxtone = u16::from_le_bytes([mem[8], mem[9]]);
        let txtone = u16::from_le_bytes([mem[10], mem[11]]);
        let tx = tone_decode(txtone)?;
        let rx = tone_decode(rxtone)?;
        let mut pol = ['N', 'N'];
        let (txmode, rxmode) = (tone_kind(&tx), tone_kind(&rx));
        match &tx {
            Tone::Ctcss(v) => ch.rtone_x10 = *v,
            Tone::Dtcs(code, rev) => {
                ch.dtcs = *code;
                if *rev {
                    pol[0] = 'R';
                }
            }
            Tone::None => {}
        }
        match &rx {
            Tone::Ctcss(v) => ch.ctone_x10 = *v,
            Tone::Dtcs(code, rev) => {
                ch.rx_dtcs = *code;
                if *rev {
                    pol[1] = 'R';
                }
            }
            Tone::None => {}
        }
        ch.dtcs_polarity = pol.iter().collect();
        ch.tmode = if txmode == "Tone" && rxmode.is_empty() {
            ToneMode::Tone
        } else if txmode == "Tone" && rxmode == "Tone" && ch.rtone_x10 == ch.ctone_x10 {
            ToneMode::Tsql
        } else if txmode == "DTCS" && rxmode == "DTCS" && ch.dtcs == ch.rx_dtcs {
            ToneMode::Dtcs
        } else if !txmode.is_empty() || !rxmode.is_empty() {
            ch.cross_mode = format!("{}->{}", txmode, rxmode);
            ToneMode::Cross
        } else {
            ToneMode::None
        };

        ch.scode = mem[12] & 0x0F;
        ch.power = if mem[14] & 0x03 == 1 {
            Power::Low
        } else {
            Power::High
        };
        ch.mode = if mem[15] & 0x40 != 0 {
            Mode::Fm
        } else {
            Mode::Nfm
        };
        ch.bcl = mem[15] & 0x08 != 0;
        ch.skip = mem[15] & 0x04 == 0;
        ch.pttid = mem[15] & 0x03;
        Ok(ch)
    }

    fn set_channel(&self, image: &mut [u8], ch: &Channel) -> Result<()> {
        if ch.number >= CHANNELS {
            return err(format!("channel {} out of range 0-127", ch.number));
        }
        let (mem_off, name_off) = channel_offset(ch.number);
        if image.len() < name_off + 16 {
            return err("image too short for channel data");
        }
        if ch.empty {
            image[mem_off..mem_off + 16].fill(0xFF);
            image[name_off..name_off + 16].fill(0xFF);
            return Ok(());
        }

        // Validate before touching a byte.
        if ch.freq_hz % 10 != 0 {
            return err(format!(
                "channel {}: frequency {} is not a multiple of 10 Hz",
                ch.number, ch.freq_hz
            ));
        }
        if !self.freq_in_band(image, ch.freq_hz) {
            return err(format!(
                "channel {}: {:.6} MHz is outside the UV-5R bands (130-176 / 400-520 MHz)",
                ch.number,
                ch.freq_hz as f64 / 1e6
            ));
        }
        let tx_hz = ch.duplex.tx_freq(ch.freq_hz, ch.offset_hz);
        if let Some(tx) = tx_hz {
            if tx % 10 != 0 || !self.freq_in_band(image, tx) {
                return err(format!(
                    "channel {}: transmit frequency {:.6} MHz is outside the UV-5R bands",
                    ch.number,
                    tx as f64 / 1e6
                ));
            }
        }
        let name = ch.name.to_uppercase();
        if name.chars().count() > 7 {
            return err(format!(
                "channel {}: name {:?} is longer than 7 characters",
                ch.number, ch.name
            ));
        }
        for c in name.chars() {
            if !CHARSET.contains(c) {
                return err(format!(
                    "channel {}: character {:?} is not in the UV-5R charset",
                    ch.number, c
                ));
            }
        }
        if ch.power == Power::Medium {
            return err(format!(
                "channel {}: Medium power does not exist on the UV-5R (High/Low only)",
                ch.number
            ));
        }
        if matches!(ch.mode, Mode::Am | Mode::Nam | Mode::Usb) {
            return err(format!(
                "channel {}: {} mode does not exist on the UV-5R (FM/NFM only)",
                ch.number,
                ch.mode.as_str()
            ));
        }
        if ch.scode > 14 {
            return err(format!("channel {}: PTT-ID code slot out of range", ch.number));
        }
        if ch.pttid > 3 {
            return err(format!("channel {}: PTT-ID timing out of range", ch.number));
        }
        let (tx_tone, rx_tone) = channel_tones(ch)?;
        let txtone = tone_encode(&tx_tone)?;
        let rxtone = tone_encode(&rx_tone)?;

        // Start from the existing bytes when overwriting a live
        // channel so unmodeled bits (mail icon, isuhf, unknowns)
        // survive; start from zero for a fresh channel, as CHIRP does.
        let was_empty = image[mem_off] == 0xFF;
        let mut mem = [0u8; 16];
        if !was_empty {
            mem.copy_from_slice(&image[mem_off..mem_off + 16]);
        }
        mem[0..4].copy_from_slice(&lbcd_encode(ch.freq_hz / 10));
        match tx_hz {
            None => mem[4..8].fill(0xFF),
            Some(tx) => mem[4..8].copy_from_slice(&lbcd_encode(tx / 10)),
        }
        mem[8..10].copy_from_slice(&rxtone.to_le_bytes());
        mem[10..12].copy_from_slice(&txtone.to_le_bytes());
        mem[12] = (mem[12] & 0xF0) | (ch.scode & 0x0F);
        // mem[13] is all unmodeled (txtoneicon + unknowns): keep.
        mem[14] = (mem[14] & 0xFC)
            | match ch.power {
                Power::High => 0,
                Power::Low => 1,
                Power::Medium => 0, // refused above; unreachable
            };
        mem[15] = (mem[15] & 0xB0)
            | if ch.mode == Mode::Fm { 0x40 } else { 0 }
            | if ch.bcl { 0x08 } else { 0 }
            | if ch.skip { 0 } else { 0x04 }
            | (ch.pttid & 0x03);
        image[mem_off..mem_off + 16].copy_from_slice(&mem);

        // Name: 7 bytes, 0xFF padded; the 9 unknown bytes after it
        // are preserved.
        let mut name_bytes = [0xFFu8; 7];
        for (i, c) in name.chars().enumerate() {
            name_bytes[i] = c as u8;
        }
        image[name_off..name_off + 7].copy_from_slice(&name_bytes);
        Ok(())
    }

    fn validate_image(&self, image: &[u8]) -> Vec<String> {
        let mut problems = Vec::new();
        match image.len() {
            MAIN_END => problems.push(
                "old-style image with no aux block (0x1808 bytes); \
                 download from the radio to get a full image before uploading"
                    .to_string(),
            ),
            FULL_SIZE | 0x1950 => {}
            n => problems.push(format!(
                "nonstandard image size {} bytes (expected {} for a full UV-5R download)",
                n, FULL_SIZE
            )),
        }
        if image.len() < MAIN_END {
            problems.push("image is too short to contain channel data".to_string());
            return problems;
        }
        if image.get(7) != Some(&0xDD) {
            problems.push("ident does not end in 0xDD; this may not be a UV-5R image".to_string());
        }
        if let Some(tag) = firmware_tag(image) {
            if !BASETYPES.iter().any(|t| find_subslice(tag, t).is_some()) {
                problems.push(format!(
                    "firmware tag {:?} does not look like a UV-5R basetype",
                    String::from_utf8_lossy(tag)
                ));
            }
        }
        for number in 0..CHANNELS {
            let (mem_off, _) = channel_offset(number);
            let mem = &image[mem_off..mem_off + 16];
            if mem[0] == 0xFF {
                continue;
            }
            if mem[14] & 0x03 > 1 {
                problems.push(format!(
                    "channel {}: invalid power level bits {}",
                    number,
                    mem[14] & 0x03
                ));
            }
            if mem[12] & 0x0F > 14 {
                problems.push(format!("channel {}: PTT-ID code slot out of range", number));
            }
            match self.get_channel(image, number) {
                Ok(ch) => {
                    if !self.freq_in_band(image, ch.freq_hz) {
                        problems.push(format!(
                            "channel {}: {:.6} MHz is outside the UV-5R bands",
                            number,
                            ch.freq_hz as f64 / 1e6
                        ));
                    }
                }
                Err(e) => problems.push(format!("channel {}: {}", number, e)),
            }
        }
        problems
    }

    fn image_firmware(&self, image: &[u8]) -> String {
        firmware_string(image)
    }

    fn download(&self, pipe: &mut dyn Transport, progress: Progress) -> Result<Vec<u8>> {
        download(self, pipe, progress)
    }

    fn verify_backup(&self, image: &[u8], backup: &[u8], backup_path: &str) -> Result<()> {
        if image.len() < MAIN_END || backup.len() < MAIN_END {
            return err("image is too short to upload");
        }
        if backup[0..8] != image[0..8] {
            return err(format!(
                "ident mismatch: radio ident {:02x?} != image ident {:02x?}. \
                 Nothing was written. Backup kept at {}. \
                 Download from this radio, edit that image, and upload it back.",
                &backup[0..8],
                &image[0..8],
                backup_path
            ));
        }
        let radio_fw = firmware_string(backup);
        let image_fw = firmware_string(image);
        if radio_fw.is_empty() || radio_fw != image_fw {
            return err(format!(
                "firmware mismatch: radio {:?} != image {:?}. \
                 Nothing was written. Backup kept at {}.",
                radio_fw, image_fw, backup_path
            ));
        }
        Ok(())
    }

    fn upload(&self, pipe: &mut dyn Transport, image: &[u8], progress: Progress) -> Result<()> {
        upload(self, pipe, image, progress)
    }
}

fn tone_kind(tone: &Tone) -> &'static str {
    match tone {
        Tone::None => "",
        Tone::Ctcss(_) => "Tone",
        Tone::Dtcs(..) => "DTCS",
    }
}

/// Split a channel's tone settings into TX/RX tone words, following
/// CHIRP set_memory exactly (including Cross polarity handling).
fn channel_tones(ch: &Channel) -> Result<(Tone, Tone)> {
    let pol = ch.dtcs_polarity.as_bytes();
    let tx_rev = pol.first() == Some(&b'R');
    let rx_rev = pol.get(1) == Some(&b'R');
    let tones = match ch.tmode {
        ToneMode::None => (Tone::None, Tone::None),
        ToneMode::Tone => (Tone::Ctcss(ch.rtone_x10), Tone::None),
        ToneMode::Tsql => (Tone::Ctcss(ch.ctone_x10), Tone::Ctcss(ch.ctone_x10)),
        ToneMode::Dtcs => (
            Tone::Dtcs(ch.dtcs, tx_rev),
            Tone::Dtcs(ch.dtcs, rx_rev),
        ),
        ToneMode::Cross => {
            let (txmode, rxmode) = ch
                .cross_mode
                .split_once("->")
                .ok_or_else(|| format!("invalid cross mode {:?}", ch.cross_mode))?;
            let tx = match txmode {
                "Tone" => Tone::Ctcss(ch.rtone_x10),
                "DTCS" => Tone::Dtcs(ch.dtcs, tx_rev),
                "" => Tone::None,
                other => return err(format!("invalid cross mode {:?}", other)),
            };
            let rx = match rxmode {
                "Tone" => Tone::Ctcss(ch.ctone_x10),
                "DTCS" => Tone::Dtcs(ch.rx_dtcs, rx_rev),
                "" => Tone::None,
                other => return err(format!("invalid cross mode {:?}", other)),
            };
            (tx, rx)
        }
    };
    Ok(tones)
}

// ---------- clone protocol (port of uv5r.py helpers) ----------

fn sleep(d: Duration) {
    if !d.is_zero() {
        std::thread::sleep(d);
    }
}

/// CHIRP _do_ident: send magic byte-by-byte, expect ACK, send 0x02,
/// read ident until 0xDD (8 or 12 bytes; 12-byte idents have 0x01
/// filler bytes stripped to the canonical 8), then second ACK.
pub fn do_ident(drv: &Uv5r, pipe: &mut dyn Transport, magic: &[u8], second_ack: bool) -> Result<Vec<u8>> {
    // Deliberate small deviation from CHIRP (which only flushes on
    // port open, via pyserial): discard any stale input before each
    // ident attempt. At this point the radio should be silent, so
    // pending bytes can only be leftovers from a previous session
    // or a failed attempt — exactly what poisons the ACK read.
    pipe.flush_input();
    for byte in magic {
        pipe.write_all(&[*byte])?;
        sleep(drv.byte_delay);
    }
    let mut ack = [0u8; 1];
    pipe.read_exact(&mut ack)
        .map_err(|_| "No response from radio. Check the cable is fully seated, the radio is on, and volume is up.".to_string())?;
    if ack[0] != 0x06 {
        return err(format!(
            "Unexpected response from radio (0x{:02x}, expected ACK). Is this a UV-5R?",
            ack[0]
        ));
    }
    pipe.write_all(&[0x02])?;

    let mut response = Vec::new();
    for _ in 0..12 {
        let mut byte = [0u8; 1];
        pipe.read_exact(&mut byte)?;
        response.push(byte[0]);
        if byte[0] == 0xDD {
            break;
        }
    }
    let ident = match response.len() {
        8 => response,
        12 => {
            let mut ident = vec![response[0], response[3], response[5]];
            ident.extend_from_slice(&response[7..]);
            ident
        }
        _ => {
            return err(format!(
                "Unexpected response from radio (ident {:02x?}).",
                response
            ))
        }
    };

    if second_ack {
        pipe.write_all(&[0x06])?;
        let mut ack = [0u8; 1];
        pipe.read_exact(&mut ack)?;
        if ack[0] != 0x06 {
            return err("Radio refused clone");
        }
    }
    Ok(ident)
}

/// CHIRP _ident_radio: try each UV-5R magic, then check the blacklist
/// so a UV-5X3 / UV-5G gets directions instead of a mystery failure.
pub fn ident_radio(drv: &Uv5r, pipe: &mut dyn Transport) -> Result<Vec<u8>> {
    let mut last_error = String::new();
    for magic in [MAGIC_291, MAGIC_ORIG] {
        match do_ident(drv, pipe, magic, true) {
            Ok(ident) => return Ok(ident),
            Err(e) => {
                last_error = e;
                sleep(drv.retry_delay);
            }
        }
    }
    for (magic, reason) in IDENT_BLACKLIST {
        if do_ident(drv, pipe, magic, false).is_ok() {
            return err(format!(
                "{}. toroid v0.1 only speaks UV-5R; do not upload a UV-5R image to it.",
                reason
            ));
        }
        // No retry sleep here, matching CHIRP's blacklist loop;
        // do_ident's input flush keeps attempts from poisoning
        // each other.
    }
    err(last_error)
}

/// CHIRP _read_block: 'S' + addr + size, (ACK unless first command),
/// 'X' + addr + size header, data, then we ACK.
fn read_block(
    drv: &Uv5r,
    pipe: &mut dyn Transport,
    start: u16,
    size: u8,
    first_command: bool,
) -> Result<Vec<u8>> {
    let mut msg = vec![b'S'];
    msg.extend_from_slice(&start.to_be_bytes());
    msg.push(size);
    pipe.write_all(&msg)?;

    if !first_command {
        let mut ack = [0u8; 1];
        pipe.read_exact(&mut ack)?;
        if ack[0] != 0x06 {
            return err(format!("Radio refused to send block 0x{:04x}", start));
        }
    }
    let mut answer = [0u8; 4];
    pipe.read_exact(&mut answer)
        .map_err(|_| format!("Radio refused to send block 0x{:04x}", start))?;
    let addr = u16::from_be_bytes([answer[1], answer[2]]);
    if answer[0] != b'X' || addr != start || answer[3] != size {
        return err(format!(
            "Unknown response from radio for block 0x{:04x}: {:02x?}",
            start, answer
        ));
    }
    let mut chunk = vec![0u8; size as usize];
    pipe.read_exact(&mut chunk)
        .map_err(|_| format!("Radio sent incomplete block 0x{:04x}", start))?;
    pipe.write_all(&[0x06])?;
    sleep(drv.block_delay);
    Ok(chunk)
}

/// CHIRP _get_radio_firmware_version, including the dropped-byte
/// detection for newer radios.
fn radio_firmware_version(drv: &Uv5r, pipe: &mut dyn Transport) -> Result<(Vec<u8>, bool)> {
    // Reading a block outside the aux area first works around new
    // radios returning bad aux data otherwise.
    let _block0 = read_block(drv, pipe, 0x1E80, 0x40, true)?;
    let block1 = read_block(drv, pipe, 0x1EC0, 0x40, false)?;
    let block2 = read_block(drv, pipe, 0x1FC0, 0x40, false)?;
    let version = block1[48..62].to_vec();
    let dropped_byte = block2[15] == 0xFF;
    Ok((version, dropped_byte))
}

/// CHIRP _get_aux_data_from_radio.
fn aux_data_from_radio(
    drv: &Uv5r,
    pipe: &mut dyn Transport,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>, bool)> {
    let _block0 = read_block(drv, pipe, 0x1E80, 0x40, true)?;
    let block1 = read_block(drv, pipe, 0x1EC0, 0x40, false)?;
    let block2 = read_block(drv, pipe, 0x1F00, 0x40, false)?;
    let block3 = read_block(drv, pipe, 0x1F40, 0x40, false)?;
    let block4 = read_block(drv, pipe, 0x1F80, 0x40, false)?;
    let block5 = read_block(drv, pipe, 0x1FC0, 0x40, false)?;
    let version = block1[48..62].to_vec();
    let mut area1 = block2.clone();
    area1.extend_from_slice(&block3[0..32]);
    let area2 = block3[48..64].to_vec();
    let area3 = block4[16..64].to_vec();
    let dropped_byte = block5[15] == 0xFF;
    Ok((version, area1, area2, area3, dropped_byte))
}

/// CHIRP _do_download.
pub fn download(drv: &Uv5r, pipe: &mut dyn Transport, progress: Progress) -> Result<Vec<u8>> {
    let mut data = ident_radio(drv, pipe)?;
    let (_version, has_dropped_byte) = radio_firmware_version(drv, pipe)?;

    for i in (0..0x1800u16).step_by(0x40) {
        let block = read_block(drv, pipe, i, 0x40, false)?;
        data.extend_from_slice(&block);
        progress(data.len(), FULL_SIZE, "Downloading from radio");
    }
    if has_dropped_byte {
        for i in (0x1EC0u16..0x1FC0).step_by(0x40) {
            let block = read_block(drv, pipe, i, 0x40, false)?;
            data.extend_from_slice(&block);
            progress(data.len(), FULL_SIZE, "Downloading aux block");
        }
        // 0x10 blocks for the last stretch: 0x40 reads drop byte 0x1FCF
        // on these radios.
        for i in (0x1FC0u16..0x2000).step_by(0x10) {
            let block = read_block(drv, pipe, i, 0x10, false)?;
            data.extend_from_slice(&block);
            progress(data.len(), FULL_SIZE, "Downloading aux block");
        }
    } else {
        // Legacy radios (pre-BFB291) do not support 0x10 aux reads.
        for i in (0x1EC0u16..0x2000).step_by(0x40) {
            let block = read_block(drv, pipe, i, 0x40, false)?;
            data.extend_from_slice(&block);
            progress(data.len(), FULL_SIZE, "Downloading aux block");
        }
    }
    debug_assert_eq!(data.len(), FULL_SIZE);
    Ok(data)
}

/// CHIRP _send_block: 'X' + addr + size + data, expect ACK.
fn send_block(drv: &Uv5r, pipe: &mut dyn Transport, addr: u16, data: &[u8]) -> Result<()> {
    let mut msg = vec![b'X'];
    msg.extend_from_slice(&addr.to_be_bytes());
    msg.push(data.len() as u8);
    msg.extend_from_slice(data);
    pipe.write_all(&msg)?;
    sleep(drv.block_delay);
    let mut ack = [0u8; 1];
    pipe.read_exact(&mut ack)
        .map_err(|_| format!("Radio refused to accept block 0x{:04x}", addr))?;
    if ack[0] != 0x06 {
        return err(format!("Radio refused to accept block 0x{:04x}", addr));
    }
    Ok(())
}

/// CHIRP _do_upload, safety checks included: upper-band match,
/// original-vs-new firmware match, aux-area match gating which aux
/// ranges may be written, and the dropped-byte refusal. toroid adds
/// its backup+verify layer above this (see main.rs upload flow);
/// this function never writes before every check has passed.
pub fn upload(
    drv: &Uv5r,
    pipe: &mut dyn Transport,
    image: &[u8],
    progress: Progress,
) -> Result<()> {
    if image.len() < MAIN_END {
        return err("image is too short to upload");
    }
    let ident = ident_radio(drv, pipe)?;
    let radio_upper = ident[3];
    let image_upper = image[3];
    // 220 MHz variant check (CHIRP vhf_220_radio == 0x02).
    if (image_upper == 0x02 || radio_upper == 0x02) && image_upper != radio_upper {
        return err("Image not supported by radio (band variant mismatch)");
    }

    let image_version = firmware_tag(image).unwrap_or(&[]).to_vec();
    let (radio_version, aux_r1, aux_r2, aux_r3, has_dropped_byte) =
        aux_data_from_radio(drv, pipe)?;

    let radio_is_orig = is_orig_firmware(&radio_version)?;
    let image_is_orig = if image_version.is_empty() {
        // Old image without aux block: CHIRP would fail parsing the
        // version; refuse plainly instead.
        return err(
            "Image has no firmware tag (old-style image). Download from \
             the radio first, edit that image, then upload.",
        );
    } else {
        is_orig_firmware(&image_version)?
    };
    if image_is_orig != radio_is_orig {
        return err("Image not supported by radio (firmware generation mismatch)");
    }

    // Aux areas of the image (file offsets) vs the radio's.
    let aux_i1 = image.get(0x1848..0x18A8).unwrap_or(&[]);
    let aux_i2 = image.get(0x18B8..0x18C8).unwrap_or(&[]);
    let aux_i3 = image.get(0x18D8..0x1908).unwrap_or(&[]);
    let aux_matched = aux_i1 == aux_r1.as_slice()
        && aux_i2 == aux_r2.as_slice()
        && aux_i3 == aux_r3.as_slice();

    if has_dropped_byte && !aux_matched {
        return err(
            "Image not supported by radio. You must:\n\
             1. Download from radio.\n\
             2. Make changes.\n\
             3. Upload back to same radio.",
        );
    }

    // Ranges CHIRP writes by default. Gaps are deliberate: those
    // bytes are calibration/identity the radio owns.
    let ranges_main: &[(usize, usize)] = &[
        (0x0008, 0x0CF8),
        (0x0D08, 0x0DF8),
        (0x0E08, 0x1808),
    ];
    let ranges_aux: &[(usize, usize)] = if image_is_orig {
        &[(0x1EE0, 0x1EF0), (0x1FC0, 0x1FE0)]
    } else if has_dropped_byte || aux_matched {
        &[(0x1EC0, 0x2000)]
    } else {
        &[
            (0x1EE0, 0x1EF0),
            (0x1F60, 0x1F70),
            (0x1F80, 0x1F90),
            (0x1FC0, 0x1FD0),
        ]
    };

    let total: usize = ranges_main.iter().map(|(a, b)| b - a).sum::<usize>()
        + ranges_aux.iter().map(|(a, b)| b - a).sum::<usize>();
    let mut done = 0usize;
    for (start, end) in ranges_main {
        let mut i = *start;
        while i < *end {
            send_block(drv, pipe, (i - 0x08) as u16, &image[i..i + 0x10])?;
            done += 0x10;
            progress(done, total, "Uploading to radio");
            i += 0x10;
        }
    }
    if image.len() == MAIN_END {
        // Old image, no aux block. (Unreachable given the firmware
        // tag check above, kept to mirror CHIRP.)
        return Ok(());
    }
    for (start, end) in ranges_aux {
        let mut i = *start;
        while i < *end {
            let addr = MAIN_END + (i - 0x1EC0);
            let block = image
                .get(addr..addr + 0x10)
                .ok_or("image too short for aux block")?;
            send_block(drv, pipe, i as u16, block)?;
            done += 0x10;
            progress(done, total, "Uploading aux block");
            i += 0x10;
        }
    }
    Ok(())
}
