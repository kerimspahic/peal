//! Dispatch: start a headless Claude Code session from the notch. It runs
//! `claude -p` in the project, and Claude Code's own hooks bring it into the
//! notch like any other session, approvals included.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::SystemTime;

use dispatch2::DispatchQueue;
use objc2_foundation::NSUUID;
use serde::{Deserialize, Serialize};

/// Projects offered, most recently worked in first.
const PROJECTS: usize = 6;

/// The permission modes offered: as the tab labels them, as the CLI names
/// them, and what each lets it do. A headless run has no editor to fall
/// back to: whatever the notch doesn't allow in time is denied.
pub const MODES: [(&str, &str, &str); 3] = [
    (
        "Ask first",
        "default",
        "Every edit and command comes to the notch first.",
    ),
    (
        "Accept edits",
        "acceptEdits",
        "Edits go ahead; commands still ask.",
    ),
    ("Plan only", "plan", "Reads and plans; changes nothing."),
];

/// The folders Claude Code was last run in, read from each project's newest
/// transcript, so they're spelled exactly as the sessions saw them.
pub fn projects() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    let Ok(dirs) = fs::read_dir(home.join(".claude/projects")) else {
        return Vec::new();
    };
    let mut newest: Vec<(SystemTime, PathBuf)> = dirs
        .flatten()
        .filter_map(|dir| newest_transcript(&dir.path()))
        .collect();
    newest.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
    let mut folders = Vec::new();
    for (_, transcript) in newest {
        let Some(cwd) = transcript_cwd(&transcript) else {
            continue;
        };
        let folder = crate::claude::session_folder(None, &cwd);
        if scratch(&folder) || !Path::new(&folder).is_dir() || folders.contains(&folder) {
            continue;
        }
        folders.push(folder);
        if folders.len() == PROJECTS {
            break;
        }
    }
    folders
}

fn newest_transcript(dir: &Path) -> Option<(SystemTime, PathBuf)> {
    fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "jsonl"))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .max_by_key(|(modified, _)| *modified)
}

/// The first `cwd` in a transcript; it's on one of the first few lines.
fn transcript_cwd(path: &Path) -> Option<String> {
    let lines = BufReader::new(File::open(path).ok()?).lines();
    lines.take(20).map_while(Result::ok).find_map(|line| {
        let value: serde_json::Value = serde_json::from_str(&line).ok()?;
        value["cwd"].as_str().map(String::from)
    })
}

/// Throwaway folders: a scratchpad or a temporary checkout isn't a project.
fn scratch(folder: &str) -> bool {
    ["/tmp/", "/private/", "/var/folders/"]
        .iter()
        .any(|prefix| folder.starts_with(prefix))
}

/// One dispatched run, as the history keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// The Claude Code session it runs as: Peal picks it, so it knows which
    /// row is the run and what to resume.
    pub session: String,
    /// The project, as its row names it.
    pub project: String,
    /// Where it runs: the project, or its worktree.
    pub dir: String,
    pub branch: Option<String>,
    pub prompt: String,
    pub mode: String,
    /// Seconds since the epoch.
    pub started: u64,
    pub ended: Option<u64>,
    /// Ended by Stop rather than on its own.
    pub stopped: bool,
}

/// Runs the history keeps, newest first.
const HISTORY: usize = 20;

fn now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn history_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Application Support/Peal/dispatch-history.json"),
    )
}

pub fn history() -> Vec<Run> {
    history_path()
        .and_then(|path| fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_history(runs: &[Run]) {
    let Some(path) = history_path() else { return };
    let kept = &runs[..runs.len().min(HISTORY)];
    if let Ok(json) = serde_json::to_vec_pretty(kept) {
        let _ = fs::write(path, json);
    }
}

/// Deletes the logs of runs the history no longer has. At launch, when no
/// run is about to write one.
pub fn sweep_logs(runs: &[Run]) {
    let Some(logs) = logs() else { return };
    for log in fs::read_dir(logs).into_iter().flatten().flatten() {
        let log = log.path();
        let kept = log
            .file_stem()
            .is_some_and(|name| runs.iter().any(|run| name == run.session.as_str()));
        if !kept && log.extension().is_some_and(|ext| ext == "log") {
            let _ = fs::remove_file(log);
        }
    }
}

fn logs() -> Option<PathBuf> {
    Some(crate::cache_dir()?.join("dispatch"))
}

/// The running dispatches' processes, by session, for Stop.
static RUNNING: Mutex<Vec<(String, u32)>> = Mutex::new(Vec::new());

/// A branch name from the prompt's first words: `peal/fix-the-two-failing`.
fn branch_for(prompt: &str) -> String {
    let words: Vec<String> = prompt
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|word| !word.is_empty())
        .take(5)
        .map(str::to_ascii_lowercase)
        .collect();
    if words.is_empty() {
        "peal/dispatch".into()
    } else {
        format!("peal/{}", words.join("-"))
    }
}

fn git(dir: &str, args: &[&str]) -> io::Result<String> {
    let out = Command::new("/usr/bin/git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        Err(io::Error::other(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ))
    }
}

/// A worktree of the project on a new branch from its current commit,
/// under `.claude/worktrees`, where Peal already maps sessions back to
/// their repo. A project inside its repository starts in the same folder of
/// the worktree, if it's committed there. `None` outside a git repository.
fn worktree(folder: &str, prompt: &str) -> io::Result<Option<(String, String)>> {
    let Ok(top) = git(folder, &["rev-parse", "--show-toplevel"]) else {
        return Ok(None);
    };
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let base = branch_for(prompt);
    let branch = match git(&top, &["rev-parse", "--verify", "--quiet", &base]) {
        Ok(_) => format!("{base}-{stamp}"),
        Err(_) => base,
    };
    let dir = format!("{top}/.claude/worktrees/dispatch-{stamp}");
    git(&top, &["worktree", "add", "-b", &branch, &dir, "HEAD"])
        .map_err(|err| io::Error::other(format!("no worktree: {err}")))?;
    let inside = git(folder, &["rev-parse", "--show-prefix"])
        .map(|prefix| Path::new(&dir).join(prefix.trim_end_matches('/')))
        .ok()
        .filter(|inside| inside.is_dir());
    // Keep the worktree out of the project's own `git status`.
    if let Ok(exclude) = git(&top, &["rev-parse", "--git-path", "info/exclude"]) {
        let _ = exclude_worktrees(&Path::new(&top).join(exclude));
    }
    let dir = inside.map_or(dir, |inside| inside.to_string_lossy().into_owned());
    Ok(Some((dir, branch)))
}

/// Adds to the file, never rewrites it: its lines are the user's, in
/// whatever encoding their file names have.
fn exclude_worktrees(exclude: &Path) -> io::Result<()> {
    const LINE: &[u8] = b".claude/worktrees/";
    let listed = fs::read(exclude).unwrap_or_default();
    if listed
        .split(|b| *b == b'\n')
        .any(|line| line.trim_ascii() == LINE)
    {
        return Ok(());
    }
    if let Some(info) = exclude.parent() {
        fs::create_dir_all(info)?;
    }
    let mut added = Vec::new();
    if listed.last().is_some_and(|last| *last != b'\n') {
        added.push(b'\n');
    }
    added.extend_from_slice(LINE);
    added.push(b'\n');
    File::options()
        .append(true)
        .create(true)
        .open(exclude)?
        .write_all(&added)
}

/// Starts the session and returns once it's running, for the caller to
/// [`follow`]. Off the main thread: adding a worktree checks out the whole
/// repository. Its output goes to a log in Peal's cache; everything worth
/// seeing arrives through the hooks.
pub fn start(folder: &str, prompt: &str, mode: &str, separate: bool) -> io::Result<(Run, Child)> {
    let claude =
        peal_proto::claude().ok_or_else(|| io::Error::other("Claude Code's CLI wasn't found"))?;
    let logs = logs().ok_or_else(|| io::Error::other("no cache folder"))?;
    fs::create_dir_all(&logs)?;
    let (dir, branch) = match separate
        .then(|| worktree(folder, prompt))
        .transpose()?
        .flatten()
    {
        Some((dir, branch)) => (dir, Some(branch)),
        None => (folder.to_string(), None),
    };
    let session = NSUUID::new().UUIDString().to_string().to_lowercase();
    let log = File::create(logs.join(format!("{session}.log")))?;
    // A login shell, for the PATH the session's own commands will need.
    // The prompt is an argument, never part of the script.
    let child = Command::new("/bin/zsh")
        .args(["-lc", r#"exec "$0" "$@""#])
        .arg(&claude)
        .args(["-p", "--permission-mode", mode, "--session-id", &session])
        // A prompt can start with a dash and still be no option.
        .args(["--", prompt])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    if let Ok(mut running) = RUNNING.lock() {
        running.push((session.clone(), child.id()));
    }
    let run = Run {
        session,
        project: crate::claude::session_folder(None, folder),
        dir,
        branch,
        prompt: prompt.to_string(),
        mode: mode.to_string(),
        started: now(),
        ended: None,
        stopped: false,
    };
    Ok((run, child))
}

/// Calls `ended` on the main thread when the run exits. Once the run is in
/// the history: one that fails at once would otherwise end before it began.
pub fn follow(session: String, mut child: Child, ended: fn(String)) {
    std::thread::spawn(move || {
        let _ = child.wait();
        if let Ok(mut running) = RUNNING.lock() {
            running.retain(|(id, _)| *id != session);
        }
        DispatchQueue::main().exec_async(move || ended(session));
    });
}

/// Interrupts a running dispatch the way Esc does in the terminal: the
/// transcript is kept, so it can be resumed. False if it isn't running.
pub fn stop(session: &str) -> bool {
    let pid = RUNNING.lock().ok().and_then(|running| {
        running
            .iter()
            .find(|(id, _)| id == session)
            .map(|(_, pid)| *pid)
    });
    pid.is_some_and(|pid| {
        Command::new("/bin/kill")
            .args(["-INT", &pid.to_string()])
            .status()
            .is_ok_and(|status| status.success())
    })
}

/// Opens Terminal in the run's folder, resuming its session there.
pub fn continue_in_terminal(run: &Run) -> io::Result<()> {
    let claude =
        peal_proto::claude().ok_or_else(|| io::Error::other("Claude Code's CLI wasn't found"))?;
    let quote = |text: &str| format!("'{}'", text.replace('\'', r"'\''"));
    let command = format!(
        "cd {} && {} --resume {}",
        quote(&run.dir),
        quote(&claude.to_string_lossy()),
        quote(&run.session)
    );
    // The command goes in as an argument, so nothing in it is AppleScript.
    run_aside(Command::new("/usr/bin/osascript").args([
        "-e",
        "on run argv",
        "-e",
        "tell application \"Terminal\"",
        "-e",
        "do script (item 1 of argv)",
        "-e",
        "activate",
        "-e",
        "end tell",
        "-e",
        "end run",
        &command,
    ]))
}

/// Runs it without waiting here, and reaps it once it's done.
fn run_aside(command: &mut Command) -> io::Result<()> {
    let mut child = command
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Shows the run's folder, its worktree when it has one, in Finder.
pub fn reveal(run: &Run) {
    let _ = run_aside(Command::new("/usr/bin/open").arg(&run.dir));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_branch_is_named_for_the_prompt() {
        assert_eq!(
            branch_for("Fix the two failing checkout tests"),
            "peal/fix-the-two-failing-checkout"
        );
        assert_eq!(
            branch_for("Review: what's uncommitted?"),
            "peal/review-what-s-uncommitted"
        );
        assert_eq!(branch_for("¿?"), "peal/dispatch");
    }

    #[test]
    fn a_project_inside_its_repository_keeps_its_folder_in_the_worktree() {
        let repo = std::env::temp_dir().join(format!("peal-worktree-{}", std::process::id()));
        let _ = fs::remove_dir_all(&repo);
        fs::create_dir_all(repo.join("web")).unwrap();
        fs::write(repo.join("web/a"), "a").unwrap();
        let repo = fs::canonicalize(&repo).unwrap();
        let top = repo.to_str().unwrap();
        for args in [
            &["init", "-q"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "a",
            ],
        ] {
            git(top, args).unwrap();
        }
        // Latin-1, as an old file name might be: not UTF-8.
        let exclude = repo.join(".git/info/exclude");
        fs::create_dir_all(exclude.parent().unwrap()).unwrap();
        fs::write(&exclude, b"caf\xe9").unwrap();

        let (dir, _) = worktree(&format!("{top}/web"), "one").unwrap().unwrap();
        assert!(dir.ends_with("/web"), "{dir}");
        assert!(Path::new(&dir).join("a").exists());
        // Never committed, so the worktree doesn't have it.
        fs::create_dir_all(repo.join("new")).unwrap();
        let (dir, _) = worktree(&format!("{top}/new"), "two").unwrap().unwrap();
        assert!(!dir.ends_with("/new"), "{dir}");
        assert_eq!(
            fs::read(&exclude).unwrap(),
            b"caf\xe9\n.claude/worktrees/\n"
        );
        fs::remove_dir_all(repo).unwrap();
    }

    #[test]
    fn scratch_folders_are_not_projects() {
        assert!(scratch("/private/tmp/claude-501/s/1/scratchpad"));
        assert!(scratch("/tmp/x"));
        assert!(!scratch("/Users/me/Projects/peal"));
    }

    #[test]
    fn the_cwd_comes_from_the_first_line_that_has_one() {
        let dir = std::env::temp_dir().join(format!("peal-dispatch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.jsonl");
        fs::write(
            &path,
            "{\"type\":\"queue-operation\"}\n{\"type\":\"user\",\"cwd\":\"/Users/me/Projects/web\"}\n",
        )
        .unwrap();
        assert_eq!(
            transcript_cwd(&path).as_deref(),
            Some("/Users/me/Projects/web")
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
