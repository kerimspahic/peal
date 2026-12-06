//! `peal update`: install.sh's steps, run from inside the installed app, so
//! the notch's Update button and a terminal both reach them.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

const RELEASES: &str = "https://github.com/kerimspahic/peal/releases";
const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// The newer release's version, if there is one. What the agent's daily
/// check runs.
pub fn check() -> io::Result<Option<String>> {
    let latest = latest()?;
    Ok(newer(&latest, CURRENT).then_some(latest))
}

pub fn run() -> io::Result<()> {
    let app = installed_app()?;
    let Some(version) = check()? else {
        println!("Peal {CURRENT} is the latest.");
        return Ok(());
    };
    println!("Updating Peal {CURRENT} to {version}…");
    let tmp = std::env::temp_dir().join(format!("peal-update-{}", std::process::id()));
    fs::create_dir_all(&tmp)?;
    let result = install(&version, &app, &tmp);
    let _ = fs::remove_dir_all(&tmp);
    result?;
    println!("Peal {version} is installed and running.");
    Ok(())
}

fn install(version: &str, app: &Path, tmp: &Path) -> io::Result<()> {
    // The tag, not `latest`: a release published mid-update can't mix files.
    let base = format!("{RELEASES}/download/v{version}");
    // curl, not URLSession: what curl saves carries no quarantine flag, so
    // Gatekeeper lets the ad-hoc signed build open.
    for file in ["Peal.zip", "Peal.zip.sha256"] {
        step(
            "download",
            Command::new("/usr/bin/curl")
                .args(["-fsSL", &format!("{base}/{file}"), "-o"])
                .arg(tmp.join(file)),
        )?;
    }
    step(
        "match its checksum",
        Command::new("/usr/bin/shasum")
            .args(["-a", "256", "-c", "Peal.zip.sha256"])
            .current_dir(tmp),
    )?;
    step(
        "unzip",
        Command::new("/usr/bin/ditto")
            .args(["-x", "-k"])
            .arg(tmp.join("Peal.zip"))
            .arg(tmp),
    )?;
    let new = tmp.join("Peal.app");
    step(
        "pass its signature check",
        Command::new("/usr/bin/codesign")
            .args(["--verify", "--deep", "--strict"])
            .arg(&new),
    )?;

    swap_in(&new, app, || {
        let _ = Command::new("/usr/bin/pkill")
            .args(["-x", "peal-agent"])
            .status();
    })?;
    reopen(app);
    // The new build may hook more events than the old one did.
    let _ = Command::new(app.join("Contents/MacOS/peal"))
        .arg("install-hooks")
        .status();
    Ok(())
}

/// Swapped in while the old Peal still runs, which keeps what it has open,
/// and the old app gone before `stop` quits it: a hook in the moment Peal
/// is down relaunches it, and must find only the new one.
fn swap_in(new: &Path, app: &Path, stop: impl FnOnce()) -> io::Result<()> {
    let staged = app.with_extension("app.new");
    let old = app.with_extension("app.old");
    for leftover in [&staged, &old] {
        let _ = fs::remove_dir_all(leftover);
    }
    if let Err(err) = step(
        "copy into place",
        Command::new("/usr/bin/ditto").arg(new).arg(&staged),
    ) {
        let _ = fs::remove_dir_all(&staged);
        return Err(err);
    }
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(&staged)
        .status();
    if let Err(err) = fs::rename(app, &old) {
        let _ = fs::remove_dir_all(&staged);
        return Err(err);
    }
    if let Err(err) = fs::rename(&staged, app) {
        fs::rename(&old, app)?;
        return Err(err);
    }
    let _ = fs::remove_dir_all(&old);
    stop();
    Ok(())
}

fn reopen(app: &Path) {
    let _ = Command::new("/usr/bin/open").arg("-g").arg(app).status();
}

/// Where `latest` redirects to names the tag: no API call, so no rate limit.
fn latest() -> io::Result<String> {
    let output = Command::new("/usr/bin/curl")
        .args(["-fsSI", "-o", "/dev/null", "-w", "%{redirect_url}"])
        .arg(format!("{RELEASES}/latest"))
        .output()?;
    if !output.status.success() {
        return Err(io::Error::other("couldn't reach GitHub"));
    }
    let url = String::from_utf8_lossy(&output.stdout);
    url.trim()
        .rsplit_once("/tag/v")
        .map(|(_, version)| version.to_string())
        .ok_or_else(|| io::Error::other("GitHub named no latest release"))
}

fn newer(candidate: &str, current: &str) -> bool {
    let parts = |version: &str| -> Vec<u64> {
        version
            .split('.')
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    parts(candidate) > parts(current)
}

/// The app this `peal` belongs to, through the `~/.local/bin` symlink.
fn installed_app() -> io::Result<PathBuf> {
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    exe.ancestors()
        .find(|dir| dir.extension().is_some_and(|ext| ext == "app"))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            io::Error::other(format!(
                "run this from the installed app, not {}",
                exe.display()
            ))
        })
}

fn step(what: &str, command: &mut Command) -> io::Result<()> {
    let status = command.status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("the update didn't {what}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_new_app_is_in_place_and_the_old_one_gone_before_peal_stops() {
        let dir = std::env::temp_dir().join(format!("peal-swap-{}", std::process::id()));
        let app = dir.join("Peal.app");
        let new = dir.join("download/Peal.app");
        fs::create_dir_all(&app).unwrap();
        fs::create_dir_all(&new).unwrap();
        fs::write(app.join("version"), "old").unwrap();
        fs::write(new.join("version"), "new").unwrap();
        // Left by an update that died halfway.
        fs::create_dir_all(dir.join("Peal.app.new")).unwrap();

        let mut stopped = false;
        swap_in(&new, &app, || {
            assert_eq!(fs::read_to_string(app.join("version")).unwrap(), "new");
            assert!(!dir.join("Peal.app.old").exists());
            stopped = true;
        })
        .unwrap();
        assert!(stopped);
        assert!(!dir.join("Peal.app.new").exists());

        // A copy that fails leaves the running app alone and Peal running.
        let missing = dir.join("nowhere/Peal.app");
        assert!(swap_in(&missing, &app, || panic!("stopped Peal")).is_err());
        assert_eq!(fs::read_to_string(app.join("version")).unwrap(), "new");
        assert!(!dir.join("Peal.app.new").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.1", "0.2.0"));
    }
}
