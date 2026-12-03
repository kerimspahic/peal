//! The hook protocol's wire logic: `notify` arguments, hook payloads and the notch's reply.

use peal_proto::{Decision, Message, Notify, PROTOCOL_VERSION, Reply};

pub fn parse_notify(args: &[String]) -> Result<Notify, String> {
    let (mut source, mut title, mut subtitle, mut body) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        let slot = match flag.as_str() {
            "--source" => &mut source,
            "--title" => &mut title,
            "--subtitle" => &mut subtitle,
            "--body" => &mut body,
            other => return Err(format!("unknown argument `{other}`")),
        };
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        *slot = Some(value.clone());
    }
    Ok(Notify {
        source: source.unwrap_or_else(|| "default".into()),
        title: title.ok_or("--title is required")?,
        subtitle,
        body,
    })
}

/// A hook's stdin as a message. The caller reads stdin and the environment.
pub fn hook_message(
    input: &str,
    host: Option<String>,
    project_dir: Option<String>,
    entrypoint: Option<String>,
) -> serde_json::Result<Message> {
    let mut payload: serde_json::Value = serde_json::from_str(input)?;
    // A tool's whole output, which can run to megabytes. Nothing in Peal
    // reads it.
    if let Some(fields) = payload.as_object_mut() {
        fields.remove("tool_response");
    }
    Ok(Message::Hook {
        payload,
        host,
        project_dir: project_dir.filter(|dir| !dir.is_empty()),
        entrypoint,
    })
}

/// A `PermissionRequest` waits on the same connection for Allow or Deny, so
/// the caller keeps the payload (for its "always" suggestion) and reads a reply.
pub fn waits_for_reply(message: &Message) -> Option<serde_json::Value> {
    match message {
        Message::Hook { payload, .. } if payload["hook_event_name"] == "PermissionRequest" => {
            Some(payload.clone())
        }
        _ => None,
    }
}

pub fn parse_reply(line: &str) -> Option<Decision> {
    let reply: Reply = serde_json::from_str(line).ok()?;
    (reply.v == PROTOCOL_VERSION).then_some(reply.decision)
}

/// What Claude Code reads from a `PermissionRequest` hook's stdout. Allow
/// always hands back the suggestion it was offered, which Claude Code saves.
pub fn decision_output(
    decision: Decision,
    always: Option<&serde_json::Value>,
    denied_by: &str,
) -> String {
    let decision = match (decision, always) {
        (Decision::AllowAlways, Some(rule)) => serde_json::json!({
            "behavior": "allow",
            "updatedPermissions": [rule],
        }),
        (Decision::Allow | Decision::AllowAlways, _) => serde_json::json!({ "behavior": "allow" }),
        (Decision::Deny, _) => serde_json::json!({
            "behavior": "deny",
            "message": format!("Denied from {denied_by}"),
        }),
    };
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn notify_defaults_the_source() {
        let notify = parse_notify(&args(&["--title", "Hi", "--body", "there"])).unwrap();
        assert_eq!(notify.source, "default");
        assert_eq!(notify.title, "Hi");
        assert_eq!(notify.body.as_deref(), Some("there"));
        assert_eq!(notify.subtitle, None);
    }

    #[test]
    fn notify_requires_a_title() {
        assert!(parse_notify(&args(&["--source", "x"])).is_err());
    }

    #[test]
    fn notify_rejects_a_flag_without_a_value() {
        assert!(parse_notify(&args(&["--title"])).is_err());
    }

    #[test]
    fn only_a_current_well_formed_reply_is_a_decision() {
        assert_eq!(
            parse_reply("{\"v\":1,\"decision\":\"allow\"}\n"),
            Some(Decision::Allow)
        );
        assert_eq!(parse_reply(""), None);
        assert_eq!(parse_reply("{\"v\":2,\"decision\":\"allow\"}"), None);
        assert_eq!(parse_reply("{\"v\":1,\"decision\":\"maybe\"}"), None);
    }

    #[test]
    fn decisions_print_as_permission_request_output() {
        let allow: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::Allow, None, "the notch in Peal"))
                .unwrap();
        assert_eq!(
            allow,
            serde_json::json!({ "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" }
            } })
        );
        let deny: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::Deny, None, "the notch in Peal"))
                .unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
    }

    #[test]
    fn allow_always_hands_back_the_suggestion_unchanged() {
        let rule = serde_json::json!({
            "type": "addRules",
            "behavior": "allow",
            "destination": "localSettings",
            "rules": [{ "toolName": "Bash", "ruleContent": "npm test" }],
        });
        let always: serde_json::Value = serde_json::from_str(&decision_output(
            Decision::AllowAlways,
            Some(&rule),
            "the notch in Peal",
        ))
        .unwrap();
        assert_eq!(
            always["hookSpecificOutput"]["decision"],
            serde_json::json!({ "behavior": "allow", "updatedPermissions": [rule] })
        );
        let no_rule: serde_json::Value = serde_json::from_str(&decision_output(
            Decision::AllowAlways,
            None,
            "the notch in Peal",
        ))
        .unwrap();
        assert_eq!(
            no_rule["hookSpecificOutput"]["decision"],
            serde_json::json!({ "behavior": "allow" })
        );
    }

    #[test]
    fn notify_rejects_unknown_flags() {
        assert!(parse_notify(&args(&["--title", "a", "--colour", "red"])).is_err());
    }

    #[test]
    fn a_hook_drops_the_tool_response_and_an_empty_project_dir() {
        let input = r#"{"hook_event_name":"PostToolUse","tool_response":"huge"}"#;
        let Message::Hook {
            payload,
            project_dir,
            ..
        } = hook_message(input, None, Some(String::new()), None).unwrap()
        else {
            panic!("not a hook");
        };
        assert!(payload.get("tool_response").is_none());
        assert_eq!(payload["hook_event_name"], "PostToolUse");
        assert_eq!(project_dir, None);
        assert!(hook_message("nope", None, None, None).is_err());
    }
}
