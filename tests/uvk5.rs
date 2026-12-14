//! UV-K5 family driver tests. Fixture is CHIRP's own test image
//! (tests/images/Quansheng_UV-K5.img, GPL-3.0; see NOTICE), so
//! decode expectations below were cross-checked against CHIRP
//! itself (UVK5Radio.get_memory on the same file), and the packet
//! framing vectors against CHIRP's _send_command output.

use toroid::channel::{Channel, Duplex, Mode, Power, ToneMode};
use toroid::csv::{export_csv, import_csv, CSV_HEADER};
use toroid::drivers::uvk5::{self, classify_firmware, Uvk5, Variant};
use toroid::drivers::{make_metadata_trailer, metadata_field, split_metadata, Driver, Transport};
use toroid::Result;

const FIXTURE: &[u8] = include_bytes!("fixtures/Quansheng_UV-K5.img");

fn drv() -> Uvk5 {
    Uvk5::new()
}

fn fixture_with_firmware(fw: &str) -> Vec<u8> {
    let (raw_len, _) = split_metadata(FIXTURE);
    let mut image = FIXTURE[..raw_len].to_vec();
    image.extend_from_slice(&make_metadata_trailer(&[
        ("uvk5_firmware", fw),
        ("rclass", classify_firmware(fw).rclass()),
        ("vendor", "Quansheng"),
        ("model", "UV-K5"),
        ("variant", classify_firmware(fw).variant_tag()),
    ]));
    image
}

#[test]
fn fixture_decodes_like_chirp() {
    let d = drv();
    // Spot values read out of CHIRP (UVK5Radio.get_memory) itself.
    // Channels are 1-200, as in CHIRP.
    let ch1 = d.get_channel(FIXTURE, 1).unwrap();
    assert_eq!(ch1.name, "GMRS 1");
    assert_eq!(ch1.freq_hz, 462_562_500);
    assert_eq!(ch1.duplex, Duplex::Simplex);
    assert_eq!(ch1.power, Power::High);
    assert_eq!(ch1.mode, Mode::Fm);
    assert_eq!(ch1.tuning_step_x100, 1250);
    assert_eq!(ch1.scanlists, 0);

    let ch8 = d.get_channel(FIXTURE, 8).unwrap();
    assert_eq!(ch8.name, "GMRS 8");
    assert_eq!(ch8.freq_hz, 467_562_500);
    assert_eq!(ch8.mode, Mode::Nfm);

    let ch23 = d.get_channel(FIXTURE, 23).unwrap();
    assert_eq!(ch23.name, "GMRS 550/1");
    assert_eq!(ch23.duplex, Duplex::Plus);
    assert_eq!(ch23.offset_hz, 5_000_000);

    let ch30 = d.get_channel(FIXTURE, 30).unwrap();
    assert_eq!(ch30.name, "GMRS 725/2");

    assert!(d.get_channel(FIXTURE, 31).unwrap().empty);
    assert!(d.get_channel(FIXTURE, 200).unwrap().empty);
    assert!(d.get_channel(FIXTURE, 0).is_err());
    assert!(d.get_channel(FIXTURE, 201).is_err());

    // Firmware identity comes from the CHIRP metadata trailer.
    assert_eq!(d.image_firmware(FIXTURE), "app_2.01.17");
    assert_eq!(classify_firmware("app_2.01.17"), Variant::Stock);
    assert_eq!(d.validate_image(FIXTURE), Vec::<String>::new());
}

#[test]
fn unmodified_image_round_trips_byte_identical() {
    let d = drv();
    let mut image = FIXTURE.to_vec();
    for n in 1..=200 {
        let ch = d.get_channel(FIXTURE, n).unwrap();
        if !ch.empty {
            d.set_channel(&mut image, &ch).unwrap();
        }
    }
    assert_eq!(image, FIXTURE);
}

#[test]
fn single_channel_edit_is_isolated() {
    let d = drv();
    let mut image = FIXTURE.to_vec();
    let mut ch = d.get_channel(&image, 23).unwrap();
    ch.name = "2M CALL".to_string();
    ch.freq_hz = 146_520_000;
    ch.duplex = Duplex::Simplex;
    ch.offset_hz = 0;
    ch.scanlists = 3;
    d.set_channel(&mut image, &ch).unwrap();

    let mem_range = (22 * 16)..(23 * 16);
    let attr_byte = 0x0D60 + 22;
    let name_range = (0x0F50 + 22 * 16)..(0x0F50 + 23 * 16);
    for (i, (a, b)) in FIXTURE.iter().zip(image.iter()).enumerate() {
        if a != b {
            assert!(
                mem_range.contains(&i) || i == attr_byte || name_range.contains(&i),
                "byte {:#x} changed outside channel 23",
                i
            );
        }
    }
    let back = d.get_channel(&image, 23).unwrap();
    assert_eq!(back.name, "2M CALL");
    assert_eq!(back.freq_hz, 146_520_000);
    assert_eq!(back.scanlists, 3);
    // Metadata trailer untouched.
    assert_eq!(d.image_firmware(&image), "app_2.01.17");
}

#[test]
fn csv_round_trip() {
    let d = drv();
    let channels: Vec<Channel> = (1..=200)
        .map(|n| d.get_channel(FIXTURE, n).unwrap())
        .collect();
    let text = export_csv(&channels, &|p| d.power_watts(p));
    assert!(text.starts_with(&CSV_HEADER.join(",")));
    // CHIRP locations are 1-based and the step is per-channel.
    assert!(text.contains("\n1,GMRS 1,462.562500,,0.000000,"));
    assert!(text.contains(",FM,12.50,,5.0W,"));
    assert!(text.contains("\n23,GMRS 550/1,462.550000,+,5.000000,"));
    let imported = import_csv(&text).unwrap();
    let live: Vec<&Channel> = channels.iter().filter(|c| !c.empty).collect();
    assert_eq!(imported.len(), live.len());
    for (a, b) in live.iter().zip(imported.iter()) {
        assert_eq!(a.number, b.number);
        assert_eq!(a.name, b.name);
        assert_eq!(a.freq_hz, b.freq_hz);
        assert_eq!(a.duplex, b.duplex);
        assert_eq!(a.offset_hz, b.offset_hz);
        assert_eq!(a.tmode, b.tmode);
        assert_eq!(a.power, b.power);
        assert_eq!(a.mode, b.mode);
        assert_eq!(a.tuning_step_x100, b.tuning_step_x100);
    }
    // CHIRP's own CSV power format (watts) imports sensibly.
    let chirp_csv = format!(
        "{}\n1,Test,146.520000,,0.000000,Tone,88.5,88.5,023,NN,023,Tone->Tone,FM,12.50,,3.0W,,,,,\n",
        CSV_HEADER.join(",")
    );
    let rows = import_csv(&chirp_csv).unwrap();
    assert_eq!(rows[0].power, Power::Medium);
}

#[test]
fn encode_decode_extras_cross_and_refusals() {
    let d = drv();
    let mut image = fixture_with_firmware("app_2.01.17");
    let mut ch = Channel::empty(50);
    ch.empty = false;
    ch.freq_hz = 146_940_000;
    ch.name = "MixedCase".to_string();
    ch.duplex = Duplex::Minus;
    ch.offset_hz = 600_000;
    ch.tmode = ToneMode::Cross;
    ch.cross_mode = "DTCS->Tone".to_string();
    ch.dtcs = 754;
    ch.dtcs_polarity = "RN".to_string();
    ch.ctone_x10 = 1567;
    ch.power = Power::Medium;
    ch.mode = Mode::Nam;
    ch.bcl = true;
    ch.frev = true;
    ch.dtmf_decode = true;
    ch.pttid = 3;
    ch.scrambler = 10;
    ch.scanlists = 2;
    ch.tuning_step_x100 = 625;
    d.set_channel(&mut image, &ch).unwrap();
    assert_eq!(d.get_channel(&image, 50).unwrap(), ch);

    // RX-only (duplex off fakes TX = 0 MHz).
    let mut wx = Channel::empty(51);
    wx.empty = false;
    wx.freq_hz = 162_550_000;
    wx.name = "WX".to_string();
    wx.duplex = Duplex::Off;
    wx.tuning_step_x100 = 1250;
    d.set_channel(&mut image, &wx).unwrap();
    assert_eq!(d.get_channel(&image, 51).unwrap(), wx);

    // Refusals happen before touching a byte.
    let before = image.clone();
    let mut bad = wx.clone();
    bad.number = 52;
    bad.duplex = Duplex::Split;
    bad.offset_hz = 446_000_000;
    assert!(d.set_channel(&mut image, &bad).is_err());
    bad.duplex = Duplex::Simplex;
    bad.offset_hz = 0;
    bad.freq_hz = 100_000_000; // FM broadcast gap, no band
    assert!(d.set_channel(&mut image, &bad).is_err());
    bad.freq_hz = 146_520_000;
    bad.name = "ELEVENCHARS".to_string();
    assert!(d.set_channel(&mut image, &bad).is_err());
    bad.name = "OK".to_string();
    bad.tuning_step_x100 = 300;
    assert!(d.set_channel(&mut image, &bad).is_err());
    assert_eq!(image, before);
}

#[test]
fn variant_classification_matches_chirp() {
    for fw in [
        "k5_2.01.27", "app_2.01.17", "2.01.26", "3.00.10", "4.00.01", "k5_4.00.01", "5.00.01",
        "7.00.11", "7.01.01", "1o11something", "1.02.01",
    ] {
        assert_eq!(classify_firmware(fw), Variant::Stock, "{}", fw);
    }
    assert_eq!(classify_firmware("OSFW-bd90ca3"), Variant::Osfw);
    assert_eq!(classify_firmware("7.03.01"), Variant::UvK1);
    // Egzumer: CHIRP's egzumer driver approves the "EGZUMER "
    // hello prefix exactly.
    for fw in ["EGZUMER v0.22", "EGZUMER v0.21", "EGZUMER abc1234"] {
        assert_eq!(classify_firmware(fw), Variant::Egzumer, "{}", fw);
    }
    assert_eq!(Variant::Egzumer.label(), "egzumer custom firmware");
    assert_eq!(Variant::Egzumer.rclass(), "UVK5RadioEgzumer");
    assert_eq!(Variant::Egzumer.variant_tag(), "egzumer");
    // F4HWN: v4.x only (V1 hardware, verified map). v5+ is
    // UV-K1/UV-K5 V3 firmware with a different map; pre-v4 is
    // unverified; lookalikes do not match.
    for fw in ["F4HWN v4.3", "F4HWN v4.0", "F4HWN v4.2.1"] {
        assert_eq!(classify_firmware(fw), Variant::F4hwn, "{}", fw);
    }
    assert_eq!(Variant::F4hwn.label(), "F4HWN custom firmware");
    assert_eq!(Variant::F4hwn.rclass(), "UVK5RadioEgzumer");
    assert_eq!(Variant::F4hwn.variant_tag(), "f4hwn");
    assert!(Variant::F4hwn.egzumer_family());
    assert!(Variant::Egzumer.egzumer_family());
    assert!(!Variant::Stock.egzumer_family());
    for fw in [
        "EGZUMER", "EGZUMERv0.22", "losehu", "F4HWN", "F4HWNv4.3", "f4hwn v4.3", "F4HWN v3.9",
        "F4HWN v5.8.0", "F4HWN v7.0.0", "7.02.01", "7.04.01", "OSFW-other", "",
    ] {
        assert_eq!(classify_firmware(fw), Variant::Restricted, "{}", fw);
    }
}

#[test]
fn hello_reply_parsing() {
    let mut reply = vec![0x15, 0x05, 0x10, 0x00];
    reply.extend_from_slice(b"app_2.01.17\x00\x00\x00");
    assert_eq!(uvk5::parse_hello_reply(&reply).unwrap(), "app_2.01.17");
    // Programming mode (PTT held at power-on) is refused by name.
    let err = uvk5::parse_hello_reply(&[0x18, 0x05, 0x00, 0x00]).unwrap_err();
    assert!(err.contains("programming mode"), "{}", err);
}

#[test]
fn packet_framing_matches_chirp() {
    // Golden bytes from CHIRP's _send_command itself.
    let hello = uvk5::frame_command(&[0x14, 0x05, 0x04, 0x00, 0x6A, 0x39, 0x57, 0x64]);
    assert_eq!(
        hello,
        vec![
            0xAB, 0xCD, 0x08, 0x00, 0x02, 0x69, 0x10, 0xE6, 0x44, 0xA8, 0x5A, 0x24, 0xB9, 0xA9, 0xDC,
            0xBA
        ]
    );
    let readmem = uvk5::frame_command(&[
        0x1B, 0x05, 0x08, 0x00, 0x00, 0x00, 0x80, 0x00, 0x6A, 0x39, 0x57, 0x64,
    ]);
    assert_eq!(
        readmem,
        vec![
            0xAB, 0xCD, 0x0C, 0x00, 0x0D, 0x69, 0x1C, 0xE6, 0x2E, 0x91, 0x8D, 0x40, 0x4B, 0x0C, 0x82,
            0x24, 0x56, 0xEC, 0xDC, 0xBA
        ]
    );
    assert_eq!(uvk5::crc16_xmodem(&[0x14, 0x05, 0x04, 0x00, 0x6A, 0x39, 0x57, 0x64]), 0x9C98);
    // XOR is its own inverse.
    let data: Vec<u8> = (0..64).collect();
    assert_eq!(uvk5::xor_obfuscate(&uvk5::xor_obfuscate(&data)), data);
}

#[test]
fn metadata_trailer_round_trip() {
    let image = fixture_with_firmware("5.00.01");
    let (raw_len, json) = split_metadata(&image);
    assert_eq!(raw_len, uvk5::MEM_SIZE);
    assert!(json.unwrap().contains("5.00.01"));
    assert_eq!(metadata_field(&image, "model").unwrap(), "UV-K5");
    let (raw_len, json) = split_metadata(&image[..uvk5::MEM_SIZE]);
    assert_eq!(raw_len, uvk5::MEM_SIZE);
    assert!(json.is_none());
}

#[test]
fn validate_flags_unknown_and_restricted_firmware() {
    let d = drv();
    let raw = FIXTURE[..uvk5::MEM_SIZE].to_vec();
    let problems = d.validate_image(&raw);
    assert!(problems.iter().any(|p| p.contains("no CHIRP metadata")), "{:?}", problems);
    let restricted = fixture_with_firmware("losehu");
    let problems = d.validate_image(&restricted);
    assert!(problems.iter().any(|p| p.contains("download-only")), "{:?}", problems);
    // Editing a restricted image is refused (CHIRP read-only).
    let mut image = restricted.clone();
    let mut ch = Channel::empty(1);
    ch.empty = false;
    ch.freq_hz = 146_520_000;
    ch.tuning_step_x100 = 1250;
    let err = d.set_channel(&mut image, &ch).unwrap_err();
    assert!(err.contains("read-only"), "{}", err);
    // An egzumer image validates clean and is editable.
    let egzumer = fixture_with_firmware("EGZUMER v0.22");
    assert_eq!(d.validate_image(&egzumer), Vec::<String>::new());
    let mut image = egzumer.clone();
    d.set_channel(&mut image, &ch).unwrap();
    assert_eq!(d.get_channel(&image, 1).unwrap().freq_hz, 146_520_000);
}

// ---------- mock radio ----------

/// A scripted UV-K5 on the other end of the Transport trait.
/// Implements the packet framing independently (own XOR/CRC code)
/// so a framing bug cannot cancel itself out.
struct MockRadio {
    image: Vec<u8>, // 0x2000 EEPROM
    firmware: String,
    programming_mode: bool,
    inbox: Vec<u8>,
    written: Vec<(usize, Vec<u8>)>,
    resets: usize,
    hellos: usize,
}

const XOR_TABLE: [u8; 16] = [22, 108, 20, 230, 46, 145, 13, 64, 33, 53, 213, 64, 19, 3, 233, 128];

fn mock_xor(data: &[u8]) -> Vec<u8> {
    data.iter()
        .enumerate()
        .map(|(i, b)| b ^ XOR_TABLE[i % 16])
        .collect()
}

fn mock_crc(data: &[u8]) -> u16 {
    let mut crc: u16 = 0;
    for &byte in data {
        crc ^= (byte as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn mock_frame(body: &[u8]) -> Vec<u8> {
    let mut payload = body.to_vec();
    payload.extend_from_slice(&mock_crc(body).to_le_bytes());
    let mut out = vec![0xAB, 0xCD, body.len() as u8, 0x00];
    out.extend_from_slice(&mock_xor(&payload));
    out.extend_from_slice(&[0xDC, 0xBA]);
    out
}

impl MockRadio {
    fn new(firmware: &str) -> MockRadio {
        MockRadio {
            image: FIXTURE[..uvk5::MEM_SIZE].to_vec(),
            firmware: firmware.to_string(),
            programming_mode: false,
            inbox: Vec::new(),
            written: Vec::new(),
            resets: 0,
            hellos: 0,
        }
    }

    fn reply(&mut self, body: &[u8]) {
        self.inbox.extend_from_slice(&mock_frame(body));
    }
}

impl Transport for MockRadio {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        // One framed command per write.
        assert_eq!(&data[0..2], &[0xAB, 0xCD], "bad frame header");
        assert_eq!(&data[data.len() - 2..], &[0xDC, 0xBA], "bad frame footer");
        let len = data[2] as usize;
        let payload = mock_xor(&data[4..4 + len + 2]);
        let (body, crc) = payload.split_at(len);
        assert_eq!(
            u16::from_le_bytes([crc[0], crc[1]]),
            mock_crc(body),
            "driver sent a bad CRC"
        );
        match body[0] {
            0x14 => {
                // hello
                self.hellos += 1;
                if self.programming_mode {
                    self.reply(&[0x18, 0x05, 0x00, 0x00]);
                } else {
                    let mut reply = vec![0x15, 0x05, 0x00, 0x00];
                    reply.extend_from_slice(self.firmware.as_bytes());
                    reply.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
                    reply[2] = (reply.len() - 4) as u8;
                    self.reply(&reply);
                }
            }
            0x1B => {
                // readmem
                let offset = u16::from_le_bytes([body[4], body[5]]) as usize;
                let length = body[6] as usize;
                let mut reply = vec![
                    0x1C,
                    0x05,
                    (length + 4) as u8,
                    0x00,
                    body[4],
                    body[5],
                    body[6],
                    0x00,
                ];
                reply.extend_from_slice(&self.image[offset..offset + length]);
                self.reply(&reply);
            }
            0x1D => {
                // writemem
                let offset = u16::from_le_bytes([body[4], body[5]]) as usize;
                let length = body[6] as usize;
                let data = body[12..12 + length].to_vec();
                self.image[offset..offset + length].copy_from_slice(&data);
                self.written.push((offset, data));
                self.reply(&[0x1E, 0x05, 0x04, 0x00, body[4], body[5], body[6], 0x01]);
            }
            0xDD => {
                self.resets += 1;
            }
            other => panic!("mock radio got unknown command {:02x}", other),
        }
        Ok(())
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        if self.inbox.len() < buf.len() {
            return Err("mock radio: timeout".to_string());
        }
        buf.copy_from_slice(&self.inbox[..buf.len()]);
        self.inbox.drain(..buf.len());
        Ok(())
    }

    fn flush_input(&mut self) {
        self.inbox.clear();
    }
}

#[test]
fn mock_download_stock_and_restricted() {
    let d = drv();
    let mut radio = MockRadio::new("app_2.01.17");
    let mut progress_calls = 0;
    let (image, fw) = d
        .download_with_firmware(&mut radio, &mut |_, _, _| progress_calls += 1)
        .unwrap();
    assert_eq!(fw, "app_2.01.17");
    assert_eq!(image, FIXTURE[..uvk5::MEM_SIZE]);
    assert_eq!(progress_calls, uvk5::MEM_SIZE / uvk5::MEM_BLOCK);

    // Egzumer firmware downloads normally (full read/write).
    let mut radio = MockRadio::new("EGZUMER v0.22");
    let (image, fw) = d.download_with_firmware(&mut radio, &mut |_, _, _| {}).unwrap();
    assert_eq!(fw, "EGZUMER v0.22");
    assert_eq!(image.len(), uvk5::MEM_SIZE);

    // Restricted firmware still downloads (read-only image).
    let mut radio = MockRadio::new("losehu");
    let (image, fw) = d.download_with_firmware(&mut radio, &mut |_, _, _| {}).unwrap();
    assert_eq!(fw, "losehu");
    assert_eq!(image.len(), uvk5::MEM_SIZE);

    // Programming mode is named, not a mystery failure.
    let mut radio = MockRadio::new("app_2.01.17");
    radio.programming_mode = true;
    let err = d.download(&mut radio, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("programming mode"), "{}", err);
}

#[test]
fn mock_upload_writes_prog_region_only_and_resets() {
    let d = drv();
    let mut image = fixture_with_firmware("app_2.01.17");
    let mut ch = d.get_channel(&image, 1).unwrap();
    ch.name = "EDITED".to_string();
    d.set_channel(&mut image, &ch).unwrap();
    // Scribble in calibration: must never be written.
    image[0x1F00] = 0x42;

    let mut radio = MockRadio::new("app_2.01.17");
    let cal_before = radio.image[uvk5::PROG_SIZE..].to_vec();
    d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap();

    assert_eq!(radio.written.len(), uvk5::PROG_SIZE / uvk5::MEM_BLOCK);
    assert!(radio
        .written
        .iter()
        .all(|(off, data)| *off < uvk5::PROG_SIZE && data.len() == uvk5::MEM_BLOCK));
    assert_eq!(radio.image[uvk5::PROG_SIZE..], cal_before[..]);
    assert_eq!(d.get_channel(&radio.image, 1).unwrap().name, "EDITED");
    assert_eq!(radio.resets, 1);
}

#[test]
fn mock_upload_refusals_write_zero_blocks() {
    let d = drv();

    // Firmware mismatch between image and radio.
    let image = fixture_with_firmware("app_2.01.17");
    let mut radio = MockRadio::new("5.00.01");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(radio.written.is_empty(), "nothing may be written");

    // Restricted radio firmware: CHIRP disables upload.
    let image = fixture_with_firmware("losehu");
    let mut radio = MockRadio::new("losehu");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("Upload is disabled"), "{}", err);
    assert!(radio.written.is_empty());

    // Egzumer image to a stock radio, and stock image to an
    // egzumer radio: firmware mismatch, zero blocks either way.
    let image = fixture_with_firmware("EGZUMER v0.22");
    let mut radio = MockRadio::new("app_2.01.17");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(err.contains("egzumer custom firmware"), "{}", err);
    assert!(radio.written.is_empty());
    let image = fixture_with_firmware("app_2.01.17");
    let mut radio = MockRadio::new("EGZUMER v0.22");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(radio.written.is_empty());

    // No firmware identity in the image: refuse before hello.
    let raw = FIXTURE[..uvk5::MEM_SIZE].to_vec();
    let mut radio = MockRadio::new("app_2.01.17");
    let err = d.upload(&mut radio, &raw, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("no firmware identity"), "{}", err);
    assert!(radio.written.is_empty());
    assert_eq!(radio.hellos, 0);
}

#[test]
fn verify_backup_gates_on_firmware_identity() {
    let d = drv();
    let image = fixture_with_firmware("app_2.01.17");
    let backup = fixture_with_firmware("app_2.01.17");
    assert!(d.verify_backup(&image, &backup, "b.img").is_ok());
    let other = fixture_with_firmware("5.00.01");
    assert!(d.verify_backup(&image, &other, "b.img").is_err());
    let raw = FIXTURE[..uvk5::MEM_SIZE].to_vec();
    assert!(d.verify_backup(&raw, &backup, "b.img").is_err());
    let restricted = fixture_with_firmware("losehu");
    assert!(d.verify_backup(&restricted, &restricted, "b.img").is_err());
    // Egzumer image + egzumer backup passes; cross-variant fails.
    let egzumer = fixture_with_firmware("EGZUMER v0.22");
    assert!(d.verify_backup(&egzumer, &egzumer, "b.img").is_ok());
    assert!(d.verify_backup(&egzumer, &backup, "b.img").is_err());
    assert!(d.verify_backup(&image, &egzumer, "b.img").is_err());
}

// ---------- egzumer firmware ----------

/// Synthetic egzumer image: CHIRP fixture EEPROM bytes relabeled
/// EGZUMER, with egzumer-specific channel encodings written
/// through the driver. NOT a hardware capture — constructed from
/// the documented egzumer memory map (CHIRP uvk5_egzumer.py).
fn synthetic_egzumer_image() -> Vec<u8> {
    let d = drv();
    let mut image = fixture_with_firmware("EGZUMER v0.22");
    // ENABLE_WIDE_RX build-option bit (0x1FF1 bit 1).
    image[0x1FF1] |= 0x02;
    // Egzumer settings bytes toroid must preserve untouched:
    // scan-list defaults/priority, flock/AM-fix block, DTMF
    // contacts, calibration.
    image[0x0F18] = 0x02;
    image[0x0F40] = 0x5A;
    image[0x1C00] = 0xA5;
    image[0x1E00] = 0x3C;

    // USB demodulation + Apollo Quindar PTT-ID + 8.33 kHz step +
    // both scan lists: none of these exist in stock encoding.
    let mut usb = Channel::empty(60);
    usb.empty = false;
    usb.freq_hz = 124_200_000;
    usb.name = "SDF TWR".to_string();
    usb.duplex = Duplex::Off;
    usb.mode = Mode::Usb;
    usb.power = Power::Low;
    usb.pttid = 4;
    usb.tuning_step_x100 = 833;
    usb.scanlists = 3;
    d.set_channel(&mut image, &usb).unwrap();
    // Compander bits (attribute 0x30) are unmodeled and must
    // survive a get/set round-trip.
    image[0x0D60 + 59] |= 0x20;

    // AM airband RX-only, DCS repeater, CTCSS repeater.
    let mut am = Channel::empty(61);
    am.empty = false;
    am.freq_hz = 119_500_000;
    am.name = "LOU TWR".to_string();
    am.duplex = Duplex::Off;
    am.mode = Mode::Am;
    am.power = Power::Low;
    am.tuning_step_x100 = 2500;
    d.set_channel(&mut image, &am).unwrap();

    let mut dcs = Channel::empty(62);
    dcs.empty = false;
    dcs.freq_hz = 442_500_000;
    dcs.name = "N4TNS DCS".to_string();
    dcs.duplex = Duplex::Plus;
    dcs.offset_hz = 5_000_000;
    dcs.tmode = ToneMode::Dtcs;
    dcs.dtcs = 365;
    dcs.rx_dtcs = 365;
    dcs.power = Power::High;
    dcs.tuning_step_x100 = 500;
    dcs.scanlists = 1;
    d.set_channel(&mut image, &dcs).unwrap();
    image
}

#[test]
fn egzumer_encoding_round_trips_byte_identical() {
    let d = drv();
    let image = synthetic_egzumer_image();
    assert_eq!(d.validate_image(&image), Vec::<String>::new());

    let usb = d.get_channel(&image, 60).unwrap();
    assert_eq!(usb.mode, Mode::Usb);
    assert_eq!(usb.pttid, 4);
    assert_eq!(usb.tuning_step_x100, 833);
    assert_eq!(usb.scanlists, 3);
    assert_eq!(usb.duplex, Duplex::Off);
    // Byte 0x0B: modulation 2 (USB) << 4 | shift 2 (off fakes -).
    assert_eq!(image[59 * 16 + 11], 0x22);
    let am = d.get_channel(&image, 61).unwrap();
    assert_eq!(am.mode, Mode::Am);
    assert_eq!(image[60 * 16 + 11], 0x12);
    let dcs = d.get_channel(&image, 62).unwrap();
    assert_eq!(dcs.tmode, ToneMode::Dtcs);
    assert_eq!(dcs.dtcs, 365);

    // Get/set every live channel: byte-identical, including
    // compander bits, egzumer settings, and calibration.
    let mut again = image.clone();
    for n in 1..=200 {
        let ch = d.get_channel(&image, n).unwrap();
        if !ch.empty {
            d.set_channel(&mut again, &ch).unwrap();
        }
    }
    assert_eq!(again, image);
}

#[test]
fn egzumer_single_edit_is_isolated_and_preserves_settings() {
    let d = drv();
    let image = synthetic_egzumer_image();
    let mut edited = image.clone();
    let mut ch = d.get_channel(&edited, 62).unwrap();
    ch.name = "RENAMED".to_string();
    d.set_channel(&mut edited, &ch).unwrap();
    let name_range = (0x0F50 + 61 * 16)..(0x0F50 + 62 * 16);
    for (i, (a, b)) in image.iter().zip(edited.iter()).enumerate() {
        if a != b {
            assert!(name_range.contains(&i), "byte {:#x} changed outside name", i);
        }
    }
    // Egzumer settings / contacts / calibration / build options.
    for addr in [0x0F18, 0x0F40, 0x1C00, 0x1E00, 0x1FF1] {
        assert_eq!(edited[addr], image[addr], "byte {:#x} preserved", addr);
    }
}

#[test]
fn egzumer_only_fields_refused_on_stock() {
    let d = drv();
    let mut stock = fixture_with_firmware("app_2.01.17");
    let before = stock.clone();
    let mut ch = Channel::empty(60);
    ch.empty = false;
    ch.freq_hz = 124_200_000;
    ch.mode = Mode::Usb;
    ch.tuning_step_x100 = 500;
    assert!(d.set_channel(&mut stock, &ch).is_err(), "USB on stock");
    ch.mode = Mode::Am;
    ch.pttid = 4;
    assert!(d.set_channel(&mut stock, &ch).is_err(), "PTT-ID 4 on stock");
    ch.pttid = 0;
    ch.tuning_step_x100 = 833;
    assert!(d.set_channel(&mut stock, &ch).is_err(), "8.33 step on stock");
    assert_eq!(stock, before, "refusals touch no byte");

    // The same fields are accepted on an egzumer image, and an
    // egzumer-only step index decodes back.
    let mut egzumer = fixture_with_firmware("EGZUMER v0.22");
    ch.mode = Mode::Usb;
    ch.pttid = 4;
    d.set_channel(&mut egzumer, &ch).unwrap();
    let back = d.get_channel(&egzumer, 60).unwrap();
    assert_eq!(back.mode, Mode::Usb);
    assert_eq!(back.pttid, 4);
    assert_eq!(back.tuning_step_x100, 833);
}

#[test]
fn egzumer_band_tables_follow_wide_rx_bit() {
    // Wide: 18-108 is band 0; standard: 50-76 only, 600 cap.
    assert_eq!(uvk5::find_band_egzumer(90_000_000, true), Some(0));
    assert_eq!(uvk5::find_band_egzumer(90_000_000, false), None);
    assert_eq!(uvk5::find_band_egzumer(108_000_000, true), Some(0));
    assert_eq!(uvk5::find_band_egzumer(124_200_000, false), Some(1));
    assert_eq!(uvk5::find_band_egzumer(146_520_000, false), Some(2));
    assert_eq!(uvk5::find_band_egzumer(462_600_000, false), Some(5));
    assert_eq!(uvk5::find_band_egzumer(900_000_000, true), Some(6));
    assert_eq!(uvk5::find_band_egzumer(900_000_000, false), None);
}

#[test]
fn louisville_csv_imports_into_egzumer_image() {
    let d = drv();
    let text = include_str!("fixtures/louisville-uvk5.csv");
    let rows = import_csv(text).unwrap();
    assert_eq!(rows.len(), 155);

    // Clean-slate import, as toroid's import-csv --clear does.
    let mut image = synthetic_egzumer_image();
    for n in 1..=200 {
        d.set_channel(&mut image, &Channel::empty(n)).unwrap();
    }
    for ch in &rows {
        d.set_channel(&mut image, ch).unwrap();
    }
    assert_eq!(d.validate_image(&image), Vec::<String>::new());
    let live: Vec<Channel> = (1..=200)
        .map(|n| d.get_channel(&image, n).unwrap())
        .filter(|c| !c.empty)
        .collect();
    assert_eq!(live.len(), 155);
    // Spot checks across banks: calling, SKYWARN, GMRS RX-only,
    // AM tower, NOAA.
    assert_eq!(live[0].name, "2M CALL");
    let skywarn = live.iter().find(|c| c.name == "SKYWARN").unwrap();
    assert_eq!(skywarn.freq_hz, 146_700_000);
    assert_eq!(skywarn.duplex, Duplex::Minus);
    assert_eq!(skywarn.rtone_x10, 797);
    let gmrs = live.iter().find(|c| c.name == "GMRS FKNOB").unwrap();
    assert_eq!(gmrs.duplex, Duplex::Off);
    let sdf = live.iter().find(|c| c.name == "SDF TWR").unwrap();
    assert_eq!(sdf.mode, Mode::Am);
    assert_eq!(sdf.duplex, Duplex::Off);
    assert_eq!(sdf.tuning_step_x100, 2500);
    let wx = live.iter().find(|c| c.name == "WX LOU").unwrap();
    assert_eq!(wx.freq_hz, 162_475_000);
    // DCS repeaters survive.
    assert!(live.iter().any(|c| c.tmode == ToneMode::Dtcs && c.dtcs == 365));

    // Export round-trips the imported rows.
    let exported = export_csv(&live, &|p| d.power_watts(p));
    let reimported = import_csv(&exported).unwrap();
    assert_eq!(reimported.len(), 155);
    for (a, b) in rows.iter().zip(reimported.iter()) {
        assert_eq!(a.number, b.number);
        assert_eq!(a.name, b.name);
        assert_eq!(a.freq_hz, b.freq_hz);
        assert_eq!(a.duplex, b.duplex);
        assert_eq!(a.mode, b.mode);
        assert_eq!(a.tmode, b.tmode);
    }
    // Firmware identity survives the import.
    assert_eq!(d.image_firmware(&image), "EGZUMER v0.22");
}

#[test]
fn mock_upload_egzumer_writes_prog_region_only() {
    let d = drv();
    let mut image = synthetic_egzumer_image();
    let mut ch = d.get_channel(&image, 62).unwrap();
    ch.name = "EDITED".to_string();
    d.set_channel(&mut image, &ch).unwrap();
    image[0x1F00] = 0x42; // calibration scribble: never written

    let mut radio = MockRadio::new("EGZUMER v0.22");
    radio.image = synthetic_egzumer_image()[..uvk5::MEM_SIZE].to_vec();
    let above_prog = radio.image[uvk5::PROG_SIZE..].to_vec();
    d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap();

    assert_eq!(radio.written.len(), uvk5::PROG_SIZE / uvk5::MEM_BLOCK);
    assert!(radio
        .written
        .iter()
        .all(|(off, data)| *off < uvk5::PROG_SIZE && data.len() == uvk5::MEM_BLOCK));
    assert_eq!(radio.image[uvk5::PROG_SIZE..], above_prog[..]);
    // Radio image now carries the edit, decoded as egzumer.
    let mut radio_image = radio.image.clone();
    radio_image.extend_from_slice(&make_metadata_trailer(&[(
        "uvk5_firmware",
        "EGZUMER v0.22",
    )]));
    assert_eq!(d.get_channel(&radio_image, 62).unwrap().name, "EDITED");
    assert_eq!(radio.resets, 1);
}

// ---------- F4HWN v4.x firmware ----------

/// Synthetic F4HWN image: CHIRP fixture EEPROM bytes relabeled
/// "F4HWN v4.3", with F4HWN-specific encodings written through
/// the driver plus raw bytes for the levels toroid's three
/// power levels do not name. NOT a hardware capture —
/// constructed from the F4HWN CHIRP driver v4.3.0 memory format
/// and the v4.3 firmware source.
fn synthetic_f4hwn_image() -> Vec<u8> {
    let d = drv();
    let mut image = fixture_with_firmware("F4HWN v4.3");
    // ENABLE_WIDE_RX build-option bit (0x1FF1 bit 1), same place
    // as egzumer; F4HWN settings above PROG_SIZE (0x1FF2..) and
    // settings-region bytes toroid must preserve untouched.
    image[0x1FF1] |= 0x02;
    image[0x0F18] = 0x05; // scan-list default/enables (3 lists)
    image[0x0F40] = 0x08; // flock (extended F4HWN list)
    image[0x1C00] = 0xA5; // DTMF contacts
    image[0x1E00] = 0x3C; // calibration
    image[0x1FF3] = 0x77; // spectrum state
    image[0x1FF7] = 0x21; // set_pwr/set_ptt

    // USB + Apollo PTT-ID + 8.33 step + all three scan lists +
    // TX lock + BCLO: F4HWN byte 0x0C / attribute layout.
    let mut usb = Channel::empty(60);
    usb.empty = false;
    usb.freq_hz = 124_200_000;
    usb.name = "SDF TWR".to_string();
    usb.duplex = Duplex::Off;
    usb.mode = Mode::Usb;
    usb.power = Power::Low;
    usb.pttid = 4;
    usb.tuning_step_x100 = 833;
    usb.scanlists = 7;
    usb.tx_lock = true;
    usb.bcl = true;
    d.set_channel(&mut image, &usb).unwrap();
    // Compander bits (attribute 0x18 on F4HWN) are unmodeled
    // and must survive a get/set round-trip.
    image[0x0D60 + 59] |= 0x10;

    // AM airband, MID power (6), scan list 3 only.
    let mut am = Channel::empty(61);
    am.empty = false;
    am.freq_hz = 119_500_000;
    am.name = "LOU TWR".to_string();
    am.duplex = Duplex::Off;
    am.mode = Mode::Am;
    am.power = Power::Medium;
    am.tuning_step_x100 = 2500;
    am.scanlists = 4;
    d.set_channel(&mut image, &am).unwrap();

    // A LOW2 channel (power bits 0b010) written raw, as the
    // radio itself would store it: toroid reads it as Low and
    // must preserve the exact bits on rewrite.
    let mut low2 = Channel::empty(62);
    low2.empty = false;
    low2.freq_hz = 146_520_000;
    low2.name = "2M CALL".to_string();
    low2.power = Power::Low;
    low2.tuning_step_x100 = 500;
    low2.scanlists = 5; // lists 1+3
    d.set_channel(&mut image, &low2).unwrap();
    image[61 * 16 + 12] = (image[61 * 16 + 12] & !0x1C) | (0b010 << 2);
    image
}

#[test]
fn f4hwn_encoding_round_trips_byte_identical() {
    let d = drv();
    let image = synthetic_f4hwn_image();
    assert_eq!(d.validate_image(&image), Vec::<String>::new());
    assert_eq!(d.image_firmware(&image), "F4HWN v4.3");

    let usb = d.get_channel(&image, 60).unwrap();
    assert_eq!(usb.mode, Mode::Usb);
    assert_eq!(usb.pttid, 4);
    assert_eq!(usb.tuning_step_x100, 833);
    assert_eq!(usb.scanlists, 7);
    assert!(usb.tx_lock);
    assert!(usb.bcl);
    assert_eq!(usb.power, Power::Low);
    // Byte 0x0B modulation 2 (USB) | shift 2; byte 0x0C:
    // tx_lock 0x40 | bclo 0x20 | LOW5 0b101<<2 | narrow 0x02.
    assert_eq!(image[59 * 16 + 11], 0x22);
    assert_eq!(image[59 * 16 + 12], 0x40 | 0x20 | 0x14 | 0x02);
    // Attribute: scanlistx 7<<5 | compander 0x18 (0x10 set
    // above, 0x08 carried from the fixture) | band 1.
    assert_eq!(image[0x0D60 + 59], 0xE0 | 0x18 | 1);

    let am = d.get_channel(&image, 61).unwrap();
    assert_eq!(am.mode, Mode::Am);
    assert_eq!(am.power, Power::Medium);
    assert_eq!(am.scanlists, 4);
    assert!(!am.tx_lock);
    assert_eq!((image[60 * 16 + 12] >> 2) & 0x07, 0b110); // MID

    let low2 = d.get_channel(&image, 62).unwrap();
    assert_eq!(low2.power, Power::Low);
    assert_eq!(low2.scanlists, 5);

    // Get/set every live channel: byte-identical, including
    // LOW2 power bits, compander, F4HWN settings, calibration.
    // (Fixture channels were stock-encoded; under F4HWN rules
    // they still decode/re-encode to themselves because power
    // bits are preserved at the same coarse level and the
    // attribute compander/is_free bits ride through.)
    let mut again = image.clone();
    for n in 1..=200 {
        let ch = d.get_channel(&image, n).unwrap();
        if !ch.empty {
            d.set_channel(&mut again, &ch).unwrap();
        }
    }
    assert_eq!(again, image);
}

#[test]
fn f4hwn_single_edit_is_isolated_and_preserves_settings() {
    let d = drv();
    let image = synthetic_f4hwn_image();
    let mut edited = image.clone();
    let mut ch = d.get_channel(&edited, 62).unwrap();
    ch.name = "RENAMED".to_string();
    d.set_channel(&mut edited, &ch).unwrap();
    let name_range = (0x0F50 + 61 * 16)..(0x0F50 + 62 * 16);
    for (i, (a, b)) in image.iter().zip(edited.iter()).enumerate() {
        if a != b {
            assert!(name_range.contains(&i), "byte {:#x} changed outside name", i);
        }
    }
    for addr in [0x0F18, 0x0F40, 0x1C00, 0x1E00, 0x1FF1, 0x1FF3, 0x1FF7] {
        assert_eq!(edited[addr], image[addr], "byte {:#x} preserved", addr);
    }
    // Clearing a channel writes the F4HWN empty attribute
    // (scanlistx 7, band 7; compander preserved).
    let mut cleared = image.clone();
    d.set_channel(&mut cleared, &Channel::empty(60)).unwrap();
    assert_eq!(cleared[0x0D60 + 59], 0xE7 | 0x18);
    assert!(d.get_channel(&cleared, 60).unwrap().empty);
}

#[test]
fn f4hwn_power_change_writes_canonical_bits() {
    let d = drv();
    let mut image = synthetic_f4hwn_image();
    // LOW2 -> High is an actual change: canonical 0b111.
    let mut ch = d.get_channel(&image, 62).unwrap();
    ch.power = Power::High;
    d.set_channel(&mut image, &ch).unwrap();
    assert_eq!((image[61 * 16 + 12] >> 2) & 0x07, 0b111);
    // High -> Low: canonical LOW5 0b101, not LOW2.
    ch.power = Power::Low;
    d.set_channel(&mut image, &ch).unwrap();
    assert_eq!((image[61 * 16 + 12] >> 2) & 0x07, 0b101);
    // Scan list 3 does not exist on egzumer/stock.
    let mut egzumer = fixture_with_firmware("EGZUMER v0.22");
    let mut bad = Channel::empty(60);
    bad.empty = false;
    bad.freq_hz = 146_520_000;
    bad.tuning_step_x100 = 500;
    bad.scanlists = 4;
    assert!(d.set_channel(&mut egzumer, &bad).is_err());
    bad.scanlists = 8;
    let mut f4hwn = fixture_with_firmware("F4HWN v4.3");
    assert!(d.set_channel(&mut f4hwn, &bad).is_err());
}

#[test]
fn louisville_csv_imports_into_f4hwn_image() {
    let d = drv();
    let text = include_str!("fixtures/louisville-uvk5.csv");
    let rows = import_csv(text).unwrap();
    assert_eq!(rows.len(), 155);

    let mut image = synthetic_f4hwn_image();
    for n in 1..=200 {
        d.set_channel(&mut image, &Channel::empty(n)).unwrap();
    }
    for ch in &rows {
        d.set_channel(&mut image, ch).unwrap();
    }
    assert_eq!(d.validate_image(&image), Vec::<String>::new());
    let live: Vec<Channel> = (1..=200)
        .map(|n| d.get_channel(&image, n).unwrap())
        .filter(|c| !c.empty)
        .collect();
    assert_eq!(live.len(), 155);
    assert_eq!(live[0].name, "2M CALL");
    assert_eq!(live[0].power, Power::High);
    // CSV 5.0W -> HIGH bits 0b111; CSV 1.0W -> Low -> LOW5.
    assert_eq!((image[12] >> 2) & 0x07, 0b111);
    let low = live.iter().find(|c| c.power == Power::Low).unwrap();
    assert_eq!((image[(low.number - 1) * 16 + 12] >> 2) & 0x07, 0b101);
    let sdf = live.iter().find(|c| c.name == "SDF TWR").unwrap();
    assert_eq!(sdf.mode, Mode::Am);
    assert_eq!(sdf.duplex, Duplex::Off);
    assert_eq!(d.image_firmware(&image), "F4HWN v4.3");
    // F4HWN settings/calibration survived the import untouched.
    assert_eq!(image[0x1FF7], 0x21);
    assert_eq!(image[0x1E00], 0x3C);
}

#[test]
fn mock_download_upload_f4hwn_writes_prog_region_only() {
    let d = drv();
    let mut radio = MockRadio::new("F4HWN v4.3");
    radio.image = synthetic_f4hwn_image()[..uvk5::MEM_SIZE].to_vec();
    let (image, fw) = d.download_with_firmware(&mut radio, &mut |_, _, _| {}).unwrap();
    assert_eq!(fw, "F4HWN v4.3");
    assert_eq!(image.len(), uvk5::MEM_SIZE);

    let mut image = synthetic_f4hwn_image();
    let mut ch = d.get_channel(&image, 62).unwrap();
    ch.name = "EDITED".to_string();
    d.set_channel(&mut image, &ch).unwrap();
    image[0x1F00] = 0x42; // calibration scribble: never written
    image[0x1FF7] = 0x55; // F4HWN settings scribble: never written

    let mut radio = MockRadio::new("F4HWN v4.3");
    radio.image = synthetic_f4hwn_image()[..uvk5::MEM_SIZE].to_vec();
    let above_prog = radio.image[uvk5::PROG_SIZE..].to_vec();
    d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap();
    assert_eq!(radio.written.len(), uvk5::PROG_SIZE / uvk5::MEM_BLOCK);
    assert!(radio
        .written
        .iter()
        .all(|(off, data)| *off < uvk5::PROG_SIZE && data.len() == uvk5::MEM_BLOCK));
    assert_eq!(radio.image[uvk5::PROG_SIZE..], above_prog[..]);
    let mut radio_image = radio.image.clone();
    radio_image.extend_from_slice(&make_metadata_trailer(&[(
        "uvk5_firmware",
        "F4HWN v4.3",
    )]));
    assert_eq!(d.get_channel(&radio_image, 62).unwrap().name, "EDITED");
    assert_eq!(radio.resets, 1);
}

#[test]
fn mock_upload_cross_variant_and_restricted_write_zero_blocks() {
    let d = drv();
    // Egzumer image -> F4HWN radio and vice versa: the maps
    // differ, so both refuse with zero blocks written.
    let image = fixture_with_firmware("EGZUMER v0.22");
    let mut radio = MockRadio::new("F4HWN v4.3");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(err.contains("F4HWN custom firmware"), "{}", err);
    assert!(radio.written.is_empty());
    let image = fixture_with_firmware("F4HWN v4.3");
    let mut radio = MockRadio::new("EGZUMER v0.22");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(radio.written.is_empty());
    // Cross-version F4HWN also refuses (exact-string identity).
    let mut radio = MockRadio::new("F4HWN v4.2");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("firmware mismatch"), "{}", err);
    assert!(radio.written.is_empty());
    // F4HWN v5 (K1/V3 map) is restricted: download-only.
    let image = fixture_with_firmware("F4HWN v5.8.0");
    let mut radio = MockRadio::new("F4HWN v5.8.0");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("Upload is disabled"), "{}", err);
    assert!(radio.written.is_empty());
    // verify_backup gates the same way.
    let f4hwn = fixture_with_firmware("F4HWN v4.3");
    let egzumer = fixture_with_firmware("EGZUMER v0.22");
    assert!(d.verify_backup(&f4hwn, &f4hwn, "b.img").is_ok());
    assert!(d.verify_backup(&f4hwn, &egzumer, "b.img").is_err());
    assert!(d.verify_backup(&egzumer, &f4hwn, "b.img").is_err());
}
