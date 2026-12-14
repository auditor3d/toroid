//! Cable access without group membership.
//!
//! USB serial ports on Arch are root:uucp 0660 and nothing tags them
//! for the desktop session, so a fresh user cannot open a programming
//! cable. The fix is a udev rule tagging ttyUSB/ttyACM with
//! `uaccess`: systemd-logind then grants the active local session an
//! ACL on the device at plug-in — no group, no re-login, revoked on
//! logout or session switch.
//!
//! The AUR package installs the rule to /usr/lib/udev/rules.d and
//! reloads/triggers udev in its scriptlet, so package users never
//! see any of this. For manual/user-level installs, `toroid
//! fix-access` (and the GUI's "Fix cable access" button) installs
//! the same rule to /etc/udev/rules.d through one pkexec prompt.
//!
//! Security: the privileged command is a compile-time constant.
//! Nothing from argv, the environment, or the filesystem is
//! interpolated into it — no port names, no paths. A test pins the
//! exact command so this cannot regress quietly.

use crate::serial;
use crate::{err, Result};
use std::ffi::CString;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The shipped rule, byte for byte (assets/70-toroid.rules). The
/// AUR package installs this file; fix-access writes the same
/// content to /etc. A test asserts the privileged script below
/// contains every line of it.
pub const UDEV_RULE: &str = include_str!("../assets/70-toroid.rules");

/// Where fix-access installs the rule (the package uses
/// /usr/lib/udev/rules.d/70-toroid.rules instead).
pub const RULE_PATH: &str = "/etc/udev/rules.d/70-toroid.rules";

/// The one and only privileged command toroid ever runs. Fixed
/// string: installs the rule, reloads udev rules, and re-triggers
/// the tty subsystem so an already-plugged cable gets its ACL
/// without a replug. `udevadm settle` waits for that to land;
/// its failure must not fail the whole fix, hence `|| true`.
pub const FIX_ACCESS_SCRIPT: &str = concat!(
    "/usr/bin/install -d -m 0755 /etc/udev/rules.d",
    " && printf '%s\\n'",
    " '# toroid: give the active local desktop session access to USB serial'",
    " '# programming cables (ttyUSB/ttyACM) via a logind ACL. No group'",
    " '# membership, no re-login; access is revoked on logout/session switch.'",
    " '# Scope is deliberately all USB serial ports: programming cables for'",
    " '# different radios enumerate both ways and share the same chips.'",
    " 'SUBSYSTEM==\"tty\", KERNEL==\"ttyUSB[0-9]*|ttyACM[0-9]*\", TAG+=\"uaccess\"'",
    " > /etc/udev/rules.d/70-toroid.rules",
    " && /usr/bin/chmod 0644 /etc/udev/rules.d/70-toroid.rules",
    " && /usr/bin/udevadm control --reload-rules",
    " && /usr/bin/udevadm trigger --subsystem-match=tty",
    "; /usr/bin/udevadm settle --timeout=5 || true",
);

/// argv for the privileged fix: pkexec running the fixed script.
/// Deliberately takes no parameters.
pub fn fix_access_argv() -> [&'static str; 3] {
    ["/bin/sh", "-c", FIX_ACCESS_SCRIPT]
}

/// What to print when pkexec is unavailable, cancelled, or fails:
/// the exact manual equivalent, so the user is never stuck.
pub const MANUAL_FIX_COMMANDS: &str = "\
printf '%s\\n' 'SUBSYSTEM==\"tty\", KERNEL==\"ttyUSB[0-9]*|ttyACM[0-9]*\", TAG+=\"uaccess\"' | sudo tee /etc/udev/rules.d/70-toroid.rules >/dev/null
sudo udevadm control --reload-rules
sudo udevadm trigger --subsystem-match=tty";

/// A detected serial port and whether this user can open it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortInfo {
    pub path: String,
    pub accessible: bool,
}

const R_OK: i32 = 4;
const W_OK: i32 = 2;

extern "C" {
    fn access(path: *const i8, mode: i32) -> i32;
}

/// Can this process open `path` read/write? Uses access(2), which
/// checks permissions (including ACLs) without opening the device —
/// opening a serial port just to test it would toggle DTR/RTS and
/// could reset whatever is attached.
pub fn port_accessible(path: &str) -> bool {
    match CString::new(path) {
        Ok(c_path) => unsafe { access(c_path.as_ptr(), R_OK | W_OK) == 0 },
        Err(_) => false,
    }
}

/// Does `path` exist at all? (For distinguishing "no such port"
/// from "port exists but no permission".)
pub fn port_exists(path: &str) -> bool {
    std::path::Path::new(path).exists()
}

/// Classify port paths by accessibility, with the checker injected
/// so the logic is unit-testable without real hardware.
pub fn classify_with(paths: Vec<String>, check: impl Fn(&str) -> bool) -> Vec<PortInfo> {
    paths
        .into_iter()
        .map(|path| {
            let accessible = check(&path);
            PortInfo { path, accessible }
        })
        .collect()
}

/// All detected programming-cable ports with accessibility.
pub fn list_port_info() -> Vec<PortInfo> {
    classify_with(serial::list_ports(), port_accessible)
}

/// True when at least one detected port cannot be opened — the
/// state the GUI banner and CLI hint exist for.
pub fn any_inaccessible(ports: &[PortInfo]) -> bool {
    ports.iter().any(|p| !p.accessible)
}

/// Run the one-time fix through pkexec. `inherit_stdio` for the CLI
/// (pkexec may fall back to a text prompt when no polkit agent is
/// running); the GUI backend captures instead so stdout stays JSON.
///
/// On success, waits briefly for the ACL to land on any plugged-in
/// cable and returns the refreshed port list. On any failure the
/// error carries the manual commands as fallback.
pub fn run_fix_access(inherit_stdio: bool) -> Result<Vec<PortInfo>> {
    let mut cmd = Command::new("pkexec");
    cmd.args(fix_access_argv());
    let status = if inherit_stdio {
        cmd.status()
    } else {
        cmd.stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map(|out| out.status)
    };
    match status {
        Ok(s) if s.success() => Ok(wait_for_access()),
        Ok(s) => err(format!(
            "the access fix did not complete (pkexec exited with {} — \
             cancelled or not authorized?). Nothing was changed. \
             You can do the same thing by hand:\n{}",
            s, MANUAL_FIX_COMMANDS
        )),
        Err(e) => err(format!(
            "could not run pkexec ({}). Nothing was changed. \
             You can do the same thing by hand:\n{}",
            e, MANUAL_FIX_COMMANDS
        )),
    }
}

/// After installing the rule, udev re-triggering is asynchronous;
/// poll for up to ~2 s so the report reflects reality instead of
/// racing the ACL.
fn wait_for_access() -> Vec<PortInfo> {
    let mut ports = list_port_info();
    for _ in 0..20 {
        if !any_inaccessible(&ports) {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        ports = list_port_info();
    }
    ports
}

/// Human summary of the post-fix state, shared by CLI and GUI.
pub fn fix_outcome_message(ports: &[PortInfo]) -> String {
    if ports.is_empty() {
        "Cable access rule installed. Plug in the programming cable — \
         it will be accessible automatically, no group or re-login needed."
            .to_string()
    } else if any_inaccessible(ports) {
        let stuck: Vec<&str> = ports
            .iter()
            .filter(|p| !p.accessible)
            .map(|p| p.path.as_str())
            .collect();
        format!(
            "Cable access rule installed, but {} still not accessible. \
             Unplug and replug the cable; if it persists, check that \
             you are in the active local desktop session (the ACL \
             follows the seat).",
            stuck.join(", ")
        )
    } else {
        let ready: Vec<&str> = ports.iter().map(|p| p.path.as_str()).collect();
        format!(
            "Cable access fixed — {} now accessible. This is permanent: \
             future cables work at plug-in, no group or re-login needed.",
            ready.join(", ")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_reports_accessibility_per_port() {
        let ports = classify_with(
            vec![
                "/dev/ttyUSB0".to_string(),
                "/dev/ttyACM0".to_string(),
                "/dev/ttyUSB1".to_string(),
            ],
            |p| p != "/dev/ttyACM0",
        );
        assert_eq!(
            ports,
            vec![
                PortInfo { path: "/dev/ttyUSB0".into(), accessible: true },
                PortInfo { path: "/dev/ttyACM0".into(), accessible: false },
                PortInfo { path: "/dev/ttyUSB1".into(), accessible: true },
            ]
        );
        assert!(any_inaccessible(&ports));
        assert!(!any_inaccessible(&ports[..1]));
        assert!(!any_inaccessible(&[]));
    }

    #[test]
    fn access_check_uses_permissions_not_open() {
        // /dev/null is world read/write everywhere toroid runs.
        assert!(port_accessible("/dev/null"));
        assert!(port_exists("/dev/null"));
        assert!(!port_accessible("/dev/toroid-no-such-port"));
        assert!(!port_exists("/dev/toroid-no-such-port"));
    }

    #[test]
    fn privileged_command_is_fixed_and_uninterpolated() {
        // Exact argv: pkexec is added by run_fix_access; the rest is
        // a compile-time constant with no parameter surface.
        assert_eq!(fix_access_argv(), ["/bin/sh", "-c", FIX_ACCESS_SCRIPT]);
        // No shell expansion of anything: no variables, no command
        // substitution, no backticks, no home-relative paths.
        for forbidden in ["$", "`", "~", "ttyUSB0", "ttyACM0"] {
            assert!(
                !FIX_ACCESS_SCRIPT.contains(forbidden),
                "privileged script must not contain {:?}",
                forbidden
            );
        }
        // It does exactly the three intended things.
        assert!(FIX_ACCESS_SCRIPT.contains("> /etc/udev/rules.d/70-toroid.rules"));
        assert!(FIX_ACCESS_SCRIPT.contains("/usr/bin/udevadm control --reload-rules"));
        assert!(FIX_ACCESS_SCRIPT.contains("/usr/bin/udevadm trigger --subsystem-match=tty"));
    }

    #[test]
    fn fix_script_writes_the_shipped_rule_verbatim() {
        for line in UDEV_RULE.lines().filter(|l| !l.trim().is_empty()) {
            assert!(
                FIX_ACCESS_SCRIPT.contains(line),
                "privileged script is missing rule line: {}",
                line
            );
        }
        assert!(UDEV_RULE.contains(
            "SUBSYSTEM==\"tty\", KERNEL==\"ttyUSB[0-9]*|ttyACM[0-9]*\", TAG+=\"uaccess\""
        ));
    }

    #[test]
    fn manual_fallback_is_complete() {
        assert!(MANUAL_FIX_COMMANDS.contains("sudo tee /etc/udev/rules.d/70-toroid.rules"));
        assert!(MANUAL_FIX_COMMANDS.contains("sudo udevadm control --reload-rules"));
        assert!(MANUAL_FIX_COMMANDS.contains("sudo udevadm trigger --subsystem-match=tty"));
        assert!(MANUAL_FIX_COMMANDS.contains("TAG+=\"uaccess\""));
    }

    #[test]
    fn outcome_message_covers_each_state() {
        assert!(fix_outcome_message(&[]).contains("Plug in"));
        let ready = vec![PortInfo { path: "/dev/ttyUSB0".into(), accessible: true }];
        assert!(fix_outcome_message(&ready).contains("now accessible"));
        let stuck = vec![PortInfo { path: "/dev/ttyUSB0".into(), accessible: false }];
        assert!(fix_outcome_message(&stuck).contains("replug"));
    }
}
