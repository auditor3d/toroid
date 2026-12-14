//! Radio-agnostic channel model, modeled on CHIRP's Memory so CSV
//! files and driver ports translate one-to-one.

/// CTCSS tones CHIRP knows (chirp_common.TONES), in tenths of Hz.
pub const TONES_X10: &[u32] = &[
    670, 693, 719, 744, 770, 797, 825, 854, 885, 915, 948, 974, 1000, 1035, 1072, 1109, 1148,
    1188, 1230, 1273, 1318, 1365, 1413, 1462, 1514, 1567, 1598, 1622, 1655, 1679, 1713, 1738,
    1773, 1799, 1835, 1862, 1899, 1928, 1966, 1995, 2035, 2065, 2107, 2181, 2257, 2291, 2336,
    2418, 2503, 2541,
];

/// DTCS codes CHIRP knows (chirp_common.DTCS_CODES), plus 645 which
/// the UV-5R driver adds (UV5R_DTCS). Sorted, as CHIRP sorts it.
pub const DTCS_CODES: &[u16] = &[
    23, 25, 26, 31, 32, 36, 43, 47, 51, 53, 54, 65, 71, 72, 73, 74, 114, 115, 116, 122, 125, 131,
    132, 134, 143, 145, 152, 155, 156, 162, 165, 172, 174, 205, 212, 223, 225, 226, 243, 244, 245,
    246, 251, 252, 255, 261, 263, 265, 266, 271, 274, 306, 311, 315, 325, 331, 332, 343, 346, 351,
    356, 364, 365, 371, 411, 412, 413, 423, 431, 432, 445, 446, 452, 454, 455, 462, 464, 465, 466,
    503, 506, 516, 523, 526, 532, 546, 565, 606, 612, 624, 627, 631, 632, 645, 654, 662, 664, 703,
    712, 723, 731, 732, 734, 743, 754,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Duplex {
    /// TX = RX
    Simplex,
    /// TX = RX - offset
    Minus,
    /// TX = RX + offset
    Plus,
    /// TX = offset (absolute frequency)
    Split,
    /// TX inhibited (receive only)
    Off,
}

impl Duplex {
    pub fn as_str(&self) -> &'static str {
        match self {
            Duplex::Simplex => "",
            Duplex::Minus => "-",
            Duplex::Plus => "+",
            Duplex::Split => "split",
            Duplex::Off => "off",
        }
    }

    pub fn parse(s: &str) -> Option<Duplex> {
        match s.trim() {
            "" => Some(Duplex::Simplex),
            "-" => Some(Duplex::Minus),
            "+" => Some(Duplex::Plus),
            "split" => Some(Duplex::Split),
            "off" => Some(Duplex::Off),
            _ => None,
        }
    }

    /// Transmit frequency in Hz, or None when TX is inhibited.
    pub fn tx_freq(&self, rx_hz: u64, offset_hz: u64) -> Option<u64> {
        match self {
            Duplex::Simplex => Some(rx_hz),
            Duplex::Minus => rx_hz.checked_sub(offset_hz),
            Duplex::Plus => Some(rx_hz + offset_hz),
            Duplex::Split => Some(offset_hz),
            Duplex::Off => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneMode {
    None,
    /// CTCSS encode only (rtone)
    Tone,
    /// CTCSS encode+decode, same tone (ctone)
    Tsql,
    /// DTCS encode+decode, same code (dtcs); polarity may differ
    Dtcs,
    /// Independent encode/decode; see cross_mode, e.g. "Tone->DTCS"
    Cross,
}

impl ToneMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            ToneMode::None => "",
            ToneMode::Tone => "Tone",
            ToneMode::Tsql => "TSQL",
            ToneMode::Dtcs => "DTCS",
            ToneMode::Cross => "Cross",
        }
    }

    pub fn parse(s: &str) -> Option<ToneMode> {
        match s.trim() {
            "" => Some(ToneMode::None),
            "Tone" => Some(ToneMode::Tone),
            "TSQL" => Some(ToneMode::Tsql),
            "DTCS" => Some(ToneMode::Dtcs),
            "Cross" => Some(ToneMode::Cross),
            _ => None,
        }
    }
}

pub const CROSS_MODES: &[&str] = &[
    "Tone->Tone",
    "Tone->DTCS",
    "DTCS->Tone",
    "->Tone",
    "->DTCS",
    "DTCS->",
    "DTCS->DTCS",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Power {
    High,
    /// UV-K5 middle level (CHIRP label "Med", 3 W); UV-5R rejects it.
    Medium,
    Low,
}

impl Power {
    pub fn as_str(&self) -> &'static str {
        match self {
            Power::High => "High",
            Power::Medium => "Med",
            Power::Low => "Low",
        }
    }
    pub fn parse(s: &str) -> Option<Power> {
        match s.trim() {
            "High" | "high" => return Some(Power::High),
            "Med" | "med" | "Medium" | "medium" => return Some(Power::Medium),
            "Low" | "low" => return Some(Power::Low),
            _ => {}
        }
        let t = s.trim().trim_end_matches(['W', 'w']).trim();
        match t {
            _ => match t.parse::<f64>() {
                // CHIRP CSV power is watts. UV-5R levels are 4W/1W,
                // UV-K5 levels are 5W/3W/1.5W; thresholds split both
                // ladders sensibly (4W and 5W read High, 3W reads
                // Med, 1W/1.5W read Low). A Med imported into a
                // UV-5R image is refused by that driver.
                Ok(w) if w >= 3.75 => Some(Power::High),
                Ok(w) if w >= 2.25 => Some(Power::Medium),
                Ok(w) if w > 0.0 => Some(Power::Low),
                _ => None,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Fm,
    Nfm,
    /// UV-K5 airband AM / narrow AM; UV-5R rejects these.
    Am,
    Nam,
    /// Egzumer/F4HWN UV-K5 SSB (USB) demodulation; other radios
    /// and stock UV-K5 firmware reject it.
    Usb,
}

impl Mode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Mode::Fm => "FM",
            Mode::Nfm => "NFM",
            Mode::Am => "AM",
            Mode::Nam => "NAM",
            Mode::Usb => "USB",
        }
    }
    pub fn parse(s: &str) -> Option<Mode> {
        match s.trim() {
            "FM" => Some(Mode::Fm),
            "NFM" => Some(Mode::Nfm),
            "AM" => Some(Mode::Am),
            "NAM" => Some(Mode::Nam),
            "USB" => Some(Mode::Usb),
            _ => None,
        }
    }
}

/// One memory channel. Field names follow CHIRP's Memory.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    pub number: usize,
    pub empty: bool,
    pub freq_hz: u64,
    pub name: String,
    pub duplex: Duplex,
    pub offset_hz: u64,
    pub tmode: ToneMode,
    /// CTCSS encode tone, tenths of Hz (885 = 88.5)
    pub rtone_x10: u32,
    /// CTCSS decode tone, tenths of Hz
    pub ctone_x10: u32,
    pub dtcs: u16,
    pub rx_dtcs: u16,
    /// Two chars, TX then RX: 'N' normal, 'R' reversed
    pub dtcs_polarity: String,
    pub cross_mode: String,
    pub power: Power,
    pub mode: Mode,
    /// Scan skip ("S" in CHIRP CSV)
    pub skip: bool,
    // Channel extras (CHIRP mem.extra). Drivers ignore the ones
    // their radio does not have.
    /// Busy-channel lockout (UV-5R BCL, UV-K5 BCLO)
    pub bcl: bool,
    /// PTT-ID timing: 0 Off, 1 BOT, 2 EOT, 3 Both;
    /// egzumer/F4HWN UV-K5 adds 4 Apollo Quindar.
    pub pttid: u8,
    /// UV-5R PTT-ID code slot, 0-based (displayed 1-15)
    pub scode: u8,
    /// UV-K5 scan lists, a bitmask: 1 list 1, 2 list 2, and on
    /// F4HWN firmware also 4 list 3 (so 0-3 stock/egzumer,
    /// 0-7 F4HWN).
    pub scanlists: u8,
    /// F4HWN UV-K5 per-channel TX lock; other drivers ignore it.
    pub tx_lock: bool,
    /// UV-K5 frequency reverse (swap TX/RX)
    pub frev: bool,
    /// UV-K5 DTMF decode enable
    pub dtmf_decode: bool,
    /// UV-K5 scrambler: 0 off, 1-10
    pub scrambler: u8,
    /// Tuning step in hundredths of a kHz (1250 = 12.50 kHz).
    /// UV-K5 stores it per channel; UV-5R ignores it (CSV 5.00).
    pub tuning_step_x100: u32,
}

impl Channel {
    pub fn empty(number: usize) -> Channel {
        Channel {
            number,
            empty: true,
            freq_hz: 0,
            name: String::new(),
            duplex: Duplex::Simplex,
            offset_hz: 0,
            tmode: ToneMode::None,
            rtone_x10: 885,
            ctone_x10: 885,
            dtcs: 23,
            rx_dtcs: 23,
            dtcs_polarity: "NN".to_string(),
            cross_mode: "Tone->Tone".to_string(),
            power: Power::High,
            mode: Mode::Fm,
            skip: false,
            bcl: false,
            pttid: 0,
            scode: 0,
            scanlists: 0,
            tx_lock: false,
            frev: false,
            dtmf_decode: false,
            scrambler: 0,
            tuning_step_x100: 500,
        }
    }
}

/// "146.520000" — CHIRP's format_freq.
pub fn format_freq(hz: u64) -> String {
    format!("{}.{:06}", hz / 1_000_000, hz % 1_000_000)
}

/// Parse a MHz string the way CHIRP's parse_freq does (also accepts
/// "146.52 MHz" / "146520 kHz"). Returns Hz.
pub fn parse_freq(s: &str) -> Option<u64> {
    let t = s.trim();
    if t.is_empty() {
        return Some(0);
    }
    if let Some(mhz) = t.strip_suffix(" MHz") {
        return parse_freq(mhz);
    }
    if let Some(khz) = t.strip_suffix(" kHz") {
        return khz.trim().parse::<u64>().ok().map(|v| v * 1000);
    }
    if let Some((mhz, khz)) = t.split_once('.') {
        let mhz: u64 = if mhz.is_empty() {
            0
        } else {
            mhz.parse().ok()?
        };
        let mut frac = khz.to_string();
        if frac.len() > 6 {
            frac.truncate(6);
        }
        while frac.len() < 6 {
            frac.push('0');
        }
        let frac: u64 = frac.parse().ok()?;
        Some(mhz * 1_000_000 + frac)
    } else {
        // Bare integer: CHIRP treats it as Hz if large, MHz-ish if not;
        // in CSV files it is always MHz with a decimal. Accept Hz.
        t.parse::<u64>().ok()
    }
}

/// "88.5" from 885.
pub fn format_tone(x10: u32) -> String {
    format!("{}.{}", x10 / 10, x10 % 10)
}

pub fn parse_tone(s: &str) -> Option<u32> {
    let v: f64 = s.trim().parse().ok()?;
    if !(50.0..300.0).contains(&v) {
        return None;
    }
    Some((v * 10.0).round() as u32)
}
