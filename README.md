# toroid

A radio programming bench in Rust, with an original Quickshell UI.
It speaks the **Baofeng UV-5R** (v0.1, hardware-verified) and, new
in v0.2, the **Xindalong UV-K5 / Quansheng UV-K5 family**
(hardware-verified on egzumer firmware).
Drivers are ported one
family at a time from [CHIRP](https://chirpmyradio.com) — toroid is
its own app (own name, own UI, own safety model), not a CHIRP fork,
but the driver knowledge comes from CHIRP and is credited in NOTICE.
GPL-3.0-or-later, because CHIRP is.

Built like ferric: zero external Rust dependencies (JSON, CSV, and
termios serial are in-tree), edition 2021, `cargo build --release`
with no network.

![toroid v0.1 editing CHIRP's UV-5R test image](screenshots/toroid-v0.1-test-image.png)

> **Status: v0.2.1 — download AND upload hardware-verified
> on both radios, including F4HWN v4.x.** Baofeng UV-5R (firmware
> HN5RV011, 109 programmed channels) since v0.1.1, and Xindalong
> UV-K5 (V1 hardware, bootloader 2.00.06) on egzumer v0.22 in
> v0.2 and on F4HWN v4.3 Bandscope in v0.2.1: download, a
> channel-rename upload, and a 155-channel CHIRP CSV import +
> upload all exercised against physical hardware, through the
> same backup-and-verify flow. Scope is deliberately the tested
> radios only: UV-5R, and UV-K5 on stock / egzumer / F4HWN v4
> firmware. The cable-access automation (udev
> `uaccess` rule, no group membership or re-login) is proven
> live. Still: keep the backup toroid makes before any upload —
> it is your undo — and download from your own radio first
> (see Safety model).

## What it does

- **Channel editor GUI** (`toroid [--radio uv5r|uvk5] [image.img]`,
  with a radio selector in the rail): all 128 UV-5R channels (or
  200 UV-K5 channels, numbered 1–200 as in CHIRP),
  editable name / frequency / duplex / offset / tone mode + value /
  power / FM-NFM / scan skip, plus an inspector for CTCSS encode and
  decode tones, DTCS codes and polarity, cross modes, BCL, PTT-ID
  timing and code slot. Empty channels show as empty; clear a
  frequency to empty a channel.
- **Clone download/upload** over a USB programming cable at 9600 8N1,
  ported faithfully from CHIRP's `uv5r.py`: ident handshake (both
  magic variants, 12-byte ident normalization, UV-5X3/UV-5G blacklist
  refusal), block transfers, dropped-byte aux handling, and CHIRP's
  upload checks (band variant, firmware generation, aux-area match
  gating, calibration-gap preservation).
- **CHIRP-compatible CSV** import/export — same 21 columns, verified
  byte-identical to CHIRP's own export of its test image. Switching
  from CHIRP is just: export CSV (or save the `.img`) there, open
  or import it here. UV-5R `.img` files saved by CHIRP open
  directly.
- **CLI**: `ports` (with per-port accessibility), `fix-access`,
  `download`, `upload`, `list`, `show`, `validate`, `export-csv`,
  `import-csv`, all taking `--radio uv5r|uvk5` (default `uv5r`, or
  `$TOROID_RADIO`). `toroid --help` has the details.
- **Cable access with zero setup**: no group membership, no
  re-login (see below).

Radio settings editing (squelch, VOX, display, DTMF, …) is a later
version. Every byte toroid doesn't model — settings, VFOs, ANI, aux
block, calibration, unmodeled channel bits — is preserved
untouched: an unmodified image round-trips byte-identical
(tested, both radios), and editing one channel changes only that
channel's bytes (tested, both radios).

## UV-K5 family (v0.2, hardware-verified on egzumer v0.22)

The Xindalong UV-K5 is a clone of the Quansheng UV-K5; CHIRP has no
Xindalong entry, and its `uvk5.py` is what this driver ports.
Select it with `--radio uvk5` or the GUI radio selector.

- **200 channels** (1–200), 10-character names, FM/NFM/AM/NAM
  (plus USB demodulation on egzumer firmware), High/Med/Low
  power, per-channel tuning step, scan lists 1/2, BCLO,
  frequency reverse, DTMF decode, scrambler, PTT-ID — the
  channel fields CHIRP models. Settings, VFO memories, DTMF
  contacts, and the calibration region (0x1D00–0x2000, never
  written) are preserved untouched.
- **Clone protocol at 38400 8N1**: XOR-obfuscated packets with
  CRC16-XMODEM, hello handshake reporting the firmware string,
  0x80-byte block read/write, radio reset after upload — ported
  from CHIRP, framing pinned by golden-byte tests from CHIRP
  itself.
- **Firmware variants, exactly as CHIRP's classes**: stock OEM
  firmware (also Retevis RA79 / MaxTalker TK-6), OSFW-bd90ca3,
  UV-K1 7.03.x, and egzumer custom firmware ("EGZUMER ..." hello,
  with its modulation/PTT-ID/step/band encoding differences) can
  download and upload. Any other firmware (losehu, other custom
  builds) is **download-only / read-only**, as in CHIRP.
  The firmware string from hello is stored in the image's CHIRP
  metadata trailer (`uvk5_firmware`) on download; upload refuses
  if the image has no firmware identity or it doesn't match the
  radio that just answered — an egzumer image will not upload to
  a stock radio, or vice versa.
- **F4HWN v4.x** (v0.2.1, hardware-verified on v4.3 Bandscope): the
  egzumer-descendant firmware for V1 hardware ("F4HWN v4.3"
  hello) can download and upload, modeled from its dedicated
  CHIRP driver v4.3.0 and the v4.3 firmware source. Same
  addresses, modulation/USB, PTT-ID, steps, and bands as
  egzumer; different byte 0x0C (3-bit power USER/LOW1-5/MID/
  HIGH, BCLO and per-channel TX lock moved), a third scan list
  in the attribute byte, and different settings semantics
  (preserved byte-for-byte; calibration and F4HWN's settings
  above 0x1D00 are never written). Toroid's High/Med/Low map
  to HIGH/MID/LOW5; exact lower power bits survive rewrites.
  Only v4.x is approved — F4HWN v5+ is UV-K1/UV-K5 V3 firmware
  with a different memory map and stays download-only, as does
  pre-v4 F4HWN. Because the maps differ, **egzumer and F4HWN
  images do not cross-upload** (refused, zero blocks written);
  migrate by CSV into a fresh download from the F4HWN radio.
- **Hardware-verified** on a Xindalong UV-K5 (V1) running first
  egzumer v0.22, then F4HWN v4.3 Bandscope: download, rename
  upload, and a 155-channel CSV import + upload on each, the
  F4HWN pass including the egzumer→F4HWN CSV migration after
  flashing. Stock/OSFW/UV-K1 variants are implemented as
  CHIRP's classes but have not been on the bench here yet, so
  download first and check the firmware string toroid reports
  before uploading. Radio prep differs from the UV-5R: turn the
  radio **on before** connecting the cable.

## Safety model

Writing to a radio is the one irreversible thing here, so:

1. **Upload is never implicit.** CLI requires `--confirm`; the GUI
   asks twice.
2. **Backup before write.** Before uploading, toroid downloads the
   radio's current image to a timestamped `*.backup-YYYYMMDD-HHMMSS.img`
   next to your image file and verifies the radio's **ident and
   firmware match** the image being uploaded. Any mismatch aborts
   before a single byte is written. The backup is your undo:
   `toroid upload <port> <backup.img> --confirm`.
3. **CHIRP's checks still run** inside the driver (see above), and
   the ranges CHIRP deliberately never writes stay unwritten.
4. **Power-cycle between backup and write** — the GUI/CLI prompt for
   it, so the radio is in a clean state for the upload session.

Workflow that keeps you safe: download from *your* radio first, edit
that image, upload it back to the same radio. Images from other
radios/firmware will (correctly) refuse at the verify step.

Radio prep (CHIRP's prompts, they matter): radio off, cable firmly
in the mic/spkr jack, radio on with volume up, tuned to a quiet
channel.

## Cable access (no group, no re-login)

USB serial ports on Arch are `root:uucp 0660`, and nothing grants
the desktop session access by default — the classic "add yourself
to `uucp` and log back in" dance. toroid automates that away with
a udev rule (`assets/70-toroid.rules`) tagging `ttyUSB*`/`ttyACM*`
with `uaccess`: systemd-logind then gives the active local session
an ACL on the cable at plug-in, revoked on logout/session switch.

- **System package install**: fully automatic. The package installs
  the rule to `/usr/lib/udev/rules.d/70-toroid.rules` and its
  scriptlet reloads udev and re-triggers the tty subsystem, so even
  an already-plugged cable works immediately. Nothing to do.
- **Manual/user-level install**: if a plugged-in cable isn't
  accessible, the GUI shows a "Fix cable access" banner and the CLI
  points at `toroid fix-access`. One click/command, one system
  password prompt (pkexec running a fixed, non-interpolated command
  that installs the same rule to `/etc/udev/rules.d/`), done
  permanently. If pkexec is unavailable or cancelled, toroid prints
  the exact manual `sudo` commands instead.

Scope tradeoff, honestly: the rule covers **all** USB serial ports,
not just radio cables — programming cables for different radios
enumerate as both ttyUSB and ttyACM and share the same USB-serial
chips, so a narrower rule would break the next driver. The grant
is only to the active local seat session, the same mechanism
distros use for other device classes. If you want it narrower,
edit the installed rule to match your cable's `ATTRS{idVendor}` /
`ATTRS{idProduct}`.

## Install from source (user-level)

```sh
cargo build --release
install -Dm755 target/release/toroid ~/.local/bin/toroid
install -Dm644 ui/shell.qml ~/.local/share/toroid/ui/shell.qml
install -Dm644 assets/toroid.desktop ~/.local/share/applications/toroid.desktop
install -Dm644 assets/toroid.svg ~/.local/share/icons/hicolor/scalable/apps/toroid.svg
```

Needs `quickshell` for the GUI; the CLI works without it.

## Tests

```sh
cargo test
```

51 tests: decode cross-checked against CHIRP itself for both
radios, byte-identical round-trip of CHIRP's UV-5R and UV-K5 test
images, single-channel edit isolation, CSV round-trip, ident/hello
parsing (UV-5R 12-byte ident and blacklist; UV-K5 firmware variant
classification and programming-mode refusal), packet framing
golden bytes from CHIRP's own `_send_command`, clone
download/upload against mock radios — including proof that
firmware mismatches, egzumer↔F4HWN cross-variant uploads, and
restricted firmware write zero blocks —
plus cable-access tests pinning the exact fixed privileged
command (no interpolation) and the accessibility logic, plus
serial tests pinning the actual 9600 and 38400 baud rates and 8N1
termios configuration on a pty (the v0.1.1 baud fix).

Real-hardware read/write is verified for the UV-5R (v0.1.1), the
UV-K5 on egzumer v0.22 (v0.2.0), and the UV-K5 on F4HWN v4.3
Bandscope (v0.2.1) — see the status note at
the top; the mock tests remain as regression coverage for
protocol shape.

## Roadmap

- Radio settings editor (the `settings`/`ani`/VFO structs are already
  mapped in `src/drivers/uv5r.rs` comments)
- Scope stays the tested radios (UV-5R; UV-K5 stock/egzumer/
  F4HWN v4) — no untested-driver expansion planned
- RepeaterBook / stock-config import
- AUR package (`yay -S toroid`; packaging in `packaging/aur/`)

## License

GPL-3.0-or-later. See LICENSE and NOTICE. CHIRP driver ports are
credited there; the UI and app design are original.
