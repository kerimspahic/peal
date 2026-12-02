//! Finding and installing a newer release. The `peal` beside the agent does
//! both, so the steps live in one place.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use dispatch2::DispatchQueue;

const RELEASES: &str = "https://github.com/kerimspahic/peal/releases";
/// Past launch, so a login doesn't wait on the network.
const FIRST_CHECK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

/// Calls `found` on the main queue with each newer version seen.
pub fn watch(found: fn(String)) {
    thread::spawn(move || {
        thread::sleep(FIRST_CHECK);
        loop {
            if let Some(version) = newer() {
                DispatchQueue::main().exec_async(move || found(version));
            }
            thread::sleep(EVERY);
        }
    });
}

fn newer() -> Option<String> {
    let output = Command::new(cli()?)
        .args(["update", "--check"])
        .output()
        .ok()?;
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !version.is_empty()).then_some(version)
}

/// Detached with no pipes: the update quits this agent, and a write to a
/// pipe nobody reads would kill the update with it.
pub fn install() {
    let Some(cli) = cli() else {
        return;
    };
    let _ = Command::new(cli)
        .arg("update")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
}

pub fn open_notes(version: &str) {
    let url = format!("{RELEASES}/tag/v{version}");
    thread::spawn(move || {
        let _ = Command::new("/usr/bin/open").arg(url).status();
    });
}

fn cli() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("peal"))
}
