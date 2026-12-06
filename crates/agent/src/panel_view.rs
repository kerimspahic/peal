//! The open panel as text: what each row and the player say. Pure, so the
//! wording is tested, and so the views only rebuild when what you'd read
//! changes, not every time an age ticks over by a second.

use std::path::PathBuf;
use std::time::Duration;

use peal_proto::APPROVAL_WAIT;

use crate::claude::{Ask, TodoState};
use crate::config::Rule;
use crate::guard::Lane;
use crate::store::{Alike, AwakeRow, MusicRow, PanelModel, SessionRow, SessionState};
use crate::usage::UsageView;

/// Full rows, for sessions waiting or working. Finished ones are compact,
/// up to `MAX_COMPACT`, and anything past both is counted.
pub const MAX_ROWS: usize = 4;
pub const MAX_COMPACT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Claude,
    Music,
    /// Dispatch: start a session from the notch.
    New,
    /// Files held at the notch.
    Shelf,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Clay,
    Grey,
    Green,
}

/// A dispatched session's own part of its row.
#[derive(Debug, Clone, PartialEq)]
pub struct RunView {
    pub running: bool,
    pub stopped: bool,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    /// The session's ID, so a row that's new since the last build can slide in.
    pub id: String,
    /// The folder: always right, so it leads.
    pub name: String,
    /// Claude Code's title for the session. It often trails the work, so
    /// it's a hint under the name, not part of it.
    pub title: String,
    pub model: Option<String>,
    /// Running subagents, when there are any.
    pub subagents: Option<String>,
    pub background: Option<String>,
    /// How full the context is, 0 to 1, and the words for its tooltip.
    pub context: Option<(f64, String)>,
    pub status: String,
    pub tone: Tone,
    /// The command or question a waiting session needs you for.
    pub detail: Option<String>,
    pub open_label: Option<&'static str>,
    pub approval: Option<ApprovalView>,
    /// The request Allow and Deny answer, so a click or Return lands on the
    /// one that was on screen.
    pub request: Option<u64>,
    /// Finished: one line, name, title and status.
    pub compact: bool,
    /// Guard's lane for the request, and whether Allow needs Touch ID.
    pub guard: Option<String>,
    /// What a request that can't be undone would lose.
    pub loses: Option<String>,
    /// The rule Allow always saves. Never offered where Guard wants a
    /// second look: that would make the look a one-off.
    pub always: Option<String>,
    /// A question to answer or a plan to approve, in place of Allow and
    /// Deny.
    pub ask: Option<Ask>,
    /// What else Allow always would allow, under the buttons.
    pub covers: Option<String>,
    /// Started from the notch.
    pub run: Option<RunView>,
    /// The to-do list, when the session keeps one.
    pub plan: Option<PlanView>,
    /// The latest calls, newest first: how long ago, the tool, and on what.
    pub trail: Vec<(String, String, String)>,
    /// Opened to show its trail and plan.
    pub expanded: bool,
    /// Its helpers, oldest first: type, the call it's on, and how long ago.
    pub helpers: Vec<(String, String, String)>,
    /// The helpers chip is open, a line per helper under the head.
    pub helpers_open: bool,
    /// What Guard allowed this turn by itself, when the trace is on.
    pub guarded: Option<String>,
    /// Its main agent is in a turn, so wake me can wait on it.
    pub mid_turn: bool,
    /// Wake me: offered on a working row (`Some(false)`), or on (`Some(true)`).
    pub wake: Option<bool>,
    /// Another session has wake me: this one waits, dimmed.
    pub dimmed: bool,
}

impl RowView {
    /// A click on the row opens it, when it has something to show.
    pub fn expandable(&self) -> bool {
        !self.compact && (!self.trail.is_empty() || self.plan.is_some())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PlanView {
    /// `3 of 5`.
    pub progress: String,
    /// Of the steps done, 0 to 1.
    pub fraction: f64,
    pub steps: Vec<(String, TodoState)>,
}

/// One Allow for several sessions waiting on the same call.
#[derive(Debug, Clone, PartialEq)]
pub struct AlikeView {
    pub heading: String,
    /// The command, path or input, without the tool's name.
    pub detail: String,
    /// Whose they are: `web, shop and docs · each in its own folder`.
    pub whose: String,
    pub button: String,
    pub members: Vec<(String, u64)>,
}

/// Allow and Deny, with how long the notch can still answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ApprovalView {
    pub left: String,
    /// Of the whole wait, 1 down to 0, so the ring can run down on its own.
    pub fraction: f64,
    pub seconds: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MusicView {
    pub name: String,
    pub byline: String,
    pub elapsed: String,
    pub total: String,
    /// How far along, 0 to 1.
    pub fraction: f64,
    /// Seconds left while playing, so the bar can animate to the end on its own.
    pub remaining: Option<f64>,
    pub playing: bool,
    pub art: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PanelView {
    pub tab: Tab,
    pub rows: Vec<RowView>,
    pub more: usize,
    pub music: Option<MusicView>,
    /// The row the keyboard is on, when the keyboard opened the panel.
    pub selected: Option<usize>,
    /// Keep awake's label, so the toolbar redraws as it changes.
    pub awake: Option<String>,
    pub alike: Option<AlikeView>,
    pub usage: Option<UsageView>,
    /// Wake me's session by name, and how many arrivals have waited.
    pub wake: Option<(String, usize)>,
}

/// The keyboard follows a session, not a row: rows reorder and leave as
/// requests are answered elsewhere, and Return must never land on a
/// request you didn't pick.
pub fn view(
    model: &PanelModel,
    tab: Tab,
    selected: Option<&str>,
    expanded: Option<&str>,
) -> PanelView {
    let shown = shown(model);
    let rows: Vec<RowView> = shown
        .iter()
        .map(|s| {
            let mut row = row(s);
            row.expanded = expanded == Some(s.id.as_str()) && row.expandable();
            row
        })
        .collect();
    PanelView {
        tab,
        selected: selected
            .filter(|_| tab == Tab::Claude)
            .and_then(|id| rows.iter().position(|row| row.id == id)),
        more: model.sessions.len() - rows.len(),
        rows,
        music: model.music.as_ref().map(music),
        awake: model.awake.as_ref().map(awake_label),
        alike: model.alike.as_ref().map(alike),
        usage: model.usage.clone(),
        wake: model
            .wake
            .as_ref()
            .map(|(_, name, held)| (name.clone(), *held)),
    }
}

fn alike(alike: &Alike) -> AlikeView {
    let n = alike.members.len();
    let what = match alike.tool.as_str() {
        "Bash" => "run the same command".to_string(),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => "edit the same file".to_string(),
        "Read" => "read the same file".to_string(),
        "WebFetch" => "fetch the same page".to_string(),
        tool => format!("make the same {tool} call"),
    };
    let detail = alike
        .detail
        .strip_prefix(&format!("{}: ", alike.tool))
        .unwrap_or(&alike.detail)
        .to_string();
    let list = |names: Vec<String>| match names.as_slice() {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    let whose = match alike.folders.as_slice() {
        [(project, _)] => format!("All in {project}"),
        folders if folders.iter().all(|(_, count)| *count == 1) => format!(
            "{} · each in its own folder",
            list(folders.iter().map(|(project, _)| project.clone()).collect())
        ),
        folders => list(
            folders
                .iter()
                .map(|(project, count)| format!("{count} in {project}"))
                .collect(),
        ),
    };
    AlikeView {
        heading: format!("{n} sessions ask to {what}"),
        detail,
        whose,
        button: format!("Allow all {n}"),
        members: alike.members.clone(),
    }
}

/// A step's age in the trail: seconds would rebuild the panel every second.
fn step_age(age: Duration) -> String {
    match self::age(age).as_str() {
        "just now" => "now".into(),
        age => age.into(),
    }
}

/// The sessions that get a row, in the store's order: waiting and working
/// first, then finished.
pub fn shown(model: &PanelModel) -> Vec<&SessionRow> {
    let live = |s: &&SessionRow| s.state != SessionState::Finished;
    model
        .sessions
        .iter()
        .filter(live)
        .take(MAX_ROWS)
        .chain(model.sessions.iter().filter(|s| !live(s)).take(MAX_COMPACT))
        .collect()
}

/// Where the keyboard lands: the oldest request the notch can answer, which
/// sorts first, or else the top row.
pub fn first_selection(model: &PanelModel) -> Option<String> {
    let shown = shown(model);
    shown
        .iter()
        .find(|s| s.approval.is_some())
        .or(shown.first())
        .map(|s| s.id.clone())
}

/// One row up or down from the selected session. If it has gone, the
/// keyboard starts again where it would on opening.
pub fn step(model: &PanelModel, selected: &str, up: bool) -> Option<String> {
    let shown = shown(model);
    let Some(at) = shown.iter().position(|s| s.id == selected) else {
        return first_selection(model);
    };
    let next = if up {
        at.saturating_sub(1)
    } else {
        (at + 1).min(shown.len() - 1)
    };
    Some(shown[next].id.clone())
}

fn row(session: &SessionRow) -> RowView {
    // Two untitled sessions in one project still differ by their ID.
    let title = session
        .title
        .clone()
        .unwrap_or_else(|| session.id.chars().take(8).collect());
    let age = age(session.age);
    let (status, tone, detail) = match session.state {
        SessionState::Waiting => (
            // Allow answers the first; the next shows once it's answered.
            match session.waits {
                0 | 1 => format!("Needs you · waiting {age}"),
                n => format!("{n} requests · waiting {age}"),
            },
            Tone::Clay,
            session.detail.clone(),
        ),
        SessionState::Working => (
            match (&session.allowed, &session.detail) {
                (Some(note), _) => format!("Working · {note}"),
                // The age goes first: the command can be long, and the line
                // is truncated at its end.
                (None, Some(detail)) => format!("Working · {age} · {detail}"),
                (None, None) => format!("Working · {age}"),
            },
            Tone::Green,
            None,
        ),
        SessionState::Finished if session.run.as_ref().is_some_and(|run| run.stopped) => (
            if age == "just now" {
                "Stopped just now".to_string()
            } else {
                format!("Stopped {age} ago")
            },
            Tone::Grey,
            None,
        ),
        SessionState::Finished => (
            if age == "just now" {
                "Finished just now".to_string()
            } else {
                format!("Finished {age} ago")
            },
            Tone::Grey,
            None,
        ),
    };
    RowView {
        id: session.id.clone(),
        name: session.project.clone(),
        title,
        model: session.model.as_deref().map(model_name),
        subagents: match session.subagents {
            0 => None,
            1 => Some("1 helper".into()),
            n => Some(format!("{n} helpers")),
        },
        context: session
            .context
            .map(|(used, window)| context_left(used, window)),
        background: (session.background > 0)
            .then(|| format!("{} in background", session.background)),
        status,
        tone,
        detail,
        open_label: session.host.as_deref().map(open_label),
        request: session.request,
        // A dispatched session keeps its full row: its buttons are the way
        // back into it.
        compact: session.state == SessionState::Finished && session.run.is_none(),
        ask: session.ask.clone(),
        run: session.run.as_ref().map(|run| RunView {
            running: run.ended.is_none(),
            stopped: run.stopped,
            branch: run.branch.clone(),
        }),
        covers: (session.covers > 0)
            .then(|| session.guard.as_ref()?.always.clone())
            .flatten()
            .map(|rule| match session.covers {
                1 => format!(
                    "Always saves {rule} to the project: it also allows 1 other waiting request"
                ),
                n => format!(
                    "Always saves {rule} to the project: it also allows {n} other waiting requests"
                ),
            }),
        // Guard has nothing to say about a question or a plan.
        guard: session
            .guard
            .as_ref()
            .filter(|_| session.ask.is_none())
            .map(|note| {
                let lane = note.lane.map_or("Unsorted", Lane::label);
                match note.rule {
                    Rule::TouchId => format!("{lane} · Touch ID"),
                    _ => lane.to_string(),
                }
            }),
        loses: session.guard.as_ref().and_then(|note| note.loses.clone()),
        always: session
            .guard
            .as_ref()
            .filter(|note| note.rule != Rule::TouchId && note.lane != Some(Lane::CantUndo))
            .filter(|_| session.ask.is_none())
            .and_then(|note| note.always.clone()),
        approval: session.approval.map(|left| ApprovalView {
            left: if left.as_secs() < 60 {
                "under a minute left".into()
            } else {
                format!("{} min left", left.as_secs().div_ceil(60))
            },
            fraction: (left.as_secs_f64() / APPROVAL_WAIT.as_secs_f64()).clamp(0.0, 1.0),
            seconds: left.as_secs_f64(),
        }),
        plan: (!session.plan.is_empty()).then(|| {
            let done = session
                .plan
                .iter()
                .filter(|(_, state)| *state == TodoState::Done)
                .count();
            let total = session.plan.len();
            PlanView {
                progress: format!("{done} of {total}"),
                fraction: done as f64 / total as f64,
                steps: session.plan.clone(),
            }
        }),
        trail: session
            .trail
            .iter()
            .map(|step| {
                (
                    step_age(step.age),
                    step.tool.clone(),
                    step.argument.clone().unwrap_or_default(),
                )
            })
            .collect(),
        expanded: false,
        helpers: session
            .helpers
            .iter()
            .map(|helper| {
                (
                    helper.kind.clone(),
                    helper.call.clone().unwrap_or_else(|| "Starting".into()),
                    step_age(helper.age),
                )
            })
            .collect(),
        helpers_open: false,
        guarded: guard_trace(&session.guarded),
        mid_turn: session.mid_turn,
        wake: None,
        dimmed: false,
    }
}

/// What Guard allowed by itself, newest first and grouped by lane:
/// `Guard allowed 4 · Looks: git status, ls src ×2 · Builds: npm test`.
pub fn guard_trace(guarded: &[(Lane, String)]) -> Option<String> {
    if guarded.is_empty() {
        return None;
    }
    let mut lanes: Vec<(Lane, Vec<(&str, usize)>)> = Vec::new();
    for (lane, what) in guarded.iter().rev() {
        let at = match lanes.iter().position(|(l, _)| l == lane) {
            Some(at) => at,
            None => {
                lanes.push((*lane, Vec::new()));
                lanes.len() - 1
            }
        };
        let calls = &mut lanes[at].1;
        match calls.iter_mut().find(|(call, _)| *call == what) {
            Some((_, n)) => *n += 1,
            None => calls.push((what, 1)),
        }
    }
    let lanes: Vec<String> = lanes
        .into_iter()
        .map(|(lane, calls)| {
            let calls: Vec<String> = calls
                .into_iter()
                .map(|(call, n)| match n {
                    1 => call.to_string(),
                    n => format!("{call} ×{n}"),
                })
                .collect();
            format!("{}: {}", lane.label(), calls.join(", "))
        })
        .collect();
    Some(format!(
        "Guard allowed {} · {}",
        guarded.len(),
        lanes.join(" · ")
    ))
}

/// `claude-opus-5-5` as people say it: Opus 5.5. Dated and older IDs too
/// (`claude-3-5-haiku-20241022` is Haiku 3.5); anything else, such as a
/// model behind a proxy, as it is.
pub fn model_name(id: &str) -> String {
    let id = id.split('[').next().unwrap_or(id);
    let Some(rest) = id.strip_prefix("claude-") else {
        return id.to_string();
    };
    let mut family = None;
    let mut version = Vec::new();
    for part in rest.split('-') {
        if part.chars().all(|c| c.is_ascii_digit()) {
            // A date, not a version.
            if part.len() <= 2 {
                version.push(part);
            }
        } else if family.is_none() {
            family = Some(part);
        } else {
            return id.to_string();
        }
    }
    let Some(family) = family else {
        return id.to_string();
    };
    let mut chars = family.chars();
    let family: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if version.is_empty() {
        family
    } else {
        format!("{family} {}", version.join("."))
    }
}

fn open_label(bundle_id: &str) -> &'static str {
    match bundle_id {
        "com.microsoft.VSCode" | "com.microsoft.VSCodeInsiders" => "Open in VS Code",
        "com.apple.Terminal" => "Open Terminal",
        "com.googlecode.iterm2" => "Open iTerm",
        _ => "Open",
    }
}

fn music(row: &MusicRow) -> MusicView {
    let track = &row.track;
    let byline = [track.artist.as_str(), track.album.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let (fraction, remaining) = match track.duration {
        Some(total) if !total.is_zero() => {
            let fraction = (track.position.as_secs_f64() / total.as_secs_f64()).clamp(0.0, 1.0);
            let left = total.saturating_sub(track.position).as_secs_f64();
            (fraction, track.playing.then_some(left))
        }
        _ => (0.0, None),
    };
    MusicView {
        name: track.name.clone(),
        byline,
        elapsed: clock(track.position),
        total: track.duration.map(clock).unwrap_or_default(),
        fraction,
        remaining,
        playing: track.playing,
        art: row.art.clone(),
    }
}

/// Minutes are enough to tell a stale approval from a fresh one; seconds
/// would rebuild the panel every second for nothing.
pub fn age(age: Duration) -> String {
    let minutes = age.as_secs() / 60;
    match minutes {
        0 => "just now".into(),
        1..=59 => format!("{minutes} min"),
        _ => format!("{} h", minutes / 60),
    }
}

fn clock(time: Duration) -> String {
    let secs = time.as_secs();
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// How full a session's context is against the window Claude Code
/// compacts it at, and the tooltip that says so.
pub fn context_left(used: u64, window: u64) -> (f64, String) {
    let window = window.max(1);
    let share = (used as f64 / window as f64).clamp(0.0, 1.0);
    let tip = format!(
        "Context {}% used: {}k of the {}k it compacts at",
        (share * 100.0).round(),
        used / 1000,
        window / 1000
    );
    (share, tip)
}

/// Keep awake's state, short: what the panel's structure compares, and the
/// strip's status line builds on.
pub fn awake_label(awake: &AwakeRow) -> String {
    match awake {
        AwakeRow::Left { left, .. } => {
            let minutes = left.as_secs().div_ceil(60);
            match (minutes / 60, minutes % 60) {
                (0, m) => format!("{m} min"),
                (h, 0) => format!("{h} h"),
                (h, m) => format!("{h} h {m} min"),
            }
        }
        AwakeRow::Session(_, name) => format!("until {}", name.split(" · ").next().unwrap_or(name)),
        AwakeRow::Sessions => "while working".into(),
        AwakeRow::Always => "on".into(),
    }
}

/// The time left beside the cup, as short as it reads: `14m`, `1h 42m`.
/// Only a set time has one.
pub fn awake_short(awake: &AwakeRow) -> Option<String> {
    let AwakeRow::Left { left, .. } = awake else {
        return None;
    };
    let minutes = left.as_secs().div_ceil(60);
    Some(match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    })
}

/// The strip's quiet status line, beside its first heading.
pub fn awake_status(awake: &AwakeRow) -> String {
    match awake {
        AwakeRow::Left { .. } => format!("{} left", awake_label(awake)),
        AwakeRow::Session(_, name) => {
            format!(
                "Until {} finishes",
                name.split(" · ").next().unwrap_or(name)
            )
        }
        AwakeRow::Sessions => "Until every session finishes".into(),
        AwakeRow::Always => "On until you turn it off".into(),
    }
}

/// The cup's tooltip, in full.
pub fn awake_tooltip(awake: Option<&AwakeRow>) -> String {
    match awake {
        None => "Keep awake".into(),
        Some(left @ AwakeRow::Left { .. }) => {
            format!(
                "Keeping the Mac and its screen awake, {} left",
                awake_label(left)
            )
        }
        Some(AwakeRow::Session(_, name)) => format!("Keeping the Mac awake until {name} finishes"),
        Some(AwakeRow::Sessions) => "Keeping the Mac awake until every session finishes".into(),
        Some(AwakeRow::Always) => {
            "Keeping the Mac and its screen awake until you turn it off".into()
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn context_is_a_share_of_the_window_it_compacts_at() {
        let (share, tip) = context_left(300_000, 400_000);
        assert_eq!(share, 0.75);
        assert_eq!(tip, "Context 75% used: 300k of the 400k it compacts at");
        assert_eq!(context_left(500_000, 400_000).0, 1.0);
    }

    #[test]
    fn keep_awake_reads_short_in_the_toolbar() {
        let left = |secs| {
            awake_label(&AwakeRow::Left {
                left: Duration::from_secs(secs),
                of: Duration::from_secs(8 * 3600),
            })
        };
        assert_eq!(left(7200), "2 h");
        assert_eq!(left(6000), "1 h 40 min");
        assert_eq!(left(59), "1 min");
        let short = |secs| {
            awake_short(&AwakeRow::Left {
                left: Duration::from_secs(secs),
                of: Duration::from_secs(8 * 3600),
            })
        };
        assert_eq!(short(840).as_deref(), Some("14m"));
        assert_eq!(short(6120).as_deref(), Some("1h 42m"));
        assert_eq!(awake_short(&AwakeRow::Always), None);
        assert_eq!(
            awake_status(&AwakeRow::Left {
                left: Duration::from_secs(6000),
                of: Duration::from_secs(7200),
            }),
            "1 h 40 min left"
        );
        assert_eq!(
            awake_status(&AwakeRow::Session("a".into(), "peal · Notch".into())),
            "Until peal finishes"
        );
        assert_eq!(
            awake_label(&AwakeRow::Session("a".into(), "peal · Notch design".into())),
            "until peal"
        );
    }

    use super::*;
    use crate::store::Track;

    fn session(state: SessionState, age_secs: u64) -> SessionRow {
        SessionRow {
            id: "a".into(),
            project: "peal".into(),
            title: Some("Notch design".into()),
            detail: Some("Bash: git push".into()),
            state,
            age: Duration::from_secs(age_secs),
            host: Some("com.microsoft.VSCode".into()),
            in_extension: false,
            folder: "/p/peal".into(),
            model: Some("claude-opus-5-5".into()),
            subagents: 0,
            background: 0,
            context: None,
            ask: None,
            covers: 0,
            allowed: None,
            trail: Vec::new(),
            plan: Vec::new(),
            run: None,
            helpers: Vec::new(),
            mid_turn: false,
            guarded: Vec::new(),
            approval: None,
            request: None,
            waits: 1,
            guard: None,
        }
    }

    #[test]
    fn waiting_row_is_clay_and_shows_what_it_waits_on() {
        let row = row(&session(SessionState::Waiting, 130));
        assert_eq!(row.name, "peal");
        assert_eq!(row.title, "Notch design");
        assert_eq!(row.model.as_deref(), Some("Opus 5.5"));
        assert_eq!(row.subagents, None);
        assert_eq!(row.status, "Needs you · waiting 2 min");
        assert_eq!(row.tone, Tone::Clay);
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
        assert_eq!(row.open_label, Some("Open in VS Code"));
    }

    #[test]
    fn several_requests_in_one_session_are_counted() {
        let mut s = session(SessionState::Waiting, 130);
        s.waits = 2;
        assert_eq!(row(&s).status, "2 requests · waiting 2 min");
    }

    #[test]
    fn working_row_names_the_tool_without_a_detail_box() {
        let row = row(&session(SessionState::Working, 400));
        assert_eq!(row.status, "Working · 6 min · Bash: git push");
        assert_eq!(row.tone, Tone::Green);
        assert_eq!(row.detail, None);
    }

    #[test]
    fn finished_row_says_how_long_ago() {
        assert_eq!(
            row(&session(SessionState::Finished, 240)).status,
            "Finished 4 min ago"
        );
        assert_eq!(
            row(&session(SessionState::Finished, 5)).status,
            "Finished just now"
        );
    }

    #[test]
    fn untitled_session_and_unknown_host() {
        let mut s = session(SessionState::Working, 0);
        s.title = None;
        s.host = Some("com.example.Term".into());
        let row = row(&s);
        assert_eq!(row.title, "a");
        assert_eq!(row.open_label, Some("Open"));
    }

    #[test]
    fn subagents_are_counted_only_while_some_run() {
        let mut s = session(SessionState::Working, 0);
        s.subagents = 1;
        assert_eq!(row(&s).subagents.as_deref(), Some("1 helper"));
        s.subagents = 3;
        assert_eq!(row(&s).subagents.as_deref(), Some("3 helpers"));
        assert_eq!(row(&s).background, None);
        s.background = 2;
        assert_eq!(row(&s).background.as_deref(), Some("2 in background"));
    }

    #[test]
    fn model_ids_read_as_people_say_them() {
        assert_eq!(model_name("claude-opus-5-5"), "Opus 5.5");
        assert_eq!(model_name("claude-sonnet-4-5-20250929"), "Sonnet 4.5");
        assert_eq!(model_name("claude-opus-4-20250514"), "Opus 4");
        assert_eq!(model_name("claude-3-5-haiku-20241022"), "Haiku 3.5");
        assert_eq!(model_name("claude-opus-4-6[1m]"), "Opus 4.6");
        assert_eq!(model_name("gpt-5"), "gpt-5");
        assert_eq!(
            model_name("claude-something-new-1"),
            "claude-something-new-1"
        );
    }

    #[test]
    fn rows_stop_at_the_limit_and_count_the_rest() {
        let model = PanelModel {
            sessions: vec![session(SessionState::Working, 0); MAX_ROWS + 2],
            music: None,
            ..Default::default()
        };
        let v = view(&model, Tab::Claude, None, None);
        assert_eq!(v.rows.len(), MAX_ROWS);
        assert_eq!(v.more, 2);
    }

    #[test]
    fn finished_sessions_get_compact_rows_after_the_full_ones() {
        let mut sessions = vec![session(SessionState::Working, 0); MAX_ROWS + 1];
        sessions.extend(vec![session(SessionState::Finished, 60); MAX_COMPACT + 2]);
        let model = PanelModel {
            sessions,
            music: None,
            ..Default::default()
        };
        let v = view(&model, Tab::Claude, None, None);
        assert_eq!(v.rows.len(), MAX_ROWS + MAX_COMPACT);
        assert!(v.rows[..MAX_ROWS].iter().all(|r| !r.compact));
        assert!(v.rows[MAX_ROWS..].iter().all(|r| r.compact));
        assert_eq!(v.more, 3);
    }

    #[test]
    fn a_held_request_counts_down_in_minutes() {
        let mut s = session(SessionState::Waiting, 10);
        s.approval = Some(APPROVAL_WAIT / 2);
        let approval = row(&s).approval.unwrap();
        assert_eq!(approval.left, "2 min left");
        assert!((approval.fraction - 0.5).abs() < 1e-9);
        s.approval = Some(Duration::from_secs(61));
        assert_eq!(row(&s).approval.unwrap().left, "2 min left");
        s.approval = Some(Duration::from_secs(20));
        assert_eq!(row(&s).approval.unwrap().left, "under a minute left");
    }

    fn with_id(id: &str, mut row: SessionRow) -> SessionRow {
        row.id = id.into();
        row
    }

    #[test]
    fn the_keyboard_starts_on_the_first_answerable_row_and_moves_by_session() {
        let mut held = with_id("held", session(SessionState::Waiting, 0));
        held.approval = Some(APPROVAL_WAIT);
        let model = PanelModel {
            sessions: vec![with_id("plain", session(SessionState::Waiting, 0)), held],
            music: None,
            ..Default::default()
        };
        assert_eq!(first_selection(&model).as_deref(), Some("held"));
        assert_eq!(
            view(&model, Tab::Claude, Some("held"), None).selected,
            Some(1)
        );
        assert_eq!(view(&model, Tab::Music, Some("held"), None).selected, None);
        assert_eq!(first_selection(&PanelModel::default()), None);
        assert_eq!(step(&model, "plain", false).as_deref(), Some("held"));
        assert_eq!(step(&model, "held", false).as_deref(), Some("held"));
        assert_eq!(step(&model, "plain", true).as_deref(), Some("plain"));
        assert_eq!(step(&model, "gone", true).as_deref(), Some("held"));
        assert_eq!(step(&PanelModel::default(), "x", false), None);
    }

    #[test]
    fn the_selection_stays_on_its_session_when_rows_reorder_or_leave() {
        let mut ls = with_id("ls", session(SessionState::Waiting, 60));
        ls.approval = Some(APPROVAL_WAIT);
        let mut rm = with_id("rm", session(SessionState::Waiting, 0));
        rm.approval = Some(APPROVAL_WAIT);
        let both = PanelModel {
            sessions: vec![ls.clone(), rm.clone()],
            music: None,
            ..Default::default()
        };
        assert_eq!(view(&both, Tab::Claude, Some("ls"), None).selected, Some(0));
        // `ls` was answered in the terminal: nothing is selected, rather
        // than `rm` sliding up under the keyboard.
        let only_rm = PanelModel {
            sessions: vec![rm],
            music: None,
            ..Default::default()
        };
        assert_eq!(view(&only_rm, Tab::Claude, Some("ls"), None).selected, None);
    }

    #[test]
    fn music_shows_progress_and_time_left_only_while_playing() {
        let track = Track {
            id: "t".into(),
            name: "Teardrop".into(),
            artist: "Massive Attack".into(),
            album: "Mezzanine".into(),
            duration: Some(Duration::from_secs(329)),
            position: Duration::from_secs(132),
            playing: true,
        };
        let playing = music(&MusicRow {
            track: track.clone(),
            art: None,
        });
        assert_eq!(playing.byline, "Massive Attack · Mezzanine");
        assert_eq!(playing.elapsed, "2:12");
        assert_eq!(playing.total, "5:29");
        assert!((playing.fraction - 132.0 / 329.0).abs() < 1e-9);
        assert_eq!(playing.remaining, Some(197.0));

        let paused = music(&MusicRow {
            track: Track {
                playing: false,
                ..track
            },
            art: None,
        });
        assert_eq!(paused.remaining, None);
    }

    #[test]
    fn an_opened_row_shows_its_plan_and_trail_and_only_one_opens() {
        let mut s = session(SessionState::Working, 240);
        s.plan = vec![
            ("Reproduce".into(), TodoState::Done),
            ("Find the rounding".into(), TodoState::Done),
            ("Fix it".into(), TodoState::Doing),
            ("Add a test".into(), TodoState::Pending),
            ("Run the suite".into(), TodoState::Pending),
        ];
        s.trail = vec![
            crate::store::TrailStep {
                tool: "Bash".into(),
                argument: Some("npm test".into()),
                age: Duration::from_secs(5),
            },
            crate::store::TrailStep {
                tool: "Edit".into(),
                argument: Some("total.ts".into()),
                age: Duration::from_secs(130),
            },
        ];
        let other = with_id("b", session(SessionState::Working, 0));
        let model = PanelModel {
            sessions: vec![s, other],
            ..Default::default()
        };
        let v = view(&model, Tab::Claude, None, Some("a"));
        let plan = v.rows[0].plan.as_ref().unwrap();
        assert_eq!(plan.progress, "2 of 5");
        assert!((plan.fraction - 0.4).abs() < 1e-9);
        assert_eq!(
            v.rows[0].trail,
            vec![
                ("now".into(), "Bash".into(), "npm test".into()),
                ("2 min".into(), "Edit".into(), "total.ts".into()),
            ]
        );
        assert!(v.rows[0].expanded);
        // Nothing to show: the click opens the session instead.
        assert!(!v.rows[1].expandable());
        assert!(!view(&model, Tab::Claude, None, Some("b")).rows[1].expanded);
    }

    #[test]
    fn sessions_alike_get_one_allow_that_names_them() {
        let alike = Alike {
            tool: "Bash".into(),
            detail: "Bash: npm test".into(),
            members: vec![("w".into(), 1), ("s".into(), 2), ("d".into(), 3)],
            folders: vec![("web".into(), 1), ("shop".into(), 1), ("docs".into(), 1)],
        };
        let v = self::alike(&alike);
        assert_eq!(v.heading, "3 sessions ask to run the same command");
        assert_eq!(v.detail, "npm test");
        assert_eq!(v.whose, "web, shop and docs · each in its own folder");
        assert_eq!(v.button, "Allow all 3");
        let pair = Alike {
            tool: "Edit".into(),
            detail: "Edit: ~/p/a.rs".into(),
            members: vec![("a".into(), 1), ("b".into(), 2)],
            folders: vec![("peal".into(), 2)],
        };
        let v = self::alike(&pair);
        assert_eq!(v.heading, "2 sessions ask to edit the same file");
        assert_eq!(v.whose, "All in peal");
        let mixed = Alike {
            folders: vec![("shop".into(), 2), ("api".into(), 1)],
            ..alike
        };
        assert_eq!(self::alike(&mixed).whose, "2 in shop and 1 in api");
    }

    #[test]
    fn ages_round_to_minutes_then_hours() {
        assert_eq!(age(Duration::from_secs(59)), "just now");
        assert_eq!(age(Duration::from_secs(60)), "1 min");
        assert_eq!(age(Duration::from_secs(3599)), "59 min");
        assert_eq!(age(Duration::from_secs(7300)), "2 h");
    }

    #[test]
    fn the_guard_trace_groups_by_lane_newest_first() {
        let guarded = [
            (Lane::Builds, "npm test".to_string()),
            (Lane::Looks, "ls src".to_string()),
            (Lane::Looks, "git status".to_string()),
            (Lane::Looks, "ls src".to_string()),
        ];
        assert_eq!(
            guard_trace(&guarded).as_deref(),
            Some("Guard allowed 4 · Looks: ls src ×2, git status · Builds: npm test")
        );
        assert_eq!(guard_trace(&[]), None);
    }
}
