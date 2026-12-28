//! The open panel as text: what each row and the player say. Pure, so the
//! wording is tested, and so the views only rebuild when what you'd read
//! changes, not every time an age ticks over by a second.

use std::path::PathBuf;
use std::time::Duration;

use peal_proto::APPROVAL_WAIT;

use crate::claude::{Ask, StepState, TodoState};
use crate::config::{PanelConfig, Rule};
use crate::guard::Lane;
use crate::store::{Alike, AwakeRow, MusicRow, PanelModel, SessionRow, SessionState};
use crate::usage::UsageView;

/// Places you go. Modes (wake me, keep awake) aren't tabs: they're chips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Sessions,
    Music,
    /// Files held at the notch.
    Shelf,
}

/// The one slot under the tabs. Opening one closes the other, so strips
/// never stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drawer {
    Usage,
    Awake,
    Wake,
    /// The New session form.
    New,
}

/// What a session needs from you, which is how the list is grouped.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    NeedsYou,
    Working,
    Finished,
}

/// A piece of a row's quiet third line, and what it means on hover.
#[derive(Debug, Clone, PartialEq)]
pub struct Quiet {
    pub text: String,
    pub hint: String,
    /// Plan progress carries a short bar.
    pub bar: Option<f64>,
    /// Lines added and removed, each in its own colour.
    pub lines: Option<(usize, usize)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Clay,
    Green,
    /// Its turn is over, and what it left running isn't.
    Background,
    /// Finished since you last looked.
    Fresh,
    Grey,
    /// You interrupted it.
    Stopped,
}

/// A call on the trail.
#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub state: StepState,
    pub tool: String,
    pub argument: String,
    /// How long ago, after how it ended if that was badly.
    pub age: String,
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
    pub group: Group,
    /// Helpers, background work, plan progress, what Guard and rules let
    /// through: one quiet line, so a row is three lines at most.
    pub quiet: Vec<Quiet>,
    /// A busy list: no quiet line or model chip, so one screen holds more.
    pub short: bool,
    /// The folder: always right, so it leads.
    pub name: String,
    /// Claude Code's title for the session. It often trails the work, so
    /// it's a hint under the name, not part of it.
    pub title: String,
    pub model: Option<String>,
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
    /// The latest calls, newest first.
    pub trail: Vec<Step>,
    /// Opened to show Now, Plan, Helpers and Guard.
    pub expanded: bool,
    /// Its helpers, oldest first: type, the call it's on, and how long ago.
    pub helpers: Vec<(String, String, String)>,
    /// What Guard allowed this turn by itself, by lane, when the trace is on.
    pub guarded: Vec<(String, String)>,
    /// How many calls that was.
    pub guarded_total: usize,
    /// Its main agent is in a turn, so wake me can wait on it.
    pub mid_turn: bool,
    /// Wake me: offered on a working row (`Some(false)`), or on (`Some(true)`).
    pub wake: Option<bool>,
    /// Another session has wake me: this one waits, dimmed.
    pub dimmed: bool,
    /// While ⌃⌥W asks which session to wake you for: this one's number key.
    pub pick: Option<usize>,
}

impl RowView {
    /// A click on the row opens it, when it has something to show.
    pub fn expandable(&self) -> bool {
        !self.compact
            && (!self.trail.is_empty()
                || self.plan.is_some()
                || !self.helpers.is_empty()
                || !self.guarded.is_empty())
    }

    /// The row as VoiceOver reads it: one sentence, in the order it's drawn.
    pub fn spoken(&self) -> String {
        let quiet: Vec<&str> = self.quiet.iter().map(|q| q.text.as_str()).collect();
        [
            Some(self.name.as_str()),
            Some(self.title.as_str()),
            // Drawn as its mark and its group.
            match self.tone {
                Tone::Green => Some("Working"),
                Tone::Fresh | Tone::Grey if self.compact => Some("Finished"),
                _ => None,
            },
            Some(self.status.as_str()),
            self.detail.as_deref(),
            Some(&*quiet.join(", ")),
        ]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(". ")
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
    pub drawer: Option<Drawer>,
    pub rows: Vec<RowView>,
    /// Working and Finished rows past the screenful, counted.
    pub more_working: usize,
    pub more_finished: usize,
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

/// What the panel shows besides the model: the tab, the drawer, the row
/// open on its details, and whether "+N more" was opened.
#[derive(Debug, Clone, Copy, Default)]
pub struct Shown<'a> {
    pub tab: Tab,
    pub drawer: Option<Drawer>,
    pub selected: Option<&'a str>,
    pub expanded: Option<&'a str>,
    pub all: bool,
    /// Settings' "Show what Guard allowed".
    pub trace: bool,
    /// How many working and finished rows before "+N more".
    pub limits: PanelConfig,
}

/// The keyboard follows a session, not a row: rows reorder and leave as
/// requests are answered elsewhere, and Return must never land on a
/// request you didn't pick.
pub fn view(model: &PanelModel, at: Shown) -> PanelView {
    let shown = shown(model, (!at.all).then_some(at.limits));
    let working = model
        .sessions
        .iter()
        .filter(|s| s.state == SessionState::Working)
        .count();
    let rows: Vec<RowView> = shown
        .iter()
        .map(|s| {
            let mut row = row(s);
            if !at.trace {
                row.guarded.clear();
                row.guarded_total = 0;
                row.quiet = quiet(s, row.plan.as_ref(), false);
            }
            row.expanded = at.expanded == Some(s.id.as_str()) && row.expandable();
            row.short = working > at.limits.rows && row.group == Group::Working && !row.expanded;
            row
        })
        .collect();
    let count = |group| rows.iter().filter(|row| row.group == group).count();
    let total = |state| model.sessions.iter().filter(|s| s.state == state).count();
    PanelView {
        tab: at.tab,
        drawer: at.drawer,
        selected: at
            .selected
            .filter(|_| at.tab == Tab::Sessions)
            .and_then(|id| rows.iter().position(|row| row.id == id)),
        more_working: total(SessionState::Working) - count(Group::Working),
        more_finished: total(SessionState::Finished) - count(Group::Finished),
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

/// The sessions that get a row, in the store's order: Needs you whole, then
/// Working and Finished up to their limits; `None` once "+N more" opened
/// them.
pub fn shown(model: &PanelModel, limits: Option<PanelConfig>) -> Vec<&SessionRow> {
    let of = |state| {
        model
            .sessions
            .iter()
            .filter(move |s: &&SessionRow| s.state == state)
    };
    let (working, finished) =
        limits.map_or((usize::MAX, usize::MAX), |l| (l.rows, l.finished_rows));
    of(SessionState::Waiting)
        .chain(of(SessionState::Working).take(working))
        .chain(of(SessionState::Finished).take(finished))
        .collect()
}

/// Where the keyboard lands: the oldest request the notch can answer, which
/// sorts first, or else the top row.
pub fn first_selection(model: &PanelModel) -> Option<String> {
    // Requests sort first and are never cut, so the limits can't matter.
    let shown = shown(model, Some(PanelConfig::default()));
    shown
        .iter()
        .find(|s| s.approval.is_some())
        .or(shown.first())
        .map(|s| s.id.clone())
}

/// One row up or down from the selected session among those drawn; `None` if
/// it isn't one of them.
pub fn step(rows: &[&str], selected: &str, up: bool) -> Option<String> {
    let at = rows.iter().position(|id| *id == selected)?;
    let next = if up {
        at.saturating_sub(1)
    } else {
        (at + 1).min(rows.len() - 1)
    };
    Some(rows[next].to_string())
}

/// A request that dropped down by itself: who asks, and what. The rest of
/// the session is in the panel.
pub fn ask(session: &SessionRow) -> RowView {
    let row = row(session);
    RowView {
        quiet: Vec::new(),
        plan: None,
        trail: Vec::new(),
        helpers: Vec::new(),
        guarded: Vec::new(),
        guarded_total: 0,
        // Its own timer is the one on screen.
        approval: row.approval.map(|approval| ApprovalView {
            left: String::new(),
            ..approval
        }),
        ..row
    }
}

fn row(session: &SessionRow) -> RowView {
    let title = session
        .title
        .clone()
        .unwrap_or_else(|| session.id.chars().take(8).collect());
    let age = age(session.age);
    let ago = if age == "just now" {
        age.clone()
    } else {
        format!("{age} ago")
    };
    let (status, tone, detail, group) = match session.state {
        SessionState::Waiting => (
            match (&session.ask, session.waits) {
                (_, n @ 2..) => format!("{n} requests · {age}"),
                (Some(Ask::Questions(_)), _) => format!("Question · {age}"),
                (Some(Ask::Plan(_)), _) => "Plan ready".to_string(),
                (None, _) => format!("Approval · {age}"),
            },
            Tone::Clay,
            session.detail.clone(),
            Group::NeedsYou,
        ),
        SessionState::Working => (
            match &session.detail {
                _ if session.command => format!("Running · {age}"),
                _ if !session.mid_turn && session.background > 0 => {
                    format!("{} in background · {age}", session.background)
                }
                _ if !session.mid_turn => "Waiting on helpers".to_string(),
                Some(detail) => detail.clone(),
                None => format!("Working · {age}"),
            },
            if session.mid_turn || session.command {
                Tone::Green
            } else {
                Tone::Background
            },
            None,
            Group::Working,
        ),
        SessionState::Finished
            if session.stopped || session.run.as_ref().is_some_and(|run| run.stopped) =>
        {
            (
                format!("Stopped · {ago}"),
                Tone::Stopped,
                None,
                Group::Finished,
            )
        }
        SessionState::Finished => (
            ago,
            if session.unseen {
                Tone::Fresh
            } else {
                Tone::Grey
            },
            None,
            Group::Finished,
        ),
    };
    let always = session
        .guard
        .as_ref()
        .filter(|note| note.rule != Rule::TouchId && note.lane != Some(Lane::CantUndo))
        .filter(|_| session.ask.is_none())
        .and_then(|note| note.always.clone());
    let plan = (!session.plan.is_empty()).then(|| {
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
    });
    RowView {
        id: session.id.clone(),
        group,
        quiet: quiet(session, plan.as_ref(), true),
        short: false,
        name: session.project.clone(),
        title,
        model: session.model.as_deref().map(model_name),
        context: session
            .context
            .map(|(used, window)| context_left(used, window)),
        status,
        tone,
        detail,
        open_label: session.host.as_deref().map(open_label),
        request: session.request,
        compact: session.state == SessionState::Finished && session.run.is_none(),
        ask: session.ask.clone(),
        run: session.run.as_ref().map(|run| RunView {
            running: run.ended.is_none(),
            stopped: run.stopped,
            branch: run.branch.clone(),
        }),
        covers: always
            .as_ref()
            .filter(|_| session.covers > 0)
            .map(|rule| match session.covers {
                1 => format!("Always would also allow 1 other waiting request: {rule}"),
                n => format!("Always would also allow {n} other waiting requests: {rule}"),
            }),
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
        always,
        approval: session.approval.map(|left| ApprovalView {
            left: if left.as_secs() < 60 {
                "under a minute left".into()
            } else {
                format!("{} min left", left.as_secs().div_ceil(60))
            },
            fraction: (left.as_secs_f64() / APPROVAL_WAIT.as_secs_f64()).clamp(0.0, 1.0),
            seconds: left.as_secs_f64(),
        }),
        plan,
        trail: session
            .trail
            .iter()
            .map(|step| {
                let age = step_age(step.age);
                Step {
                    state: step.state,
                    tool: step.tool.clone(),
                    argument: step.argument.clone().unwrap_or_default(),
                    age: match step.state {
                        StepState::Failed => format!("Failed · {age}"),
                        StepState::Denied => format!("Denied · {age}"),
                        _ => age,
                    },
                }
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
        guarded: guard_lanes(&session.guarded),
        guarded_total: session.guarded.len(),
        mid_turn: session.mid_turn,
        wake: None,
        dimmed: false,
        pick: None,
    }
}

/// The quiet third line: what's going on beside the main agent, and what
/// let its calls through. Each piece explains itself on hover.
fn quiet(session: &SessionRow, plan: Option<&PlanView>, trace: bool) -> Vec<Quiet> {
    let mut parts = Vec::new();
    let mut add = |text: String, hint: &str, bar: Option<f64>| {
        parts.push(Quiet {
            text,
            hint: hint.to_string(),
            bar,
            lines: None,
        });
    };
    if let Some(run) = &session.run {
        let mode = crate::dispatch::MODES
            .iter()
            .find(|(_, id, _)| *id == run.mode)
            .map_or("", |(label, _, _)| label);
        let mut text = "Started from Peal".to_string();
        if !mode.is_empty() {
            text += &format!(" · {mode}");
        }
        if run.branch.is_some() {
            text += " · in a worktree";
        }
        add(
            text,
            "A headless session you started with + New. Its buttons stop it, or carry it on in Terminal or VS Code.",
            None,
        );
    }
    if let Some(plan) = plan {
        add(
            format!("Tasks {}", plan.progress),
            "Tasks on its list that are done. Open the row to see them.",
            Some(plan.fraction),
        );
    }
    match session.subagents {
        0 => {}
        1 => add(
            "1 helper".into(),
            "A subagent it started, working beside it. Open the row to see what it's on.",
            None,
        ),
        n => add(
            format!("{n} helpers"),
            "Subagents it started, working beside it. Open the row to see what each is on.",
            None,
        ),
    }
    // Once the turn is over, the status says it.
    if session.background > 0 && session.mid_turn {
        add(
            format!("{} in background", session.background),
            "Commands, monitors or workflows it left running. It counts as working until they end.",
            None,
        );
    }
    if trace && !session.guarded.is_empty() {
        add(
            format!("Guard allowed {}", session.guarded.len()),
            "Calls Guard answered by itself this turn, from a lane set to Allow. Open the row for the list.",
            None,
        );
    }
    if let Some(note) = &session.allowed {
        let mut chars = note.chars();
        let text: String = chars
            .next()
            .map(|c| c.to_uppercase().chain(chars).collect())
            .unwrap_or_default();
        add(
            text,
            "What let its last call through without asking you: a saved rule, or Allow all.",
            None,
        );
    }
    if session.changed != (0, 0) {
        let (added, removed) = session.changed;
        parts.push(Quiet {
            text: format!("{added} lines added, {removed} removed"),
            hint: "Lines its edits added and removed since your last prompt. What shell commands change isn't counted.".into(),
            bar: None,
            lines: Some(session.changed),
        });
    }
    // Last, since it's the one that can run long.
    if let Some((task, _)) = plan
        .filter(|_| session.mid_turn)
        .and_then(|plan| plan.steps.iter().find(|(_, s)| *s == TodoState::Doing))
    {
        parts.push(Quiet {
            text: task.clone(),
            hint: "The task it's on now.".into(),
            bar: None,
            lines: None,
        });
    }
    parts
}

/// Guard's calls this turn by lane, newest first, a repeat counted once:
/// `Builds`, `rails test ×2`.
pub fn guard_lanes(guarded: &[(Lane, String)]) -> Vec<(String, String)> {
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
    lanes
        .into_iter()
        .map(|(lane, calls)| {
            let calls: Vec<String> = calls
                .into_iter()
                .map(|(call, n)| match n {
                    1 => call.to_string(),
                    n => format!("{call} ×{n}"),
                })
                .collect();
            (lane.label().to_string(), calls.join(", "))
        })
        .collect()
}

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
        crate::desktop::BUNDLE_ID => "Open in Claude",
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

/// The keep awake chip: how long, as short as it reads.
pub fn awake_chip(awake: &AwakeRow) -> String {
    match awake {
        AwakeRow::Left { .. } => awake_short(awake).unwrap_or_default(),
        AwakeRow::Session(_, name) => {
            format!("Until {}", name.split(" · ").next().unwrap_or(name))
        }
        AwakeRow::Sessions => "Until all done".into(),
        AwakeRow::Always => "On".into(),
    }
}

/// The drawer's quiet status line, beside its title.
pub fn awake_status(awake: &AwakeRow, clock: crate::usage::Clock) -> String {
    match awake {
        AwakeRow::Left { left, .. } => format!(
            "On · until {}",
            crate::usage::time_of_day(clock.now + left.as_secs() as i64, clock)
        ),
        AwakeRow::Session(_, name) => format!(
            "On · until {} is done",
            name.split(" · ").next().unwrap_or(name)
        ),
        AwakeRow::Sessions => "On · until every session is done".into(),
        AwakeRow::Always => "On · no end".into(),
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
        // 18:00 UTC in a zone an hour ahead.
        let clock = crate::usage::Clock {
            now: 1_796_493_600,
            offset: |_| 3600,
        };
        assert_eq!(
            awake_status(
                &AwakeRow::Left {
                    left: Duration::from_secs(6000),
                    of: Duration::from_secs(7200),
                },
                clock
            ),
            "On · until 20:40"
        );
        assert_eq!(
            awake_status(&AwakeRow::Session("a".into(), "peal · Notch".into()), clock),
            "On · until peal is done"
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
            in_app: false,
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
            mid_turn: state == SessionState::Working,
            changed: (0, 0),
            stopped: false,
            unseen: false,
            guarded: Vec::new(),
            approval: None,
            request: None,
            waits: 1,
            guard: None,
            command: false,
            tty: None,
        }
    }

    #[test]
    fn waiting_row_is_clay_and_shows_what_it_waits_on() {
        let row = row(&session(SessionState::Waiting, 130));
        assert_eq!(row.name, "peal");
        assert_eq!(row.title, "Notch design");
        assert_eq!(row.model.as_deref(), Some("Opus 5.5"));
        assert!(row.quiet.is_empty());
        assert_eq!(row.group, Group::NeedsYou);
        assert_eq!(row.status, "Approval · 2 min");
        assert_eq!(row.tone, Tone::Clay);
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
        assert_eq!(row.open_label, Some("Open in VS Code"));
    }

    #[test]
    fn a_terminal_command_reads_as_running() {
        let mut s = session(SessionState::Working, 130);
        s.command = true;
        s.mid_turn = false;
        s.title = Some("cargo build --release".into());
        let row = row(&s);
        assert_eq!(row.status, "Running · 2 min");
        assert_eq!(row.title, "cargo build --release");
        assert_eq!((row.group, row.tone), (Group::Working, Tone::Green));
        assert!(!row.expandable());
    }

    #[test]
    fn several_requests_in_one_session_are_counted() {
        let mut s = session(SessionState::Waiting, 130);
        s.waits = 2;
        assert_eq!(row(&s).status, "2 requests · 2 min");
    }

    #[test]
    fn working_row_names_the_tool_without_a_detail_box() {
        let row = row(&session(SessionState::Working, 400));
        assert_eq!(row.status, "Bash: git push");
        assert_eq!(row.tone, Tone::Green);
        assert_eq!(row.detail, None);
    }

    #[test]
    fn a_turn_that_is_over_says_what_it_left_running() {
        let mut s = session(SessionState::Working, 130);
        s.mid_turn = false;
        s.subagents = 1;
        assert_eq!(row(&s).status, "Waiting on helpers");
        s.background = 1;
        assert_eq!(row(&s).status, "1 in background · 2 min");
        assert_eq!(row(&s).tone, Tone::Background);
    }

    #[test]
    fn finished_rows_tell_new_seen_and_stopped_apart() {
        let mut s = session(SessionState::Finished, 130);
        assert_eq!(row(&s).tone, Tone::Grey);
        s.unseen = true;
        assert_eq!(row(&s).tone, Tone::Fresh);
        s.stopped = true;
        assert_eq!(row(&s).tone, Tone::Stopped);
        assert_eq!(row(&s).status, "Stopped · 2 min ago");
    }

    #[test]
    fn lines_changed_end_the_quiet_line() {
        let mut s = session(SessionState::Finished, 0);
        s.subagents = 1;
        s.changed = (128, 41);
        let last = row(&s).quiet.pop().unwrap();
        assert_eq!(last.lines, Some((128, 41)));
        assert_eq!(last.text, "128 lines added, 41 removed");
    }

    #[test]
    fn finished_row_says_how_long_ago() {
        assert_eq!(
            row(&session(SessionState::Finished, 240)).status,
            "4 min ago"
        );
        assert_eq!(row(&session(SessionState::Finished, 5)).status, "just now");
    }

    #[test]
    fn untitled_session_and_unknown_host() {
        let mut s = session(SessionState::Working, 0);
        s.title = None;
        s.host = Some("com.example.Term".into());
        let row = row(&s);
        assert_eq!(row.title, "a");
        assert_eq!(row.open_label, Some("Open"));
        s.host = Some("com.anthropic.claudefordesktop".into());
        assert_eq!(self::row(&s).open_label, Some("Open in Claude"));
    }

    #[test]
    fn helpers_background_and_guard_share_the_quiet_line() {
        let texts =
            |s: &SessionRow| -> Vec<String> { row(s).quiet.into_iter().map(|q| q.text).collect() };
        let mut s = session(SessionState::Working, 0);
        s.subagents = 1;
        assert_eq!(texts(&s), ["1 helper"]);
        s.subagents = 2;
        s.background = 1;
        s.guarded = vec![(Lane::Looks, "ls".into()); 4];
        assert_eq!(
            texts(&s),
            ["2 helpers", "1 in background", "Guard allowed 4"]
        );
        s.allowed = Some("allowed by Bash(npm test:*)".into());
        assert_eq!(texts(&s).last().unwrap(), "Allowed by Bash(npm test:*)");
        assert!(row(&s).quiet.iter().all(|q| !q.hint.is_empty()));
    }

    #[test]
    fn voiceover_reads_a_row_as_one_sentence() {
        let mut s = session(SessionState::Working, 0);
        s.subagents = 2;
        s.background = 1;
        let r = row(&s);
        assert_eq!(
            r.spoken(),
            format!(
                "{}. {}. Working. {}. 2 helpers, 1 in background",
                r.name, r.title, r.status
            )
        );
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
            sessions: vec![session(SessionState::Working, 0); PanelConfig::default().rows + 2],
            music: None,
            ..Default::default()
        };
        let v = view(&model, Shown::default());
        assert_eq!(v.rows.len(), PanelConfig::default().rows);
        assert_eq!(v.more_working, 2);
        assert!(v.rows.iter().all(|r| r.short));
        let all = view(
            &model,
            Shown {
                all: true,
                ..Default::default()
            },
        );
        assert_eq!(
            (all.rows.len(), all.more_working),
            (PanelConfig::default().rows + 2, 0)
        );
    }

    #[test]
    fn finished_sessions_get_compact_rows_after_the_full_ones() {
        let mut sessions = vec![session(SessionState::Working, 0); PanelConfig::default().rows + 1];
        sessions.extend(vec![
            session(SessionState::Finished, 60);
            PanelConfig::default().finished_rows + 2
        ]);
        let model = PanelModel {
            sessions,
            music: None,
            ..Default::default()
        };
        let v = view(&model, Shown::default());
        assert_eq!(
            v.rows.len(),
            PanelConfig::default().rows + PanelConfig::default().finished_rows
        );
        assert!(
            v.rows[..PanelConfig::default().rows]
                .iter()
                .all(|r| !r.compact)
        );
        assert!(
            v.rows[PanelConfig::default().rows..]
                .iter()
                .all(|r| r.compact)
        );
        assert_eq!((v.more_working, v.more_finished), (1, 2));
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
        let at = |tab, selected| Shown {
            tab,
            selected,
            ..Default::default()
        };
        assert_eq!(
            view(&model, at(Tab::Sessions, Some("held"))).selected,
            Some(1)
        );
        assert_eq!(view(&model, at(Tab::Music, Some("held"))).selected, None);
        assert_eq!(first_selection(&PanelModel::default()), None);
        let rows = ["plain", "held"];
        assert_eq!(step(&rows, "plain", false).as_deref(), Some("held"));
        assert_eq!(step(&rows, "held", false).as_deref(), Some("held"));
        assert_eq!(step(&rows, "plain", true).as_deref(), Some("plain"));
        assert_eq!(step(&rows, "gone", true), None);
        // The rest ran past the canvas: Return must not answer what the
        // arrows can't show.
        assert_eq!(step(&rows[..1], "plain", false).as_deref(), Some("plain"));
        assert_eq!(step(&[], "plain", false), None);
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
        let at = |selected| Shown {
            selected,
            ..Default::default()
        };
        assert_eq!(view(&both, at(Some("ls"))).selected, Some(0));
        // `ls` was answered in the terminal: nothing is selected, rather
        // than `rm` sliding up under the keyboard.
        let only_rm = PanelModel {
            sessions: vec![rm],
            music: None,
            ..Default::default()
        };
        assert_eq!(view(&only_rm, at(Some("ls"))).selected, None);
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
                state: StepState::Running,
            },
            crate::store::TrailStep {
                tool: "Edit".into(),
                argument: Some("total.ts".into()),
                age: Duration::from_secs(130),
                state: StepState::Failed,
            },
        ];
        let other = with_id("b", session(SessionState::Working, 0));
        let model = PanelModel {
            sessions: vec![s, other],
            ..Default::default()
        };
        let opened = |id| Shown {
            expanded: Some(id),
            ..Default::default()
        };
        let v = view(&model, opened("a"));
        let plan = v.rows[0].plan.as_ref().unwrap();
        assert_eq!(plan.progress, "2 of 5");
        assert!((plan.fraction - 0.4).abs() < 1e-9);
        assert_eq!(
            v.rows[0].trail,
            vec![
                Step {
                    state: StepState::Running,
                    tool: "Bash".into(),
                    argument: "npm test".into(),
                    age: "now".into(),
                },
                Step {
                    state: StepState::Failed,
                    tool: "Edit".into(),
                    argument: "total.ts".into(),
                    age: "Failed · 2 min".into(),
                },
            ]
        );
        assert!(v.rows[0].expanded);
        // Nothing to show: the click opens the session instead.
        assert!(!v.rows[1].expandable());
        assert!(!view(&model, opened("b")).rows[1].expanded);
        assert_eq!(
            v.rows[0].quiet[0],
            Quiet {
                text: "Tasks 2 of 5".into(),
                hint: "Tasks on its list that are done. Open the row to see them.".into(),
                bar: Some(0.4),
                lines: None,
            }
        );
        assert_eq!(v.rows[0].quiet.last().unwrap().text, "Fix it");
        let mut over = model.clone();
        over.sessions[0].mid_turn = false;
        assert_eq!(view(&over, opened("a")).rows[0].quiet.len(), 1);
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
            guard_lanes(&guarded),
            [
                ("Looks".to_string(), "ls src ×2, git status".to_string()),
                ("Builds".to_string(), "npm test".to_string()),
            ]
        );
        assert!(guard_lanes(&[]).is_empty());
    }
}
