//! CHIRP CSV import/export. Column format is CHIRP's
//! Memory.CSV_FORMAT exactly, so files move between toroid and
//! CHIRP-next without translation.

use crate::channel::{
    format_freq, format_tone, parse_freq, parse_tone, Channel, Duplex, Mode, Power, ToneMode,
};
use crate::{err, Result};

pub const CSV_HEADER: &[&str] = &[
    "Location",
    "Name",
    "Frequency",
    "Duplex",
    "Offset",
    "Tone",
    "rToneFreq",
    "cToneFreq",
    "DtcsCode",
    "DtcsPolarity",
    "RxDtcsCode",
    "CrossMode",
    "Mode",
    "TStep",
    "Skip",
    "Power",
    "Comment",
    "URCALL",
    "RPT1CALL",
    "RPT2CALL",
    "DVCODE",
];

fn csv_escape(field: &str) -> String {
    if field.contains(',') || field.contains('"') || field.contains('\n') {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// Split one CSV line, honoring double-quoted fields.
fn csv_split(line: &str) -> Vec<String> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    let mut in_quotes = false;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' && cur.is_empty() {
            in_quotes = true;
        } else if c == ',' {
            fields.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    fields.push(cur);
    fields
}

/// Export non-empty channels, CHIRP-style (empty channels omitted).
/// Power is written in watts, as CHIRP's CSV format requires;
/// `power_watts` maps a level to the radio's wattage string.
pub fn export_csv(channels: &[Channel], power_watts: &dyn Fn(Power) -> &'static str) -> String {
    let mut out = String::new();
    out.push_str(&CSV_HEADER.join(","));
    out.push('\n');
    for ch in channels {
        if ch.empty {
            continue;
        }
        let row = [
            ch.number.to_string(),
            ch.name.clone(),
            format_freq(ch.freq_hz),
            ch.duplex.as_str().to_string(),
            format_freq(ch.offset_hz),
            ch.tmode.as_str().to_string(),
            format_tone(ch.rtone_x10),
            format_tone(ch.ctone_x10),
            format!("{:03}", ch.dtcs),
            ch.dtcs_polarity.clone(),
            format!("{:03}", ch.rx_dtcs),
            ch.cross_mode.clone(),
            ch.mode.as_str().to_string(),
            format!("{}.{:02}", ch.tuning_step_x100 / 100, ch.tuning_step_x100 % 100),
            if ch.skip { "S".to_string() } else { String::new() },
            power_watts(ch.power).to_string(),
            String::new(), // Comment
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        ];
        let escaped: Vec<String> = row.iter().map(|f| csv_escape(f)).collect();
        out.push_str(&escaped.join(","));
        out.push('\n');
    }
    out
}

/// Import CHIRP CSV. Returns channels by Location; locations not in
/// the file are untouched by the caller (CHIRP import semantics:
/// rows present replace, absent rows keep what's in the image —
/// callers that want a clean slate clear first, explicitly).
pub fn import_csv(text: &str) -> Result<Vec<Channel>> {
    let mut lines = text.lines();
    let header_line = lines
        .next()
        .ok_or("CSV file is empty")?
        .trim_start_matches('\u{feff}');
    let headers = csv_split(header_line);
    let col = |name: &str| headers.iter().position(|h| h.trim() == name);
    for required in ["Location", "Frequency"] {
        if col(required).is_none() {
            return err(format!(
                "CSV header is missing the {} column (is this a CHIRP CSV?)",
                required
            ));
        }
    }
    let get = |fields: &[String], name: &str| -> String {
        col(name)
            .and_then(|i| fields.get(i))
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    };

    let mut channels = Vec::new();
    for (lineno, line) in lines.enumerate() {
        let lineno = lineno + 2;
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields = csv_split(line);
        let number: usize = get(&fields, "Location")
            .parse()
            .map_err(|_| format!("CSV line {}: bad Location", lineno))?;
        let freq_hz = parse_freq(&get(&fields, "Frequency"))
            .ok_or_else(|| format!("CSV line {}: bad Frequency", lineno))?;
        if freq_hz == 0 {
            continue; // CHIRP skips zero-frequency rows
        }
        let mut ch = Channel::empty(number);
        ch.empty = false;
        ch.freq_hz = freq_hz;
        ch.name = get(&fields, "Name");
        ch.duplex = Duplex::parse(&get(&fields, "Duplex"))
            .ok_or_else(|| format!("CSV line {}: bad Duplex", lineno))?;
        ch.offset_hz = parse_freq(&get(&fields, "Offset")).unwrap_or(0);
        ch.tmode = ToneMode::parse(&get(&fields, "Tone"))
            .ok_or_else(|| format!("CSV line {}: bad Tone mode", lineno))?;
        if let Some(v) = parse_tone(&get(&fields, "rToneFreq")) {
            ch.rtone_x10 = v;
        }
        if let Some(v) = parse_tone(&get(&fields, "cToneFreq")) {
            ch.ctone_x10 = v;
        }
        if let Ok(v) = get(&fields, "DtcsCode").parse::<u16>() {
            ch.dtcs = v;
        }
        let pol = get(&fields, "DtcsPolarity");
        if pol.len() == 2 && pol.chars().all(|c| c == 'N' || c == 'R') {
            ch.dtcs_polarity = pol;
        }
        if let Ok(v) = get(&fields, "RxDtcsCode").parse::<u16>() {
            ch.rx_dtcs = v;
        }
        let cross = get(&fields, "CrossMode");
        if !cross.is_empty() {
            ch.cross_mode = cross;
        }
        let mode = get(&fields, "Mode");
        if !mode.is_empty() {
            ch.mode = Mode::parse(&mode)
                .ok_or_else(|| format!("CSV line {}: bad Mode {:?}", lineno, mode))?;
        }
        ch.skip = get(&fields, "Skip") == "S";
        if let Ok(step) = get(&fields, "TStep").parse::<f64>() {
            if step > 0.0 {
                ch.tuning_step_x100 = (step * 100.0).round() as u32;
            }
        }
        let power = get(&fields, "Power");
        if !power.is_empty() {
            ch.power = Power::parse(&power)
                .ok_or_else(|| format!("CSV line {}: bad Power {:?}", lineno, power))?;
        }
        channels.push(ch);
    }
    if channels.is_empty() {
        return err("no channels found in CSV");
    }
    Ok(channels)
}
