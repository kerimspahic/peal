use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use peal_proto::APPROVAL_HOOK_TIMEOUT_SECS;
use serde_json::{Map, Value, json};

/// Every event the agent reads: the banner events, plus the ones that track a
/// session's state for the notch. None needs a matcher.
const HOOKS: &[(&str, Option<&str>)] = &[
    ("SessionStart", None),
    ("UserPromptSubmit", None),
    ("PreToolUse", None),
    ("PermissionRequest", None),
    ("PostToolUse", None),
    ("PostToolUseFailure", None),
    ("Notification", None),
    ("Stop", None),
    (INTERRUPT, None),
    ("SubagentStart", None),
    ("SubagentStop", None),
    ("SessionEnd", None),
];

const INTERRUPT: &str = "Interrupt";

/// The first Claude Code with `Interrupt`. An older one opens every terminal
/// session with a warning about a hook event it doesn't know.
const INTERRUPT_SINCE: [u32; 3] = [2, 1, 335];

#[derive(Debug, PartialEq)]
pub enum Change {
    Added,
    Updated,
    Unchanged,
}

pub fn run() -> io::Result<()> {
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    if !exe.to_string_lossy().contains(".app/Contents/MacOS/") {
        return Err(io::Error::other(format!(
            "run this from the installed app, not {} (./build.sh install, then `peal install-hooks`)",
            exe.display()
        )));
    }
    let command = hook_command(&exe.to_string_lossy());
    let path = settings_path()?;

    let mut settings = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let changes = merge(&mut settings, &command, knows_interrupt())?;

    if changes
        .iter()
        .any(|(_, change)| *change != Change::Unchanged)
    {
        save(&path, &settings)?;
    }
    for (event, change) in &changes {
        println!("{event:<18} {change:?}");
    }
    println!("Hooks run: {command}");
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let path = settings_path()?;
    let mut settings: Value = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let removed = remove(&mut settings);
    if removed.is_empty() {
        println!("No Peal hooks in {}", path.display());
        return Ok(());
    }
    save(&path, &settings)?;
    for event in &removed {
        println!("{event:<18} Removed");
    }
    Ok(())
}

/// Whether the `claude` in the terminal has the `Interrupt` event. Without
/// one, only the editor's is left, which updates itself.
fn knows_interrupt() -> bool {
    let Some(claude) = peal_proto::claude() else {
        return true;
    };
    std::process::Command::new(claude)
        .arg("--version")
        .output()
        .ok()
        .and_then(|out| version(&String::from_utf8_lossy(&out.stdout)))
        .is_some_and(|version| version >= INTERRUPT_SINCE)
}

/// `2.1.346 (Claude Code)` as numbers that compare.
fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split_whitespace().next()?.split('.');
    let mut next = || parts.next()?.parse().ok();
    Some([next()?, next()?, next()?])
}

/// Writes the settings back, first copying the file it replaces: one copy per
/// run, so a later run never overwrites the copy from before Peal touched it.
fn save(path: &Path, settings: &Value) -> io::Result<()> {
    if path.exists() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let backup = (0..)
            .map(|n| match n {
                0 => path.with_extension(format!("json.peal-backup-{stamp}")),
                n => path.with_extension(format!("json.peal-backup-{stamp}-{n}")),
            })
            .find(|backup| !backup.exists())
            .expect("some backup name is free");
        fs::copy(path, &backup)?;
        println!("Backed up {} to {}", path.display(), backup.display());
    }
    fs::create_dir_all(path.parent().expect("settings path has a parent"))?;
    fs::write(path, serde_json::to_string_pretty(settings)? + "\n")
}

/// The command Claude Code runs through `sh -c`, quoted so any path works,
/// including one with a `'` in it.
fn hook_command(exe: &str) -> String {
    format!("'{}' hook", exe.replace('\'', r"'\''"))
}

fn settings_path() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(Path::new(&home).join(".claude/settings.json"))
}

/// Adds Peal's handler to each event, or repoints an existing one at `command`.
/// Every other hook in the file is left exactly as it was.
pub fn merge(
    settings: &mut Value,
    command: &str,
    interrupt: bool,
) -> io::Result<Vec<(&'static str, Change)>> {
    let not_an_object =
        || io::Error::other("~/.claude/settings.json: expected objects for `hooks`");
    let hooks = settings
        .as_object_mut()
        .ok_or_else(not_an_object)?
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or_else(not_an_object)?;

    let mut changes = Vec::new();
    for &(event, matcher) in HOOKS {
        if event == INTERRUPT && !interrupt && !hooks.contains_key(event) {
            continue;
        }
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(not_an_object)?;
        let has_peal = |group: &Value| {
            group["hooks"]
                .as_array()
                .is_some_and(|handlers| handlers.iter().any(is_peal_handler))
        };
        // Two Peal handlers for one event would run it twice: the first
        // group's is kept and repointed, any later one is removed, and so is
        // a group left with no handlers.
        let mut duplicates = false;
        if let Some(first) = groups.iter().position(has_peal) {
            for group in groups.iter_mut().skip(first + 1).filter(|g| has_peal(g)) {
                if let Some(handlers) = group["hooks"].as_array_mut() {
                    handlers.retain(|h| !is_peal_handler(h));
                    duplicates = true;
                }
            }
            groups.retain(|group| {
                group["hooks"]
                    .as_array()
                    .is_none_or(|handlers| !handlers.is_empty())
            });
        }
        let existing = groups.iter_mut().find(|group| has_peal(group));
        let change = match existing {
            Some(group) => {
                let mut changed = false;
                let current_matcher = group.get("matcher").and_then(Value::as_str);
                if current_matcher != matcher {
                    let group = group.as_object_mut().ok_or_else(not_an_object)?;
                    match matcher {
                        Some(matcher) => group.insert("matcher".into(), matcher.into()),
                        None => group.remove("matcher"),
                    };
                    changed = true;
                }
                let current = group["hooks"]
                    .as_array_mut()
                    .and_then(|handlers| handlers.iter_mut().find(|h| is_peal_handler(h)))
                    .expect("the group was found by this handler");
                let wanted = handler(event, command);
                if *current != wanted {
                    *current = wanted;
                    changed = true;
                }
                if changed || duplicates {
                    Change::Updated
                } else {
                    Change::Unchanged
                }
            }
            None => {
                let mut group = Map::new();
                if let Some(matcher) = matcher {
                    group.insert("matcher".into(), matcher.into());
                }
                group.insert("hooks".into(), json!([handler(event, command)]));
                groups.push(Value::Object(group));
                Change::Added
            }
        };
        changes.push((event, change));
    }
    Ok(changes)
}

/// Takes Peal's handler out of every event, and with it any group or event it
/// leaves empty. Returns the events it was taken from.
pub fn remove(settings: &mut Value) -> Vec<String> {
    let Some(hooks) = settings.get_mut("hooks").and_then(Value::as_object_mut) else {
        return Vec::new();
    };
    let mut removed = Vec::new();
    hooks.retain(|event, groups| {
        let Some(groups) = groups.as_array_mut() else {
            return true;
        };
        let mut found = false;
        for handlers in groups
            .iter_mut()
            .filter_map(|group| group.get_mut("hooks").and_then(Value::as_array_mut))
        {
            let before = handlers.len();
            handlers.retain(|h| !is_peal_handler(h));
            found |= handlers.len() != before;
        }
        if !found {
            return true;
        }
        removed.push(event.clone());
        groups.retain(|group| {
            group
                .get("hooks")
                .and_then(Value::as_array)
                .is_none_or(|handlers| !handlers.is_empty())
        });
        !groups.is_empty()
    });
    if !removed.is_empty() && hooks.is_empty() {
        settings
            .as_object_mut()
            .map(|fields| fields.remove("hooks"));
    }
    removed
}

/// Every event runs async, so the notch never holds up a session, except
/// `PermissionRequest`: it waits for Allow or Deny from the notch, so it runs
/// synchronously, bounded by a timeout. Its prompt is on screen in the editor
/// the whole time, so waiting never blocks anyone.
fn handler(event: &str, command: &str) -> Value {
    if event == "PermissionRequest" {
        json!({ "type": "command", "command": command, "timeout": APPROVAL_HOOK_TIMEOUT_SECS })
    } else {
        json!({ "type": "command", "command": command, "async": true })
    }
}

fn is_peal_handler(handler: &Value) -> bool {
    handler["command"].as_str().is_some_and(is_peal)
}

fn is_peal(command: &str) -> bool {
    command.ends_with("/peal' hook") || command.ends_with("/peal hook") || command == "peal hook"
}

#[cfg(test)]
mod tests {
    use super::*;

    const CMD: &str = "'/Applications/Peal.app/Contents/MacOS/peal' hook";

    #[test]
    fn adds_every_hook_to_empty_settings() {
        let mut settings = json!({});
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Added));
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0]["command"], CMD);
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0]["async"], true);
        assert!(settings["hooks"]["PreToolUse"][0].get("matcher").is_none());
        assert_eq!(
            settings["hooks"]["SessionEnd"][0]["hooks"][0]["command"],
            CMD
        );
    }

    #[test]
    fn interrupt_waits_for_a_claude_code_that_knows_it() {
        let mut settings = json!({});
        merge(&mut settings, CMD, false).unwrap();
        assert!(settings["hooks"].get("Interrupt").is_none());
        merge(&mut settings, CMD, true).unwrap();
        assert!(settings["hooks"].get("Interrupt").is_some());
        // Added once, it stays: a version that can't be read is no reason to
        // take it out.
        let changes = merge(&mut settings, CMD, false).unwrap();
        assert!(changes.contains(&("Interrupt", Change::Unchanged)));
    }

    #[test]
    fn versions_compare_as_numbers() {
        assert_eq!(version("2.1.346 (Claude Code)\n"), Some([2, 1, 346]));
        assert!(version("2.1.99").unwrap() < INTERRUPT_SINCE);
        assert!(version("3.0.0").unwrap() > INTERRUPT_SINCE);
        assert_eq!(version("command not found"), None);
    }

    #[test]
    fn permission_request_runs_synchronously_with_a_timeout() {
        let mut settings = json!({});
        merge(&mut settings, CMD, true).unwrap();
        let handler = &settings["hooks"]["PermissionRequest"][0]["hooks"][0];
        assert_eq!(handler["command"], CMD);
        assert!(handler.get("async").is_none());
        assert_eq!(handler["timeout"], APPROVAL_HOOK_TIMEOUT_SECS);
        assert!(APPROVAL_HOOK_TIMEOUT_SECS > peal_proto::APPROVAL_WAIT.as_secs() + 10);
    }

    #[test]
    fn upgrades_an_async_permission_request_from_an_older_install() {
        let mut settings = json!({ "hooks": { "PermissionRequest": [{
            "hooks": [{ "type": "command", "command": CMD, "async": true }]
        }] } });
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.contains(&("PermissionRequest", Change::Updated)));
        assert!(changes.contains(&("Stop", Change::Added)));
        let groups = settings["hooks"]["PermissionRequest"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert!(groups[0]["hooks"][0].get("async").is_none());
        assert_eq!(groups[0]["hooks"][0]["timeout"], APPROVAL_HOOK_TIMEOUT_SECS);
    }

    #[test]
    fn is_idempotent() {
        let mut settings = json!({});
        merge(&mut settings, CMD, true).unwrap();
        let before = settings.clone();
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Unchanged));
        assert_eq!(settings, before);
    }

    #[test]
    fn repoints_a_moved_install() {
        let mut settings = json!({});
        merge(
            &mut settings,
            "'/old/Peal.app/Contents/MacOS/peal' hook",
            true,
        )
        .unwrap();
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Updated));
        assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn drops_a_matcher_an_older_install_set() {
        let mut settings = json!({ "hooks": { "PreToolUse": [{
            "matcher": "AskUserQuestion|ExitPlanMode",
            "hooks": [{ "type": "command", "command": CMD, "async": true }]
        }] } });
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.contains(&("PreToolUse", Change::Updated)));
        assert!(settings["hooks"]["PreToolUse"][0].get("matcher").is_none());
        assert_eq!(settings["hooks"]["PreToolUse"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn leaves_other_hooks_and_settings_alone() {
        let mut settings = json!({
            "model": "opus",
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other.sh" }] }] }
        });
        merge(&mut settings, CMD, true).unwrap();
        assert_eq!(settings["model"], "opus");
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], "other.sh");
    }

    #[test]
    fn a_quote_in_the_path_is_escaped_for_the_shell() {
        let command = hook_command("/Users/me/Kerim's Apps/Peal.app/Contents/MacOS/peal");
        assert_eq!(
            command,
            r"'/Users/me/Kerim'\''s Apps/Peal.app/Contents/MacOS/peal' hook"
        );
        assert!(is_peal(&command));
        let out = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf %s {}", command.trim_end_matches(" hook")),
            ])
            .output()
            .unwrap();
        assert_eq!(
            String::from_utf8(out.stdout).unwrap(),
            "/Users/me/Kerim's Apps/Peal.app/Contents/MacOS/peal"
        );
    }

    #[test]
    fn a_second_peal_handler_for_an_event_is_removed() {
        let mut settings = json!({ "hooks": { "Stop": [
            { "hooks": [{ "type": "command", "command": "'/old/Peal.app/Contents/MacOS/peal' hook" }] },
            { "hooks": [
                { "type": "command", "command": "other.sh" },
                { "type": "command", "command": "'/older/Peal.app/Contents/MacOS/peal' hook" }
            ] },
            { "hooks": [{ "type": "command", "command": "peal hook" }] }
        ] } });
        let changes = merge(&mut settings, CMD, true).unwrap();
        assert!(changes.contains(&("Stop", Change::Updated)));
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], CMD);
        assert_eq!(stop[1]["hooks"].as_array().unwrap().len(), 1);
        assert_eq!(stop[1]["hooks"][0]["command"], "other.sh");
        assert!(
            merge(&mut settings, CMD, true)
                .unwrap()
                .iter()
                .all(|(_, c)| *c == Change::Unchanged)
        );
    }

    #[test]
    fn keeps_key_order() {
        let mut settings: Value = serde_json::from_str(r#"{"zeta":1,"alpha":2}"#).unwrap();
        merge(&mut settings, CMD, true).unwrap();
        let keys: Vec<_> = settings.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["zeta", "alpha", "hooks"]);
    }

    #[test]
    fn removing_undoes_an_install_and_nothing_else() {
        let original = json!({
            "model": "opus",
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other.sh" }] }] }
        });
        let mut settings = original.clone();
        merge(&mut settings, CMD, true).unwrap();
        let removed = remove(&mut settings);
        assert_eq!(removed.len(), HOOKS.len());
        assert_eq!(settings, original);
        assert!(remove(&mut settings).is_empty());
    }

    #[test]
    fn removing_from_settings_peal_filled_leaves_no_hooks_key() {
        let mut settings = json!({ "model": "opus" });
        merge(&mut settings, CMD, true).unwrap();
        remove(&mut settings);
        assert_eq!(settings, json!({ "model": "opus" }));
    }

    #[test]
    fn removing_keeps_a_group_s_other_handlers() {
        let mut settings = json!({ "hooks": { "Stop": [{ "hooks": [
            { "type": "command", "command": "other.sh" },
            { "type": "command", "command": CMD }
        ] }] } });
        assert_eq!(remove(&mut settings), ["Stop"]);
        assert_eq!(
            settings["hooks"]["Stop"][0]["hooks"],
            json!([{ "type": "command", "command": "other.sh" }])
        );
    }
}

/// Marks Peal's two lines in `~/.zshrc`.
const SHELL_MARK: &str = "# Peal: slow commands arrive in the notch";

/// The zsh hook: preexec notes the time, precmd sends a command that ran
/// at least 30 s (the shortest setting; Peal applies the one you chose) to
/// Peal, in the background, so the prompt never waits on it.
fn shell_script(exe: &str) -> String {
    let exe = exe.replace('\'', r"'\''");
    format!(
        r#"# Written by `peal install-shell`, which rewrites it: edits here are lost.
zmodload zsh/datetime 2>/dev/null || return 0
typeset -g _peal_start _peal_command
_peal_preexec() {{ _peal_command=$1; _peal_start=$EPOCHREALTIME }}
_peal_precmd() {{
  local code=$?
  [[ -n $_peal_start ]] || return 0
  local seconds=$(( EPOCHREALTIME - _peal_start ))
  _peal_start=
  (( seconds >= 30 )) || return 0
  '{exe}' command --code $code --seconds $seconds --cwd "$PWD" --tty "$TTY" -- "$_peal_command" &>/dev/null &!
}}
autoload -Uz add-zsh-hook
add-zsh-hook preexec _peal_preexec
add-zsh-hook precmd _peal_precmd
"#
    )
}

fn home() -> io::Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or_else(|| io::Error::other("HOME is not set"))
}

/// `~/.config/peal/shell.zsh`, sourced by two lines added to `~/.zshrc`.
pub fn shell() -> io::Result<()> {
    let exe = fs::canonicalize(std::env::current_exe()?)?;
    let home = home()?;
    let script = home.join(".config/peal/shell.zsh");
    fs::create_dir_all(script.parent().expect("has a parent"))?;
    fs::write(&script, shell_script(&exe.to_string_lossy()))?;
    let zshrc = zshrc(&home);
    let text = fs::read_to_string(&zshrc).unwrap_or_default();
    if text.contains(SHELL_MARK) {
        println!(
            "Already in {}; {} rewritten",
            zshrc.display(),
            script.display()
        );
    } else {
        let mut text = text;
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&shell_lines());
        fs::write(&zshrc, text)?;
        println!("Added two lines to {}", zshrc.display());
    }
    println!("New terminal windows report slow commands to Peal.");
    Ok(())
}

/// Where zsh reads its settings: `$ZDOTDIR/.zshrc` when that is set.
fn zshrc(home: &Path) -> PathBuf {
    std::env::var_os("ZDOTDIR")
        .filter(|dir| !dir.is_empty())
        .map_or_else(
            || home.join(".zshrc"),
            |dir| PathBuf::from(dir).join(".zshrc"),
        )
}

fn shell_lines() -> String {
    format!(
        "{SHELL_MARK} (peal uninstall-shell removes it)\n[[ -r ~/.config/peal/shell.zsh ]] && source ~/.config/peal/shell.zsh\n"
    )
}

pub fn unshell() -> io::Result<()> {
    let home = home()?;
    let zshrc = zshrc(&home);
    let text = fs::read_to_string(&zshrc).unwrap_or_default();
    let kept = remove_shell_lines(&text);
    if kept == text {
        println!("No Peal lines in {}", zshrc.display());
    } else {
        fs::write(&zshrc, kept)?;
        println!("Removed Peal's lines from {}", zshrc.display());
    }
    let _ = fs::remove_file(home.join(".config/peal/shell.zsh"));
    Ok(())
}

/// The marked line and the one after it, which sources the script.
fn remove_shell_lines(text: &str) -> String {
    let mut kept = Vec::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        if line.starts_with(SHELL_MARK) {
            // Only the line Peal wrote after it, not one edited in since.
            let mut rest = lines.clone();
            if rest
                .next()
                .is_some_and(|next| next.contains(".config/peal/shell.zsh"))
            {
                lines.next();
            }
            continue;
        }
        kept.push(line);
    }
    kept.concat()
}

#[cfg(test)]
mod shell_tests {
    use super::*;

    #[test]
    fn the_shell_lines_come_out_as_they_went_in() {
        let before = "export PATH=$HOME/bin:$PATH\nalias g=git\n";
        let with = format!("{before}{}", shell_lines());
        assert_eq!(remove_shell_lines(&with), before);
        assert_eq!(remove_shell_lines(before), before);
        assert!(
            shell_script("/Applications/Pe'al.app/peal")
                .contains(r"'/Applications/Pe'\''al.app/peal' command")
        );
    }
}
