use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

/// The events Peal turns into banners, with the tool matcher where one is needed.
const HOOKS: &[(&str, Option<&str>)] = &[
    ("PermissionRequest", None),
    ("PreToolUse", Some("AskUserQuestion|ExitPlanMode")),
    ("Notification", None),
    ("Stop", None),
];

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
    let command = format!("'{}' hook", exe.display());
    let path = settings_path()?;

    let mut settings = match fs::read_to_string(&path) {
        Ok(text) => serde_json::from_str(&text)?,
        Err(err) if err.kind() == io::ErrorKind::NotFound => json!({}),
        Err(err) => return Err(err),
    };
    let changes = merge(&mut settings, &command)?;

    if changes
        .iter()
        .any(|(_, change)| *change != Change::Unchanged)
    {
        if path.exists() {
            let backup = path.with_extension("json.peal-backup");
            fs::copy(&path, &backup)?;
            println!("Backed up {} to {}", path.display(), backup.display());
        }
        fs::create_dir_all(path.parent().expect("settings path has a parent"))?;
        fs::write(&path, serde_json::to_string_pretty(&settings)? + "\n")?;
    }
    for (event, change) in &changes {
        println!("{event:<18} {change:?}");
    }
    println!("Hooks run: {command}");
    Ok(())
}

fn settings_path() -> io::Result<PathBuf> {
    let home = std::env::var_os("HOME").ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(Path::new(&home).join(".claude/settings.json"))
}

/// Adds Peal's handler to each event, or repoints an existing one at `command`.
/// Every other hook in the file is left exactly as it was.
pub fn merge(settings: &mut Value, command: &str) -> io::Result<Vec<(&'static str, Change)>> {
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
        let groups = hooks
            .entry(event)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .ok_or_else(not_an_object)?;
        let existing = groups.iter_mut().find_map(|group| {
            group["hooks"]
                .as_array_mut()?
                .iter_mut()
                .find(|handler| handler["command"].as_str().is_some_and(is_peal))
        });
        let change = match existing {
            Some(handler) if handler["command"] == command => Change::Unchanged,
            Some(handler) => {
                handler["command"] = command.into();
                Change::Updated
            }
            None => {
                let mut group = Map::new();
                if let Some(matcher) = matcher {
                    group.insert("matcher".into(), matcher.into());
                }
                // Async: banners never hold up the session. Approvals from the
                // notch (phase 5) will need this hook to run synchronously.
                group.insert(
                    "hooks".into(),
                    json!([{ "type": "command", "command": command, "async": true }]),
                );
                groups.push(Value::Object(group));
                Change::Added
            }
        };
        changes.push((event, change));
    }
    Ok(changes)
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
        let changes = merge(&mut settings, CMD).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Added));
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0]["command"], CMD);
        assert_eq!(settings["hooks"]["Stop"][0]["hooks"][0]["async"], true);
        assert_eq!(
            settings["hooks"]["PreToolUse"][0]["matcher"],
            "AskUserQuestion|ExitPlanMode"
        );
        assert!(settings["hooks"]["Stop"][0].get("matcher").is_none());
    }

    #[test]
    fn is_idempotent() {
        let mut settings = json!({});
        merge(&mut settings, CMD).unwrap();
        let before = settings.clone();
        let changes = merge(&mut settings, CMD).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Unchanged));
        assert_eq!(settings, before);
    }

    #[test]
    fn repoints_a_moved_install() {
        let mut settings = json!({});
        merge(&mut settings, "'/old/Peal.app/Contents/MacOS/peal' hook").unwrap();
        let changes = merge(&mut settings, CMD).unwrap();
        assert!(changes.iter().all(|(_, c)| *c == Change::Updated));
        assert_eq!(settings["hooks"]["Stop"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn leaves_other_hooks_and_settings_alone() {
        let mut settings = json!({
            "model": "opus",
            "hooks": { "Stop": [{ "hooks": [{ "type": "command", "command": "other.sh" }] }] }
        });
        merge(&mut settings, CMD).unwrap();
        assert_eq!(settings["model"], "opus");
        let stop = settings["hooks"]["Stop"].as_array().unwrap();
        assert_eq!(stop.len(), 2);
        assert_eq!(stop[0]["hooks"][0]["command"], "other.sh");
    }

    #[test]
    fn keeps_key_order() {
        let mut settings: Value = serde_json::from_str(r#"{"zeta":1,"alpha":2}"#).unwrap();
        merge(&mut settings, CMD).unwrap();
        let keys: Vec<_> = settings.as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["zeta", "alpha", "hooks"]);
    }
}
