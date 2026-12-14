//! Xindalong UV-K5 / Quansheng UV-K5 family driver — a Rust port of
//! CHIRP's `chirp/drivers/uvk5.py` plus its egzumer extension
//! (`uvk5_egzumer.py`, in official CHIRP) and the F4HWN project's
//! dedicated CHIRP driver (`uvk5_egzumer_f4hwn_ver_4_3_0.py`),
//! GPL-3.0-or-later. Original CHIRP driver: Copyright 2023 Jacek
//! Lipkowski <sq5bpf@lipkowski.org> (UV-K5), Copyright 2025
//! Thibaut Berg (UV-K1), egzumer adaptation by EGZUMER and JOC2,
//! F4HWN re-adaptation by JOC2, based on template.py Copyright
//! 2012 Dan Smith <dsmith@danplanet.com>. See NOTICE.
//!
//! Jon's radio is a Xindalong UV-K5, a clone of the Quansheng UV-K5.
//! CHIRP has no Xindalong entry; its uvk5.py covers the Quansheng
//! UV-K5/K1, the OSFW custom firmware, restricted (unsupported
//! custom firmware) radios, and the Retevis RA79 / MaxTalker TK-6
//! clones. This driver follows CHIRP's variant classes exactly:
//!
//!   - Stock firmware (UVK5Radio, also RA79/TK-6): full read/write.
//!   - OSFW-bd90ca3 (OSFWUVK5Radio): full read/write, expanded
//!     band limits.
//!   - UV-K1 firmware 7.03.x (UVK1Radio): read/write of channels
//!     (CHIRP disables settings editing there; toroid does not edit
//!     settings on any variant yet, so nothing changes).
//!   - Egzumer custom firmware (UVK5RadioEgzumer, hello string
//!     "EGZUMER ..."): full read/write, with egzumer's channel
//!     encoding differences (below). Jon's Xindalong runs this.
//!   - F4HWN v4.x custom firmware (hello string "F4HWN v4...."):
//!     full read/write. F4HWN is an egzumer descendant for the
//!     same V1 (DP32G030) hardware; its dedicated CHIRP driver
//!     (v4.3.0, for firmware v4.3) and the v4.3 firmware source
//!     were compared against egzumer's map — see the F4HWN notes
//!     below. Only v4.x is approved: F4HWN v5+ targets the
//!     UV-K1 / UV-K5 V3 (PY32F071) with a different memory map,
//!     and pre-v4 F4HWN encodings were not verified, so both stay
//!     restricted. Added in 0.2.1; hardware-verified on F4HWN
//!     v4.3 Bandscope (Xindalong UV-K5 V1, bootloader 2.00.06).
//!   - Anything else (UVK5RestrictedRadio — losehu, F4HWN v5+,
//!     other custom firmware): download-only. CHIRP reads the
//!     image but refuses memory edits and upload; toroid does
//!     the same.
//!
//! Variant detection is by the firmware string in the hello reply,
//! exactly CHIRP's k5_approve_firmware checks. The string is stored
//! in the .img metadata trailer (uvk5_firmware) on download, as
//! CHIRP does, because it exists nowhere in the EEPROM. Upload
//! refuses when the image carries no firmware identity, when it
//! does not match the radio that just answered hello, or when the
//! firmware is restricted — zero blocks written in every case.
//!
//! Memory map (EEPROM offsets, MEM_FORMAT in uvk5.py):
//!   0x0000  channel[214] 16 bytes each (200 memories + 14 VFOs;
//!           toroid edits the 200, VFO bytes preserved)
//!   0x0D60  channel_attributes[200], 1 byte each
//!   0x0E40  FM broadcast memories, settings, DTMF, scan-list and
//!           lock settings (not modeled, preserved byte-for-byte)
//!   0x0F50  channelname[200], 16 bytes each (10-char name)
//!   0x1C00  DTMF contacts (preserved)
//!   0x1D00  end of the region CHIRP writes (PROG_SIZE); calibration
//!           and battery data above it are never written
//!   0x2000  end of EEPROM (MEM_SIZE)
//!
//! Channel struct (16 bytes), bitfields MSB-first as CHIRP bitwise:
//!   ul32 freq (/10 Hz), ul32 offset, u8 rxcode, u8 txcode,
//!   u8 txcodeflag:4, rxcodeflag:4,
//!   u8 unk:3, enable_am:1, unk:1, is_in_scanlist:1, shift:2,
//!   u8 unk:3, bclo:1, txpower:2, bandwidth:1, freq_reverse:1,
//!   u8 unk:5, dtmf_pttid:2, dtmf_decode:1,
//!   u8 step, u8 scrambler
//! Attribute byte: is_scanlist1:1, is_scanlist2:1, compander:2,
//!   is_free:1, band:3.
//!
//! Egzumer keeps that layout and addresses (channels 0x0000,
//! attributes 0x0D60, settings 0x0E40.., names 0x0F50, DTMF
//! contacts 0x1C00, calibration 0x1E00..) and changes only:
//!   - byte 0x0B is modulation:4, shift:4 — modulation 0 FM,
//!     1 AM, 2 USB (SSB demod), combined with the bandwidth bit
//!     for FM/NFM/AM/NAM/USB; shift values are unchanged. (For
//!     FM/AM this coincides with stock's enable_am bit.)
//!   - byte 0x0D is unk:4, dtmf_pttid:3, dtmf_decode:1 — PTT-ID
//!     gains value 4 (Apollo Quindar).
//!   - the step byte indexes egzumer's 24-entry step list (the
//!     first six entries match stock, then 8.33, 0.01, ... kHz).
//!   - attribute band indexes egzumer's band table, wide-RX or
//!     standard per the ENABLE_WIDE_RX build-option bit the
//!     firmware writes at 0x1FF1 (never written by toroid).
//!   - egzumer settings live in the same settings region
//!     (scan-list defaults/priority at 0x0F18, flock/AM-fix/etc.
//!     at 0x0F40); toroid does not model settings on any variant,
//!     so they ride through byte-for-byte in the image, and
//!     calibration/build options above PROG_SIZE are never
//!     written. Compander (attribute bits) is likewise preserved
//!     unmodeled, as on stock.
//!
//! F4HWN v4.x keeps the same addresses again (verified against
//! its CHIRP driver v4.3.0 MEM_FORMAT and the v4.3 firmware
//! source: settings.c / radio.c / frequencies.c). Identical to
//! egzumer: channel struct layout, 10-char names at 0x0F50,
//! modulation byte (0 FM, 1 AM, 2 USB; BYP/RAW values 3/4 exist
//! only in ENABLE_BYP_RAW_DEMODULATORS builds, off in the
//! Bandscope edition, and are not modeled — as in CHIRP),
//! 3-bit PTT-ID with Apollo Quindar, the same 24-entry tuning
//! step table, the same band tables keyed off the same
//! ENABLE_WIDE_RX build-option bit at 0x1FF1, DTMF contacts at
//! 0x1C00, calibration at 0x1E00, PROG_SIZE 0x1D00 (the F4HWN
//! CHIRP driver also writes only 0x0000..PROG_SIZE with its
//! default upload_calibration=False). Different from egzumer:
//!   - byte 0x0C is unk:1, tx_lock:1, bclo:1, txpower:3,
//!     bandwidth:1, freq_reverse:1 — power gains USER/LOW1-5/
//!     MID/HIGH (0-7), BCLO moves from bit 4 to bit 5, and
//!     bit 6 is a per-channel TX lock. Toroid's three power
//!     levels map High=7, Med=6 (MID 2W), Low=5 (LOW5 1W) when
//!     a channel is written fresh or its power actually changes;
//!     rewriting a live channel at the same coarse level
//!     preserves its exact 3 power bits, so USER/LOW1-4 channels
//!     round-trip byte-identical.
//!   - attribute byte is scanlistx:3, compander:2, band:3 —
//!     a third scan list (bitmask 1/2/4), compander shifts to
//!     bits 4-3, and there is no is_free bit (empty is freq
//!     0/0xFFFFFFFF only, as in the F4HWN CHIRP driver).
//!   - settings semantics differ inside the same region (third
//!     scan list at 0x0F18, extended flock list at 0x0F40,
//!     key-lock packing at 0x0E74, F4HWN's own settings at
//!     0x1FF2.. above PROG_SIZE, spectrum state at 0x1FF3);
//!     toroid models no settings on any variant, so they are
//!     preserved byte-for-byte, and nothing at/above 0x1D00 —
//!     calibration, build options, F4HWN settings — is ever
//!     written. The scrambler byte keeps its egzumer position;
//!     F4HWN firmware ignores it (scramble is disabled there),
//!     and toroid preserves/models it as on egzumer.
//!
//! Cross-variant policy: because the egzumer and F4HWN maps
//! differ in modeled bits (power/BCLO/TX-lock, attribute byte)
//! and in unmodeled settings semantics, an egzumer image must
//! NOT upload to an F4HWN radio or vice versa. The exact
//! firmware-string identity gate already refuses every
//! cross-variant (and cross-version) upload with zero blocks
//! written; that stays. Migration is by CSV: download from the
//! F4HWN radio, import the CSV into that image, upload it back.
//!
//! Clone protocol (38400 8N1): packets are
//!   AB CD <len> 00 | xor(data + crc16-xmodem-le) | DC BA
//! with a 16-byte repeating XOR table. Hello (0x1405...) returns
//! the firmware string; readmem 0x1B05, writemem 0x1D05 (ack
//! 0x1E05), reset 0xDD05. Like CHIRP, toroid does not verify the
//! reply CRC (the footer check is CHIRP's); the request CRC is
//! computed exactly as CHIRP's checksum.crc16_xmodem.

use super::{metadata_field, Driver, Progress, Transport};
use crate::channel::{Channel, Duplex, Mode, Power, ToneMode, TONES_X10};
use crate::{err, Result};

pub const CHANNELS: usize = 200;
pub const MEM_SIZE: usize = 0x2000;
pub const PROG_SIZE: usize = 0x1D00;
pub const MEM_BLOCK: usize = 0x80;
const ATTR_BASE: usize = 0x0D60;
const NAME_BASE: usize = 0x0F50;

/// CHIRP chirp_common.DTCS_CODES (104 codes; note: no 645 — that is
/// a UV-5R addition, and the index in this table is what the radio
/// stores, so the tables must not be shared).
pub const DTCS_CODES: &[u16] = &[
    23, 25, 26, 31, 32, 36, 43, 47, 51, 53, 54, 65, 71, 72, 73, 74, 114, 115, 116, 122, 125, 131,
    132, 134, 143, 145, 152, 155, 156, 162, 165, 172, 174, 205, 212, 223, 225, 226, 243, 244, 245,
    246, 251, 252, 255, 261, 263, 265, 266, 271, 274, 306, 311, 315, 325, 331, 332, 343, 346, 351,
    356, 364, 365, 371, 411, 412, 413, 423, 431, 432, 445, 446, 452, 454, 455, 462, 464, 465, 466,
    503, 506, 516, 523, 526, 532, 546, 565, 606, 612, 624, 627, 631, 632, 654, 662, 664, 703, 712,
    723, 731, 732, 734, 743, 754,
];

/// Tuning steps (kHz x100), CHIRP _steps.
pub const STEPS_X100: &[u32] = &[250, 500, 625, 1000, 1250, 2500];

/// Egzumer/F4HWN tuning steps (kHz x100), their CHIRP drivers'
/// _steps/STEPS (identical lists):
/// 2.5, 5, 6.25, 10, 12.5, 25, 8.33, 0.01, 0.05, 0.1, 0.25, 0.5,
/// 1, 1.25, 9, 15, 20, 30, 50, 100, 125, 200, 250, 500 kHz.
/// The first six match stock, so CSV steps 5.00/25.00 encode the
/// same index on both.
pub const STEPS_EGZUMER_X100: &[u32] = &[
    250, 500, 625, 1000, 1250, 2500, 833, 1, 5, 10, 25, 50, 100, 125, 900, 1500, 2000, 3000,
    5000, 10000, 12500, 20000, 25000, 50000,
];

/// Bands the radio's channel-attribute band index refers to.
/// CHIRP's get_features advertises BANDS_NOLIMITS and its
/// set_memory (via a long-standing quirk) bands channels with the
/// no-limits table too; toroid validates against the same table so
/// channels CHIRP accepts are accepted here. Actual TX permission
/// is the radio firmware's flock/lock settings, preserved as-is.
const BANDS_NOLIMITS: &[(u64, u64)] = &[
    (18_000_000, 76_000_000),
    (108_000_000, 136_999_900),
    (137_000_000, 173_999_900),
    (174_000_000, 349_999_900),
    (350_000_000, 399_999_900),
    (400_000_000, 469_999_900),
    (470_000_000, 1_300_000_000),
];

/// CHIRP _find_band with nolimits (incl. its below-50MHz quirk).
pub fn find_band(hz: u64) -> Option<u8> {
    if hz < 50_000_000 && hz >= 18_000_000 {
        return Some(1);
    }
    BANDS_NOLIMITS
        .iter()
        .position(|(lo, hi)| hz >= *lo && hz <= *hi)
        .map(|i| i as u8)
}

/// Egzumer/F4HWN band tables (their CHIRP drivers' BANDS_WIDE /
/// BANDS_STANDARD, MHz ranges as Hz). Which one applies is the
/// firmware's ENABLE_WIDE_RX build option, recorded by the
/// firmware itself at EEPROM 0x1FF1 bit 1.
const BANDS_EGZUMER_WIDE: &[(u64, u64)] = &[
    (18_000_000, 108_000_000),
    (108_000_000, 136_999_900),
    (137_000_000, 173_999_900),
    (174_000_000, 349_999_900),
    (350_000_000, 399_999_900),
    (400_000_000, 469_999_900),
    (470_000_000, 1_300_000_000),
];
const BANDS_EGZUMER_STANDARD: &[(u64, u64)] = &[
    (50_000_000, 76_000_000),
    (108_000_000, 136_999_900),
    (137_000_000, 173_999_900),
    (174_000_000, 349_999_900),
    (350_000_000, 399_999_900),
    (400_000_000, 469_999_900),
    (470_000_000, 600_000_000),
];

/// Egzumer/F4HWN _find_band: first table entry containing the
/// frequency (so exactly 108.000 MHz is band 0 on wide builds,
/// as in CHIRP's dict-order scan).
pub fn find_band_egzumer(hz: u64, wide_rx: bool) -> Option<u8> {
    let bands = if wide_rx {
        BANDS_EGZUMER_WIDE
    } else {
        BANDS_EGZUMER_STANDARD
    };
    bands
        .iter()
        .position(|(lo, hi)| hz >= *lo && hz <= *hi)
        .map(|i| i as u8)
}

/// ENABLE_WIDE_RX build-option bit in an egzumer/F4HWN image
/// (BUILD_OPTIONS at 0x1FF0; second byte, bit 1 — the F4HWN
/// firmware writes it in the same place, settings.c
/// SETTINGS_WriteBuildOptions). CHIRP defaults to wide when it
/// has no image; toroid images are full EEPROM dumps, so a
/// short image simply reads as not-wide.
fn egzumer_wide_rx(image: &[u8]) -> bool {
    image.get(0x1FF1).map(|b| b & 0x02 != 0).unwrap_or(false)
}

/// Which of CHIRP's uvk5.py variant classes a firmware string
/// belongs to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Variant {
    /// UVK5Radio / RA79Radio / MaxTalkerTK6 (stock OEM firmware)
    Stock,
    /// OSFWUVK5Radio
    Osfw,
    /// UVK1Radio
    UvK1,
    /// UVK5RadioEgzumer: egzumer custom firmware, full read/write
    /// with egzumer channel encoding.
    Egzumer,
    /// F4HWN v4.x custom firmware (egzumer descendant, V1
    /// hardware): full read/write with F4HWN channel encoding.
    /// Its CHIRP driver reuses the UVK5RadioEgzumer class name.
    F4hwn,
    /// UVK5RestrictedRadio: unsupported (custom) firmware,
    /// download-only.
    Restricted,
}

impl Variant {
    pub fn label(&self) -> &'static str {
        match self {
            Variant::Stock => "stock UV-K5 firmware",
            Variant::Osfw => "OSFW custom firmware",
            Variant::UvK1 => "UV-K1 firmware",
            Variant::Egzumer => "egzumer custom firmware",
            Variant::F4hwn => "F4HWN custom firmware",
            Variant::Restricted => "unsupported firmware (download-only)",
        }
    }
    /// CHIRP class name, for the .img metadata trailer.
    pub fn rclass(&self) -> &'static str {
        match self {
            Variant::Stock => "UVK5Radio",
            Variant::Osfw => "OSFWUVK5Radio",
            Variant::UvK1 => "UVK1Radio",
            // The F4HWN CHIRP driver class is also named
            // UVK5RadioEgzumer; the variant tag distinguishes.
            Variant::Egzumer | Variant::F4hwn => "UVK5RadioEgzumer",
            Variant::Restricted => "UVK5RestrictedRadio",
        }
    }
    pub fn variant_tag(&self) -> &'static str {
        match self {
            Variant::Osfw => "OSFW",
            Variant::Egzumer => "egzumer",
            Variant::F4hwn => "f4hwn",
            Variant::Restricted => "unsupported",
            _ => "",
        }
    }
}

impl Variant {
    /// Egzumer-family encoding (modulation byte, 3-bit PTT-ID,
    /// 24-entry steps, egzumer band tables): egzumer itself and
    /// its F4HWN descendant.
    pub fn egzumer_family(&self) -> bool {
        matches!(self, Variant::Egzumer | Variant::F4hwn)
    }
}

/// CHIRP's k5_approve_firmware checks, class by class, plus
/// toroid's F4HWN v4.x approval. Order matters only for strings
/// that could match two classes; none do.
pub fn classify_firmware(firmware: &str) -> Variant {
    // UVK5RadioEgzumer: CHIRP's egzumer driver approves exactly
    // the "EGZUMER " hello prefix (e.g. "EGZUMER v0.22").
    if firmware.starts_with("EGZUMER ") {
        return Variant::Egzumer;
    }
    // F4HWN: approve the v4.x line only ("F4HWN v4.3" hello).
    // That is the V1-hardware egzumer descendant whose map was
    // verified against its v4.3.0 CHIRP driver. F4HWN v5+ is
    // UV-K1/UV-K5 V3 firmware with a different memory map, and
    // pre-v4 encodings are unverified; both stay restricted.
    if firmware.starts_with("F4HWN v4.") {
        return Variant::F4hwn;
    }
    // OSFWUVK5Radio: exactly one approved build.
    if firmware == "OSFW-bd90ca3" {
        return Variant::Osfw;
    }
    // UVK5Radio approved OEM prefixes (RA79/TK-6 inherit these).
    const STOCK_PREFIXES: &[&str] = &[
        "k5_2.01.", "app_2.01.", "2.01.", "3.00.", "4.00.", "k5_4.00.", "5.00.", "7.00.", "7.01.",
        // "oneofeeleven" user-built firmwares, reported working
        // with the base driver.
        "1o11",
        // OEM, newer than the originals (late 2025).
        "1.02.",
    ];
    if STOCK_PREFIXES.iter().any(|p| firmware.starts_with(p)) {
        return Variant::Stock;
    }
    // UVK1Radio: 7.03.x only, deliberately narrow.
    if firmware.starts_with("7.03.") {
        return Variant::UvK1;
    }
    Variant::Restricted
}

#[derive(Debug, Clone, Default)]
pub struct Uvk5;

impl Uvk5 {
    pub fn new() -> Self {
        Uvk5
    }
    /// Firmware recorded in an image's metadata trailer, if any.
    pub fn firmware_of(image: &[u8]) -> Option<String> {
        metadata_field(image, "uvk5_firmware")
    }
    /// Variant an image belongs to, from its recorded firmware.
    /// No identity reads as stock encoding (CHIRP's base driver
    /// is the detecting class); upload still refuses identity-
    /// less images outright, so this only affects local editing
    /// of a trailer-less dump, never what reaches a radio.
    pub fn variant_of(image: &[u8]) -> Variant {
        Self::firmware_of(image)
            .map(|fw| classify_firmware(&fw))
            .unwrap_or(Variant::Stock)
    }
}

// ---------- channel codec ----------

fn channel_offset(number: usize) -> Result<(usize, usize, usize)> {
    if !(1..=CHANNELS).contains(&number) {
        return err(format!("channel {} out of range 1-{}", number, CHANNELS));
    }
    let i = number - 1;
    Ok((i * 16, ATTR_BASE + i, NAME_BASE + i * 16))
}

enum Tone {
    None,
    Ctcss(u32),
    Dtcs(u16, bool),
}

/// CHIRP _get_tone: flag 0 none, 1 CTCSS index, 2 DTCS index,
/// 3 DTCS index reversed. Out-of-range index reads as no tone.
fn tone_decode(flag: u8, code: u8) -> Tone {
    match flag {
        1 => match TONES_X10.get(code as usize) {
            Some(t) => Tone::Ctcss(*t),
            None => Tone::None,
        },
        2 | 3 => match DTCS_CODES.get(code as usize) {
            Some(c) => Tone::Dtcs(*c, flag == 3),
            None => Tone::None,
        },
        _ => Tone::None,
    }
}

fn tone_encode(tone: &Tone) -> Result<(u8, u8)> {
    match tone {
        Tone::None => Ok((0, 0)),
        Tone::Ctcss(x10) => match TONES_X10.iter().position(|t| t == x10) {
            Some(i) => Ok((1, i as u8)),
            None => err(format!(
                "CTCSS tone {}.{} Hz is not a standard tone",
                x10 / 10,
                x10 % 10
            )),
        },
        Tone::Dtcs(code, reversed) => match DTCS_CODES.iter().position(|c| c == code) {
            Some(i) => Ok((if *reversed { 3 } else { 2 }, i as u8)),
            None => err(format!("DTCS code {} is not a valid code", code)),
        },
    }
}

fn tone_kind(tone: &Tone) -> &'static str {
    match tone {
        Tone::None => "",
        Tone::Ctcss(_) => "Tone",
        Tone::Dtcs(..) => "DTCS",
    }
}

/// Split a channel's tone settings into TX/RX tones
/// (chirp_common.split_tone_encode).
fn channel_tones(ch: &Channel) -> Result<(Tone, Tone)> {
    let pol = ch.dtcs_polarity.as_bytes();
    let tx_rev = pol.first() == Some(&b'R');
    let rx_rev = pol.get(1) == Some(&b'R');
    Ok(match ch.tmode {
        ToneMode::None => (Tone::None, Tone::None),
        ToneMode::Tone => (Tone::Ctcss(ch.rtone_x10), Tone::None),
        ToneMode::Tsql => (Tone::Ctcss(ch.ctone_x10), Tone::Ctcss(ch.ctone_x10)),
        ToneMode::Dtcs => (Tone::Dtcs(ch.dtcs, tx_rev), Tone::Dtcs(ch.dtcs, rx_rev)),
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
    })
}

impl Driver for Uvk5 {
    fn id(&self) -> &'static str {
        "uvk5"
    }
    fn vendor(&self) -> &'static str {
        "Quansheng"
    }
    fn model(&self) -> &'static str {
        "UV-K5"
    }
    fn display_name(&self) -> String {
        "Xindalong UV-K5 / Quansheng UV-K5".to_string()
    }
    fn channel_count(&self) -> usize {
        CHANNELS
    }
    fn first_channel(&self) -> usize {
        1
    }
    fn baud_rate(&self) -> u32 {
        38400
    }
    fn max_name_len(&self) -> usize {
        10
    }
    fn modes(&self) -> &'static [&'static str] {
        // USB is egzumer/F4HWN-only; the backend load result
        // trims it for other images, set_channel refuses it there.
        &["FM", "NFM", "AM", "NAM", "USB"]
    }
    fn power_levels(&self) -> &'static [&'static str] {
        &["High", "Med", "Low"]
    }
    fn power_watts(&self, power: Power) -> &'static str {
        // CHIRP UVK5_POWER_LEVELS: Low 1.5W, Med 3W, High 5W.
        match power {
            Power::High => "5.0W",
            Power::Medium => "3.0W",
            Power::Low => "1.5W",
        }
    }
    fn has_skip(&self) -> bool {
        false
    }

    fn get_channel(&self, image: &[u8], number: usize) -> Result<Channel> {
        let (mem_off, attr_off, name_off) = channel_offset(number)?;
        let mem = image
            .get(mem_off..mem_off + 16)
            .ok_or("image too short for channel data")?;
        let attr = *image.get(attr_off).ok_or("image too short for channel attributes")?;
        let nam = image
            .get(name_off..name_off + 16)
            .ok_or("image too short for channel names")?;

        let variant = Self::variant_of(image);
        let f4hwn = variant == Variant::F4hwn;
        let mut ch = Channel::empty(number);
        ch.tuning_step_x100 = 250;
        let freq_raw = u32::from_le_bytes([mem[0], mem[1], mem[2], mem[3]]);
        // F4HWN has no is_free attribute bit (bit 3 is compander
        // there); empty is the frequency alone, as in its CHIRP
        // driver.
        let is_free = !f4hwn && attr & 0x08 != 0;
        if is_free || freq_raw == 0xFFFF_FFFF || freq_raw == 0 {
            return Ok(ch);
        }
        ch.empty = false;
        // Stored frequency is exact (CHIRP additionally rounds
        // airband values to 8.33 kHz channels on decode; toroid
        // keeps the stored value so an unmodified image round-trips
        // byte-identical).
        ch.freq_hz = freq_raw as u64 * 10;
        let offset_raw = u32::from_le_bytes([mem[4], mem[5], mem[6], mem[7]]);
        ch.offset_hz = offset_raw as u64 * 10;
        let shift = mem[11] & 0x03;
        if ch.offset_hz == 0 {
            ch.duplex = Duplex::Simplex;
        } else if shift == 0b10 {
            if freq_raw == offset_raw {
                // TX disabled is faked as tx = 0 MHz.
                ch.duplex = Duplex::Off;
                ch.offset_hz = 0;
            } else {
                ch.duplex = Duplex::Minus;
            }
        } else if shift == 0b01 {
            ch.duplex = Duplex::Plus;
        } else {
            ch.duplex = Duplex::Simplex;
            ch.offset_hz = 0;
        }

        // Name: latin-1 bytes, ends at NUL or 0xFF, trailing space
        // trimmed (CHIRP _decode_name).
        let end = nam
            .iter()
            .position(|b| *b == 0x00 || *b == 0xFF)
            .unwrap_or(nam.len());
        ch.name = nam[..end]
            .iter()
            .map(|b| *b as char)
            .collect::<String>()
            .trim_end()
            .to_string();

        let tx = tone_decode(mem[10] >> 4, mem[9]);
        let rx = tone_decode(mem[10] & 0x0F, mem[8]);
        let mut pol = ['N', 'N'];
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
        let (txmode, rxmode) = (tone_kind(&tx), tone_kind(&rx));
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

        let egzumer = variant.egzumer_family();
        let bandwidth = mem[12] & 0x02 != 0;
        ch.mode = if egzumer {
            // modulation:4 — 0 FM, 1 AM, 2 USB; bandwidth picks
            // the narrow variant (USB is always narrow in the
            // egzumer/F4HWN CHIRP drivers). Unknown modulation
            // reads as FM, as CHIRP does.
            match (mem[11] >> 4, bandwidth) {
                (1, true) => Mode::Nam,
                (1, false) => Mode::Am,
                (2, _) => Mode::Usb,
                (0, true) => Mode::Nfm,
                _ => Mode::Fm,
            }
        } else {
            let enable_am = mem[11] & 0x10 != 0;
            match (enable_am, bandwidth) {
                (true, true) => Mode::Nam,
                (true, false) => Mode::Am,
                (false, true) => Mode::Nfm,
                (false, false) => Mode::Fm,
            }
        };
        if f4hwn {
            // Byte 0x0C: unk:1, tx_lock:1, bclo:1, txpower:3,
            // bandwidth:1, freq_reverse:1. Power 7 HIGH, 6 MID,
            // 5 LOW5 .. 1 LOW1, 0 USER; toroid's three levels
            // read 7/6 as High/Med and everything below as Low
            // (exact bits preserved on rewrite, see set_channel).
            ch.tx_lock = mem[12] & 0x40 != 0;
            ch.bcl = mem[12] & 0x20 != 0;
            ch.power = match (mem[12] >> 2) & 0x07 {
                0b111 => Power::High,
                0b110 => Power::Medium,
                _ => Power::Low,
            };
        } else {
            ch.bcl = mem[12] & 0x10 != 0;
            ch.power = match (mem[12] >> 2) & 0x03 {
                0b10 => Power::High,
                0b01 => Power::Medium,
                _ => Power::Low,
            };
        }
        ch.frev = mem[12] & 0x01 != 0;
        // Egzumer/F4HWN PTT-ID is 3 bits (adds 4 Apollo
        // Quindar); stock is 2 bits in the same position.
        ch.pttid = if egzumer {
            (mem[13] >> 1) & 0x07
        } else {
            (mem[13] >> 1) & 0x03
        };
        ch.dtmf_decode = mem[13] & 0x01 != 0;
        let steps = if egzumer { STEPS_EGZUMER_X100 } else { STEPS_X100 };
        ch.tuning_step_x100 = steps.get(mem[14] as usize).copied().unwrap_or(250);
        let scrambler = mem[15] & 0x0F;
        ch.scrambler = if (scrambler as usize) <= 10 { scrambler } else { 0 };
        ch.scanlists = if f4hwn {
            // scanlistx:3 bitmask — 1 list 1, 2 list 2, 4 list 3.
            (attr >> 5) & 0x07
        } else {
            match (attr & 0x80 != 0, attr & 0x40 != 0) {
                (true, true) => 3,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 0,
            }
        };
        Ok(ch)
    }

    fn set_channel(&self, image: &mut [u8], ch: &Channel) -> Result<()> {
        let (mem_off, attr_off, name_off) = channel_offset(ch.number)?;
        if image.len() < MEM_SIZE {
            return err("image too short for UV-K5 channel data (expected a 0x2000-byte EEPROM dump)");
        }
        // Restricted firmware images are read-only, as in CHIRP
        // (UVK5RestrictedRadio.set_memory raises). Egzumer and
        // F4HWN images are editable with their own encodings.
        let variant = Self::variant_of(image);
        let egzumer = variant.egzumer_family();
        let f4hwn = variant == Variant::F4hwn;
        if variant == Variant::Restricted {
            let fw = Self::firmware_of(image).unwrap_or_default();
            return err(format!(
                "image firmware {:?} is unsupported (custom firmware): \
                 download-only, memories are read-only. toroid will not \
                 edit or upload it, exactly as CHIRP refuses.",
                fw
            ));
        }
        if ch.empty {
            image[mem_off..mem_off + 16].fill(0xFF);
            image[name_off..name_off + 16].fill(0xFF);
            // Compander bits are unmodeled and preserved (CHIRP
            // zeroes them). Stock/egzumer: scanlists off, is_free,
            // band 0x7. F4HWN (its CHIRP set_memory): scanlistx
            // 0x7, band 0x7 — 0xFF before compander preservation.
            image[attr_off] = if f4hwn {
                (image[attr_off] & 0x18) | 0xE7
            } else {
                (image[attr_off] & 0x30) | 0x0F
            };
            return Ok(());
        }

        // Validate before touching a byte.
        if ch.freq_hz % 10 != 0 || ch.offset_hz % 10 != 0 {
            return err(format!(
                "channel {}: frequency/offset must be a multiple of 10 Hz",
                ch.number
            ));
        }
        let band_of = |hz: u64| {
            if egzumer {
                find_band_egzumer(hz, egzumer_wide_rx(image))
            } else {
                find_band(hz)
            }
        };
        let band = band_of(ch.freq_hz).ok_or_else(|| {
            format!(
                "channel {}: {:.6} MHz is outside the UV-K5 bands",
                ch.number,
                ch.freq_hz as f64 / 1e6
            )
        })?;
        match ch.duplex {
            Duplex::Split => {
                return err(format!(
                    "channel {}: split duplex does not exist on the UV-K5 (use + / - offset, or off)",
                    ch.number
                ))
            }
            Duplex::Minus | Duplex::Plus => {
                let tx = ch.duplex.tx_freq(ch.freq_hz, ch.offset_hz).unwrap_or(0);
                if band_of(tx).is_none() {
                    return err(format!(
                        "channel {}: transmit frequency {:.6} MHz is outside the UV-K5 bands",
                        ch.number,
                        tx as f64 / 1e6
                    ));
                }
            }
            _ => {}
        }
        if ch.mode == Mode::Usb && !egzumer {
            return err(format!(
                "channel {}: USB mode exists only on egzumer/F4HWN firmware",
                ch.number
            ));
        }
        if ch.name.chars().count() > 10 {
            return err(format!(
                "channel {}: name {:?} is longer than 10 characters",
                ch.number, ch.name
            ));
        }
        for c in ch.name.chars() {
            if !('\u{20}'..='\u{7e}').contains(&c) && !('\u{a0}'..='\u{ff}').contains(&c) {
                return err(format!(
                    "channel {}: character {:?} is not in the UV-K5 charset (printable ASCII)",
                    ch.number, c
                ));
            }
        }
        let pttid_max = if egzumer { 4 } else { 3 };
        if ch.pttid > pttid_max {
            return err(format!("channel {}: PTT-ID timing out of range", ch.number));
        }
        if ch.scrambler > 10 {
            return err(format!("channel {}: scrambler out of range (off, 1-10)", ch.number));
        }
        let scanlists_max = if f4hwn { 7 } else { 3 };
        if ch.scanlists > scanlists_max {
            return err(format!("channel {}: scan lists out of range", ch.number));
        }
        let steps = if egzumer { STEPS_EGZUMER_X100 } else { STEPS_X100 };
        let step_index = steps
            .iter()
            .position(|s| *s == ch.tuning_step_x100)
            .ok_or_else(|| {
                format!(
                    "channel {}: tuning step {}.{:02} kHz is not one the {} stores",
                    ch.number,
                    ch.tuning_step_x100 / 100,
                    ch.tuning_step_x100 % 100,
                    if egzumer { "egzumer/F4HWN firmware" } else { "UV-K5" }
                )
            })? as u8;
        let (tx_tone, rx_tone) = channel_tones(ch)?;
        let (txflag, txcode) = tone_encode(&tx_tone)?;
        let (rxflag, rxcode) = tone_encode(&rx_tone)?;

        // Start from the existing bytes when overwriting a live
        // channel so unmodeled bits survive (CHIRP's SAVE_MASK_*
        // bits); start from zero for a fresh channel, as CHIRP does.
        let was_blank = image[mem_off] == 0xFF
            || u32::from_le_bytes([
                image[mem_off],
                image[mem_off + 1],
                image[mem_off + 2],
                image[mem_off + 3],
            ]) == 0;
        let mut mem = [0u8; 16];
        if !was_blank {
            mem.copy_from_slice(&image[mem_off..mem_off + 16]);
        }
        mem[0..4].copy_from_slice(&((ch.freq_hz / 10) as u32).to_le_bytes());
        let (offset_raw, shift) = match ch.duplex {
            Duplex::Simplex => (0, 0b00),
            Duplex::Minus => ((ch.offset_hz / 10) as u32, 0b10),
            Duplex::Plus => ((ch.offset_hz / 10) as u32, 0b01),
            Duplex::Off => ((ch.freq_hz / 10) as u32, 0b10),
            Duplex::Split => unreachable!(),
        };
        mem[4..8].copy_from_slice(&offset_raw.to_le_bytes());
        mem[8] = rxcode;
        mem[9] = txcode;
        mem[10] = (mem[10] & 0xCC) | (txflag << 4) | rxflag;
        // Byte 0x0B: egzumer/F4HWN modulation:4,shift:4 fills it;
        // stock keeps its unmodeled bits around enable_am/shift.
        mem[11] = if egzumer {
            let modulation = match ch.mode {
                Mode::Fm | Mode::Nfm => 0,
                Mode::Am | Mode::Nam => 1,
                Mode::Usb => 2,
            };
            (modulation << 4) | shift
        } else {
            let enable_am = matches!(ch.mode, Mode::Am | Mode::Nam);
            (mem[11] & 0xCC) | if enable_am { 0x10 } else { 0 } | shift
        };
        // USB is always narrow in the egzumer/F4HWN CHIRP drivers.
        let bandwidth = matches!(ch.mode, Mode::Nfm | Mode::Nam | Mode::Usb);
        // Power: rewriting a live channel at the same coarse
        // level preserves its exact power bits (F4HWN USER/
        // LOW1-4 and the unused stock value 3 round-trip
        // byte-identical); a fresh channel or an actual power
        // change writes the canonical value for the level.
        let existing_power = if was_blank {
            None
        } else if f4hwn {
            Some(match (mem[12] >> 2) & 0x07 {
                0b111 => Power::High,
                0b110 => Power::Medium,
                _ => Power::Low,
            })
        } else {
            Some(match (mem[12] >> 2) & 0x03 {
                0b10 => Power::High,
                0b01 => Power::Medium,
                _ => Power::Low,
            })
        };
        mem[12] = if f4hwn {
            let txpower = if existing_power == Some(ch.power) {
                (mem[12] >> 2) & 0x07
            } else {
                match ch.power {
                    Power::High => 0b111,
                    Power::Medium => 0b110,
                    Power::Low => 0b101,
                }
            };
            (mem[12] & 0x80)
                | if ch.tx_lock { 0x40 } else { 0 }
                | if ch.bcl { 0x20 } else { 0 }
                | (txpower << 2)
                | if bandwidth { 0x02 } else { 0 }
                | if ch.frev { 0x01 } else { 0 }
        } else {
            let txpower = if existing_power == Some(ch.power) {
                (mem[12] >> 2) & 0x03
            } else {
                match ch.power {
                    Power::High => 0b10,
                    Power::Medium => 0b01,
                    Power::Low => 0b00,
                }
            };
            (mem[12] & 0xE0)
                | if ch.bcl { 0x10 } else { 0 }
                | (txpower << 2)
                | if bandwidth { 0x02 } else { 0 }
                | if ch.frev { 0x01 } else { 0 }
        };
        // Byte 0x0D: egzumer/F4HWN PTT-ID is 3 bits, stock 2;
        // the unmodeled bits above it either way.
        let pttid_mask = if egzumer { 0xF0 } else { 0xF8 };
        mem[13] =
            (mem[13] & pttid_mask) | (ch.pttid << 1) | if ch.dtmf_decode { 0x01 } else { 0 };
        mem[14] = step_index;
        mem[15] = (mem[15] & 0xF0) | (ch.scrambler & 0x0F);
        image[mem_off..mem_off + 16].copy_from_slice(&mem);

        // Attributes: scan lists + band; compander preserved
        // (bits 5-4 stock/egzumer, bits 4-3 F4HWN).
        image[attr_off] = if f4hwn {
            (image[attr_off] & 0x18) | (ch.scanlists << 5) | band
        } else {
            let scan_bits = match ch.scanlists {
                1 => 0x80,
                2 => 0x40,
                3 => 0xC0,
                _ => 0,
            };
            (image[attr_off] & 0x30) | scan_bits | band
        };

        // Name: 10 latin-1 bytes, space-padded, then six NULs
        // (byte-for-byte what CHIRP writes).
        let mut name_bytes = [0u8; 16];
        for b in name_bytes[..10].iter_mut() {
            *b = b' ';
        }
        for (i, c) in ch.name.chars().enumerate() {
            name_bytes[i] = c as u32 as u8;
        }
        image[name_off..name_off + 16].copy_from_slice(&name_bytes);
        Ok(())
    }

    fn validate_image(&self, image: &[u8]) -> Vec<String> {
        let mut problems = Vec::new();
        let (raw_len, metadata) = super::split_metadata(image);
        if raw_len != MEM_SIZE {
            problems.push(format!(
                "nonstandard image size {} bytes of EEPROM data (expected {} for a full UV-K5 download)",
                raw_len, MEM_SIZE
            ));
        }
        if raw_len < MEM_SIZE {
            problems.push("image is too short to contain UV-K5 channel data".to_string());
            return problems;
        }
        match Self::firmware_of(image) {
            Some(fw) => {
                let variant = classify_firmware(&fw);
                if variant == Variant::Restricted {
                    problems.push(format!(
                        "firmware {:?} is unsupported (custom firmware): image is download-only / read-only",
                        fw
                    ));
                }
            }
            None => {
                if metadata.is_some() {
                    problems.push(
                        "image metadata carries no uvk5_firmware; upload will refuse until \
                         the image is downloaded from the radio with toroid or CHIRP"
                            .to_string(),
                    );
                } else {
                    problems.push(
                        "image has no CHIRP metadata trailer, so its firmware is unknown; \
                         upload will refuse. Download from the radio first."
                            .to_string(),
                    );
                }
            }
        }
        let egzumer = Self::variant_of(image).egzumer_family();
        for number in 1..=CHANNELS {
            match self.get_channel(image, number) {
                Ok(ch) => {
                    let band = if egzumer {
                        find_band_egzumer(ch.freq_hz, egzumer_wide_rx(image))
                    } else {
                        find_band(ch.freq_hz)
                    };
                    if !ch.empty && band.is_none() {
                        problems.push(format!(
                            "channel {}: {:.6} MHz is outside the UV-K5 bands",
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
        Self::firmware_of(image).unwrap_or_default()
    }

    fn download(&self, pipe: &mut dyn Transport, progress: Progress) -> Result<Vec<u8>> {
        Ok(download(self, pipe, progress)?.0)
    }

    fn download_with_firmware(
        &self,
        pipe: &mut dyn Transport,
        progress: Progress,
    ) -> Result<(Vec<u8>, String)> {
        download(self, pipe, progress)
    }

    fn upload(&self, pipe: &mut dyn Transport, image: &[u8], progress: Progress) -> Result<()> {
        upload(self, pipe, image, progress)
    }

    fn verify_backup(&self, image: &[u8], backup: &[u8], backup_path: &str) -> Result<()> {
        let image_fw = Self::firmware_of(image).ok_or_else(|| {
            format!(
                "image carries no firmware identity (no uvk5_firmware metadata), so toroid \
                 cannot verify it belongs to this radio. Nothing was written. Backup kept at {}. \
                 Download from this radio, edit that image, and upload it back.",
                backup_path
            )
        })?;
        let radio_fw = Self::firmware_of(backup).unwrap_or_default();
        if classify_firmware(&image_fw) == Variant::Restricted {
            return err(format!(
                "image firmware {:?} is unsupported (custom firmware): upload is disabled, \
                 exactly as CHIRP refuses. Nothing was written. Backup kept at {}.",
                image_fw, backup_path
            ));
        }
        if radio_fw.is_empty() || radio_fw != image_fw {
            // Exact-string identity: cross-variant uploads (e.g.
            // egzumer image to F4HWN radio) refuse here, because
            // the maps differ in modeled bits and settings
            // semantics. Migrate by CSV into a fresh download.
            return err(format!(
                "firmware mismatch: radio {:?} ({}) != image {:?} ({}). \
                 Nothing was written. Backup kept at {}.",
                radio_fw,
                classify_firmware(&radio_fw).label(),
                image_fw,
                classify_firmware(&image_fw).label(),
                backup_path
            ));
        }
        Ok(())
    }
}

// ---------- clone protocol (port of uvk5.py helpers) ----------

const XOR_TABLE: [u8; 16] = [22, 108, 20, 230, 46, 145, 13, 64, 33, 53, 213, 64, 19, 3, 233, 128];

pub fn xor_obfuscate(data: &[u8]) -> Vec<u8> {
    data.iter()
        .enumerate()
        .map(|(i, b)| b ^ XOR_TABLE[i % 16])
        .collect()
}

/// CHIRP checksum.crc16_xmodem: poly 0x1021, init 0, no reflection.
pub fn crc16_xmodem(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// CHIRP _send_command: AB CD len 00, xor(data + crc-le), DC BA.
pub fn frame_command(data: &[u8]) -> Vec<u8> {
    let mut payload = data.to_vec();
    payload.extend_from_slice(&crc16_xmodem(data).to_le_bytes());
    let mut out = vec![0xAB, 0xCD, data.len() as u8, 0x00];
    out.extend_from_slice(&xor_obfuscate(&payload));
    out.extend_from_slice(&[0xDC, 0xBA]);
    out
}

fn send_command(pipe: &mut dyn Transport, data: &[u8]) -> Result<()> {
    pipe.write_all(&frame_command(data))
        .map_err(|e| format!("Error writing data to radio: {}", e))
}

/// CHIRP _receive_reply. Returns the de-obfuscated command body
/// (length from the header; the trailing CRC bytes ride in the
/// 4-byte footer and, as in CHIRP, are not verified).
fn receive_reply(pipe: &mut dyn Transport) -> Result<Vec<u8>> {
    let mut header = [0u8; 4];
    pipe.read_exact(&mut header).map_err(|_| {
        "No response from radio. Check the cable is fully seated in the mic/spkr jack, \
         the radio is on (turn it on before connecting the cable), and the UV-K5 driver \
         is selected — this family talks at 38400 baud, not 9600."
            .to_string()
    })?;
    if header[0] != 0xAB || header[1] != 0xCD || header[3] != 0x00 {
        return err(format!(
            "Bad response header from radio: {:02x?}. Is this a UV-K5-family radio?",
            header
        ));
    }
    let mut body = vec![0u8; header[2] as usize];
    pipe.read_exact(&mut body)
        .map_err(|_| "Command body short read from radio".to_string())?;
    let mut footer = [0u8; 4];
    pipe.read_exact(&mut footer)
        .map_err(|_| "Footer short read from radio".to_string())?;
    if footer[2] != 0xDC || footer[3] != 0xBA {
        return err(format!("Bad response footer from radio: {:02x?}", footer));
    }
    Ok(xor_obfuscate(&body))
}

/// CHIRP _getstring: printable run starting at `begin`, bounded so
/// the slice examined is data[begin..min(maxlen+1, len)].
fn get_string(data: &[u8], begin: usize, maxlen: usize) -> String {
    let end = (maxlen + 1).min(data.len());
    if begin >= end {
        return String::new();
    }
    let slice = &data[begin..end];
    match slice.iter().position(|b| !(0x20..=0x7E).contains(b)) {
        Some(key) => slice[..key].iter().map(|b| *b as char).collect(),
        None => String::new(),
    }
}

/// Parse a hello reply into the firmware string (CHIRP _sayhello's
/// reply handling, including the programming-mode refusal).
pub fn parse_hello_reply(reply: &[u8]) -> Result<String> {
    if reply.starts_with(&[0x18, 0x05]) {
        return err(
            "Radio is in programming mode, restart radio into normal mode \
             (power off, then on normally — do not hold PTT).",
        );
    }
    Ok(get_string(reply, 4, 24))
}

/// CHIRP _sayhello: send the hello packet (up to 5 tries while the
/// reply is empty), return the firmware string.
pub fn say_hello(pipe: &mut dyn Transport) -> Result<String> {
    pipe.flush_input();
    let hello: &[u8] = &[0x14, 0x05, 0x04, 0x00, 0x6A, 0x39, 0x57, 0x64];
    let mut tries = 5;
    let reply = loop {
        send_command(pipe, hello)?;
        let reply = receive_reply(pipe)?;
        if !reply.is_empty() {
            break reply;
        }
        tries -= 1;
        if tries == 0 {
            return err("Failed to initialize radio");
        }
    };
    parse_hello_reply(&reply)
}

/// CHIRP _readmem.
fn read_mem(pipe: &mut dyn Transport, offset: usize, length: usize) -> Result<Vec<u8>> {
    let mut cmd = vec![0x1B, 0x05, 0x08, 0x00];
    cmd.extend_from_slice(&(offset as u16).to_le_bytes());
    cmd.push(length as u8);
    cmd.push(0);
    cmd.extend_from_slice(&[0x6A, 0x39, 0x57, 0x64]);
    send_command(pipe, &cmd)?;
    let reply = receive_reply(pipe)?;
    if reply.len() < 8 {
        return err(format!(
            "Short readmem reply at 0x{:04x} ({} bytes)",
            offset,
            reply.len()
        ));
    }
    Ok(reply[8..].to_vec())
}

/// CHIRP _writemem.
fn write_mem(pipe: &mut dyn Transport, data: &[u8], offset: usize) -> Result<()> {
    let mut cmd = vec![0x1D, 0x05, (data.len() + 8) as u8, 0x00];
    cmd.extend_from_slice(&(offset as u16).to_le_bytes());
    cmd.push(data.len() as u8);
    cmd.push(1);
    cmd.extend_from_slice(&[0x6A, 0x39, 0x57, 0x64]);
    cmd.extend_from_slice(data);
    send_command(pipe, &cmd)?;
    let reply = receive_reply(pipe)?;
    if reply.len() >= 6
        && reply[0] == 0x1E
        && reply[4] == (offset & 0xFF) as u8
        && reply[5] == ((offset >> 8) & 0xFF) as u8
    {
        Ok(())
    } else {
        err(format!(
            "Bad response to writemem at 0x{:04x}: {:02x?}",
            offset, reply
        ))
    }
}

/// CHIRP _resetradio. Fire-and-forget; the radio reboots.
fn reset_radio(pipe: &mut dyn Transport) {
    let _ = send_command(pipe, &[0xDD, 0x05, 0x00, 0x00]);
}

/// CHIRP do_download. Restricted firmware may download (the image
/// is then read-only); every other variant downloads normally.
/// Returns (EEPROM image, firmware string).
pub fn download(
    _drv: &Uvk5,
    pipe: &mut dyn Transport,
    progress: Progress,
) -> Result<(Vec<u8>, String)> {
    let firmware = say_hello(pipe)?;
    if firmware.is_empty() {
        return err("Unable to determine firmware version");
    }
    // CHIRP: `if not approve(f) and VARIANT != 'unsupported': raise`.
    // toroid's single driver is the detecting class, so unsupported
    // firmware lands in the restricted variant and downloads —
    // read-only — exactly as CHIRP's detect_from_serial routes it.
    let mut eeprom = Vec::with_capacity(MEM_SIZE);
    let mut addr = 0;
    while addr < MEM_SIZE {
        let data = read_mem(pipe, addr, MEM_BLOCK)?;
        if data.len() != MEM_BLOCK {
            return err("Memory download incomplete");
        }
        eeprom.extend_from_slice(&data);
        addr += MEM_BLOCK;
        progress(addr, MEM_SIZE, "Downloading from radio");
    }
    Ok((eeprom, firmware))
}

/// CHIRP do_upload with toroid's identity gate in front: hello,
/// variant approval, image-firmware match — all before the first
/// writemem. Writes only 0x0000..PROG_SIZE (calibration above it
/// is never written), then resets the radio.
pub fn upload(
    _drv: &Uvk5,
    pipe: &mut dyn Transport,
    image: &[u8],
    progress: Progress,
) -> Result<()> {
    let (raw_len, _) = super::split_metadata(image);
    if raw_len < PROG_SIZE {
        return err("image is too short to upload");
    }
    let image_fw = Uvk5::firmware_of(image).ok_or(
        "image carries no firmware identity (no uvk5_firmware metadata); \
         refusing to upload. Download from this radio, edit that image, \
         and upload it back.",
    )?;

    let firmware = say_hello(pipe)?;
    if firmware.is_empty() {
        return err("Unable to determine firmware version");
    }
    let variant = classify_firmware(&firmware);
    if variant == Variant::Restricted {
        return err(format!(
            "Upload is disabled due to unsupported firmware version ({:?}). \
             This radio is download-only in toroid, exactly as in CHIRP. \
             Nothing was written.",
            firmware
        ));
    }
    if image_fw != firmware {
        return err(format!(
            "firmware mismatch: radio {:?} ({}) != image {:?} ({}). \
             Nothing was written. Download from this radio, edit that \
             image, and upload it back.",
            firmware,
            variant.label(),
            image_fw,
            classify_firmware(&image_fw).label()
        ));
    }

    let mut addr = 0;
    while addr < PROG_SIZE {
        write_mem(pipe, &image[addr..addr + MEM_BLOCK], addr)?;
        addr += MEM_BLOCK;
        progress(addr, PROG_SIZE, "Uploading to radio");
    }
    reset_radio(pipe);
    Ok(())
}
