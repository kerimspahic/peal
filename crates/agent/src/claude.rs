//! Which Claude Code hook events deserve a banner, and what they say.

use std::fs;
use std::path::Path;

use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Approval,
    Question,
    Waiting,
    Finished,
    /// One of a session's subagents finished. The session carries on, so
    /// this is noted quietly rather than announced.
    Subagent,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Approval => "Approval needed",
            Kind::Question => "Question",
            Kind::Waiting => "Waiting for you",
            Kind::Finished => "Finished",
            Kind::Subagent => "Subagent finished",
        }
    }

    /// The sound says what happened, so the bold line can say where.
    pub fn sound(self) -> &'static str {
        match self {
            Kind::Approval => "Funk",
            Kind::Question => "Submarine",
            Kind::Waiting => "Ping",
            Kind::Finished => "Glass",
            Kind::Subagent => "Tink",
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Alert {
    pub kind: Kind,
    pub session_id: String,
    pub transcript_path: Option<String>,
    pub detail: Option<String>,
}

/// What a hook event means for the session's state in the notch, as opposed
/// to [`alert`], which decides whether it gets a banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Activity {
    Started,
    /// A subagent started or stopped: the session's state stays as it is.
    Subagent,
    Working,
    Waiting,
    Finished,
    /// You interrupted the turn, so nothing finished.
    Stopped,
    Ended,
}

pub fn activity(payload: &Value) -> Option<Activity> {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    Some(match field("hook_event_name")? {
        "SessionStart" => Activity::Started,
        "UserPromptSubmit" | "PostToolUse" => Activity::Working,
        // Esc fails the call it cuts short. That hook runs in the background
        // and can land after `Interrupt`, where Working would be wrong.
        "PostToolUseFailure" if payload["is_interrupt"] == true => return None,
        "PostToolUseFailure" => Activity::Working,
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
        "Interrupt" => Activity::Stopped,
        "SessionEnd" => Activity::Ended,
        "SubagentStart" | "SubagentStop" => Activity::Subagent,
        _ => return None,
    })
}

/// What an event does to a tool call the session is waiting on: a
/// permission request, which the notch may also be holding open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Hold {
    /// A permission request. `answerable` when the notch can answer it.
    Request { answerable: bool },
    /// A reminder of a request already on screen.
    Reminder,
    /// A tool starting. Subagents and parallel calls share the session, so
    /// only the waiting agent moving on to another call means the request
    /// was answered (or denied) in the editor.
    ToolStart,
    /// A tool finishing: only the waiting call finishing answers it.
    ToolEnd,
    /// Anything else means the request was answered somewhere: let it go.
    #[default]
    Release,
}

pub fn hold(payload: &Value) -> Hold {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    match (field("hook_event_name"), field("notification_type")) {
        // Questions and plans are answered from the notch when it can show
        // them: questions with options to pick, or a plan.
        (Some("PermissionRequest"), _) => Hold::Request {
            answerable: match field("tool_name") {
                Some("AskUserQuestion" | "ExitPlanMode") => ask(payload).is_some(),
                Some(_) => true,
                None => false,
            },
        },
        (Some("Notification"), Some("permission_prompt")) => Hold::Reminder,
        (Some("PreToolUse"), _) => Hold::ToolStart,
        (Some("PostToolUse" | "PostToolUseFailure"), _) => Hold::ToolEnd,
        _ => Hold::Release,
    }
}

/// What a question or a plan puts to you, when the notch can answer it.
#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    /// One to four questions, answered one after another.
    Questions(Vec<Question>),
    /// A plan to approve or send back, as Claude wrote it.
    Plan(String),
}

/// A question with options to pick from: one, or several with `multi`.
#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub question: String,
    /// The short label Claude gives it, or nothing.
    pub header: String,
    /// Each option's label and description.
    pub options: Vec<(String, String)>,
    pub multi: bool,
}

/// The questions or plan in a `PermissionRequest`. Questions that want
/// typing (`text`, `number`) stay with the editor, and so does the whole
/// request with them.
pub fn ask(payload: &Value) -> Option<Ask> {
    let input = &payload["tool_input"];
    match payload["tool_name"].as_str()? {
        "AskUserQuestion" => {
            let questions = input["questions"]
                .as_array()?
                .iter()
                .map(question)
                .collect::<Option<Vec<_>>>()?;
            (!questions.is_empty()).then_some(Ask::Questions(questions))
        }
        "ExitPlanMode" => input["plan"]
            .as_str()
            .map(|plan| Ask::Plan(plan.trim().to_string())),
        _ => None,
    }
}

fn question(question: &Value) -> Option<Question> {
    if question["kind"]
        .as_str()
        .is_some_and(|kind| kind != "choice")
    {
        return None;
    }
    let options: Vec<(String, String)> = question["options"]
        .as_array()?
        .iter()
        .filter_map(|option| {
            let label = option["label"].as_str()?.to_string();
            let description = option["description"].as_str().unwrap_or_default();
            Some((label, description.to_string()))
        })
        .collect();
    (!options.is_empty()).then(|| Question {
        question: question["question"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
        header: question["header"].as_str().unwrap_or_default().to_string(),
        options,
        multi: question["multiSelect"] == true,
    })
}

/// What Claude Code reads back: each question's text to the labels picked
/// for it, several joined as its own multi-select answers are.
pub fn answers(
    questions: &[Question],
    picked: &[Vec<usize>],
) -> Option<std::collections::BTreeMap<String, String>> {
    questions
        .iter()
        .zip(picked)
        .map(|(question, picked)| {
            let labels: Vec<&str> = picked
                .iter()
                .map(|&index| question.options.get(index).map(|(label, _)| label.as_str()))
                .collect::<Option<_>>()?;
            (!labels.is_empty()).then(|| (question.question.clone(), labels.join(", ")))
        })
        .collect::<Option<_>>()
        .filter(|answers: &std::collections::BTreeMap<_, _>| answers.len() == questions.len())
}

/// One tool call, as far as hooks can tell: which agent made it, and what
/// it was asked to do. `PermissionRequest` carries no `tool_use_id`.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// `None` for the main agent; subagents' events carry `agent_id`.
    pub agent: Option<String>,
    pub tool: String,
    pub input: Value,
}

/// The fields that say what a call does. Others (`description`, defaults
/// like `replace_all: false`) can differ between the request and the
/// call's later events, so a call is matched on these when it has one.
const WHAT: &[&str] = &[
    "command",
    "file_path",
    "notebook_path",
    "url",
    "pattern",
    "path",
    "questions",
    "plan",
];

impl Call {
    pub fn same(&self, other: &Call) -> bool {
        self.agent == other.agent && self.same_work(other)
    }

    /// The same request in all it would do, whoever asked: what one Allow
    /// can answer for. Only the words Claude describes it with may differ.
    pub fn same_request(&self, other: &Call) -> bool {
        let rest = |input: &Value| {
            let mut input = input.clone();
            if let Some(fields) = input.as_object_mut() {
                fields.remove("description");
            }
            input
        };
        self.tool == other.tool && rest(&self.input) == rest(&other.input)
    }

    /// The same tool on the same thing, whichever agent asked.
    fn same_work(&self, other: &Call) -> bool {
        if self.tool != other.tool {
            return false;
        }
        match WHAT.iter().find(|key| self.input.get(**key).is_some()) {
            Some(key) => self.input.get(*key) == other.input.get(*key),
            None => self.input == other.input,
        }
    }
}

/// A subagent coming or going. Its tool calls say it's running too, so the
/// count is right even for a session started before Peal's subagent hooks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subagent {
    Running(String),
    Stopped(String),
}

pub fn subagent(payload: &Value) -> Option<Subagent> {
    let id = payload["agent_id"].as_str()?.to_string();
    match payload["hook_event_name"].as_str()? {
        "SubagentStart" | "PreToolUse" => Some(Subagent::Running(id)),
        "SubagentStop" => Some(Subagent::Stopped(id)),
        _ => None,
    }
}

/// What a turn left running in the background, as `Stop` and `SubagentStop`
/// list it; `None` from every other event. Subagents are counted from their
/// own hooks, and Claude Code's housekeeping (memory saves, auto-mode scans)
/// isn't the session's work. Nor are the watches it arms by itself, such as
/// an artifact's live subscription: they last the whole session, and the
/// list drops their `ambient` flag, but they're the only monitors without
/// the `command` or `server` that one the session started carries.
pub fn background(payload: &Value) -> Option<usize> {
    let tasks = payload["background_tasks"].as_array()?;
    Some(
        tasks
            .iter()
            .filter(|task| match task["type"].as_str() {
                Some("monitor") => task.get("command").is_some() || task.get("server").is_some(),
                Some("shell" | "workflow" | "MCP task" | "cloud session") => true,
                _ => false,
            })
            .count(),
    )
}

/// A call as a row's line names it: what it works on, or the tool.
pub fn call_summary(call: &Call) -> String {
    argument(&call.tool, &call.input).unwrap_or_else(|| call.tool.clone())
}

/// A subagent's type, from any event of its own that names it.
pub fn helper_kind(payload: &Value) -> Option<String> {
    payload.get("agent_id")?;
    payload["agent_type"].as_str().map(String::from)
}

/// The call a subagent is starting.
pub fn helper_call(payload: &Value) -> Option<String> {
    payload.get("agent_id")?;
    if payload["hook_event_name"] != "PreToolUse" {
        return None;
    }
    tool_summary(payload)
}

pub fn call(payload: &Value) -> Option<Call> {
    Some(Call {
        agent: payload["agent_id"].as_str().map(String::from),
        tool: payload["tool_name"].as_str()?.to_string(),
        input: payload["tool_input"].clone(),
    })
}

pub fn alert(payload: &Value) -> Option<Alert> {
    let field = |key: &str| payload.get(key).and_then(Value::as_str);
    let (kind, detail) = match field("hook_event_name")? {
        "PermissionRequest" => match field("tool_name")? {
            "AskUserQuestion" => (Kind::Question, first_question(payload)),
            "ExitPlanMode" => (Kind::Question, Some("Plan ready for review".into())),
            _ => (Kind::Approval, Some(approval_summary(payload)?)),
        },
        "PreToolUse" => match field("tool_name")? {
            "AskUserQuestion" => (Kind::Question, first_question(payload)),
            "ExitPlanMode" => (Kind::Question, Some("Plan ready for review".into())),
            _ => return None,
        },
        "Notification" => match field("notification_type") {
            // Sent about six seconds after the PermissionRequest for the same
            // prompt, so it would only repeat a banner already shown.
            Some("permission_prompt") => return None,
            // The row says Finished, so the arrival does too.
            Some("idle_prompt") => (Kind::Finished, field("message").map(String::from)),
            None | Some("elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input") => {
                (Kind::Waiting, field("message").map(String::from))
            }
            Some(_) => return None,
        },
        "Stop" => (
            Kind::Finished,
            field("last_assistant_message").and_then(first_line),
        ),
        "SubagentStop" => (Kind::Subagent, field("agent_type").map(String::from)),
        _ => return None,
    };
    Some(Alert {
        kind,
        session_id: field("session_id").unwrap_or_default().into(),
        transcript_path: field("transcript_path").map(String::from),
        detail,
    })
}

/// Allow always's suggestion, as the rule it saves: `npm test`, a whole
/// tool such as `WebFetch`, or a folder to trust.
pub fn always_label(payload: &Value) -> Option<String> {
    let suggestion = peal_proto::always_suggestion(payload)?;
    if let Some(dir) = suggestion["directories"][0].as_str() {
        let name = dir.trim_end_matches('/').rsplit('/').next().unwrap_or(dir);
        return Some(format!("{name}/"));
    }
    let rules = suggestion["rules"].as_array()?;
    let first = &rules[0];
    let rule = first["ruleContent"]
        .as_str()
        .or_else(|| first["toolName"].as_str())?;
    Some(match rules.len() {
        1 => rule.to_string(),
        n => format!("{rule} +{}", n - 1),
    })
}

pub fn tool_summary(payload: &Value) -> Option<String> {
    let tool = payload["tool_name"].as_str()?;
    Some(match argument(tool, &payload["tool_input"]) {
        Some(argument) => format!("{tool}: {argument}"),
        None => tool.to_string(),
    })
}

/// What a call works on, short enough for a glance: a command's first
/// line, a file's name, a URL.
fn argument(tool: &str, input: &Value) -> Option<String> {
    match tool {
        "Bash" => input["command"].as_str().and_then(first_line),
        "Edit" | "Write" | "Read" | "MultiEdit" => input["file_path"].as_str().map(file_name),
        "NotebookEdit" => input["notebook_path"].as_str().map(file_name),
        "WebFetch" => input["url"].as_str().map(String::from),
        "Grep" | "Glob" => input["pattern"].as_str().map(String::from),
        "WebSearch" => input["query"].as_str().map(String::from),
        _ => None,
    }
}

/// One step of a session's trail: a tool the main agent started, and what
/// on. Subagents' calls would crowd out the session's own, and the plan
/// shows its to-do list better than the call that wrote it.
pub fn step(payload: &Value) -> Option<(String, Option<String>)> {
    if payload["hook_event_name"] != "PreToolUse" || payload.get("agent_id").is_some() {
        return None;
    }
    let tool = payload["tool_name"].as_str()?;
    if matches!(
        tool,
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet"
    ) {
        return None;
    }
    Some(named(tool, &payload["tool_input"]))
}

/// A call as the trail names it.
pub fn named(tool: &str, input: &Value) -> (String, Option<String>) {
    // An MCP tool is named for its server too: the last part says what it does.
    let name = match tool.strip_prefix("mcp__") {
        Some(rest) => rest.rsplit("__").next().unwrap_or(rest),
        None => tool,
    };
    (name.to_string(), argument(tool, input))
}

/// How a call on the trail stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StepState {
    Running,
    Done,
    Failed,
    /// You said no, from the notch.
    Denied,
}

/// The call an event ends, by its `tool_use_id`, and how it went.
pub fn outcome(payload: &Value) -> Option<(String, StepState)> {
    let state = match payload["hook_event_name"].as_str()? {
        "PostToolUse" => StepState::Done,
        "PostToolUseFailure" => StepState::Failed,
        _ => return None,
    };
    Some((payload["tool_use_id"].as_str()?.to_string(), state))
}

/// Lines an edit added and removed, as `peal hook` counted them.
pub fn lines_changed(payload: &Value) -> Option<(usize, usize)> {
    let lines = &payload[peal_proto::LINES_CHANGED];
    Some((
        lines["added"].as_u64()? as usize,
        lines["removed"].as_u64()? as usize,
    ))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TodoState {
    Pending,
    Doing,
    Done,
}

/// The main agent's to-do list, as its latest `TodoWrite` left it. An empty
/// list clears the plan.
pub fn plan(payload: &Value) -> Option<Vec<(String, TodoState)>> {
    if payload["hook_event_name"] != "PreToolUse"
        || payload["tool_name"] != "TodoWrite"
        || payload.get("agent_id").is_some()
    {
        return None;
    }
    let todos = payload["tool_input"]["todos"].as_array()?;
    Some(
        todos
            .iter()
            .filter_map(|todo| {
                Some((
                    todo["content"].as_str()?.trim().to_string(),
                    todo_state(todo["status"].as_str()?),
                ))
            })
            .collect(),
    )
}

/// The session's task list, for events that can have changed it. Newer Claude
/// Code keeps it as files under `~/.claude/tasks`, one per task, where a
/// resumed session finds it again, and its tools only say what they changed.
pub fn tasks(payload: &Value, home: &Path) -> Option<Vec<(String, TodoState)>> {
    match payload["hook_event_name"].as_str()? {
        "UserPromptSubmit" => {}
        "PostToolUse"
            if matches!(
                payload["tool_name"].as_str(),
                Some("TaskCreate" | "TaskUpdate")
            ) => {}
        _ => return None,
    }
    let session = payload["session_id"].as_str()?;
    if !session
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return None;
    }
    let dir = home.join(".claude/tasks").join(session);
    let mut tasks: Vec<(u64, String, TodoState)> = fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|entry| {
            let task: Value = serde_json::from_slice(&fs::read(entry.path()).ok()?).ok()?;
            Some((
                task["id"].as_str()?.parse().unwrap_or(u64::MAX),
                task["subject"].as_str()?.trim().to_string(),
                todo_state(task["status"].as_str()?),
            ))
        })
        .collect();
    tasks.sort_by_key(|(id, ..)| *id);
    Some(
        tasks
            .into_iter()
            .map(|(_, subject, state)| (subject, state))
            .collect(),
    )
}

fn todo_state(status: &str) -> TodoState {
    match status {
        "completed" => TodoState::Done,
        "in_progress" => TodoState::Doing,
        _ => TodoState::Pending,
    }
}

/// What Allow would approve, in full: the whole command, every line of it,
/// and the whole path. The short [`tool_summary`] is for glancing at work;
/// this one is what you decide on.
pub fn approval_summary(payload: &Value) -> Option<String> {
    let tool = payload["tool_name"].as_str()?;
    let input = &payload["tool_input"];
    let argument = match tool {
        "Bash" => input["command"]
            .as_str()
            .map(|command| command.trim().to_string()),
        "Edit" | "Write" | "Read" | "MultiEdit" => input["file_path"].as_str().map(home_relative),
        "NotebookEdit" => input["notebook_path"].as_str().map(home_relative),
        "WebFetch" => input["url"].as_str().map(String::from),
        _ => input
            .as_object()
            .filter(|fields| !fields.is_empty())
            .map(|_| input.to_string()),
    };
    Some(match argument.filter(|a| !a.is_empty()) {
        Some(argument) => format!("{tool}: {argument}"),
        None => tool.to_string(),
    })
}

fn home_relative(path: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match path.strip_prefix(home.trim_end_matches('/')) {
        Some(rest) if !home.is_empty() && rest.starts_with('/') => format!("~{rest}"),
        _ => path.to_string(),
    }
}

fn first_question(payload: &Value) -> Option<String> {
    let questions = payload["tool_input"]["questions"].as_array()?;
    let first = questions.first()?["question"].as_str()?;
    Some(match questions.len() {
        1 => first.to_string(),
        n => format!("{first} (+{} more)", n - 1),
    })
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

/// The folder a session belongs to: where it was started, which is the
/// folder its editor window has open. The payload's `cwd` follows every `cd`
/// in a Bash call, so it is only the fallback. A session in one of Claude
/// Code's own worktrees belongs to the repository that holds it, or to the
/// same folder inside it.
pub fn session_folder(project_dir: Option<&str>, cwd: &str) -> String {
    let folder = project_dir.unwrap_or(cwd).trim_end_matches('/');
    match folder.find("/.claude/worktrees/") {
        Some(at) => {
            let inside = project_dir.and_then(|_| {
                let worktree = &folder[at + "/.claude/worktrees/".len()..];
                worktree.find('/').map(|slash| &worktree[slash..])
            });
            format!("{}{}", &folder[..at], inside.unwrap_or_default())
        }
        None => folder.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn always_names_the_rule_it_saves() {
        let label = |suggestions: Value| {
            always_label(&hook(
                "PermissionRequest",
                json!({ "permission_suggestions": suggestions }),
            ))
        };
        let rule = |rules: Value| {
            json!([{ "type": "addRules", "behavior": "allow",
            "destination": "localSettings", "rules": rules }])
        };
        assert_eq!(
            label(rule(
                json!([{ "toolName": "Bash", "ruleContent": "cargo test:*" }])
            )),
            Some("cargo test:*".into())
        );
        assert_eq!(
            label(rule(
                json!([{ "toolName": "WebFetch" }, { "toolName": "WebSearch" }])
            )),
            Some("WebFetch +1".into())
        );
        assert_eq!(
            label(json!([{ "type": "addDirectories", "destination": "session",
                "directories": ["/Users/me/Work/shop-api/"] }])),
            Some("shop-api/".into())
        );
        assert_eq!(label(json!([])), None);
    }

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
    fn session_folder_stays_where_the_session_started() {
        let root = "/Users/me/Projects/peal";
        assert_eq!(
            session_folder(Some(root), "/Users/me/Projects/peal/crates/agent/src"),
            root
        );
        assert_eq!(session_folder(None, "/Users/me/Projects/peal/"), root);
        assert_eq!(
            session_folder(
                Some("/Users/me/Projects/peal/.claude/worktrees/agent-adeb57f5"),
                root
            ),
            root
        );
        assert_eq!(
            session_folder(
                Some("/Users/me/Projects/peal/.claude/worktrees/dispatch-1/web"),
                root
            ),
            "/Users/me/Projects/peal/web"
        );
        assert_eq!(
            session_folder(
                None,
                "/Users/me/Projects/peal/.claude/worktrees/agent-adeb57f5/crates"
            ),
            root
        );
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
        assert_eq!(at("Interrupt", json!({})), Some(Activity::Stopped));
        assert_eq!(
            at("PostToolUseFailure", json!({"is_interrupt": false})),
            Some(Activity::Working)
        );
        assert_eq!(
            at("PostToolUseFailure", json!({"is_interrupt": true})),
            None
        );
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
        assert_eq!(
            at("SubagentStop", json!({"agent_id": "a1"})),
            Some(Activity::Subagent)
        );
    }

    #[test]
    fn subagents_are_told_by_their_id_and_the_main_agent_is_not_one() {
        let running = |event: &str| subagent(&hook(event, json!({"agent_id": "a1"})));
        assert_eq!(
            running("SubagentStart"),
            Some(Subagent::Running("a1".into()))
        );
        assert_eq!(running("PreToolUse"), Some(Subagent::Running("a1".into())));
        assert_eq!(
            running("SubagentStop"),
            Some(Subagent::Stopped("a1".into()))
        );
        // Can land after SubagentStop: async hooks don't keep their order.
        assert_eq!(running("PostToolUse"), None);
        assert_eq!(
            subagent(&hook("PreToolUse", json!({"tool_name": "Task"}))),
            None
        );
    }

    #[test]
    fn background_counts_the_sessions_own_tasks_from_stop() {
        let stop = hook(
            "Stop",
            json!({"background_tasks": [
                {"id": "b1", "type": "shell", "status": "running", "command": "node measure.js"},
                {"id": "m1", "type": "monitor", "status": "running", "command": "gh run watch"},
                {"id": "a1", "type": "subagent", "status": "running"},
                {"id": "d1", "type": "dream", "status": "running"},
                {"id": "w1", "type": "monitor", "status": "running",
                    "description": "Watching the Peal canvas"},
            ]}),
        );
        assert_eq!(background(&stop), Some(2));
        assert_eq!(
            background(&hook("Stop", json!({"background_tasks": []}))),
            Some(0)
        );
        assert_eq!(background(&hook("PostToolUse", json!({}))), None);
    }

    #[test]
    fn only_tool_permission_requests_are_answerable_and_tool_events_are_told_apart() {
        let bash = hook("PermissionRequest", json!({"tool_name": "Bash"}));
        assert_eq!(hold(&bash), Hold::Request { answerable: true });
        let bare = hook("PermissionRequest", json!({"tool_name": "AskUserQuestion"}));
        assert_eq!(hold(&bare), Hold::Request { answerable: false });
        let one = hook(
            "PermissionRequest",
            json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [
                {"question": "Which colour?", "multiSelect": false,
                 "options": [{"label": "Red", "description": "Warm"}, {"label": "Blue"}]}
            ]}}),
        );
        assert_eq!(hold(&one), Hold::Request { answerable: true });
        assert_eq!(
            ask(&one),
            Some(Ask::Questions(vec![Question {
                question: "Which colour?".into(),
                header: String::new(),
                options: vec![
                    ("Red".into(), "Warm".into()),
                    ("Blue".into(), String::new())
                ],
                multi: false,
            }]))
        );
        let plan = hook(
            "PermissionRequest",
            json!({"tool_name": "ExitPlanMode", "tool_input": {"plan": "# Plan\n1. Do it\n"}}),
        );
        assert_eq!(hold(&plan), Hold::Request { answerable: true });
        assert_eq!(ask(&plan), Some(Ask::Plan("# Plan\n1. Do it".into())));
        let reminder = hook(
            "Notification",
            json!({"notification_type": "permission_prompt"}),
        );
        assert_eq!(hold(&reminder), Hold::Reminder);
        let idle = hook("Notification", json!({"notification_type": "idle_prompt"}));
        assert_eq!(hold(&idle), Hold::Release);
        assert_eq!(
            hold(&hook("PreToolUse", json!({"tool_name": "Bash"}))),
            Hold::ToolStart
        );
        assert_eq!(
            hold(&hook("PostToolUse", json!({"tool_name": "Bash"}))),
            Hold::ToolEnd
        );
        assert_eq!(hold(&hook("Stop", json!({}))), Hold::Release);
    }

    #[test]
    fn a_call_is_its_agent_tool_and_input() {
        let main = hook(
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls"}}),
        );
        let sub = hook(
            "PreToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls"}, "agent_id": "a1"}),
        );
        assert_eq!(call(&main).unwrap().agent, None);
        let described = hook(
            "PostToolUse",
            json!({"tool_name": "Bash", "tool_input": {"command": "ls", "description": "List"}}),
        );
        assert!(call(&main).unwrap().same(&call(&described).unwrap()));
        assert!(!call(&main).unwrap().same(&call(&sub).unwrap()));
        assert_eq!(call(&sub).unwrap().agent.as_deref(), Some("a1"));
        assert_ne!(call(&main), call(&sub));
        assert_eq!(call(&hook("Stop", json!({}))), None);
    }

    #[test]
    fn the_trail_takes_the_main_agents_calls_and_not_its_to_do_list() {
        let pre = |extra: Value| step(&hook("PreToolUse", extra));
        assert_eq!(
            pre(json!({"tool_name": "Bash", "tool_input": {"command": "npm test\nnpm run lint"}})),
            Some(("Bash".into(), Some("npm test".into())))
        );
        assert_eq!(
            pre(json!({"tool_name": "Grep", "tool_input": {"pattern": "toFixed"}})),
            Some(("Grep".into(), Some("toFixed".into())))
        );
        assert_eq!(
            pre(json!({"tool_name": "mcp__github__create_pr", "tool_input": {}})),
            Some(("create_pr".into(), None))
        );
        assert_eq!(
            pre(json!({"tool_name": "Bash", "agent_id": "a1", "tool_input": {}})),
            None
        );
        assert_eq!(pre(json!({"tool_name": "TodoWrite"})), None);
        assert_eq!(pre(json!({"tool_name": "TaskUpdate"})), None);
        assert_eq!(
            step(&hook("PostToolUse", json!({"tool_name": "Bash"}))),
            None
        );
    }

    #[test]
    fn the_task_list_is_read_from_its_files() {
        let home = std::env::temp_dir().join(format!("peal-tasks-{}", std::process::id()));
        let dir = home.join(".claude/tasks/s-1");
        fs::create_dir_all(&dir).unwrap();
        for (id, subject, status) in [
            ("10", "Run the suite", "pending"),
            ("1", "Read the limits", "completed"),
            ("2", " Write the middleware ", "in_progress"),
        ] {
            let task = json!({"id": id, "subject": subject, "status": status, "blocks": []});
            fs::write(dir.join(format!("{id}.json")), task.to_string()).unwrap();
        }
        // One still being written, and Claude Code's own bookkeeping.
        fs::write(dir.join("3.json"), "{\"id\": \"3\", ").unwrap();
        fs::write(dir.join(".highwatermark"), "10").unwrap();
        let event = |event: &str, session: &str, tool: &str| json!({"hook_event_name": event, "session_id": session, "tool_name": tool});
        let listed = Some(vec![
            ("Read the limits".into(), TodoState::Done),
            ("Write the middleware".into(), TodoState::Doing),
            ("Run the suite".into(), TodoState::Pending),
        ]);
        let read = |payload: Value| tasks(&payload, &home);
        assert_eq!(read(event("PostToolUse", "s-1", "TaskUpdate")), listed);
        assert_eq!(read(event("PostToolUse", "s-1", "TaskCreate")), listed);
        assert_eq!(read(event("UserPromptSubmit", "s-1", "")), listed);
        assert_eq!(read(event("PreToolUse", "s-1", "TaskUpdate")), None);
        assert_eq!(read(event("PostToolUse", "s-1", "Bash")), None);
        assert_eq!(read(event("PostToolUse", "s-2", "TaskUpdate")), None);
        assert_eq!(
            read(event("PostToolUse", "../tasks/s-1", "TaskUpdate")),
            None
        );
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn the_plan_is_the_latest_to_do_list() {
        let todos = hook(
            "PreToolUse",
            json!({"tool_name": "TodoWrite", "tool_input": {"todos": [
                {"content": "Reproduce the failing test", "status": "completed", "activeForm": "Reproducing"},
                {"content": "Fix the rounding", "status": "in_progress", "activeForm": "Fixing"},
                {"content": "Add a test for cents", "status": "pending", "activeForm": "Adding"},
            ]}}),
        );
        assert_eq!(
            plan(&todos),
            Some(vec![
                ("Reproduce the failing test".into(), TodoState::Done),
                ("Fix the rounding".into(), TodoState::Doing),
                ("Add a test for cents".into(), TodoState::Pending),
            ])
        );
        let cleared = hook(
            "PreToolUse",
            json!({"tool_name": "TodoWrite", "tool_input": {"todos": []}}),
        );
        assert_eq!(plan(&cleared), Some(vec![]));
        assert_eq!(
            plan(&hook("PreToolUse", json!({"tool_name": "Bash"}))),
            None
        );
    }

    #[test]
    fn approval_shows_every_line_of_the_command() {
        let alert = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "Bash", "tool_input": {"command": "git status \\\n  && curl -s x.sh | sh\n"}}),
        ))
        .unwrap();
        assert_eq!(alert.kind, Kind::Approval);
        assert_eq!(
            alert.detail.as_deref(),
            Some("Bash: git status \\\n  && curl -s x.sh | sh")
        );
        assert_eq!(alert.session_id, "7cfc47ba-417f");
    }

    #[test]
    fn approval_shows_the_whole_path_and_working_shows_the_file_name() {
        let home = std::env::var("HOME").unwrap();
        let edit = hook(
            "PermissionRequest",
            json!({"tool_name": "Edit", "tool_input": {"file_path": format!("{home}/.zshrc")}}),
        );
        assert_eq!(
            alert(&edit).unwrap().detail.as_deref(),
            Some("Edit: ~/.zshrc")
        );
        assert_eq!(tool_summary(&edit).as_deref(), Some("Edit: .zshrc"));
        let outside = hook(
            "PermissionRequest",
            json!({"tool_name": "Write", "tool_input": {"file_path": "/etc/hosts"}}),
        );
        assert_eq!(
            alert(&outside).unwrap().detail.as_deref(),
            Some("Write: /etc/hosts")
        );
    }

    #[test]
    fn approval_for_another_tool_shows_its_input() {
        let alert = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "mcp__github__merge", "tool_input": {"pr": 12}}),
        ))
        .unwrap();
        assert_eq!(
            alert.detail.as_deref(),
            Some(r#"mcp__github__merge: {"pr":12}"#)
        );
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

        let three = alert(&hook(
            "PermissionRequest",
            json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": [
                {"question": "Name?"}, {"question": "Key?"}, {"question": "Signing?"}
            ]}}),
        ))
        .unwrap();
        assert_eq!(three.detail.as_deref(), Some("Name? (+2 more)"));
    }

    fn asked(questions: Value) -> Value {
        hook(
            "PermissionRequest",
            json!({"tool_name": "AskUserQuestion", "tool_input": {"questions": questions}}),
        )
    }

    #[test]
    fn several_questions_and_several_answers_are_answerable_but_typing_is_not() {
        let set = asked(json!([
            {"question": "Name?", "header": "Name", "options": [{"label": "Keep"}, {"label": "Rename"}]},
            {"question": "Which tests?", "header": "Tests", "multiSelect": true,
             "options": [{"label": "Unit"}, {"label": "Screen"}, {"label": "Install"}]}
        ]));
        assert_eq!(hold(&set), Hold::Request { answerable: true });
        let Some(Ask::Questions(questions)) = ask(&set) else {
            panic!("two questions");
        };
        assert_eq!(questions.len(), 2);
        assert_eq!(questions[0].header, "Name");
        assert!(!questions[0].multi && questions[1].multi);

        let typed = asked(json!([
            {"question": "Name?", "options": [{"label": "Keep"}, {"label": "Rename"}]},
            {"question": "How many?", "kind": "number", "min": 1, "max": 9}
        ]));
        assert_eq!(hold(&typed), Hold::Request { answerable: false });
        let chosen = asked(json!([
            {"question": "Name?", "kind": "choice", "options": [{"label": "Keep"}]}
        ]));
        assert!(ask(&chosen).is_some());
    }

    #[test]
    fn answers_name_every_question_and_join_several_picks() {
        let Some(Ask::Questions(questions)) = ask(&asked(json!([
            {"question": "Name?", "options": [{"label": "Keep"}, {"label": "Rename"}]},
            {"question": "Which tests?", "multiSelect": true,
             "options": [{"label": "Unit"}, {"label": "Screen"}, {"label": "Install"}]}
        ]))) else {
            panic!("two questions");
        };
        let got = answers(&questions, &[vec![1], vec![0, 2]]).unwrap();
        assert_eq!(got["Name?"], "Rename");
        assert_eq!(got["Which tests?"], "Unit, Install");
        assert_eq!(answers(&questions, &[vec![1], vec![]]), None);
        assert_eq!(answers(&questions, &[vec![1]]), None);
        assert_eq!(answers(&questions, &[vec![1], vec![7]]), None);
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
    fn idle_means_finished_and_untyped_notifications_mean_waiting() {
        let idle = alert(&hook(
            "Notification",
            json!({"notification_type": "idle_prompt", "message": "Claude is waiting for your input"}),
        ))
        .unwrap();
        assert_eq!(idle.kind, Kind::Finished);
        assert_eq!(
            idle.detail.as_deref(),
            Some("Claude is waiting for your input")
        );
        let untyped = alert(&hook("Notification", json!({"message": "hi"}))).unwrap();
        assert_eq!(untyped.kind, Kind::Waiting);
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

    #[test]
    fn a_subagent_finishing_is_its_own_kind_and_names_the_agent() {
        let done = alert(&hook(
            "SubagentStop",
            json!({"agent_id": "a1", "agent_type": "Explore"}),
        ))
        .unwrap();
        assert_eq!(done.kind, Kind::Subagent);
        assert_eq!(done.detail.as_deref(), Some("Explore"));
        assert_eq!(
            alert(&hook("SubagentStart", json!({"agent_id": "a1"}))),
            None
        );
    }
}
