//! toroid CLI + GUI launcher + backend JSON mode for the Quickshell UI.
//!
//! Safety model (the short version):
//!   - Upload never happens implicitly: CLI needs --confirm, GUI
//!     needs two explicit confirmations.
//!   - Before any upload, toroid downloads the radio's current image
//!     to a timestamped backup and verifies ident + firmware match
//!     the image being uploaded. Mismatch = abort, nothing written.
//!   - The driver itself re-checks band variant, firmware generation
//!     and aux-memory match before writing a single block (CHIRP's
//!     checks, ported).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use toroid::channel::{format_freq, format_tone, parse_freq, parse_tone, Channel, Duplex, Mode, Power, ToneMode};
use toroid::drivers::uv5r::{firmware_string, Uv5r};
use toroid::drivers::Driver;
use toroid::json::Json;
use toroid::access::{self, PortInfo};
use toroid::{csv, serial, Result, NAME, VERSION};

fn driver() -> Uv5r {
    Uv5r::default()
}

fn main() -> ExitCode {
    // Die quietly on broken pipe (e.g. `toroid list x.img | head`)
    // instead of panicking in println!.
    unsafe {
        extern "C" {
            fn signal(signum: i32, handler: usize) -> usize;
        }
        signal(13, 0); // SIGPIPE -> SIG_DFL
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = run(&args);
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}: {}", NAME, e);
            ExitCode::FAILURE
        }
    }
}

const HELP: &str = "\
toroid 0.1.1 — radio programming bench (Baofeng UV-5R)

Usage:
  toroid [image.img]                 open the GUI (optionally on an image)
  toroid ports                       list serial ports + accessibility
  toroid fix-access                  one-time cable-access fix (udev rule
                                     via one password prompt; no group,
                                     no re-login — package installs do
                                     this automatically)
  toroid download <port> <file.img>  download image from radio
  toroid upload <port> <file.img> --confirm
                                     back up radio, verify, then upload
  toroid list <file.img> [--all]     list channels in an image
  toroid show <file.img> <channel>   show one channel
  toroid validate <file.img>         check an image for problems
  toroid export-csv <file.img> [out.csv]
  toroid import-csv <file.img> <in.csv> [--clear]
  toroid --help | --version

Upload safety: --confirm is required. toroid first downloads the
radio's current image to a timestamped backup next to the image
file and verifies ident + firmware match before writing anything.
Keep that backup; it is your undo.

Radio prep (CHIRP's prompts, they matter): radio off, cable firmly
in the mic/spkr jack, radio on with volume up, tuned to a quiet
channel.
";

fn run(args: &[String]) -> Result<()> {
    match args.first().map(|s| s.as_str()) {
        None => gui(None),
        Some("--help") | Some("-h") | Some("help") => {
            print!("{}", HELP);
            Ok(())
        }
        Some("--version") | Some("-V") => {
            println!("{} {}", NAME, VERSION);
            Ok(())
        }
        Some("ports") => {
            let ports = access::list_port_info();
            if ports.is_empty() {
                println!("no serial ports found (plug in the programming cable)");
                println!(
                    "cable access is automatic once toroid's udev rule is installed; \
                     `{} fix-access` installs it ahead of time if you like",
                    NAME
                );
            }
            for p in &ports {
                if p.accessible {
                    println!("{}  accessible", p.path);
                } else {
                    println!(
                        "{}  NO PERMISSION — one-time fix: {} fix-access",
                        p.path, NAME
                    );
                }
            }
            Ok(())
        }
        Some("fix-access") => fix_access_cli(),
        Some("download") => {
            let (port, file) = two_args(args, "download <port> <file.img>")?;
            if Path::new(&file).exists() && !args.iter().any(|a| a == "--force") {
                return toroid::err(format!(
                    "{} already exists (use --force to overwrite)",
                    file
                ));
            }
            let image = download_image(&port, &mut cli_progress)?;
            std::fs::write(&file, &image)
                .map_err(|e| format!("cannot write {}: {}", file, e))?;
            println!(
                "downloaded {} bytes from {} to {} (firmware {})",
                image.len(),
                port,
                file,
                firmware_string(&image)
            );
            Ok(())
        }
        Some("upload") => {
            let (port, file) = two_args(args, "upload <port> <file.img> --confirm")?;
            if !args.iter().any(|a| a == "--confirm") {
                return toroid::err(
                    "upload writes to the radio and needs explicit confirmation: \
                     re-run with --confirm. toroid will back up the radio first \
                     and verify ident + firmware before writing.",
                );
            }
            let image = read_image(&file)?;
            let backup = upload_prepare(&port, &file, &image, &mut cli_progress)?;
            println!("backup saved: {}", backup.display());
            println!("ident + firmware verified against the radio.");
            if !args.iter().any(|a| a == "--no-pause") {
                println!("Power-cycle the radio (off, then on, volume up), then press Enter to upload...");
                let mut line = String::new();
                let _ = std::io::stdin().lock().read_line(&mut line);
            }
            upload_execute(&port, &image, &mut cli_progress)?;
            println!("upload complete. Power-cycle the radio to use the new channels.");
            println!("undo, if ever needed: {} upload {} {} --confirm", NAME, port, backup.display());
            Ok(())
        }
        Some("list") => {
            let file = one_arg(args, "list <file.img> [--all]")?;
            let image = read_image(&file)?;
            let drv = driver();
            println!(
                "{} {} image, {} bytes, firmware {}",
                drv.vendor(),
                drv.model(),
                image.len(),
                firmware_string(&image)
            );
            let all = args.iter().any(|a| a == "--all");
            for n in 0..drv.channel_count() {
                let ch = drv.get_channel(&image, n)?;
                if ch.empty && !all {
                    continue;
                }
                println!("{}", format_channel(&ch));
            }
            Ok(())
        }
        Some("show") => {
            let (file, chan) = two_args(args, "show <file.img> <channel>")?;
            let image = read_image(&file)?;
            let n: usize = chan.parse().map_err(|_| "channel must be a number 0-127".to_string())?;
            let ch = driver().get_channel(&image, n)?;
            println!("{}", format_channel(&ch));
            Ok(())
        }
        Some("validate") => {
            let file = one_arg(args, "validate <file.img>")?;
            let image = read_image(&file)?;
            let problems = driver().validate_image(&image);
            if problems.is_empty() {
                println!("{}: OK ({} bytes, firmware {})", file, image.len(), firmware_string(&image));
                Ok(())
            } else {
                for p in &problems {
                    println!("problem: {}", p);
                }
                toroid::err(format!("{} problem(s) found", problems.len()))
            }
        }
        Some("export-csv") => {
            let file = one_arg(args, "export-csv <file.img> [out.csv]")?;
            let image = read_image(&file)?;
            let channels = all_channels(&image)?;
            let text = csv::export_csv(&channels);
            match args.get(2) {
                Some(out) if out != "-" => {
                    std::fs::write(out, text).map_err(|e| format!("cannot write {}: {}", out, e))?;
                    println!("wrote {}", out);
                }
                _ => print!("{}", text),
            }
            Ok(())
        }
        Some("import-csv") => {
            let (file, csv_file) = two_args(args, "import-csv <file.img> <in.csv> [--clear]")?;
            let clear = args.iter().any(|a| a == "--clear");
            let n = import_csv_into(&file, &csv_file, clear)?;
            println!("imported {} channel(s) into {}", n, file);
            Ok(())
        }
        Some("backend") => backend(&args[1..]),
        Some(path) if path.ends_with(".img") => gui(Some(path.to_string())),
        Some(other) => toroid::err(format!("unknown command {:?}\n\n{}", other, HELP)),
    }
}

fn one_arg(args: &[String], usage: &str) -> Result<String> {
    args.get(1)
        .cloned()
        .ok_or_else(|| format!("usage: {} {}", NAME, usage))
}

fn two_args(args: &[String], usage: &str) -> Result<(String, String)> {
    match (args.get(1), args.get(2)) {
        (Some(a), Some(b)) => Ok((a.clone(), b.clone())),
        _ => toroid::err(format!("usage: {} {}", NAME, usage)),
    }
}

fn read_image(file: &str) -> Result<Vec<u8>> {
    std::fs::read(file).map_err(|e| format!("cannot read {}: {}", file, e))
}

fn all_channels(image: &[u8]) -> Result<Vec<Channel>> {
    let drv = driver();
    (0..drv.channel_count())
        .map(|n| drv.get_channel(image, n))
        .collect()
}

fn format_channel(ch: &Channel) -> String {
    if ch.empty {
        return format!("{:3}  (empty)", ch.number);
    }
    let duplex = match ch.duplex {
        Duplex::Simplex => String::new(),
        Duplex::Minus => format!(" -{}", format_freq(ch.offset_hz)),
        Duplex::Plus => format!(" +{}", format_freq(ch.offset_hz)),
        Duplex::Split => format!(" split {}", format_freq(ch.offset_hz)),
        Duplex::Off => " RX-only".to_string(),
    };
    let tone = match ch.tmode {
        ToneMode::None => String::new(),
        ToneMode::Tone => format!(" Tone {}", format_tone(ch.rtone_x10)),
        ToneMode::Tsql => format!(" TSQL {}", format_tone(ch.ctone_x10)),
        ToneMode::Dtcs => format!(" DTCS {:03} {}", ch.dtcs, ch.dtcs_polarity),
        ToneMode::Cross => format!(" Cross {}", ch.cross_mode),
    };
    format!(
        "{:3}  {:>10}  {:<7}{}{}  {} {}{}",
        ch.number,
        format_freq(ch.freq_hz),
        ch.name,
        duplex,
        tone,
        ch.power.as_str(),
        ch.mode.as_str(),
        if ch.skip { " skip" } else { "" }
    )
}

fn cli_progress(done: usize, total: usize, what: &str) {
    if total > 0 {
        eprint!("\r{}: {}% ({}/{})", what, done * 100 / total, done, total);
        if done >= total {
            eprintln!();
        }
        let _ = std::io::stderr().flush();
    }
}

/// `toroid fix-access`: explain, run the fixed pkexec command,
/// re-check, report. Package installs never need this (the rule
/// ships in /usr/lib/udev/rules.d); this is for manual installs.
fn fix_access_cli() -> Result<()> {
    let before = access::list_port_info();
    if !before.is_empty() && !access::any_inaccessible(&before) {
        println!("detected cable(s) are already accessible:");
        for p in &before {
            println!("  {}  accessible", p.path);
        }
        println!("installing the rule anyway makes future cables work too.");
    }
    println!(
        "This installs a udev rule at {} tagging USB serial ports\n\
         (ttyUSB/ttyACM) for your desktop session (logind \"uaccess\" ACL),\n\
         then reloads udev and re-triggers the tty subsystem so an\n\
         already-plugged cable works without a replug. No group\n\
         membership, no re-login; access ends at logout/session switch.\n\
         You will get one password prompt (pkexec).",
        access::RULE_PATH
    );
    let after = access::run_fix_access(true)?;
    println!("{}", access::fix_outcome_message(&after));
    for p in &after {
        println!(
            "  {}  {}",
            p.path,
            if p.accessible { "accessible" } else { "NO PERMISSION" }
        );
    }
    Ok(())
}

fn ports_json(ports: &[PortInfo]) -> Json {
    Json::Arr(
        ports
            .iter()
            .map(|p| {
                Json::Obj(vec![
                    ("path".into(), Json::Str(p.path.clone())),
                    ("accessible".into(), Json::Bool(p.accessible)),
                ])
            })
            .collect(),
    )
}

fn download_image(
    port: &str,
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<Vec<u8>> {
    let drv = driver();
    let mut pipe = serial::SerialPort::open(port, drv.baud_rate())?;
    drv.download(&mut pipe, progress)
}

/// Phase 1 of upload: download the radio's current image to a
/// timestamped backup and verify ident + firmware match the image
/// we are about to write. Writes nothing to the radio.
fn upload_prepare(
    port: &str,
    image_path: &str,
    image: &[u8],
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<PathBuf> {
    if image.len() < toroid::drivers::uv5r::MAIN_END {
        return toroid::err("image is too short to upload");
    }
    let backup_image = download_image(port, progress)?;
    let backup_path = backup_path_for(image_path);
    std::fs::write(&backup_path, &backup_image)
        .map_err(|e| format!("cannot write backup {}: {}", backup_path.display(), e))?;

    if backup_image[0..8] != image[0..8] {
        return toroid::err(format!(
            "ident mismatch: radio ident {:02x?} != image ident {:02x?}. \
             Nothing was written. Backup kept at {}. \
             Download from this radio, edit that image, and upload it back.",
            &backup_image[0..8],
            &image[0..8],
            backup_path.display()
        ));
    }
    let radio_fw = firmware_string(&backup_image);
    let image_fw = firmware_string(image);
    if radio_fw.is_empty() || radio_fw != image_fw {
        return toroid::err(format!(
            "firmware mismatch: radio {:?} != image {:?}. \
             Nothing was written. Backup kept at {}.",
            radio_fw,
            image_fw,
            backup_path.display()
        ));
    }
    Ok(backup_path)
}

/// Phase 2 of upload: the driver re-runs CHIRP's checks, then writes.
fn upload_execute(
    port: &str,
    image: &[u8],
    progress: &mut dyn FnMut(usize, usize, &str),
) -> Result<()> {
    let drv = driver();
    let mut pipe = serial::SerialPort::open(port, drv.baud_rate())?;
    drv.upload(&mut pipe, image, progress)
}

fn backup_path_for(image_path: &str) -> PathBuf {
    let path = Path::new(image_path);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "uv5r".to_string());
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    dir.join(format!("{}.backup-{}.img", stem, timestamp()))
}

/// YYYYMMDD-HHMMSS local-ish (UTC; backups only need to sort and be
/// unique, and zero-dep local time is a rabbit hole).
fn timestamp() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (days, rem) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    let (h, m, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        year, month, d, h, m, s
    )
}

fn import_csv_into(image_path: &str, csv_path: &str, clear: bool) -> Result<usize> {
    let mut image = read_image(image_path)?;
    let text = std::fs::read_to_string(csv_path)
        .map_err(|e| format!("cannot read {}: {}", csv_path, e))?;
    let channels = csv::import_csv(&text)?;
    let drv = driver();
    // Apply to a copy first: a bad row must not half-write the image.
    let mut next = image.clone();
    if clear {
        for n in 0..drv.channel_count() {
            drv.set_channel(&mut next, &Channel::empty(n))?;
        }
    }
    for ch in &channels {
        // Preserve UV-5R extras (BCL/PTT-ID) from the existing channel
        // when CSV replaces it, since CSV cannot express them.
        let mut merged = ch.clone();
        if let Ok(existing) = drv.get_channel(&next, ch.number) {
            if !existing.empty {
                merged.bcl = existing.bcl;
                merged.pttid = existing.pttid;
                merged.scode = existing.scode;
            }
        }
        drv.set_channel(&mut next, &merged)?;
    }
    image = next;
    write_atomic(Path::new(image_path), &image)?;
    Ok(channels.len())
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("img.tmp");
    std::fs::write(&tmp, data).map_err(|e| format!("cannot write {}: {}", tmp.display(), e))?;
    std::fs::rename(&tmp, path)
        .map_err(|e| format!("cannot replace {}: {}", path.display(), e))?;
    Ok(())
}

// ---------- backend JSON mode (Quickshell UI) ----------
//
//   backend ports
//   backend check-port <path>
//   backend fix-access
//   backend load <image>
//   backend save <image> <session.json>
//   backend download <port> <image>
//   backend upload-prepare <port> <image>
//   backend upload-execute <port> <image> --confirm
//   backend export-csv <image> <csv>
//   backend import-csv <image> <csv>
// Progress events are JSON lines; the last line is the result.

fn backend(args: &[String]) -> Result<()> {
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    let result = backend_inner(cmd, &args[1..]);
    match result {
        Ok(json) => {
            println!("{}", json.serialize());
            Ok(())
        }
        Err(e) => {
            println!(
                "{}",
                Json::Obj(vec![
                    ("ok".into(), Json::Bool(false)),
                    ("error".into(), Json::Str(e.clone())),
                ])
                .serialize()
            );
            toroid::err(e)
        }
    }
}

fn json_progress(done: usize, total: usize, what: &str) {
    println!(
        "{}",
        Json::Obj(vec![
            ("event".into(), Json::Str("progress".into())),
            ("done".into(), Json::Num(done as f64)),
            ("total".into(), Json::Num(total as f64)),
            ("msg".into(), Json::Str(what.to_string())),
        ])
        .serialize()
    );
    let _ = std::io::stdout().flush();
}

fn ok_obj(extra: Vec<(String, Json)>) -> Json {
    let mut pairs = vec![("ok".to_string(), Json::Bool(true))];
    pairs.extend(extra);
    Json::Obj(pairs)
}

fn backend_inner(cmd: &str, args: &[String]) -> Result<Json> {
    match cmd {
        "ports" => Ok(ok_obj(vec![(
            "ports".into(),
            ports_json(&access::list_port_info()),
        )])),
        "check-port" => {
            let path = args.first().ok_or("backend check-port <path>")?;
            Ok(ok_obj(vec![
                ("path".into(), Json::Str(path.clone())),
                ("exists".into(), Json::Bool(access::port_exists(path))),
                (
                    "accessible".into(),
                    Json::Bool(access::port_accessible(path)),
                ),
            ]))
        }
        "fix-access" => {
            // pkexec prompt is the system's; stdout must stay JSON,
            // so the privileged command's stdio is captured/null.
            let ports = access::run_fix_access(false)?;
            Ok(ok_obj(vec![
                ("ports".into(), ports_json(&ports)),
                (
                    "message".into(),
                    Json::Str(access::fix_outcome_message(&ports)),
                ),
            ]))
        }
        "load" => {
            let file = args.first().ok_or("backend load <image>")?;
            let image = read_image(file)?;
            load_json(file, &image)
        }
        "save" => {
            let (file, session) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend save <image> <session.json>"),
            };
            let changed = save_session(file, session)?;
            let image = read_image(file)?;
            let mut json = load_json(file, &image)?;
            if let Json::Obj(pairs) = &mut json {
                pairs.push(("changed".into(), Json::Num(changed as f64)));
            }
            Ok(json)
        }
        "download" => {
            let (port, file) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend download <port> <image>"),
            };
            let image = download_image(port, &mut json_progress)?;
            std::fs::write(file, &image)
                .map_err(|e| format!("cannot write {}: {}", file, e))?;
            load_json(file, &image)
        }
        "upload-prepare" => {
            let (port, file) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend upload-prepare <port> <image>"),
            };
            let image = read_image(file)?;
            let backup = upload_prepare(port, file, &image, &mut json_progress)?;
            Ok(ok_obj(vec![
                ("backup".into(), Json::Str(backup.display().to_string())),
                ("firmware".into(), Json::Str(firmware_string(&image))),
            ]))
        }
        "upload-execute" => {
            let (port, file) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend upload-execute <port> <image> --confirm"),
            };
            if !args.iter().any(|a| a == "--confirm") {
                return toroid::err("upload-execute needs --confirm");
            }
            let image = read_image(file)?;
            upload_execute(port, &image, &mut json_progress)?;
            Ok(ok_obj(vec![]))
        }
        "export-csv" => {
            let (file, out) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend export-csv <image> <csv>"),
            };
            let image = read_image(file)?;
            let text = csv::export_csv(&all_channels(&image)?);
            std::fs::write(out, text).map_err(|e| format!("cannot write {}: {}", out, e))?;
            Ok(ok_obj(vec![("path".into(), Json::Str(out.clone()))]))
        }
        "import-csv" => {
            let (file, csv_file) = match (args.first(), args.get(1)) {
                (Some(a), Some(b)) => (a, b),
                _ => return toroid::err("backend import-csv <image> <csv>"),
            };
            let n = import_csv_into(file, csv_file, false)?;
            let image = read_image(file)?;
            let mut json = load_json(file, &image)?;
            if let Json::Obj(pairs) = &mut json {
                pairs.push(("imported".into(), Json::Num(n as f64)));
            }
            Ok(json)
        }
        other => toroid::err(format!("unknown backend command {:?}", other)),
    }
}

fn load_json(file: &str, image: &[u8]) -> Result<Json> {
    let drv = driver();
    let channels = all_channels(image)?;
    Ok(ok_obj(vec![
        ("path".into(), Json::Str(file.to_string())),
        ("size".into(), Json::Num(image.len() as f64)),
        ("firmware".into(), Json::Str(firmware_string(image))),
        (
            "ident".into(),
            Json::Str(
                image
                    .get(0..8)
                    .map(|b| b.iter().map(|x| format!("{:02x}", x)).collect::<Vec<_>>().join(" "))
                    .unwrap_or_default(),
            ),
        ),
        (
            "problems".into(),
            Json::Arr(drv.validate_image(image).into_iter().map(Json::Str).collect()),
        ),
        (
            "channels".into(),
            Json::Arr(channels.iter().map(channel_json).collect()),
        ),
    ]))
}

fn channel_json(ch: &Channel) -> Json {
    Json::Obj(vec![
        ("number".into(), Json::Num(ch.number as f64)),
        ("empty".into(), Json::Bool(ch.empty)),
        (
            "freq".into(),
            Json::Str(if ch.empty { String::new() } else { format_freq(ch.freq_hz) }),
        ),
        ("name".into(), Json::Str(ch.name.clone())),
        ("duplex".into(), Json::Str(ch.duplex.as_str().to_string())),
        ("offset".into(), Json::Str(format_freq(ch.offset_hz))),
        ("tmode".into(), Json::Str(ch.tmode.as_str().to_string())),
        ("rtone".into(), Json::Str(format_tone(ch.rtone_x10))),
        ("ctone".into(), Json::Str(format_tone(ch.ctone_x10))),
        ("dtcs".into(), Json::Num(ch.dtcs as f64)),
        ("rx_dtcs".into(), Json::Num(ch.rx_dtcs as f64)),
        ("polarity".into(), Json::Str(ch.dtcs_polarity.clone())),
        ("cross".into(), Json::Str(ch.cross_mode.clone())),
        ("power".into(), Json::Str(ch.power.as_str().to_string())),
        ("mode".into(), Json::Str(ch.mode.as_str().to_string())),
        ("skip".into(), Json::Bool(ch.skip)),
        ("bcl".into(), Json::Bool(ch.bcl)),
        ("pttid".into(), Json::Num(ch.pttid as f64)),
        // Displayed 1-15 in the UI; stored 0-14.
        ("scode".into(), Json::Num((ch.scode as u16 + 1) as f64)),
    ])
}

fn channel_from_json(j: &Json) -> Result<Channel> {
    let number = j
        .get("number")
        .and_then(|v| v.as_f64())
        .ok_or("session channel missing number")? as usize;
    let mut ch = Channel::empty(number);
    let freq_text = j.get("freq").and_then(|v| v.as_str()).unwrap_or("");
    let empty = j.get("empty").and_then(|v| v.as_bool()).unwrap_or(false)
        || freq_text.trim().is_empty();
    if empty {
        return Ok(ch);
    }
    ch.empty = false;
    ch.freq_hz = parse_freq(freq_text)
        .filter(|f| *f > 0)
        .ok_or_else(|| format!("channel {}: bad frequency {:?}", number, freq_text))?;
    ch.name = j.get("name").and_then(|v| v.as_str()).unwrap_or("").to_string();
    ch.duplex = Duplex::parse(j.get("duplex").and_then(|v| v.as_str()).unwrap_or(""))
        .ok_or_else(|| format!("channel {}: bad duplex", number))?;
    ch.offset_hz = parse_freq(j.get("offset").and_then(|v| v.as_str()).unwrap_or("0"))
        .unwrap_or(0);
    ch.tmode = ToneMode::parse(j.get("tmode").and_then(|v| v.as_str()).unwrap_or(""))
        .ok_or_else(|| format!("channel {}: bad tone mode", number))?;
    if let Some(v) = parse_tone(j.get("rtone").and_then(|v| v.as_str()).unwrap_or("")) {
        ch.rtone_x10 = v;
    }
    if let Some(v) = parse_tone(j.get("ctone").and_then(|v| v.as_str()).unwrap_or("")) {
        ch.ctone_x10 = v;
    }
    if let Some(v) = j.get("dtcs").and_then(|v| v.as_f64()) {
        ch.dtcs = v as u16;
    }
    if let Some(v) = j.get("rx_dtcs").and_then(|v| v.as_f64()) {
        ch.rx_dtcs = v as u16;
    }
    let pol = j.get("polarity").and_then(|v| v.as_str()).unwrap_or("NN");
    if pol.len() == 2 {
        ch.dtcs_polarity = pol.to_string();
    }
    let cross = j.get("cross").and_then(|v| v.as_str()).unwrap_or("");
    if !cross.is_empty() {
        ch.cross_mode = cross.to_string();
    }
    ch.power = Power::parse(j.get("power").and_then(|v| v.as_str()).unwrap_or("High"))
        .unwrap_or(Power::High);
    ch.mode = Mode::parse(j.get("mode").and_then(|v| v.as_str()).unwrap_or("FM"))
        .unwrap_or(Mode::Fm);
    ch.skip = j.get("skip").and_then(|v| v.as_bool()).unwrap_or(false);
    ch.bcl = j.get("bcl").and_then(|v| v.as_bool()).unwrap_or(false);
    ch.pttid = j.get("pttid").and_then(|v| v.as_f64()).unwrap_or(0.0) as u8;
    let scode = j.get("scode").and_then(|v| v.as_f64()).unwrap_or(1.0) as i64;
    ch.scode = (scode - 1).clamp(0, 14) as u8;
    Ok(ch)
}

/// Apply a GUI session to an image file. Only channels that actually
/// changed are re-encoded, so untouched channels keep their exact
/// bytes (unknown bits and all).
fn save_session(image_path: &str, session_path: &str) -> Result<usize> {
    let image = read_image(image_path)?;
    let text = std::fs::read_to_string(session_path)
        .map_err(|e| format!("cannot read session {}: {}", session_path, e))?;
    let session = toroid::json::parse(&text).ok_or("session file is not valid JSON")?;
    let rows = session
        .get("channels")
        .and_then(|v| v.as_arr())
        .ok_or("session has no channels array")?;
    let drv = driver();
    let mut next = image.clone();
    let mut changed = 0;
    for row in rows {
        let ch = channel_from_json(row)?;
        let existing = drv.get_channel(&image, ch.number)?;
        if channels_equal(&existing, &ch) {
            continue;
        }
        drv.set_channel(&mut next, &ch)?;
        changed += 1;
    }
    if changed > 0 {
        write_atomic(Path::new(image_path), &next)?;
    }
    Ok(changed)
}

fn channels_equal(a: &Channel, b: &Channel) -> bool {
    if a.empty && b.empty {
        return true;
    }
    let mut b = b.clone();
    b.name = b.name.to_uppercase();
    *a == b
}

// ---------- GUI launcher (Quickshell, like ferric) ----------

fn home_dir() -> PathBuf {
    std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("."))
}

fn find_ui_file() -> Option<PathBuf> {
    let home = home_dir();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    let mut candidates = Vec::new();
    if let Ok(dir) = std::env::var("TOROID_UI_DIR") {
        candidates.push(PathBuf::from(dir).join("shell.qml"));
    }
    candidates.push(home.join(".config/toroid/ui/shell.qml"));
    candidates.push(home.join(".local/share/toroid/ui/shell.qml"));
    if let Some(dir) = &exe_dir {
        candidates.push(dir.join("../share/toroid/ui/shell.qml"));
        candidates.push(dir.join("ui/shell.qml"));
        // Dev build: target/release/toroid -> ../../ui/shell.qml
        candidates.push(dir.join("../../ui/shell.qml"));
    }
    candidates.push(PathBuf::from("/usr/share/toroid/ui/shell.qml"));
    candidates.into_iter().find(|p| p.is_file())
}

fn last_image_path() -> PathBuf {
    home_dir().join(".config/toroid/last-image")
}

fn gui(image_arg: Option<String>) -> Result<()> {
    let ui = find_ui_file().ok_or(
        "cannot find toroid UI (ui/shell.qml). Install it to ~/.local/share/toroid/ui/ \
         or set TOROID_UI_DIR.",
    )?;
    let image = match image_arg {
        Some(path) => {
            let abs = std::fs::canonicalize(&path)
                .map(|p| p.display().to_string())
                .unwrap_or(path);
            let _ = std::fs::create_dir_all(home_dir().join(".config/toroid"));
            let _ = std::fs::write(last_image_path(), &abs);
            abs
        }
        None => std::fs::read_to_string(last_image_path())
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
    };
    let user = std::env::var("USER").unwrap_or_else(|_| "user".to_string());
    let data_file = PathBuf::from(format!("/tmp/toroid-data-{}.json", user));
    let engine = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| NAME.to_string());
    let data = Json::Obj(vec![
        ("engine".into(), Json::Str(engine.clone())),
        ("image".into(), Json::Str(image)),
        ("home".into(), Json::Str(home_dir().display().to_string())),
        (
            "ports".into(),
            ports_json(&access::list_port_info()),
        ),
        // TOROID_PORT preselects a non-enumerated port (e.g. a
        // built-in /dev/ttyS0 or an rfcomm device).
        (
            "selected_port".into(),
            Json::Str(std::env::var("TOROID_PORT").unwrap_or_default()),
        ),
    ]);
    std::fs::write(&data_file, data.serialize())
        .map_err(|e| format!("cannot write {}: {}", data_file.display(), e))?;

    let status = std::process::Command::new("quickshell")
        .arg("-p")
        .arg(&ui)
        .env("TOROID_ENGINE_BIN", &engine)
        .status()
        .map_err(|e| format!("cannot launch quickshell (is it installed?): {}", e))?;
    if status.success() {
        Ok(())
    } else {
        toroid::err(format!("quickshell exited with {}", status))
    }
}
