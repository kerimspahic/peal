mod install;
mod run;
mod update;

use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Command, ExitCode};
use std::thread;
use std::time::Duration;

use peal_proto::{
    APPROVAL_WAIT, BUNDLE_ID, CommandDone, Decision, Envelope, Message, Notify, PROTOCOL_VERSION,
    Reply, always_suggestion, quit_marker, socket_path,
};

const USAGE: &str = "usage:
  peal notify --title <text> [--source <name>] [--subtitle <text>] [--body <text>]
  peal run <command> [<arg>...]
  peal hook < hook.json
  peal install-hooks
  peal uninstall-hooks
  peal install-shell
  peal uninstall-shell
  peal command --code <n> --seconds <s> [--cwd <dir>] [--tty <dev>] -- <command>
  peal update [--check]";

fn main() -> ExitCode {
    // Lossy, not `args()`: that panics on an argument that isn't UTF-8.
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    match args.first().map(String::as_str) {
        Some("notify") => match parse_notify(&args[1..]) {
            Ok(notify) => report(send(Message::Notify(notify)).map(drop)),
            Err(err) => {
                eprintln!("peal: {err}\n{USAGE}");
                ExitCode::from(2)
            }
        },
        // A hook must never fail or block the Claude Code session it runs in,
        // so every error is swallowed and Claude Code carries on as if Peal
        // weren't installed. Only an answer from the notch prints anything.
        Some("hook") => {
            match hook() {
                Ok(Some((decision, payload))) => {
                    println!("{}", decision_output(decision, &payload));
                }
                Ok(None) => {}
                Err(err) => peal_proto::log!("hook didn't reach Peal: {err}"),
            }
            ExitCode::SUCCESS
        }
        // An update from 0.10.0 or older runs this from the new build after
        // its own stop missed the agent, so the new build finishes the job.
        Some("install-hooks") => {
            report(install::run().and_then(|()| update::restart_stale().map(drop)))
        }
        Some("uninstall-hooks") => report(install::uninstall()),
        Some("install-shell") => report(install::shell()),
        Some("uninstall-shell") => report(install::unshell()),
        Some("run") => run::run(std::env::args_os().skip(2).collect()),
        // Sent from the shell after a command, in the background: it never
        // starts Peal, and says nothing if Peal isn't running.
        Some("command") => match parse_command(&args[1..]) {
            Ok(done) => {
                let _ = send_to_running(&Message::Command(done));
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("peal: {err}");
                ExitCode::from(2)
            }
        },
        Some("update") if args.get(1).is_some_and(|arg| arg == "--check") => {
            report(update::check().map(|newer| {
                if let Some(version) = newer {
                    println!("{version}");
                }
            }))
        }
        Some("update") => report(update::run().inspect_err(|err| {
            // Started by the notch's button, nobody reads the terminal.
            let _ = send(Message::Notify(Notify {
                source: "peal".into(),
                title: "Peal couldn't update".into(),
                subtitle: None,
                body: Some(err.to_string()),
            }));
        })),
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn parse_notify(args: &[String]) -> Result<Notify, String> {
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

fn parse_command(args: &[String]) -> Result<CommandDone, String> {
    let (mut code, mut seconds, mut cwd, mut tty) = (None, None, None, None);
    let mut args = args.iter();
    while let Some(flag) = args.next() {
        if flag == "--" {
            break;
        }
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--code" => code = value.parse().ok(),
            "--seconds" => {
                seconds = value
                    .parse::<f64>()
                    .ok()
                    .filter(|s| s.is_finite() && *s >= 0.0)
            }
            "--cwd" => cwd = Some(value.clone()).filter(|v| !v.is_empty()),
            "--tty" => tty = Some(value.clone()).filter(|v| !v.is_empty()),
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    let command = args.cloned().collect::<Vec<_>>().join(" ");
    if command.trim().is_empty() {
        return Err("no command".into());
    }
    Ok(CommandDone {
        command,
        code: code.ok_or("--code is required")?,
        seconds: seconds.ok_or("--seconds is required")?,
        cwd,
        tty,
        host: std::env::var("__CFBundleIdentifier").ok(),
        watched: false,
    })
}

/// Only to an agent already running: a shell command finishing must not
/// start Peal.
fn send_to_running(message: &Message) -> io::Result<UnixStream> {
    let path = socket_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
    let line = line(message)?;
    let mut stream = UnixStream::connect(path)?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(&line)?;
    Ok(stream)
}

fn line(message: &Message) -> io::Result<Vec<u8>> {
    let mut line = serde_json::to_vec(&Envelope::new(message))?;
    line.push(b'\n');
    Ok(line)
}

fn read_hook() -> io::Result<Message> {
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let Payload(payload) = serde_json::from_str(&input)?;
    Ok(Message::Hook {
        payload,
        host: std::env::var("__CFBundleIdentifier").ok(),
        project_dir: std::env::var("CLAUDE_PROJECT_DIR")
            .ok()
            .filter(|dir| !dir.is_empty()),
        entrypoint: std::env::var("CLAUDE_CODE_ENTRYPOINT").ok(),
    })
}

/// A hook's stdin without `tool_response`: a tool's whole output, which can
/// run to megabytes. Skipped while parsing, never built, but for the patch an
/// edit comes with, which is counted.
struct Payload(serde_json::Value);

/// The one part of a `tool_response` Peal reads. Other tools answer with
/// text, lists or objects of their own, and any shape must parse.
struct Patch(Option<(usize, usize)>);

impl<'de> serde::Deserialize<'de> for Patch {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Response;
        impl<'de> serde::de::Visitor<'de> for Response {
            type Value = Patch;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a tool's response")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Patch, A::Error> {
                let mut lines = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "structuredPatch" {
                        lines = patch_lines(&map.next_value()?);
                    } else {
                        map.next_value::<serde::de::IgnoredAny>()?;
                    }
                }
                Ok(Patch(lines))
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Patch, A::Error> {
                while seq.next_element::<serde::de::IgnoredAny>()?.is_some() {}
                Ok(Patch(None))
            }
            fn visit_str<E>(self, _: &str) -> Result<Patch, E> {
                Ok(Patch(None))
            }
            fn visit_bool<E>(self, _: bool) -> Result<Patch, E> {
                Ok(Patch(None))
            }
            fn visit_i64<E>(self, _: i64) -> Result<Patch, E> {
                Ok(Patch(None))
            }
            fn visit_u64<E>(self, _: u64) -> Result<Patch, E> {
                Ok(Patch(None))
            }
            fn visit_f64<E>(self, _: f64) -> Result<Patch, E> {
                Ok(Patch(None))
            }
            fn visit_unit<E>(self) -> Result<Patch, E> {
                Ok(Patch(None))
            }
        }
        deserializer.deserialize_any(Response)
    }
}

/// The lines a patch adds and removes; `None` for an empty one.
fn patch_lines(patch: &serde_json::Value) -> Option<(usize, usize)> {
    let lines = || {
        patch
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|hunk| hunk["lines"].as_array())
            .flatten()
            .filter_map(serde_json::Value::as_str)
    };
    let starting = |sign| lines().filter(|line| line.starts_with(sign)).count();
    lines().next()?;
    Some((starting('+'), starting('-')))
}

impl<'de> serde::Deserialize<'de> for Payload {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Fields;
        impl<'de> serde::de::Visitor<'de> for Fields {
            type Value = Payload;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a hook's JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Payload, A::Error> {
                let mut fields = serde_json::Map::new();
                let mut patch = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "tool_response" {
                        patch = map.next_value::<Patch>()?.0;
                    } else {
                        fields.insert(key, map.next_value()?);
                    }
                }
                let created = || {
                    let content = fields.get("tool_input")?["content"].as_str()?;
                    let wrote = fields.get("tool_name")? == "Write"
                        && fields.get("hook_event_name")? == "PostToolUse";
                    // A new file has no patch: every line of it is added.
                    wrote.then(|| (content.lines().count(), 0))
                };
                if let Some((added, removed)) = patch.or_else(created) {
                    fields.insert(
                        peal_proto::LINES_CHANGED.into(),
                        serde_json::json!({ "added": added, "removed": removed }),
                    );
                }
                Ok(Payload(fields.into()))
            }
        }
        deserializer.deserialize_map(Fields)
    }
}

/// A `PermissionRequest` waits on the same connection for Allow or Deny from
/// the notch. The agent closes it without a word when it isn't holding the
/// request, and anything unreadable counts as no answer too, so Claude Code's
/// own prompt stays in charge.
fn hook() -> io::Result<Option<(Decision, serde_json::Value)>> {
    let message = read_hook()?;
    let waits = match &message {
        Message::Hook { payload, .. } if payload["hook_event_name"] == "PermissionRequest" => {
            Some(payload.clone())
        }
        _ => None,
    };
    let stream = send(message)?;
    let Some(payload) = waits else {
        return Ok(None);
    };
    stream.set_read_timeout(Some(APPROVAL_WAIT + Duration::from_secs(10)))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    Ok(parse_reply(&line).map(|decision| (decision, payload)))
}

fn parse_reply(line: &str) -> Option<Decision> {
    let reply: Reply = serde_json::from_str(line).ok()?;
    (reply.v == PROTOCOL_VERSION).then_some(reply.decision)
}

/// What Claude Code reads from a `PermissionRequest` hook's stdout. Allow
/// always hands back the suggestion it was offered, which Claude Code saves.
/// A question and a plan only go ahead with their input handed back: a
/// question's with the answers added to it.
fn decision_output(decision: Decision, payload: &serde_json::Value) -> String {
    let input = &payload["tool_input"];
    let interactive = matches!(
        payload["tool_name"].as_str(),
        Some("AskUserQuestion" | "ExitPlanMode")
    );
    let decision = match decision {
        Decision::AllowAlways if always_suggestion(payload).is_some() => serde_json::json!({
            "behavior": "allow",
            "updatedPermissions": [always_suggestion(payload)],
        }),
        Decision::Allow | Decision::AllowAlways if interactive => serde_json::json!({
            "behavior": "allow",
            "updatedInput": input,
        }),
        Decision::Allow | Decision::AllowAlways => serde_json::json!({ "behavior": "allow" }),
        Decision::Answer(answers) => {
            let mut updated = input.clone();
            updated["answers"] = serde_json::json!(answers);
            serde_json::json!({ "behavior": "allow", "updatedInput": updated })
        }
        Decision::AllowAcceptEdits => serde_json::json!({
            "behavior": "allow",
            "updatedInput": input,
            "updatedPermissions": [{
                "type": "setMode",
                "mode": "acceptEdits",
                "destination": "session",
            }],
        }),
        Decision::KeepPlanning => serde_json::json!({
            "behavior": "deny",
            "message": "Not approved from the notch in Peal. Keep planning, and ask what should change.",
        }),
        Decision::Deny => serde_json::json!({
            "behavior": "deny",
            "message": "Denied from the notch in Peal",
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

fn send(message: Message) -> io::Result<UnixStream> {
    let path = socket_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
    let line = line(&message)?;
    let mut stream = connect(&path)?;
    // An agent that has stopped reading must not hold the hook, and so the
    // Claude Code session, until Claude Code's own timeout.
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    stream.write_all(&line)?;
    Ok(stream)
}

fn connect(path: &Path) -> io::Result<UnixStream> {
    if let Ok(stream) = UnixStream::connect(path) {
        return Ok(stream);
    }
    if quit_marker().is_some_and(|quit| quit.exists()) {
        return Err(io::Error::other("Peal was quit. Open it to start it again"));
    }
    let launched = Command::new("/usr/bin/open")
        .args(["-g", "-b", BUNDLE_ID])
        .status()?;
    if !launched.success() {
        return Err(io::Error::other("Peal.app is not installed"));
    }
    for _ in 0..10 {
        thread::sleep(Duration::from_millis(100));
        if let Ok(stream) = UnixStream::connect(path) {
            return Ok(stream);
        }
    }
    UnixStream::connect(path)
}

fn report(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("peal: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hook_keeps_its_fields_in_order_but_not_the_tools_output() {
        let input = r#"{"session_id":"s","tool_response":{"stdout":"x\\n"},"cwd":"/w","hook_event_name":"PostToolUse"}"#;
        let Payload(payload) = serde_json::from_str(input).unwrap();
        let keys: Vec<&String> = payload.as_object().unwrap().keys().collect();
        assert_eq!(keys, ["session_id", "cwd", "hook_event_name"]);
        assert!(serde_json::from_str::<Payload>("[1]").is_err());
    }

    fn changed(event: serde_json::Value) -> serde_json::Value {
        let Payload(payload) = serde_json::from_str(&event.to_string()).unwrap();
        payload[peal_proto::LINES_CHANGED].clone()
    }

    #[test]
    fn an_edit_s_patch_is_counted_and_left_out() {
        let edit = serde_json::json!({
            "hook_event_name": "PostToolUse",
            "tool_name": "Edit",
            "tool_response": {
                "filePath": "/w/a.rs",
                "structuredPatch": [
                    { "oldStart": 1, "lines": [" a", "-b", "+c", "+d"] },
                    { "oldStart": 9, "lines": ["+e"] },
                ],
                "userModified": false,
            },
        });
        assert_eq!(
            changed(edit),
            serde_json::json!({ "added": 3, "removed": 1 })
        );
    }

    #[test]
    fn a_new_file_counts_every_line() {
        let write = |event: &str| {
            changed(serde_json::json!({
                "hook_event_name": event,
                "tool_name": "Write",
                "tool_input": { "file_path": "/w/a", "content": "one\ntwo\n" },
                "tool_response": { "type": "create", "structuredPatch": [] },
            }))
        };
        assert_eq!(
            write("PostToolUse"),
            serde_json::json!({ "added": 2, "removed": 0 })
        );
        assert!(write("PreToolUse").is_null());
    }

    #[test]
    fn a_tool_s_response_can_have_any_shape() {
        for response in [
            serde_json::json!("text"),
            serde_json::json!([{ "type": "text" }, 1]),
            serde_json::json!(null),
            serde_json::json!(true),
            serde_json::json!(-1),
            serde_json::json!(1.5),
            serde_json::json!({ "structuredPatch": "no" }),
            serde_json::json!({ "structuredPatch": [{ "lines": 3 }, 4] }),
        ] {
            let event = serde_json::json!({
                "hook_event_name": "PostToolUse",
                "tool_name": "Edit",
                "tool_response": response,
            });
            assert!(changed(event).is_null());
        }
    }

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
            serde_json::from_str(&decision_output(Decision::Allow, &serde_json::json!({})))
                .unwrap();
        assert_eq!(
            allow,
            serde_json::json!({ "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" }
            } })
        );
        let deny: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::Deny, &serde_json::json!({}))).unwrap();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
    }

    #[test]
    fn questions_and_plans_go_ahead_with_their_input_handed_back() {
        let question = serde_json::json!({
            "tool_name": "AskUserQuestion",
            "tool_input": { "questions": [{ "question": "Which colour?" }] },
        });
        let answers = [("Which colour?".to_string(), "Blue".to_string())].into();
        let answered: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::Answer(answers), &question)).unwrap();
        let decision = &answered["hookSpecificOutput"]["decision"];
        assert_eq!(decision["behavior"], "allow");
        assert_eq!(decision["updatedInput"]["answers"]["Which colour?"], "Blue");
        assert_eq!(
            decision["updatedInput"]["questions"][0]["question"],
            "Which colour?"
        );

        let plan = serde_json::json!({
            "tool_name": "ExitPlanMode",
            "tool_input": { "plan": "# Plan" },
        });
        let approved: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::Allow, &plan)).unwrap();
        assert_eq!(
            approved["hookSpecificOutput"]["decision"]["updatedInput"]["plan"],
            "# Plan"
        );
        let edits: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::AllowAcceptEdits, &plan)).unwrap();
        assert_eq!(
            edits["hookSpecificOutput"]["decision"]["updatedPermissions"][0]["mode"],
            "acceptEdits"
        );
        let back: serde_json::Value =
            serde_json::from_str(&decision_output(Decision::KeepPlanning, &plan)).unwrap();
        assert_eq!(back["hookSpecificOutput"]["decision"]["behavior"], "deny");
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
            &serde_json::json!({ "permission_suggestions": [rule.clone()] }),
        ))
        .unwrap();
        assert_eq!(
            always["hookSpecificOutput"]["decision"],
            serde_json::json!({ "behavior": "allow", "updatedPermissions": [rule] })
        );
        let no_rule: serde_json::Value = serde_json::from_str(&decision_output(
            Decision::AllowAlways,
            &serde_json::json!({}),
        ))
        .unwrap();
        assert_eq!(
            no_rule["hookSpecificOutput"]["decision"],
            serde_json::json!({ "behavior": "allow" })
        );
    }

    #[test]
    fn a_command_needs_its_code_a_real_length_and_the_command() {
        let done = parse_command(&args(&[
            "--code",
            "1",
            "--seconds",
            "31.5",
            "--tty",
            "",
            "--",
            "npm",
            "test",
        ]))
        .unwrap();
        assert_eq!((done.code, done.seconds), (1, 31.5));
        assert_eq!(done.command, "npm test");
        assert_eq!(done.tty, None);
        for bad in [
            &["--code", "0", "--seconds", "NaN", "--", "make"][..],
            &["--code", "0", "--seconds", "inf", "--", "make"],
            &["--code", "0", "--seconds", "-5", "--", "make"],
            &["--code", "0", "--seconds", "40", "--"],
            &["--seconds", "40", "--", "make"],
        ] {
            assert!(parse_command(&args(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn notify_rejects_unknown_flags() {
        assert!(parse_notify(&args(&["--title", "a", "--colour", "red"])).is_err());
    }
}
