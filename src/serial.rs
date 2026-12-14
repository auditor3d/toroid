//! Serial ports with no external crates: termios via extern "C".
//! 9600 8N1 raw, DTR+RTS asserted (CHIRP's WANTS_DTR/WANTS_RTS),
//! read timeouts so a silent cable fails instead of hanging.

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

const B9600: u32 = 0o15;
const CS8: u32 = 0o60;
const CREAD: u32 = 0o200;
const CLOCAL: u32 = 0o4000;
const HUPCL: u32 = 0o2000;
const PARENB: u32 = 0o400;
const CSTOPB: u32 = 0o100;
const CRTSCTS: u32 = 0o20000000000;

const IGNBRK: u32 = 0o1;
const BRKINT: u32 = 0o2;
const PARMRK: u32 = 0o10;
const ISTRIP: u32 = 0o20;
const INLCR: u32 = 0o100;
const IGNCR: u32 = 0o200;
const ICRNL: u32 = 0o400;
const IXON: u32 = 0o2000;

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

pub struct SerialPort {
    fd: RawFd,
    path: String,
    /// Per-read-call deadline. CHIRP runs the UV-5R pipe at a 1 s
    /// timeout; we allow a little more for slow cables.
    pub read_timeout: Duration,
}

impl SerialPort {
    pub fn open(path: &str, baud: u32) -> Result<SerialPort> {
        if baud != 9600 {
            return err(format!("toroid serial layer only does 9600 baud for now (asked {})", baud));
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
            read_timeout: Duration::from_millis(1500),
        };
        port.configure()?;
        Ok(port)
    }

    fn configure(&self) -> Result<()> {
        unsafe {
            let mut tio: Termios = std::mem::zeroed();
            if tcgetattr(self.fd, &mut tio) != 0 {
                return err(os_error(&format!("tcgetattr {}", self.path)));
            }
            // Raw 8N1, like pyserial defaults + CHIRP's discipline.
            tio.c_iflag &= !(IGNBRK | BRKINT | PARMRK | ISTRIP | INLCR | IGNCR | ICRNL | IXON);
            tio.c_oflag &= !OPOST;
            tio.c_lflag &= !(ECHO | ECHONL | ICANON | ISIG | IEXTEN);
            tio.c_cflag &= !(PARENB | CSTOPB | CRTSCTS | HUPCL);
            tio.c_cflag |= CS8 | CREAD | CLOCAL;
            tio.c_cc[VMIN] = 0;
            tio.c_cc[VTIME] = 1; // 0.1 s read tick; deadline handled above
            cfsetispeed(&mut tio, B9600);
            cfsetospeed(&mut tio, B9600);
            if tcsetattr(self.fd, TCSANOW, &tio) != 0 {
                return err(os_error(&format!("tcsetattr {}", self.path)));
            }
            // Assert DTR + RTS (CHIRP WANTS_DTR / WANTS_RTS = True).
            let bits: i32 = TIOCM_DTR | TIOCM_RTS;
            ioctl(self.fd, TIOCMBIS, &bits as *const i32);
            // Flush anything the cable said while opening.
            ioctl(self.fd, TCFLSH, TCIFLUSH);
        }
        Ok(())
    }
}

impl Drop for SerialPort {
    fn drop(&mut self) {
        unsafe {
            close(self.fd);
        }
    }
}

impl Transport for SerialPort {
    fn write_all(&mut self, data: &[u8]) -> Result<()> {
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
                got += n as usize;
            } else if n == 0 || (n < 0 && (errno() == 11 || errno() == 4)) {
                if Instant::now() > deadline {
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
        unsafe {
            ioctl(self.fd, TCFLSH, TCIFLUSH);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::PERMISSION_HINT;

    #[test]
    fn permission_hint_points_at_the_fix_not_a_group() {
        assert!(PERMISSION_HINT.contains("toroid fix-access"));
        assert!(PERMISSION_HINT.contains("Fix cable access"));
        assert!(!PERMISSION_HINT.contains("uucp"));
        assert!(!PERMISSION_HINT.contains("dialout"));
    }
}
