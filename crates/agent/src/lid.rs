//! Keeping the Mac awake with the lid closed. macOS sleeps on a closed lid
//! whatever a power assertion says; `pmset -a disablesleep 1` is the one
//! switch that stops it, and it needs root. One password, once, installs a
//! sudoers rule for exactly the two commands, so switching is silent after.
//! The setting outlives Peal, so Peal turns it off whenever it isn't
//! keeping the Mac awake, at launch included.

use std::io;
use std::process::{Command, Stdio};

const RULE_FILE: &str = "/etc/sudoers.d/peal-lid";
const ON: [&str; 3] = ["-a", "disablesleep", "1"];
const OFF: [&str; 3] = ["-a", "disablesleep", "0"];
const PMSET: &str = "/usr/bin/pmset";

/// Whether the rule lets Peal switch without a password.
pub fn ready() -> bool {
    Command::new("/usr/bin/sudo")
        .args(["-n", "-l", PMSET])
        .args(ON)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

pub fn set(on: bool) -> io::Result<()> {
    let status = Command::new("/usr/bin/sudo")
        .args(["-n", PMSET])
        .args(if on { ON } else { OFF })
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("pmset exited with {status}")))
    }
}

/// Asks for an administrator's password, then installs the rule, checked
/// by `visudo` first so a bad file can never lock sudo. Blocks until the
/// dialog is answered: call it off the main thread.
pub fn install() -> io::Result<()> {
    // An app started at login may have only LOGNAME.
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .map_err(|_| io::Error::other("no user name"))?;
    if user.is_empty()
        || !user
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
    {
        return Err(io::Error::other(
            "an unusual user name; not writing a sudoers rule for it",
        ));
    }
    let rule = format!(
        "{user} ALL=(root) NOPASSWD: {PMSET} {}, {PMSET} {}",
        ON.join(" "),
        OFF.join(" ")
    );
    let script = format!(
        "tmp=$(/usr/bin/mktemp) && printf '%s\\n' '{rule}' > \"$tmp\" \
         && /usr/sbin/visudo -cf \"$tmp\" \
         && /usr/bin/install -m 0440 -o root -g wheel \"$tmp\" {RULE_FILE}; \
         rc=$?; /bin/rm -f \"$tmp\"; exit $rc"
    );
    let prompt = "Peal wants to keep your Mac awake with the lid closed. This allows it to switch \
                  sleep on a closed lid off and on, and nothing else.";
    // The script and prompt go in as arguments, so nothing in them is
    // AppleScript.
    let status = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "do shell script (item 1 of argv) with administrator privileges with prompt (item 2 of argv)",
            "-e",
            "end run",
            &script,
            prompt,
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() && ready() {
        Ok(())
    } else {
        Err(io::Error::other("not allowed"))
    }
}
