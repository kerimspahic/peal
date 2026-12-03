//! Dispatch: start a headless Claude Code session from the notch. It runs
//! `claude -p` in the project, and Claude Code's own hooks bring it into the
//! notch like any other session, approvals included.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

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

/// The CLI the terminal would run. Peal starts from launchd with a bare
/// PATH, so it looks where the installers put it.
fn claude() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    [
        home.join(".local/bin/claude"),
        home.join(".claude/local/claude"),
        PathBuf::from("/opt/homebrew/bin/claude"),
        PathBuf::from("/usr/local/bin/claude"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

/// Starts the session and returns once it's running. Its output goes to a
/// log in Peal's cache; everything worth seeing arrives through the hooks.
pub fn start(folder: &str, prompt: &str, mode: &str) -> io::Result<()> {
    let claude = claude().ok_or_else(|| io::Error::other("Claude Code's CLI wasn't found"))?;
    let logs = crate::cache_dir()
        .ok_or_else(|| io::Error::other("no cache folder"))?
        .join("dispatch");
    fs::create_dir_all(&logs)?;
    let stamp = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    let log = File::create(logs.join(format!("{stamp}.log")))?;
    // A login shell, for the PATH the session's own commands will need.
    // The prompt is an argument, never part of the script.
    let mut child = Command::new("/bin/zsh")
        .args(["-lc", r#"exec "$0" "$@""#])
        .arg(&claude)
        .args(["-p", prompt, "--permission-mode", mode])
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
