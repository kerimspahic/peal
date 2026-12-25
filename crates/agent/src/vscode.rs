//! Bringing a Claude Code session back in VS Code: the window it lives in,
//! then, for a session in the extension's own panel, its tab.
//!
//! VS Code only reuses a window when it's asked for exactly the folder or
//! workspace that window has open. A session's folder is often something
//! else (a folder inside a multi-root `.code-workspace`, or a subfolder), and
//! asking for it opens a new window. So the window is looked up in VS Code's
//! own record of what it has open.

use std::path::{Path, PathBuf};

/// A VS Code build Peal knows how to talk to.
pub struct Editor {
    /// Under `~/Library/Application Support`.
    support_dir: &'static str,
    scheme: &'static str,
}

/// An open window: what to hand to `open` to bring it forward, and the
/// folders it shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub open: PathBuf,
    pub roots: Vec<PathBuf>,
}

impl Editor {
    pub fn for_bundle(bundle_id: &str) -> Option<Self> {
        match bundle_id {
            "com.microsoft.VSCode" => Some(Self {
                support_dir: "Code",
                scheme: "vscode",
            }),
            "com.microsoft.VSCodeInsiders" => Some(Self {
                support_dir: "Code - Insiders",
                scheme: "vscode-insiders",
            }),
            _ => None,
        }
    }

    /// The folder or workspace to open so the session's own window comes
    /// forward; the session's folder when no open window holds it.
    pub fn window_for(&self, folder: &Path) -> PathBuf {
        let windows = self.open_windows();
        best_window(folder, &windows).unwrap_or_else(|| folder.to_path_buf())
    }

    /// The extension's own link: it brings up the session's tab, in
    /// whichever window is in front.
    pub fn session_link(&self, session: &str) -> Option<String> {
        is_session_id(session).then(|| {
            format!(
                "{}://anthropic.claude-code/open?session={session}",
                self.scheme
            )
        })
    }

    fn open_windows(&self) -> Vec<Window> {
        let Some(home) = std::env::var_os("HOME") else {
            return Vec::new();
        };
        let state = PathBuf::from(home)
            .join("Library/Application Support")
            .join(self.support_dir)
            .join("User/globalStorage/storage.json");
        match std::fs::read_to_string(state) {
            Ok(text) => windows(&text, |path| std::fs::read_to_string(path).ok()),
            Err(_) => Vec::new(),
        }
    }
}

/// The window whose folder holds `folder` most closely: the folder itself,
/// else the nearest one above it. When a workspace and a bare folder window
/// hold it equally, the workspace wins: VS Code's record can list a folder
/// window long closed, and opening that folder is what makes a stray window.
pub fn best_window(folder: &Path, windows: &[Window]) -> Option<PathBuf> {
    windows
        .iter()
        .flat_map(|window| window.roots.iter().map(move |root| (window, root)))
        .filter(|(_, root)| folder.starts_with(root))
        .max_by_key(|(window, root)| {
            let workspace = window
                .open
                .extension()
                .is_some_and(|e| e == "code-workspace");
            (root.components().count(), workspace)
        })
        .map(|(window, _)| window.open.clone())
}

/// Every window in VS Code's `storage.json`, the last active one first. A
/// workspace's folders are read from its `.code-workspace` file with `read`.
pub fn windows(state: &str, read: impl Fn(&Path) -> Option<String>) -> Vec<Window> {
    let Ok(state) = serde_json::from_str::<serde_json::Value>(state) else {
        return Vec::new();
    };
    let all = &state["windowsState"];
    let entries = std::iter::once(&all["lastActiveWindow"])
        .chain(all["openedWindows"].as_array().into_iter().flatten());
    let mut found: Vec<Window> = Vec::new();
    for entry in entries {
        let window = if let Some(folder) = entry["folder"].as_str().and_then(file_path) {
            Window {
                open: folder.clone(),
                roots: vec![folder],
            }
        } else if let Some(file) = entry["workspaceIdentifier"]["configURIPath"]
            .as_str()
            .and_then(file_path)
        {
            let roots = read(&file)
                .map(|text| workspace_folders(&file, &text))
                .unwrap_or_default();
            Window { open: file, roots }
        } else {
            continue;
        };
        if !found.iter().any(|w| w.open == window.open) {
            found.push(window);
        }
    }
    found
}

/// A `.code-workspace` file's folders, resolved against the file's own
/// folder. The file is JSON with comments and trailing commas.
fn workspace_folders(file: &Path, text: &str) -> Vec<PathBuf> {
    let base = file.parent().unwrap_or(Path::new("/"));
    let Ok(workspace) = serde_json::from_str::<serde_json::Value>(&strip_jsonc(text)) else {
        return Vec::new();
    };
    workspace["folders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|folder| folder["path"].as_str())
        .map(|path| normalize(&base.join(path)))
        .collect()
}

/// Drops `//` and `/* */` comments, then commas before a closing bracket,
/// leaving strings alone.
fn strip_jsonc(text: &str) -> String {
    let mut bare = String::with_capacity(text.len());
    scan(
        text,
        |c, rest, out| match (c, rest.clone().next()) {
            ('/', Some('/')) => {
                let skipped = rest.take_while(|c| *c != '\n').count();
                out.push('\n');
                skipped + 1
            }
            ('/', Some('*')) => {
                let body: String = rest.clone().skip(1).collect();
                body.find("*/").map_or(body.chars().count() + 1, |end| {
                    body[..end].chars().count() + 3
                })
            }
            _ => {
                out.push(c);
                0
            }
        },
        &mut bare,
    );
    let mut json = String::with_capacity(bare.len());
    scan(
        &bare,
        |c, rest, out| {
            let closes = || matches!(rest.clone().find(|c| !c.is_whitespace()), Some(']' | '}'));
            if c != ',' || !closes() {
                out.push(c);
            }
            0
        },
        &mut json,
    );
    json
}

/// Feeds every character outside a string to `outside`, which may write to
/// `out` and returns how many of the following characters to skip; strings
/// are copied as they are.
fn scan(
    text: &str,
    mut outside: impl FnMut(char, std::str::Chars, &mut String) -> usize,
    out: &mut String,
) {
    let mut chars = text.chars();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            match c {
                '\\' => out.extend(chars.next()),
                '"' => in_string = false,
                _ => {}
            }
        } else if c == '"' {
            in_string = true;
            out.push(c);
        } else {
            let skip = outside(c, chars.clone(), out);
            for _ in 0..skip {
                chars.next();
            }
        }
    }
}

/// `..` and `.` resolved without touching the disk.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn file_path(uri: &str) -> Option<PathBuf> {
    let path = uri.strip_prefix("file://")?;
    let bytes = path.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let Some(byte) = path
                .get(i + 1..i + 3)
                .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            decoded.push(byte);
            i += 3;
        } else {
            decoded.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(decoded).ok().map(PathBuf::from)
}

/// Claude Code's session IDs are UUIDs; nothing else goes into a link.
pub fn is_session_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATE: &str = r#"{"windowsState": {
        "lastActiveWindow": {"folder": "file:///Users/me/Projects/api"},
        "openedWindows": [
            {"workspaceIdentifier": {"id": "x", "configURIPath": "file:///Users/me/Projects/shop.code-workspace"}},
            {"folder": "file:///Users/me/Projects/my%20notes"},
            {"folder": "file:///Users/me/Projects/api"}
        ]
    }}"#;

    const WORKSPACE: &str = r#"{
        // two repos side by side
        "folders": [
            { "path": "shop-web" },
            { "path": "../Work/shop-api", },  /* trailing comma */
        ],
        "settings": { "url": "http://example.com/a//b" }
    }"#;

    fn read(path: &Path) -> Option<String> {
        (path == Path::new("/Users/me/Projects/shop.code-workspace")).then(|| WORKSPACE.into())
    }

    #[test]
    fn every_window_is_found_once_with_a_workspace_s_folders() {
        let windows = windows(STATE, read);
        assert_eq!(
            windows,
            [
                Window {
                    open: "/Users/me/Projects/api".into(),
                    roots: vec!["/Users/me/Projects/api".into()],
                },
                Window {
                    open: "/Users/me/Projects/shop.code-workspace".into(),
                    roots: vec![
                        "/Users/me/Projects/shop-web".into(),
                        "/Users/me/Work/shop-api".into(),
                    ],
                },
                Window {
                    open: "/Users/me/Projects/my notes".into(),
                    roots: vec!["/Users/me/Projects/my notes".into()],
                },
            ]
        );
    }

    #[test]
    fn a_session_goes_to_the_window_that_holds_its_folder_most_closely() {
        let windows = windows(STATE, read);
        let pick = |folder: &str| best_window(Path::new(folder), &windows);
        assert_eq!(
            pick("/Users/me/Work/shop-api"),
            Some("/Users/me/Projects/shop.code-workspace".into())
        );
        assert_eq!(
            pick("/Users/me/Projects/api/crates/cli"),
            Some("/Users/me/Projects/api".into())
        );
        assert_eq!(pick("/Users/me/Projects/apiary"), None);
        assert_eq!(pick("/Users/me/Elsewhere"), None);
    }

    #[test]
    fn a_workspace_beats_a_bare_window_of_the_same_folder() {
        let state = r#"{"windowsState": {
            "lastActiveWindow": {"folder": "file:///Users/me/Projects/shop-web"},
            "openedWindows": [
                {"workspaceIdentifier": {"configURIPath": "file:///Users/me/Projects/shop.code-workspace"}}
            ]
        }}"#;
        assert_eq!(
            best_window(
                Path::new("/Users/me/Projects/shop-web"),
                &windows(state, read)
            ),
            Some("/Users/me/Projects/shop.code-workspace".into())
        );
    }

    #[test]
    fn unreadable_state_means_no_windows() {
        assert!(windows("not json", read).is_empty());
        assert!(windows("{}", read).is_empty());
    }

    #[test]
    fn only_a_session_id_goes_into_the_link() {
        let code = Editor::for_bundle("com.microsoft.VSCode").unwrap();
        assert_eq!(
            code.session_link("a748e63c-15f9-49a8-b8b8-790e63bf6991")
                .as_deref(),
            Some(
                "vscode://anthropic.claude-code/open?session=a748e63c-15f9-49a8-b8b8-790e63bf6991"
            )
        );
        assert_eq!(code.session_link("x&prompt=rm -rf"), None);
        assert_eq!(code.session_link(""), None);
        assert!(Editor::for_bundle("com.apple.Terminal").is_none());
    }
}
