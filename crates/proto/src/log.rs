//! `~/Library/Logs/Peal/peal.log`: what reached Peal, what it did with it,
//! and what went wrong. The agent and the hook CLI both write here, so a
//! hook that never reached the agent shows too.
//!
//! Names of events, tools, projects and apps only: never a prompt, a command
//! or an answer, which can hold secrets.

use std::fmt::Arguments;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// A few busy days. The one before it is kept as `peal.1.log`.
const FULL: u64 = 4 * 1024 * 1024;

pub fn path() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Logs/Peal/peal.log"))
}

/// One line, stamped with the local time and who wrote it. Never fails the
/// caller: a full disk must not cost a hook. Tests leave no lines.
#[macro_export]
macro_rules! log {
    ($($line:tt)*) => {
        if !cfg!(test) {
            $crate::log::write(env!("CARGO_PKG_NAME"), format_args!($($line)*))
        }
    };
}

pub fn write(who: &str, line: Arguments) {
    if let Some(path) = path() {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default();
        let at = now.as_secs() as i64;
        let stamp = stamp(at + crate::local_offset(at), now.subsec_millis());
        let who = who.trim_start_matches("peal-");
        let _ = append(&path, &format!("{stamp} {who} {line}"), FULL);
    }
}

fn append(path: &Path, line: &str, full: u64) -> io::Result<()> {
    if fs::metadata(path).is_ok_and(|file| file.len() >= full) {
        fs::rename(path, path.with_extension("1.log"))?;
    }
    if let Some(dir) = path.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
    }
    // One write, so lines from two processes don't mix.
    OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(path)?
        .write_all(format!("{}\n", line.replace('\n', " ")).as_bytes())
}

/// `2026-12-28 16:04:11.250`, from seconds since 1970 in local time.
fn stamp(local: i64, millis: u32) -> String {
    let (days, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
    // Days to a date, counting years from March so a leap day comes last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year}-{month:02}-{day:02} {:02}:{:02}:{:02}.{millis:03}",
        secs / 3600,
        secs / 60 % 60,
        secs % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_moment_reads_as_its_date_and_time() {
        assert_eq!(stamp(0, 0), "1970-01-01 00:00:00.000");
        assert_eq!(stamp(1_798_473_851, 250), "2026-12-28 16:04:11.250");
        assert_eq!(stamp(1_709_164_800, 0), "2024-02-29 00:00:00.000");
    }

    #[test]
    fn a_full_log_starts_over_and_keeps_the_last() {
        let dir = std::env::temp_dir().join(format!("peal-log-{}", std::process::id()));
        let path = dir.join("Logs/peal.log");
        append(&path, "one\ntwo", 5).unwrap();
        append(&path, "three", 5).unwrap();
        let read = |path: &Path| fs::read_to_string(path).unwrap();
        let (kept, now) = (read(&path.with_extension("1.log")), read(&path));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!((kept.as_str(), now.as_str()), ("one two\n", "three\n"));
    }
}
