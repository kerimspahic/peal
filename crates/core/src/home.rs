//! The user's home folder: `$HOME` on macOS, `%USERPROFILE%` on Windows when `HOME` isn't set.

use std::ffi::OsString;

pub fn var() -> Option<OsString> {
    std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .or_else(|| {
            if cfg!(windows) {
                std::env::var_os("USERPROFILE")
            } else {
                None
            }
        })
}

pub fn string() -> String {
    var()
        .map(|home| home.to_string_lossy().into_owned())
        .unwrap_or_default()
}
