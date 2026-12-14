//! Serial ports with no external crates: termios via extern "C".
//! 8N1 raw at the driver's baud rate (UV-5R 9600, UV-K5 38400),
//! DTR+RTS asserted (CHIRP's WANTS_DTR/WANTS_RTS), read timeouts
//! so a silent cable fails instead of hanging.
//!
//! Set TOROID_DEBUG=1 to hex-dump every TX/RX byte with timestamps
//! to stderr (off by default; works for CLI and GUI backend alike).

use crate::drivers::Transport;
use crate::{err, Result};
use std::ffi::CString;
use std::os::unix::io::RawFd;
use std::time::{Duration, Instant};

// Linux termios constants (asm-generic / glibc).
const O_RDWR: i32 = 0o2;
const O_NOCTTY: i32 = 0o400;
const O_NONBLOCK: i32 = 0o4000;
const TCSANOW: i32 = 0;
const TCFLSH: i32 = 0x540B;
const TCIFLUSH: i32 = 0;
const TIOCMBIS: i32 = 0x5416;
const TIOCM_DTR: i32 = 0x002;
const TIOCM_RTS: i32 = 0x004;

// glibc speed_t is the actual baud rate (bits/termios-baud.h:
// `#define B9600 9600U`); cfsetispeed converts to the CBAUD encoding.
// Passing the kernel's CBAUD bit pattern (0o15) here sets 13 baud —
// that was the v0.1 live-radio bug: the port ran at 13 baud and the
// radio's reply came back as garbage (0xb0 instead of ACK).
const B9600: u32 = 9600;
/// UV-K5 family baud rate; glibc speed_t is the rate itself, same
/// as B9600 above (B38400 is 38400U, not the CBAUD pattern 0o17).
const B38400: u32 = 38400;
const CSIZE: u32 = 0o60;
const CS8: u32 = 0o60;
const CREAD: u32 = 0o200;
const CLOCAL: u32 = 0o4000;
const HUPCL: u32 = 0o2000;
const PARENB: u32 = 0o400;
const PARODD: u32 = 0o1000;
const CMSPAR: u32 = 0o10000000000;
const CSTOPB: u32 = 0o100;
const CRTSCTS: u32 = 0o20000000000;

const IGNBRK: u32 = 0o1;
const BRKINT: u32 = 0o2;
const IGNPAR: u32 = 0o4;
const PARMRK: u32 = 0o10;
const INPCK: u32 = 0o20;
const ISTRIP: u32 = 0o40;
const INLCR: u32 = 0o100;
const IGNCR: u32 = 0o200;
const ICRNL: u32 = 0o400;
const IXON: u32 = 0o2000;
const IXANY: u32 = 0o4000;
const IXOFF: u32 = 0o10000;

const OPOST: u32 = 0o1;

const ECHO: u32 = 0o10;
const ECHONL: u32 = 0o100;
const ICANON: u32 = 0o2;
const ISIG: u32 = 0o1;
const IEXTEN: u32 = 0o100000;

const VMIN: usize = 6;
const VTIME: usize = 5;
const NCCS: usize = 32;

#[repr(C)]
#[derive(Clone, Copy)]
struct Termios {
    c_iflag: u32,
    c_oflag: u32,
    c_cflag: u32,
    c_lflag: u32,
    c_line: u8,
    c_cc: [u8; NCCS],
    c_ispeed: u32,
    c_ospeed: u32,
}

extern "C" {
    fn open(path: *const i8, flags: i32, ...) -> i32;
    fn close(fd: i32) -> i32;
    fn read(fd: i32, buf: *mut std::ffi::c_void, count: usize) -> isize;
    fn write(fd: i32, buf: *const std::ffi::c_void, count: usize) -> isize;
    fn tcgetattr(fd: i32, termios: *mut Termios) -> i32;
    fn tcsetattr(fd: i32, action: i32, termios: *const Termios) -> i32;
    fn ioctl(fd: i32, request: i32, ...) -> i32;
    fn cfsetispeed(termios: *mut Termios, speed: u32) -> i32;
    fn cfsetospeed(termios: *mut Termios, speed: u32) -> i32;
    fn cfgetispeed(termios: *const Termios) -> u32;
    fn cfgetospeed(termios: *const Termios) -> u32;
    fn __errno_location() -> *mut i32;
}

fn errno() -> i32 {
    unsafe { *__errno_location() }
}

fn os_error(what: &str) -> String {
    let e = std::io::Error::from_raw_os_error(errno());
    format!("{}: {}", what, e)
}

/// Enumerate likely programming-cable ports: /dev/ttyUSB*, ttyACM*.
pub fn list_ports() -> Vec<String> {
    let mut ports = Vec::new();
    if let Ok(entries) = std::fs::read_dir("/dev") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("ttyUSB") || name.starts_with("ttyACM") {
                ports.push(format!("/dev/{}", name));
            }
        }
    }
    ports.sort();
    ports
}

/// Appended to EACCES open failures: point at the automated fix,
/// never at group membership (see access.rs).
pub const PERMISSION_HINT: &str =
    " (permission denied — one-time fix: run `toroid fix-access`, \
     or click \"Fix cable access\" in the GUI; it installs a udev rule \
     so your desktop session can use the cable, no group or re-login)";

/// TOROID_DEBUG=1 (or any value except 0/false/no) enables the
/// TX/RX hex trace on stderr.
fn debug_enabled() -> bool {
    match std::env::var("TOROID_DEBUG") {
        Ok(v) => !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "no"),
        Err(_) => false,
    }
}

fn hex_dump(data: &[u8]) -> String {
    data.iter()
        .map(|b| format!("{:02x}", b))
        .collect::<Vec<_>>()
        .join(" ")
}

pub struct SerialPort {
    fd: RawFd,
    path: String,
    baud: u32,
    /// Per-read-call deadline; CHIRP sets serial.timeout = 1 in
    /// _do_ident and it stays for the whole clone session.
    pub read_timeout: Duration,
    debug: bool,
    opened: Instant,
}

impl SerialPort {
    fn trace(&self, what: &str) {
        if self.debug {
            eprintln!(
                "[toroid +{:.3}s] {} {}",
                self.opened.elapsed().as_secs_f64(),
                self.path,
                what
            );
        }
    }

    fn trace_bytes(&self, dir: &str, data: &[u8]) {
        if self.debug {
            self.trace(&format!("{} {} bytes: {}", dir, data.len(), hex_dump(data)));
        }
    }
}

impl SerialPort {
    pub fn open(path: &str, baud: u32) -> Result<SerialPort> {
        if baud != B9600 && baud != B38400 {
            return err(format!(
                "toroid serial layer does 9600 (UV-5R) and 38400 (UV-K5) baud for now (asked {})",
                baud
            ));
        }
        let c_path = CString::new(path).map_err(|_| "invalid port path".to_string())?;
        let fd = unsafe { open(c_path.as_ptr(), O_RDWR | O_NOCTTY | O_NONBLOCK) };
        if fd < 0 {
            let hint = if errno() == 13 {
                PERMISSION_HINT
            } else {
                ""
            };
            return err(format!("{}{}", os_error(&format!("cannot open {}", path)), hint));
        }
        let port = SerialPort {
            fd,
            path: path.to_string(),
            baud,
            read_timeout: Duration::from_secs(1),
            debug: debug_enabled(),
            opened: Instant::now(),
        };
        port.trace("open");
        // Assert DTR + RTS immediately (CHIRP sets WANTS_DTR/WANTS_RTS
        // before pyserial opens the port; some K1 cables draw their
        // line power from these).
        port.assert_dtr_rts();
        port.configure()?;
        port.trace(&format!("configured {} 8N1 raw, DTR+RTS asserted, input flushed", baud));
        Ok(port)
    }

    fn assert_dtr_rts(&self) {
        unsafe {
            let bits: i32 = TIOCM_DTR | TIOCM_RTS;
            ioctl(self.fd, TIOCMBIS, &bits as *const i32);
        }
    }

    fn configure(&self) -> Result<()> {
        unsafe {
            let mut tio: Termios = std::mem::zeroed();
            if tcgetattr(self.fd, &mut tio) != 0 {
                return err(os_error(&format!("tcgetattr {}", self.path)));
            }
            // Raw 8N1, no flow control: pyserial defaults as CHIRP
            // opens it (rtscts=HARDWARE_FLOW=False, xonxoff off,
            // parity none, stopbits 1, bytesize 8).
            tio.c_iflag &= !(IGNBRK
                | BRKINT
                | IGNPAR
                | PARMRK
                | INPCK
                | ISTRIP
                | INLCR
                | IGNCR
                | ICRNL
                | IXON
                | IXANY
                | IXOFF);
            tio.c_oflag &= !OPOST;
            tio.c_lflag &= !(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
            tio.c_cflag &= !(CSIZE | PARENB | PARODD | CMSPAR | CSTOPB | CRTSCTS | HUPCL);
            tio.c_cflag |= CS8 | CREAD | CLOCAL;
            tio.c_cc[VMIN] = 0;
            tio.c_cc[VTIME] = 1; // 0.1 s read tick; deadline handled in read_exact
            if cfsetispeed(&mut tio, self.baud) != 0 || cfsetospeed(&mut tio, self.baud) != 0 {
                return err(os_error(&format!("cfset*speed {}", self.path)));
            }
            if tcsetattr(self.fd, TCSANOW, &tio) != 0 {
                return err(os_error(&format!("tcsetattr {}", self.path)));
            }
            // Verify the baud actually stuck. v0.1 passed the CBAUD
            // bit pattern instead of 9600 and silently ran at 13
            // baud; never let that class of bug through again.
            let mut check: Termios = std::mem::zeroed();
            if tcgetattr(self.fd, &mut check) != 0 {
                return err(os_error(&format!("tcgetattr {}", self.path)));
            }
            let (ispeed, ospeed) = (cfgetispeed(&check), cfgetospeed(&check));
            if ispeed != self.baud || ospeed != self.baud {
                return err(format!(
                    "{}: baud did not stick (in {} out {}, wanted {})",
                    self.path, ispeed, ospeed, self.baud
                ));
            }
            self.assert_dtr_rts();
            // Flush anything the cable said while opening (pyserial
            // flushes on open too).
            ioctl(self.fd, TCFLSH, TCIFLUSH);
        }
        Ok(())
    }
}

impl Drop for SerialPort {
    fn drop(&mut self) {
        self.trace("close");
        unsafe {
            close(self.fd);
        }
    }
}

impl Transport for SerialPort {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
        self.trace_bytes("TX", data);
        let mut written = 0;
        let deadline = Instant::now() + Duration::from_secs(2);
        while written < data.len() {
            let n = unsafe {
                write(
                    self.fd,
                    data[written..].as_ptr() as *const std::ffi::c_void,
                    data.len() - written,
                )
            };
            if n > 0 {
                written += n as usize;
            } else if n < 0 && (errno() == 11 || errno() == 4) {
                // EAGAIN / EINTR: brief wait, bounded by the deadline.
                if Instant::now() > deadline {
                    return err(format!("write to {} timed out", self.path));
                }
                std::thread::sleep(Duration::from_millis(5));
            } else {
                return err(os_error(&format!("write to {}", self.path)));
            }
        }
        Ok(())
    }

    fn read_exact(&mut self, buf: &mut [u8]) -> Result<()> {
        let mut got = 0;
        let deadline = Instant::now() + self.read_timeout;
        while got < buf.len() {
            let n = unsafe {
                read(self.fd, buf[got..].as_mut_ptr() as *mut std::ffi::c_void, buf.len() - got)
            };
            if n > 0 {
                self.trace_bytes("RX", &buf[got..got + n as usize]);
                got += n as usize;
            } else if n == 0 || (n < 0 && (errno() == 11 || errno() == 4)) {
                if Instant::now() > deadline {
                    self.trace(&format!(
                        "RX timeout ({} of {} bytes)",
                        got,
                        buf.len()
                    ));
                    return err(format!(
                        "timed out reading from {} ({} of {} bytes)",
                        self.path,
                        got,
                        buf.len()
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            } else {
                return err(os_error(&format!("read from {}", self.path)));
            }
        }
        Ok(())
    }

    fn flush_input(&mut self) {
        self.trace("flush input");
        unsafe {
            ioctl(self.fd, TCFLSH, TCIFLUSH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_hint_points_at_the_fix_not_a_group() {
        assert!(PERMISSION_HINT.contains("toroid fix-access"));
        assert!(PERMISSION_HINT.contains("Fix cable access"));
        assert!(!PERMISSION_HINT.contains("uucp"));
        assert!(!PERMISSION_HINT.contains("dialout"));
    }

    #[test]
    fn baud_constant_is_the_actual_rate() {
        // glibc cfsetispeed takes the baud rate itself; the CBAUD
        // bit pattern (13) silently configured 13 baud in v0.1.
        assert_eq!(B9600, 9600);
        assert_eq!(B38400, 38400);
    }

    #[test]
    fn hex_dump_formats_bytes() {
        assert_eq!(hex_dump(&[0x50, 0xBB, 0x06, 0xDD]), "50 bb 06 dd");
        assert_eq!(hex_dump(&[]), "");
    }

    /// Regression test for the 13-baud bug: open a pty slave through
    /// SerialPort and prove the line really ends up at 9600 8N1.
    #[test]
    fn configure_sets_9600_8n1_on_a_pty() {
        configure_sets_baud_8n1_on_a_pty(9600);
    }

    /// Same proof at the UV-K5 family's 38400 baud.
    #[test]
    fn configure_sets_38400_8n1_on_a_pty() {
        configure_sets_baud_8n1_on_a_pty(38400);
    }

    fn configure_sets_baud_8n1_on_a_pty(baud: u32) {
        extern "C" {
            fn posix_openpt(flags: i32) -> i32;
            fn grantpt(fd: i32) -> i32;
            fn unlockpt(fd: i32) -> i32;
            fn ptsname_r(fd: i32, buf: *mut i8, buflen: usize) -> i32;
        }
        unsafe {
            let master = posix_openpt(O_RDWR | O_NOCTTY);
            assert!(master >= 0, "posix_openpt failed");
            assert_eq!(grantpt(master), 0);
            assert_eq!(unlockpt(master), 0);
            let mut name = [0i8; 128];
            assert_eq!(ptsname_r(master, name.as_mut_ptr(), name.len()), 0);
            let slave = std::ffi::CStr::from_ptr(name.as_ptr())
                .to_string_lossy()
                .into_owned();

            let port = SerialPort::open(&slave, baud).expect("open pty slave");
            let mut tio: Termios = std::mem::zeroed();
            assert_eq!(tcgetattr(port.fd, &mut tio), 0);
            assert_eq!(cfgetispeed(&tio), baud, "input baud");
            assert_eq!(cfgetospeed(&tio), baud, "output baud");
            assert_eq!(tio.c_cflag & CSIZE, CS8, "8 data bits");
            assert_eq!(tio.c_cflag & PARENB, 0, "no parity");
            assert_eq!(tio.c_cflag & CSTOPB, 0, "1 stop bit");
            assert_eq!(tio.c_cflag & CRTSCTS, 0, "no hardware flow");
            assert_eq!(tio.c_iflag & (IXON | IXOFF | IXANY), 0, "no sw flow");
            drop(port);
            close(master);
        }
    }
}
