//! `peal update`: install.sh's steps, run from inside the installed app, so
//! the notch's Update button and a terminal both reach them.

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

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
        if !restart_stale()? {
            println!("Peal {CURRENT} is the latest.");
        }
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

    println!("Stopping Peal {CURRENT}…");
    swap_in(&new, app, || stop(app))?;
    // The new build may hook more events than the old one did.
    let _ = Command::new(app.join("Contents/MacOS/peal"))
        .arg("install-hooks")
        .status();
    println!("Starting Peal {version}…");
    start(app)
}

/// Swapped in while the old Peal still runs, which keeps what it has open,
/// and the old app gone before `stop` quits it: a hook in the moment Peal
/// is down relaunches it, and must find only the new one.
fn swap_in(new: &Path, app: &Path, stop: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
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
    stop()
}

/// An update that put the files in place but left the Peal from before it
/// running is finished here: that Peal quits and this one starts.
pub fn restart_stale() -> io::Result<bool> {
    let Ok(app) = installed_app() else {
        return Ok(false);
    };
    if !stale(&app) {
        return Ok(false);
    }
    println!("Peal {CURRENT} is installed, but an older Peal is still running. Restarting it…");
    stop(&app)?;
    start(&app)?;
    println!("Peal {CURRENT} is running.");
    Ok(true)
}

/// By pid, not `pkill`: pkill leaves out its own ancestors, and the Update
/// button makes the agent this update's parent.
fn stop(app: &Path) -> io::Result<()> {
    let pids: Vec<u32> = agents(app).iter().map(|agent| agent.pid).collect();
    if pids.is_empty() {
        return Ok(());
    }
    signal("-TERM", &pids);
    if gone(app, &pids, Duration::from_secs(3)) {
        return Ok(());
    }
    println!("Peal didn't quit. Forcing it…");
    signal("-KILL", &pids);
    if gone(app, &pids, Duration::from_secs(2)) {
        Ok(())
    } else {
        Err(io::Error::other(
            "the update couldn't quit the Peal that's running",
        ))
    }
}

fn signal(which: &str, pids: &[u32]) {
    let _ = Command::new("/bin/kill")
        .arg(which)
        .args(pids.iter().map(u32::to_string))
        .status();
}

fn gone(app: &Path, pids: &[u32], within: Duration) -> bool {
    let until = Instant::now() + within;
    loop {
        if !agents(app).iter().any(|agent| pids.contains(&agent.pid)) {
            return true;
        }
        if Instant::now() > until {
            return false;
        }
        thread::sleep(Duration::from_millis(100));
    }
}

/// `open` can fail with -600 right after the files changed, so it tries
/// again until the agent is up.
fn start(app: &Path) -> io::Result<()> {
    for _ in 0..3 {
        let _ = Command::new("/usr/bin/open").arg("-g").arg(app).status();
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if !agents(app).is_empty() {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
    Err(io::Error::other(
        "Peal is installed but didn't start. Open it from Applications",
    ))
}

/// An agent older than its own file: an update put the files in place,
/// but the Peal from before it still runs.
fn stale(app: &Path) -> bool {
    let Ok(file) = fs::metadata(agent_exe(app)) else {
        return false;
    };
    let placed = UNIX_EPOCH + Duration::from_secs(file.ctime().max(0) as u64);
    let Ok(since) = SystemTime::now().duration_since(placed) else {
        return false;
    };
    agents(app)
        .iter()
        .any(|agent| agent.running_for > since + Duration::from_secs(1))
}

fn agent_exe(app: &Path) -> PathBuf {
    app.join("Contents/MacOS/peal-agent")
}

struct Agent {
    pid: u32,
    running_for: Duration,
}

/// This app's agents only: one run from another copy, a build being tried,
/// is left alone.
fn agents(app: &Path) -> Vec<Agent> {
    let Ok(output) = Command::new("/bin/ps")
        .args(["-axo", "pid=,etime=,comm="])
        .output()
    else {
        return Vec::new();
    };
    parse_agents(&String::from_utf8_lossy(&output.stdout), &agent_exe(app))
}

fn parse_agents(ps: &str, exe: &Path) -> Vec<Agent> {
    ps.lines()
        .filter_map(|line| {
            let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
            let (etime, comm) = rest.trim_start().split_once(char::is_whitespace)?;
            (Path::new(comm.trim()) == exe).then_some(Agent {
                pid: pid.parse().ok()?,
                running_for: elapsed(etime)?,
            })
        })
        .collect()
}

/// ps's `etime`: `[[dd-]hh:]mm:ss`.
fn elapsed(etime: &str) -> Option<Duration> {
    let (days, clock) = match etime.split_once('-') {
        Some((days, clock)) => (days.parse().ok()?, clock),
        None => (0, etime),
    };
    let seconds = clock.split(':').try_fold(0u64, |total, part| {
        Some(total * 60 + part.parse::<u64>().ok()?)
    })?;
    Some(Duration::from_secs(days * 86_400 + seconds))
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
            Ok(())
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
    fn only_this_apps_agents_count_and_ps_times_read_in_full() {
        let exe = Path::new("/Users/me/Applications/Peal.app/Contents/MacOS/peal-agent");
        let ps = "  412      01:05 /Users/me/Applications/Peal.app/Contents/MacOS/peal-agent
94546 1-18:43:36 /Users/me/Applications/Peal.app/Contents/MacOS/peal-agent
  977   03:00:00 /Users/me/Projects/peal/build/Peal.app/Contents/MacOS/peal-agent
  978      00:01 /Users/me/Applications/Peal.app/Contents/MacOS/peal
";
        let agents = parse_agents(ps, exe);
        let seen: Vec<(u32, u64)> = agents
            .iter()
            .map(|agent| (agent.pid, agent.running_for.as_secs()))
            .collect();
        assert_eq!(
            seen,
            [(412, 65), (94546, 86_400 + 18 * 3600 + 43 * 60 + 36)]
        );
    }

    /// The bug this replaced: `pkill` from the update skipped the agent that
    /// started it. A stand-in agent that's this test's parent can't be
    /// made, but one that ignores the polite signal can.
    #[test]
    fn stop_quits_this_apps_agent_even_one_that_ignores_term() {
        use std::os::unix::process::CommandExt;
        let app = std::env::temp_dir().join(format!("peal-stop-{}/Peal.app", std::process::id()));
        // ps names a process by its argv[0], which is all `agents` reads.
        let mut agent = Command::new("/bin/sh")
            .arg0(agent_exe(&app))
            .args(["-c", "trap '' TERM; while :; do sleep 1; done"])
            .spawn()
            .unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while agents(&app).is_empty() && Instant::now() < until {
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(agents(&app).len(), 1);

        stop(&app).unwrap();
        assert!(agents(&app).is_empty());
        let _ = agent.wait();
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
