//! Which Claude Code hook events deserve a banner, and what they say.

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Approval,
    Question,
    Waiting,
    Finished,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Approval => "Approval needed",
            Kind::Question => "Question",
            Kind::Waiting => "Waiting for you",
            Kind::Finished => "Finished",
        }
    }

    /// The sound says what happened, so the bold line can say where.
    pub fn sound(self) -> &'static str {
        match self {
            Kind::Approval => "Funk",
            Kind::Question => "Submarine",
            Kind::Waiting => "Ping",
            Kind::Finished => "Glass",
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Alert {
    pub kind: Kind,
    pub session_id: String,
    pub cwd: String,
    pub transcript_path: Option<String>,
    pub detail: Option<String>,
}

/// What a hook event means for the session's state in the notch, as opposed
/// to [`alert`], which decides whether it gets a banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Started,
    Working,
    Waiting,
    Finished,
    Ended,
}

pub fn activity(payload: &Value) -> Option<Activity> {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    Some(match field("hook_event_name")? {
        "SessionStart" => Activity::Started,
        "UserPromptSubmit" | "PostToolUse" => Activity::Working,
        "PreToolUse" => match field("tool_name") {
            Some("AskUserQuestion" | "ExitPlanMode") => Activity::Waiting,
            _ => Activity::Working,
        },
        "PermissionRequest" => Activity::Waiting,
        "Notification" => match field("notification_type") {
            // Sent a minute after a turn ends, and after an interrupt (which
            // skips Stop). The session is done, not blocked on you.
            Some("idle_prompt") => Activity::Finished,
            None
            | Some(
                "permission_prompt"
                | "elicitation_dialog"
                | "elicitation_url_dialog"
                | "agent_needs_input",
            ) => Activity::Waiting,
            Some(_) => return None,
        },
        "Stop" => Activity::Finished,
        "SessionEnd" => Activity::Ended,
        _ => return None,
    })
}

/// What an event does to a permission request the notch is holding open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hold {
    /// A request the notch can answer.
    Start,
    /// A reminder of a request already on screen.
    Keep,
    /// Anything else means the request was answered somewhere: let it go.
    #[default]
    Release,
}

pub fn hold(payload: &Value) -> Hold {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    match (field("hook_event_name"), field("notification_type")) {
        // Allowing these needs `updatedInput` with the user's answers, which
        // only the editor can collect.
        (Some("PermissionRequest"), _) => match field("tool_name") {
            Some("AskUserQuestion" | "ExitPlanMode") | None => Hold::Release,
            Some(_) => Hold::Start,
        },
        (Some("Notification"), Some("permission_prompt")) => Hold::Keep,
        _ => Hold::Release,
    }
}

pub fn alert(payload: &Value) -> Option<Alert> {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    let (kind, detail) = match field("hook_event_name")? {
        "PermissionRequest" => (Kind::Approval, Some(tool_summary(payload)?)),
        "PreToolUse" => match field("tool_name")? {
            "AskUserQuestion" => (Kind::Question, first_question(payload)),
            "ExitPlanMode" => (Kind::Question, Some("Plan ready for review".into())),
            _ => return None,
        },
        "Notification" => match field("notification_type") {
            // Sent about six seconds after the PermissionRequest for the same
            // prompt, so it would only repeat a banner already shown.
            Some("permission_prompt") => return None,
            None
            | Some(
                "idle_prompt"
                | "elicitation_dialog"
                | "elicitation_url_dialog"
                | "agent_needs_input",
            ) => (Kind::Waiting, field("message").map(String::from)),
            Some(_) => return None,
        },
        "Stop" => (
            Kind::Finished,
            field("last_assistant_message").and_then(first_line),
        ),
        _ => return None,
    };
    Some(Alert {
        kind,
        session_id: field("session_id").unwrap_or_default().into(),
        cwd: field("cwd").unwrap_or_default().into(),
        transcript_path: field("transcript_path").map(String::from),
        detail,
    })
}

pub fn tool_summary(payload: &Value) -> Option<String> {
    let tool = payload["tool_name"].as_str()?;
    let input = &payload["tool_input"];
    let argument = match tool {
        "Bash" => input["command"].as_str().and_then(first_line),
        "Edit" | "Write" | "Read" | "MultiEdit" => input["file_path"].as_str().map(file_name),
        "NotebookEdit" => input["notebook_path"].as_str().map(file_name),
        "WebFetch" => input["url"].as_str().map(String::from),
        _ => None,
    };
    Some(match argument {
        Some(argument) => format!("{tool}: {argument}"),
        None => tool.to_string(),
    })
}

fn first_question(payload: &Value) -> Option<String> {
    payload["tool_input"]["questions"][0]["question"]
        .as_str()
        .map(String::from)
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(String::from)
}

fn file_name(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hook(event: &str, extra: Value) -> Value {
        let mut payload = json!({
            "hook_event_name": event,
            "session_id": "7cfc47ba-417f",
            "cwd": "/Users/me/Projects/peal",
            "transcript_path": "/tmp/t.jsonl",
        });
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        payload
    }

    #[test]
    fn activity_follows_the_session_through_a_turn() {
        let at = |event: &str, extra: Value| activity(&hook(event, extra));
        assert_eq!(at("SessionStart", json!({})), Some(Activity::Started));
        assert_eq!(at("UserPromptSubmit", json!({})), Some(Activity::Working));
        assert_eq!(
            at("PreToolUse", json!({"tool_name": "Bash"})),
            Some(Activity::Working)
        );
        assert_eq!(
            at("PermissionRequest", json!({"tool_name": "Bash"})),
            Some(Activity::Waiting)
        );
        assert_eq!(
            at("PostToolUse", json!({"tool_name": "Bash"})),
            Some(Activity::Working)
        );
        assert_eq!(
            at("PreToolUse", json!({"tool_name": "AskUserQuestion"})),
            Some(Activity::Waiting)
        );
        assert_eq!(at("Stop", json!({})), Some(Activity::Finished));
        assert_eq!(
            at("Notification", json!({"notification_type": "idle_prompt"})),
            Some(Activity::Finished)
        );
        assert_eq!(
            at("SessionEnd", json!({"reason": "clear"})),
            Some(Activity::Ended)
        );
        assert_eq!(
            at("Notification", json!({"notification_type": "auth_success"})),
            None
        );
    }

    #[test]
    fn only_tool_permission_requests_are_held_and_the_reminder_keeps_them() {
        let bash = hook("PermissionRequest", json!({"tool_name": "Bash"}));
        assert_eq!(hold(&bash), Hold::Start);
        let ask = hook("PermissionRequest", json!({"tool_name": "AskUserQuestion"}));
        assert_eq!(hold(&ask), Hold::Release);
        let reminder = hook(
            "Notification",
            json!({"notification_type": "permission_prompt"}),
        );
        assert_eq!(hold(&reminder), Hold::Keep);
        let idle = hook("Notification", json!({"notification_type": "idle_prompt"}));
        assert_eq!(hold(&idle), Hold::Release);
        assert_eq!(
            hold(&hook("PostToolUse", json!({"tool_name": "Bash"}))),
            Hold::Release
        );
    }

    #[test]
    fn approval_shows_the_command() {
        let alert = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": {"command": "git push origin main\necho done"}}),
        ))
        .unwrap();
        assert_eq!(alert.kind, Kind::Approval);
        assert_eq!(alert.detail.as_deref(), Some("Bash: git push origin main"));
        assert_eq!(alert.session_id, "7cfc47ba-417f");
    }

    #[test]
    fn approval_shows_only_the_file_name_for_edits() {
        let alert = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "Edit", "tool_input": {"file_path": "/Users/me/.zshrc"}}),
        ))
        .unwrap();
        assert_eq!(alert.detail.as_deref(), Some("Edit: .zshrc"));
    }

    #[test]
    fn approval_for_an_unknown_tool_names_the_tool() {
        let alert = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "mcp__github__create_pr", "tool_input": {}}),
        ))
        .unwrap();
        assert_eq!(alert.detail.as_deref(), Some("mcp__github__create_pr"));
    }

    #[test]
    fn questions_come_from_ask_user_question_and_plans() {
        let ask = alert(&hook(
            "PreToolUse",
            json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [{"question": "Which bundle ID?"}]}}),
        ))
        .unwrap();
        assert_eq!(ask.kind, Kind::Question);
        assert_eq!(ask.detail.as_deref(), Some("Which bundle ID?"));

        let plan = alert(&hook("PreToolUse", json!({"tool_name": "ExitPlanMode"}))).unwrap();
        assert_eq!(plan.kind, Kind::Question);
    }

    #[test]
    fn other_tool_uses_are_silent() {
        assert_eq!(
            alert(&hook("PreToolUse", json!({"tool_name": "Bash"}))),
            None
        );
        assert_eq!(
            alert(&hook("PostToolUse", json!({"tool_name": "Bash"}))),
            None
        );
    }

    #[test]
    fn the_permission_reminder_is_dropped() {
        let reminder = hook(
            "Notification",
            json!({"notification_type": "permission_prompt", "message": "Claude needs your permission"}),
        );
        assert_eq!(alert(&reminder), None);
    }

    #[test]
    fn idle_and_untyped_notifications_mean_waiting() {
        let idle = alert(&hook(
            "Notification",
            json!({"notification_type": "idle_prompt", "message": "Claude is waiting for your input"}),
        ))
        .unwrap();
        assert_eq!(idle.kind, Kind::Waiting);
        assert_eq!(
            idle.detail.as_deref(),
            Some("Claude is waiting for your input")
        );
        assert!(alert(&hook("Notification", json!({"message": "hi"}))).is_some());
        assert_eq!(
            alert(&hook(
                "Notification",
                json!({"notification_type": "auth_success"})
            )),
            None
        );
    }

    #[test]
    fn finished_carries_the_first_line_of_the_last_message() {
        let done = alert(&hook(
            "Stop",
            json!({"last_assistant_message": "\n\nScaffolded the workspace.\n\nDetails…"}),
        ))
        .unwrap();
        assert_eq!(done.kind, Kind::Finished);
        assert_eq!(done.detail.as_deref(), Some("Scaffolded the workspace."));
    }
}
