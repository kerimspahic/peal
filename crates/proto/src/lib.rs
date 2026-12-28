//! Messages from the `peal` CLI to `peal-agent`: one JSON [`Envelope`] per line
//! over the Unix socket at [`socket_path`].

pub mod log;

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

/// Must match `CFBundleIdentifier` in `Resources/Info.plist`.
pub const BUNDLE_ID: &str = "io.github.kerimspahic.peal";

/// What `peal hook` adds to the payload of an edit in place of the tool's
/// whole output: `{"added": 3, "removed": 1}`.
pub const LINES_CHANGED: &str = "peal_lines_changed";

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Envelope<M = Message> {
    pub v: u32,
    #[serde(flatten)]
    pub message: M,
}

impl<M> Envelope<M> {
    pub fn new(message: M) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            message,
        }
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Message {
    Notify(Notify),
    /// A Claude Code hook's stdin, passed through as it came, so the CLI
    /// never needs updating when Claude Code adds fields. Only a tool's
    /// output is left out, with [`LINES_CHANGED`] in its place.
    Hook {
        payload: serde_json::Value,
        /// Bundle ID of the app the session runs in (VS Code, Terminal…), from
        /// the `__CFBundleIdentifier` that macOS sets and hooks inherit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
        /// The folder the session was started in, from the
        /// `CLAUDE_PROJECT_DIR` that Claude Code gives its hooks. Unlike the
        /// payload's `cwd`, it doesn't follow a `cd` in a Bash call.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        project_dir: Option<String>,
        /// How the session was started, from `CLAUDE_CODE_ENTRYPOINT`:
        /// `claude-vscode` for the VS Code extension's own panel, `cli` for
        /// a terminal, even one inside VS Code.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entrypoint: Option<String>,
    },
    /// A terminal command that ran long, from the shell hook
    /// `peal install-shell` adds.
    Command(CommandDone),
    /// `peal run` started a command. The connection stays open while it runs,
    /// and carries a second line as it ends: the [`Message::Command`]. Closed
    /// without one, `peal run` itself was ended.
    Run(CommandStarted),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandStarted {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tty: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct CommandDone {
    pub command: String,
    pub code: i32,
    pub seconds: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The terminal's device, so its tab can be brought back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tty: Option<String>,
    /// The terminal app's bundle ID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Under `peal run`: news however short it was.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub watched: bool,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Notify {
    pub source: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// How long the agent holds a `PermissionRequest` open for an answer from the
/// notch. The hook's own timeout in `settings.json` is longer, so Claude Code
/// never cancels a hook that is still about to answer.
pub const APPROVAL_WAIT: Duration = Duration::from_secs(240);
pub const APPROVAL_HOOK_TIMEOUT_SECS: u64 = 300;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and save the rule `always_suggestion` picks.
    AllowAlways,
    Deny,
    /// A question answered: each question's text, and the label picked.
    Answer(std::collections::BTreeMap<String, String>),
    /// A plan approved, with the session switched to accepting edits.
    AllowAcceptEdits,
    /// A plan sent back to keep planning.
    KeepPlanning,
}

/// The "don't ask again" Claude Code offers for a `PermissionRequest` that
/// Allow always saves: its first allow rule, or a directory to trust. A mode
/// change is left out: it reaches past this one kind of call.
pub fn always_suggestion(payload: &serde_json::Value) -> Option<&serde_json::Value> {
    payload["permission_suggestions"]
        .as_array()?
        .iter()
        .find(|suggestion| match suggestion["type"].as_str() {
            Some("addRules") => {
                suggestion["behavior"] == "allow"
                    && suggestion["rules"]
                        .as_array()
                        .is_some_and(|rules| !rules.is_empty())
            }
            Some("addDirectories") => suggestion["directories"]
                .as_array()
                .is_some_and(|dirs| !dirs.is_empty()),
            _ => false,
        })
}

/// The agent's answer to a held `PermissionRequest`: one JSON line back over
/// the connection the request came in on. No answer is a closed connection.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub v: u32,
    pub decision: Decision,
}

impl Reply {
    pub fn new(decision: Decision) -> Self {
        Self {
            v: PROTOCOL_VERSION,
            decision,
        }
    }
}

/// The CLI the terminal would run. Peal starts from launchd with a bare
/// PATH, so it looks where the installers put it.
pub fn claude() -> Option<PathBuf> {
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

pub fn socket_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support/Peal/peal.sock"))
}

/// There while Peal is quit by hand, so hooks leave it that way. The agent
/// removes it as it starts, however it was started.
pub fn quit_marker() -> Option<PathBuf> {
    Some(socket_path()?.with_file_name("quit"))
}

#[repr(C)]
struct Tm {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,
    year: i32,
    wday: i32,
    yday: i32,
    isdst: i32,
    gmtoff: std::ffi::c_long,
    zone: *const std::ffi::c_char,
}

unsafe extern "C" {
    fn localtime_r(time: *const i64, result: *mut Tm) -> *mut Tm;
}

/// The local zone's offset from UTC at that moment, summer time included.
pub fn local_offset(at: i64) -> i64 {
    let mut tm = std::mem::MaybeUninit::<Tm>::zeroed();
    // SAFETY: localtime_r fills the struct it's given, and the pointers live
    // for the call.
    let filled = unsafe { localtime_r(&at, tm.as_mut_ptr()) };
    if filled.is_null() {
        return 0;
    }
    unsafe { tm.assume_init() }.gmtoff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notify_round_trips_as_one_flat_object() {
        let envelope = Envelope::new(Message::Notify(Notify {
            source: "backup".into(),
            title: "Backup finished".into(),
            subtitle: None,
            body: Some("nightly-backup.sh".into()),
        }));
        let json = serde_json::to_string(&envelope).unwrap();
        assert_eq!(
            json,
            r#"{"v":1,"kind":"notify","source":"backup","title":"Backup finished","body":"nightly-backup.sh"}"#
        );
        assert_eq!(serde_json::from_str::<Envelope>(&json).unwrap(), envelope);
    }

    #[test]
    fn reply_is_one_small_object() {
        let json = serde_json::to_string(&Reply::new(Decision::Deny)).unwrap();
        assert_eq!(json, r#"{"v":1,"decision":"deny"}"#);
        assert_eq!(
            serde_json::from_str::<Reply>(&json).unwrap(),
            Reply::new(Decision::Deny)
        );
    }

    #[test]
    fn always_picks_the_first_allow_rule_or_directory_and_never_a_mode() {
        let payload = serde_json::json!({ "permission_suggestions": [
            { "type": "setMode", "mode": "acceptEdits", "destination": "session" },
            { "type": "addRules", "behavior": "deny", "rules": [{ "toolName": "Bash" }] },
            { "type": "addRules", "behavior": "allow", "rules": [],
              "destination": "localSettings" },
            { "type": "addRules", "behavior": "allow", "destination": "localSettings",
              "rules": [{ "toolName": "Bash", "ruleContent": "npm test" }] },
        ] });
        assert_eq!(
            always_suggestion(&payload).unwrap()["rules"][0]["ruleContent"],
            "npm test"
        );
        let mode_only = serde_json::json!({ "permission_suggestions": [
            { "type": "setMode", "mode": "bypassPermissions", "destination": "session" },
        ] });
        assert_eq!(always_suggestion(&mode_only), None);
        assert_eq!(always_suggestion(&serde_json::json!({})), None);
    }

    #[test]
    fn hook_payload_is_kept_verbatim() {
        let json = r#"{"v":1,"kind":"hook","payload":{"hook_event_name":"Stop","session_id":"abc","extra":[1,2]}}"#;
        let envelope: Envelope = serde_json::from_str(json).unwrap();
        let Message::Hook {
            payload,
            host,
            project_dir,
            entrypoint,
        } = envelope.message
        else {
            panic!("expected a hook message");
        };
        assert_eq!(payload["hook_event_name"], "Stop");
        assert_eq!(payload["extra"][1], 2);
        assert_eq!(host, None);
        assert_eq!(project_dir, None);
        assert_eq!(entrypoint, None);
    }
}
