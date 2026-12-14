# toroid

A radio programming bench in Rust, with an original Quickshell UI.
v0.1 speaks one radio: the **Baofeng UV-5R**. Drivers are ported one
family at a time from [CHIRP](https://chirpmyradio.com) — toroid is
its own app (own name, own UI, own safety model), not a CHIRP fork,
but the driver knowledge comes from CHIRP and is credited in NOTICE.
GPL-3.0-or-later, because CHIRP is.

Built like ferric: zero external Rust dependencies (JSON, CSV, and
termios serial are in-tree), edition 2021, `cargo build --release`
with no network.

![toroid v0.1 editing CHIRP's UV-5R test image](screenshots/toroid-v0.1-test-image.png)

> **Status: v0.1.1 — download AND upload hardware-verified on a
> real Baofeng UV-5R (firmware HN5RV011).** The clone protocol,
> channel editing, and the backup-and-verify upload flow have all
> been exercised against physical hardware (109 programmed
> channels), and the cable-access automation (udev `uaccess` rule,
> no group membership or re-login) is proven live. Still: keep
> the backup toroid makes before any upload — it is your undo —
> and download from your own radio first (see Safety model).

## What v0.1 does

- **Channel editor GUI** (`toroid [image.img]`): all 128 channels,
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
  `import-csv`. `toroid --help` has the details.
- **Cable access with zero setup**: no group membership, no
  re-login (see below).

Radio settings editing (squelch, VOX, display, DTMF, …) is a later
version. In v0.1 every byte toroid doesn't model — settings, VFOs,
ANI, aux block, unmodeled channel bits — is preserved untouched:
an unmodified image round-trips byte-identical (tested), and editing
one channel changes only that channel's bytes (tested).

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

24 tests: decode cross-checked against CHIRP itself, byte-identical
round-trip of CHIRP's UV-5R test image, single-channel edit
isolation, CSV round-trip, ident parsing (including the 12-byte
variant and the blacklist), clone download/upload against a mock
radio — including proof that a firmware-generation mismatch writes
zero blocks — plus cable-access tests pinning the exact fixed
privileged command (no interpolation) and the accessibility logic,
plus serial tests pinning the actual 9600 baud rate and 8N1 termios
configuration on a pty (the v0.1.1 baud fix).

Real-hardware read/write is verified as of v0.1.1 (see the
status note at the top); the mock tests remain as regression
coverage for protocol shape.

## Roadmap

- Radio settings editor (the `settings`/`ani`/VFO structs are already
  mapped in `src/drivers/uv5r.rs` comments)
- More drivers, family by family: UV-82 / BF-F8HP (same file in
  CHIRP), then whatever radio is on the bench next
- RepeaterBook / stock-config import
- AUR package (`yay -S toroid`; packaging in `packaging/aur/`)

## License

GPL-3.0-or-later. See LICENSE and NOTICE. CHIRP driver ports are
credited there; the UI and app design are original.
