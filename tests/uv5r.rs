//! UV-5R driver tests. Fixture is CHIRP's own test image
//! (tests/images/Baofeng_UV-5R.img, GPL-3.0; see NOTICE), so decode
//! expectations below were cross-checked against CHIRP itself.

use toroid::channel::{Channel, Duplex, Mode, Power, ToneMode};
use toroid::csv::{export_csv, import_csv, CSV_HEADER};
use toroid::drivers::uv5r::{self, Uv5r};
use toroid::drivers::{Driver, Transport};
use toroid::Result;

const FIXTURE: &[u8] = include_bytes!("fixtures/Baofeng_UV-5R.img");

fn drv() -> Uv5r {
    Uv5r::fast()
}

#[test]
fn fixture_decodes_like_chirp() {
    let d = drv();
    // Spot values read out of CHIRP (BaofengUV5R.get_memory) itself.
    let ch0 = d.get_channel(FIXTURE, 0).unwrap();
    assert_eq!(ch0.freq_hz, 146_000_000);
    assert_eq!(ch0.duplex, Duplex::Simplex);
    assert_eq!(ch0.power, Power::High);

    let ch1 = d.get_channel(FIXTURE, 1).unwrap();
    assert_eq!(ch1.duplex, Duplex::Split);
    assert_eq!(ch1.offset_hz, 446_000_000);

    let ch25 = d.get_channel(FIXTURE, 25).unwrap();
    assert_eq!(ch25.name, "HTAC1");
    assert_eq!(ch25.freq_hz, 443_000_000);
    assert_eq!(ch25.duplex, Duplex::Plus);
    assert_eq!(ch25.offset_hz, 5_000_000);
    assert_eq!(ch25.tmode, ToneMode::Dtcs);
    assert_eq!(ch25.dtcs, 23);
    assert_eq!(ch25.power, Power::Low);
    assert_eq!(ch25.mode, Mode::Fm);

    let ch51 = d.get_channel(FIXTURE, 51).unwrap();
    assert_eq!(ch51.name, "WAPRIR");
    assert_eq!(ch51.tmode, ToneMode::Tsql);
    assert_eq!(ch51.ctone_x10, 1273);

    assert!(d.get_channel(FIXTURE, 2).unwrap().empty);
    assert!(d.get_channel(FIXTURE, 100).unwrap().empty);
    assert_eq!(uv5r::firmware_string(FIXTURE), "Ver  BFB231");
}

#[test]
fn unmodified_image_round_trips_byte_identical() {
    let d = drv();
    // Re-encoding every live channel from its decoded form must not
    // change a single byte anywhere in the image.
    let mut image = FIXTURE.to_vec();
    for n in 0..128 {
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
    let mut ch = d.get_channel(&image, 26).unwrap();
    ch.name = "NEWNAME".to_string();
    ch.freq_hz = 146_520_000;
    ch.duplex = Duplex::Simplex;
    ch.offset_hz = 0;
    d.set_channel(&mut image, &ch).unwrap();

    let mem_range = (0x0008 + 26 * 16)..(0x0008 + 27 * 16);
    let name_range = (0x1008 + 26 * 16)..(0x1008 + 26 * 16 + 7);
    for (i, (a, b)) in FIXTURE.iter().zip(image.iter()).enumerate() {
        if a != b {
            assert!(
                mem_range.contains(&i) || name_range.contains(&i),
                "byte {:#x} changed outside channel 26",
                i
            );
        }
    }
    let back = d.get_channel(&image, 26).unwrap();
    assert_eq!(back.name, "NEWNAME");
    assert_eq!(back.freq_hz, 146_520_000);
}

#[test]
fn validate_fixture_only_flags_size() {
    let problems = drv().validate_image(FIXTURE);
    assert_eq!(problems.len(), 1, "{:?}", problems);
    assert!(problems[0].contains("nonstandard image size"));
}

#[test]
fn csv_round_trip() {
    let d = drv();
    let channels: Vec<Channel> = (0..128)
        .map(|n| d.get_channel(FIXTURE, n).unwrap())
        .collect();
    let text = export_csv(&channels, &|p| d.power_watts(p));
    assert!(text.starts_with(&CSV_HEADER.join(",")));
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
        assert_eq!(a.rtone_x10, b.rtone_x10);
        assert_eq!(a.ctone_x10, b.ctone_x10);
        assert_eq!(a.dtcs, b.dtcs);
        assert_eq!(a.power, b.power);
        assert_eq!(a.mode, b.mode);
        assert_eq!(a.skip, b.skip);
    }
}

#[test]
fn encode_decode_cross_and_extras() {
    let d = drv();
    let mut image = synthetic_image();
    let mut ch = Channel::empty(7);
    ch.empty = false;
    ch.freq_hz = 462_562_500; // GMRS simplex, in UHF band
    ch.name = "GMRS1".to_string();
    ch.tmode = ToneMode::Cross;
    ch.cross_mode = "DTCS->Tone".to_string();
    ch.dtcs = 645;
    ch.dtcs_polarity = "RN".to_string();
    ch.ctone_x10 = 1567;
    ch.power = Power::Low;
    ch.mode = Mode::Nfm;
    ch.skip = true;
    ch.bcl = true;
    ch.pttid = 3;
    ch.scode = 14;
    d.set_channel(&mut image, &ch).unwrap();
    let back = d.get_channel(&image, 7).unwrap();
    assert_eq!(back, ch);

    // RX-only
    let mut wx = Channel::empty(8);
    wx.empty = false;
    wx.freq_hz = 162_550_000;
    wx.name = "WX".to_string();
    wx.duplex = Duplex::Off;
    d.set_channel(&mut image, &wx).unwrap();
    assert_eq!(d.get_channel(&image, 8).unwrap(), wx);

    // Out-of-band and bad names are refused before touching bytes.
    let before = image.clone();
    let mut bad = wx.clone();
    bad.number = 9;
    bad.freq_hz = 300_000_000;
    assert!(d.set_channel(&mut image, &bad).is_err());
    bad.freq_hz = 146_520_000;
    bad.name = "TOOLONGNAME".to_string();
    assert!(d.set_channel(&mut image, &bad).is_err());
    assert_eq!(image, before);
}

/// Full-size synthetic image: fixture main block + aux padded out,
/// dropped-byte marker cleared. Generated from the memory map.
fn synthetic_image() -> Vec<u8> {
    let mut image = vec![0xFFu8; uv5r::FULL_SIZE];
    image[0..8].copy_from_slice(&FIXTURE[0..8]);
    image[0x0008..0x1808].copy_from_slice(&FIXTURE[0x0008..0x1808]);
    // Fixture carries trailing bytes past a full download's aux
    // block; take only the aux-sized prefix.
    let aux_len = (uv5r::FULL_SIZE - 0x1808).min(FIXTURE.len() - 0x1808);
    image[0x1808..0x1808 + aux_len].copy_from_slice(&FIXTURE[0x1808..0x1808 + aux_len]);
    // Byte the radio would drop on newer firmware; clear = legacy.
    image[0x1808 + 0x100 + 15] = 0x00;
    image
}

// ---------- mock radio ----------

/// A scripted UV-5R on the other end of the Transport trait.
/// Speaks ident + 'S'/'X' block protocol against an in-memory image.
struct MockRadio {
    /// Radio-addressed memory: main 0x0000..0x1800, aux 0x1EC0..0x2000
    /// stored at file offsets (image layout).
    image: Vec<u8>,
    ident: Vec<u8>,
    accept_magics: Vec<Vec<u8>>,
    inbox: Vec<u8>,   // bytes queued for the driver to read
    magic_buf: Vec<u8>,
    state: State,
    first_command: bool,
    written_blocks: Vec<(u16, Vec<u8>)>,
}

#[derive(PartialEq)]
enum State {
    Ident,
    AwaitIdentRequest, // got ACK out, waiting for 0x02
    AwaitSecondAck,    // sent ident, waiting for 0x06
    Commands,
}

const MAGIC_291: &[u8] = &[0x50, 0xBB, 0xFF, 0x20, 0x12, 0x07, 0x25];
const MAGIC_ORIG: &[u8] = &[0x50, 0xBB, 0xFF, 0x01, 0x25, 0x98, 0x4D];
const MAGIC_UV5X3: &[u8] = &[0x50, 0x0D, 0x0C, 0x20, 0x16, 0x03, 0x28];

impl MockRadio {
    fn new(image: Vec<u8>) -> MockRadio {
        MockRadio {
            ident: image[0..8].to_vec(),
            image,
            accept_magics: vec![MAGIC_291.to_vec(), MAGIC_ORIG.to_vec()],
            inbox: Vec::new(),
            magic_buf: Vec::new(),
            state: State::Ident,
            first_command: true,
            written_blocks: Vec::new(),
        }
    }

    fn radio_read(&self, addr: u16, size: usize) -> Vec<u8> {
        let addr = addr as usize;
        if addr >= 0x1EC0 {
            let off = uv5r::MAIN_END + (addr - 0x1EC0);
            self.image[off..off + size].to_vec()
        } else if addr >= 0x1800 {
            vec![0xFF; size] // gap between main and aux
        } else {
            self.image[8 + addr..8 + addr + size].to_vec()
        }
    }

    fn radio_write(&mut self, addr: u16, data: &[u8]) {
        let addr = addr as usize;
        let off = if addr >= 0x1EC0 {
            uv5r::MAIN_END + (addr - 0x1EC0)
        } else {
            8 + addr
        };
        self.image[off..off + data.len()].copy_from_slice(data);
        self.written_blocks.push((addr as u16, data.to_vec()));
    }
}

impl Transport for MockRadio {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        match self.state {
            State::Ident => {
                self.magic_buf.extend_from_slice(data);
                // A real radio ignores magics that are not its own;
                // drop the buffer once it stops being a prefix.
                if !self
                    .accept_magics
                    .iter()
                    .any(|m| m.starts_with(&self.magic_buf))
                {
                    self.magic_buf.clear();
                    self.magic_buf.extend_from_slice(data);
                    if !self
                        .accept_magics
                        .iter()
                        .any(|m| m.starts_with(&self.magic_buf))
                    {
                        self.magic_buf.clear();
                    }
                }
                if self.accept_magics.iter().any(|m| *m == self.magic_buf) {
                    self.inbox.push(0x06);
                    self.state = State::AwaitIdentRequest;
                    self.magic_buf.clear();
                } else if self.magic_buf.len() > 7 {
                    self.magic_buf.clear();
                }
                Ok(())
            }
            State::AwaitIdentRequest => {
                assert_eq!(data, &[0x02]);
                self.inbox.extend_from_slice(&self.ident);
                self.state = State::AwaitSecondAck;
                Ok(())
            }
            State::AwaitSecondAck => {
                assert_eq!(data, &[0x06]);
                self.inbox.push(0x06);
                self.state = State::Commands;
                self.first_command = true;
                Ok(())
            }
            State::Commands => {
                if data == [0x06] {
                    return Ok(()); // driver's block ACK
                }
                let addr = u16::from_be_bytes([data[1], data[2]]);
                let size = data[3] as usize;
                match data[0] {
                    b'S' => {
                        if !self.first_command {
                            self.inbox.push(0x06);
                        }
                        self.first_command = false;
                        self.inbox.push(b'X');
                        self.inbox.extend_from_slice(&addr.to_be_bytes());
                        self.inbox.push(size as u8);
                        let block = self.radio_read(addr, size);
                        self.inbox.extend_from_slice(&block);
                        Ok(())
                    }
                    b'X' => {
                        self.radio_write(addr, &data[4..4 + size]);
                        self.inbox.push(0x06);
                        Ok(())
                    }
                    other => panic!("mock radio got unknown command {:02x}", other),
                }
            }
        }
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
fn ident_ignores_stale_bytes_from_previous_session() {
    // The live-radio failure mode: a leftover byte (0xb0) sitting
    // in the input buffer must not be mistaken for the ident ACK.
    let mut radio = MockRadio::new(synthetic_image());
    radio.inbox = vec![0xb0, 0x50, 0xbb];
    let ident = uv5r::ident_radio(&drv(), &mut radio).unwrap();
    assert_eq!(ident, synthetic_image()[0..8].to_vec());
}

#[test]
fn mock_download_matches_image() {
    let image = synthetic_image();
    let mut radio = MockRadio::new(image.clone());
    let mut progress_calls = 0;
    let downloaded = drv()
        .download(&mut radio, &mut |_, _, _| progress_calls += 1)
        .unwrap();
    assert_eq!(downloaded, image);
    assert!(progress_calls > 90);
}

#[test]
fn mock_upload_writes_ranges_and_preserves_gaps() {
    let d = drv();
    let mut image = synthetic_image();
    // Edit a channel and scribble in a gap CHIRP never writes.
    let mut ch = d.get_channel(&image, 26).unwrap();
    ch.name = "EDITED".to_string();
    d.set_channel(&mut image, &ch).unwrap();
    image[0x0CF8] = 0x42;
    image[0x0DF8] = 0x43;

    let mut radio = MockRadio::new(synthetic_image());
    let radio_before = radio.image.clone();
    d.upload(&mut radio, &image, &mut |_, _, _| {}).unwrap();

    // Channel landed, gaps untouched, blocks were 0x10 writes.
    let landed = d.get_channel(&radio.image, 26).unwrap();
    assert_eq!(landed.name, "EDITED");
    assert_eq!(radio.image[0x0CF8], radio_before[0x0CF8]);
    assert_eq!(radio.image[0x0DF8], radio_before[0x0DF8]);
    assert!(radio.written_blocks.iter().all(|(_, b)| b.len() == 0x10));
    assert!(!radio.written_blocks.is_empty());
}

#[test]
fn mock_upload_refuses_firmware_generation_mismatch() {
    let mut image = synthetic_image();
    // Same ident, but image claims newer-generation firmware.
    image[0x1838..0x1846].copy_from_slice(b"  Ver  BFB297 ");
    let mut radio = MockRadio::new(synthetic_image());
    let result = drv().upload(&mut radio, &image, &mut |_, _, _| {});
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("firmware generation"));
    assert!(radio.written_blocks.is_empty(), "nothing may be written");
}

#[test]
fn ident_12_byte_variant_is_normalized() {
    let mut radio = MockRadio::new(synthetic_image());
    // 12-byte ident: filler 0x01 at positions 1, 2(?), 4, 6 per
    // CHIRP's shrink: ident = [r0, r3, r5] + r[7..]
    radio.ident = vec![
        0xAA, 0x01, 0x01, b'B', 0x01, b'F', 0x01, b'B', b'2', b'3', b'1', 0xDD,
    ];
    let ident = uv5r::ident_radio(&drv(), &mut radio).unwrap();
    assert_eq!(ident, synthetic_image()[0..8].to_vec());
}

#[test]
fn ident_blacklist_names_the_radio() {
    let mut radio = MockRadio::new(synthetic_image());
    radio.accept_magics = vec![MAGIC_UV5X3.to_vec()];
    let result = uv5r::ident_radio(&drv(), &mut radio);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("BTECH UV-5X3"));
}

#[test]
fn ident_no_response_errors() {
    struct Dead;
    impl Transport for Dead {
        fn write_all(&mut self, _data: &[u8]) -> Result<()> {
            Ok(())
        }
        fn read_exact(&mut self, _buf: &mut [u8]) -> Result<()> {
            Err("timed out".to_string())
        }
    }
    let result = uv5r::ident_radio(&drv(), &mut Dead);
    assert!(result.is_err());
    assert!(result.unwrap_err().contains("No response"));
}

#[test]
fn power_parse_low_is_not_stripped() {
    // Regression: "Low" must not lose its trailing 'w' to watts parsing.
    assert_eq!(Power::parse("Low"), Some(Power::Low));
    assert_eq!(Power::parse("High"), Some(Power::High));
    assert_eq!(Power::parse("1.0W"), Some(Power::Low));
    assert_eq!(Power::parse("4.0W"), Some(Power::High));
    assert_eq!(Power::parse("50W"), Some(Power::High));
}
