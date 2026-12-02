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

    let _ = Command::new("/usr/bin/pkill")
        .args(["-x", "peal-agent"])
        .status();
    // Moved aside rather than deleted, so a failed copy can put it back.
    let old = app.with_extension("app.old");
    let _ = fs::remove_dir_all(&old);
    fs::rename(app, &old)?;
    if let Err(err) = step(
        "copy into place",
        Command::new("/usr/bin/ditto").arg(&new).arg(app),
    ) {
        let _ = fs::remove_dir_all(app);
        fs::rename(&old, app)?;
        reopen(app);
        return Err(err);
    }
    let _ = fs::remove_dir_all(&old);
    let _ = Command::new("/usr/bin/xattr")
        .args(["-dr", "com.apple.quarantine"])
        .arg(app)
        .status();
    // The new build may hook more events than the old one did.
    let _ = Command::new(app.join("Contents/MacOS/peal"))
        .arg("install-hooks")
        .status();
    reopen(app);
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
    use super::newer;

    #[test]
    fn versions_compare_by_number_not_text() {
        assert!(newer("0.10.0", "0.9.0"));
        assert!(newer("0.3.0", "0.2.0"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.2.0", "0.2.0"));
        assert!(!newer("0.1.1", "0.2.0"));
    }
}
