//! What one hook event means, worked out off the main thread: the session event for the store, and what an
//! announcement (Peal's banner, Carillon's toast) still needs once the transcript has been read.

use serde_json::Value;

use crate::claude::{self, Activity, Alert};
use crate::store::{self, SessionEvent};
use crate::{config, guard, transcript};

pub struct Prepared {
    pub session: Option<(SessionEvent, Activity)>,
    pub banner: Option<PendingBanner>,
}

/// An announcement whose title may still need the transcript.
pub struct PendingBanner {
    pub alert: Option<Alert>,
    pub folder: String,
    pub host: Option<String>,
    pub in_extension: bool,
    /// From the payload, when the user named the session.
    pub title: Option<String>,
    pub transcript: Option<String>,
    /// An idle prompt, sent a minute after a turn ends.
    pub idle: bool,
}

pub fn hook(
    payload: &Value,
    host: Option<String>,
    project_dir: Option<&str>,
    entrypoint: Option<&str>,
) -> Prepared {
    let field = |key: &str| payload.get(key).and_then(|v| v.as_str());
    let folder = claude::session_folder(project_dir, field("cwd").unwrap_or_default());
    let alert = claude::alert(payload);
    let activity = claude::activity(payload);
    let id = field("session_id").unwrap_or_default();
    let in_extension = entrypoint == Some("claude-vscode");

    // Reading the transcript costs a file read, so only the events where the
    // title can be new or a banner needs it pay for it; tool events reuse the
    // last one.
    let wants_title = alert.is_some()
        || matches!(
            field("hook_event_name"),
            Some("SessionStart" | "UserPromptSubmit")
        );

    let session = activity.filter(|_| !id.is_empty()).map(|activity| {
        let detail = match &alert {
            Some(alert) => alert.detail.clone(),
            None if field("hook_event_name") == Some("PreToolUse") => claude::tool_summary(payload),
            None => None,
        };
        let event = SessionEvent {
            id: id.into(),
            folder: folder.clone(),
            host: host.clone(),
            in_extension,
            title: field("session_title").map(String::from),
            detail,
            hold: claude::hold(payload),
            call: claude::call(payload),
            // The payload's is the model the session started on; the
            // transcript's is the one answering now.
            model: field("transcript_path")
                .and_then(|path| std::fs::File::open(path).ok())
                .and_then(transcript::model)
                .or_else(|| field("model").map(String::from)),
            subagent: claude::subagent(payload),
            background: claude::background(payload),
            idle_prompt: field("notification_type") == Some("idle_prompt"),
            guard: (field("hook_event_name") == Some("PermissionRequest")).then(|| {
                let home = crate::home::string();
                let tool = field("tool_name").unwrap_or_default();
                // The shell keeps its directory between calls: once it has
                // left the project, relative paths aren't the project's.
                let cwd = field("cwd")
                    .unwrap_or_default()
                    .trim_end_matches(crate::home::SEPARATORS);
                let inside = cwd == folder
                    || cwd
                        .strip_prefix(folder.as_str())
                        .is_some_and(|rest| rest.starts_with(crate::home::SEPARATORS));
                let project = if inside { folder.as_str() } else { "" };
                let verdict = guard::classify(tool, &payload["tool_input"], project, &home);
                store::GuardNote {
                    lane: verdict.lane,
                    loses: verdict.loses,
                    // Set from the config on the main thread.
                    rule: config::Rule::Ask,
                    always: claude::always_label(payload),
                }
            }),
        };
        (event, activity)
    });
    let banner = wants_title.then(|| PendingBanner {
        alert,
        folder,
        host,
        in_extension,
        title: field("session_title").map(String::from),
        transcript: field("transcript_path").map(String::from),
        idle: field("notification_type") == Some("idle_prompt"),
    });
    Prepared { session, banner }
}
