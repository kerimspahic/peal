//! Bringing a Claude Code session back in the Claude desktop app.
//!
//! The app gives each session an ID of its own, `local_…`, and its link takes
//! only that. The record it keeps per session ties it to Claude Code's ID.
//! `claude://resume` takes Claude Code's ID, but it imports a terminal
//! session rather than opening the one that's there.

use std::path::{Path, PathBuf};

pub const BUNDLE_ID: &str = "com.anthropic.claudefordesktop";

/// The app's own link to the session; `None` when it has no record of it.
pub fn session_link(session: &str) -> Option<String> {
    let home = PathBuf::from(std::env::var_os("HOME")?);
    link_in(
        &home.join("Library/Application Support/Claude/claude-code-sessions"),
        session,
    )
}

/// Records lie two folders down, by account and organisation.
fn link_in(records: &Path, session: &str) -> Option<String> {
    let entries = |dir: PathBuf| {
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
    };
    entries(records.to_path_buf())
        .flat_map(entries)
        .flat_map(entries)
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("local_") && name.ends_with(".json"))
        })
        .filter_map(|path| std::fs::read_to_string(path).ok())
        .find_map(|record| link(&record, session))
}

fn link(record: &str, session: &str) -> Option<String> {
    let record: serde_json::Value = serde_json::from_str(record).ok()?;
    let id = record["sessionId"].as_str()?;
    let known = id
        .strip_prefix("local_")
        .is_some_and(crate::vscode::is_session_id);
    (known && record["cliSessionId"].as_str() == Some(session))
        .then(|| format!("claude://code/continue?session={id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLI: &str = "7f9e21e5-f1dc-4412-8715-2ac730ce536c";
    const RECORD: &str = r#"{"sessionId": "local_8feea1eb-5cab-4830-81aa-497fb887a8ac",
        "cliSessionId": "7f9e21e5-f1dc-4412-8715-2ac730ce536c", "title": "Notch"}"#;
    const LINK: &str = "claude://code/continue?session=local_8feea1eb-5cab-4830-81aa-497fb887a8ac";

    #[test]
    fn the_link_carries_the_apps_id_for_the_session() {
        assert_eq!(link(RECORD, CLI).as_deref(), Some(LINK));
        assert_eq!(link(RECORD, "a748e63c-15f9-49a8-b8b8-790e63bf6991"), None);
    }

    #[test]
    fn a_record_peal_cant_read_gives_no_link() {
        assert_eq!(link("not json", CLI), None);
        assert_eq!(link("{}", CLI), None);
        let odd = RECORD.replace("local_8feea1eb", "local_x&q=rm");
        assert_eq!(link(&odd, CLI), None);
    }

    #[test]
    fn the_record_is_found_among_the_accounts() {
        let root = std::env::temp_dir().join(format!("peal-desktop-{}", std::process::id()));
        let dir = root.join("account/organisation");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("scheduled-tasks.json"), "{}").unwrap();
        std::fs::write(dir.join("local_broken.json"), "{").unwrap();
        std::fs::write(dir.join("local_8feea1eb.json"), RECORD).unwrap();
        let found = link_in(&root, CLI);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found.as_deref(), Some(LINK));
        assert_eq!(link_in(&root, CLI), None);
    }
}
