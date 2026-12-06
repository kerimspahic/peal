//! Finding and installing a newer release. The `peal` beside the agent does
//! both, so the steps live in one place.

use std::fs::File;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, SystemTime};

use dispatch2::DispatchQueue;

const RELEASES: &str = "https://github.com/kerimspahic/peal/releases";
/// Past launch, so a login doesn't wait on the network.
const FIRST_CHECK: Duration = Duration::from_secs(60);
const EVERY: Duration = Duration::from_secs(24 * 60 * 60);

static LAST_CHECK: Mutex<Option<SystemTime>> = Mutex::new(None);

/// When a check last came back, for About to say.
pub fn last_checked() -> Option<SystemTime> {
    *LAST_CHECK.lock().ok()?
}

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

/// One check now, off the main thread: `found` with a newer version, then
/// `done` either way.
pub fn check_now(found: fn(String), done: fn()) {
    thread::spawn(move || {
        let version = newer();
        DispatchQueue::main().exec_async(move || {
            if let Some(version) = version {
                found(version);
            }
            done();
        });
    });
}

fn newer() -> Option<String> {
    let output = Command::new(cli()?)
        .args(["update", "--check"])
        .output()
        .ok()?;
    if let Ok(mut last) = LAST_CHECK.lock() {
        *last = Some(SystemTime::now());
    }
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    (output.status.success() && !version.is_empty()).then_some(version)
}

/// No pipes: the update quits this agent, and a write to a pipe nobody
/// reads would kill the update with it. Its output goes to a file instead.
/// An update that works never returns here; one that ends while this
/// agent still runs stopped short, and `failed` gets its last line.
pub fn install(failed: fn(String)) {
    let log = crate::cache_dir().map(|dir| dir.join("update.log"));
    let file = log.as_ref().and_then(|log| File::create(log).ok());
    let output = |file: Option<File>| file.map_or_else(Stdio::null, Stdio::from);
    let stderr = file.as_ref().and_then(|file| file.try_clone().ok());
    let child = cli().ok_or(()).and_then(|cli| {
        Command::new(cli)
            .arg("update")
            .stdin(Stdio::null())
            .stdout(output(file))
            .stderr(output(stderr))
            .spawn()
            .map_err(drop)
    });
    thread::spawn(move || {
        let reason = match child {
            Ok(mut child) => {
                let _ = child.wait();
                last_line(log.as_deref()).unwrap_or_else(|| "it stopped early".into())
            }
            Err(()) => "it couldn't start".into(),
        };
        DispatchQueue::main().exec_async(move || failed(reason));
    });
}

/// What the update said last, as a reason: `peal: the update didn't
/// download` reads "the update didn't download".
fn last_line(log: Option<&std::path::Path>) -> Option<String> {
    let text = std::fs::read_to_string(log?).ok()?;
    let line = text.lines().rev().find(|line| !line.trim().is_empty())?;
    Some(line.trim().trim_start_matches("peal: ").to_string())
}

pub fn open_notes(version: &str) {
    let url = format!("{RELEASES}/tag/v{version}");
    thread::spawn(move || {
        let _ = Command::new("/usr/bin/open").arg(url).status();
    });
}

pub fn cli() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.with_file_name("peal"))
}
