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
    for fw in ["EGZUMER v0.21", "losehu", "7.02.01", "7.04.01", "OSFW-other", ""] {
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
    let restricted = fixture_with_firmware("EGZUMER v0.21");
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

    // Restricted firmware still downloads (read-only image).
    let mut radio = MockRadio::new("EGZUMER v0.21");
    let (image, fw) = d.download_with_firmware(&mut radio, &mut |_, _, _| {}).unwrap();
    assert_eq!(fw, "EGZUMER v0.21");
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
    let image = fixture_with_firmware("EGZUMER v0.21");
    let mut radio = MockRadio::new("EGZUMER v0.21");
    let err = d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap_err();
    assert!(err.contains("Upload is disabled"), "{}", err);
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
    let restricted = fixture_with_firmware("EGZUMER v0.21");
    assert!(d.verify_backup(&restricted, &restricted, "b.img").is_err());
}
