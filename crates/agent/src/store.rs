//! Everything live, reduced to what the notch shows. Pure: no AppKit, and
//! time is passed in, so every state in the brief is a unit test.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use peal_proto::{APPROVAL_WAIT, CommandStarted};

use crate::claude::{Activity, Ask, Call, Hold, StepState, Subagent, TodoState};
use crate::config::Rule;
use crate::dispatch::Run;
use crate::guard::Lane;

/// A working session that has gone quiet this long is assumed dead (a crash
/// skips `SessionEnd`), so it stops counting as working.
const WORKING_STALE: Duration = Duration::from_secs(10 * 60);
/// Waiting stays until answered, but not forever: a session closed while it
/// waited would otherwise hold the clay wing for good.
const WAITING_STALE: Duration = Duration::from_secs(60 * 60);
/// Finished sessions clear themselves after this long.
const FINISHED_STALE: Duration = Duration::from_secs(10 * 60);
/// A background task sends no hooks while it runs, only the turn that reads
/// its result does; a session quiet this long is assumed to have died with
/// its task.
const BACKGROUND_STALE: Duration = Duration::from_secs(60 * 60);
/// One agent's calls that arrive this close together were made at once. Any
/// later one means it moved on: refusing the first in the editor and Claude
/// thinking of the next take longer.
const AT_ONCE: Duration = Duration::from_secs(2);
/// Calls a session is remembered to be in, at most.
const OPEN_CALLS: usize = 64;
/// A paused track stays in the notch this long, then leaves it and the panel.
const PAUSED_STALE: Duration = Duration::from_secs(5 * 60);
/// Async hooks can land after `SessionEnd`; for this long they don't bring
/// the session back.
const ENDED_FOR: Duration = Duration::from_secs(10 * 60);
/// A finished session says "1 done" in the wing this long, or until the
/// panel is opened. The row stays in the panel until `FINISHED_STALE`.
const DONE_SHOWN: Duration = Duration::from_secs(2 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Working,
    Waiting,
    Finished,
}

/// One hook event, as the store needs it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionEvent {
    pub id: String,
    /// Where the session was started; see [`crate::claude::session_folder`].
    pub folder: String,
    pub host: Option<String>,
    /// Started from the VS Code extension's panel, not a terminal.
    pub in_extension: bool,
    /// Only worked out for the events where it can change; `None` keeps the
    /// last one.
    pub title: Option<String>,
    /// What it's doing or waiting on, such as `Bash: npm test`.
    pub detail: Option<String>,
    pub hold: Hold,
    /// The tool call the event is about, if any.
    pub call: Option<Call>,
    /// `None` keeps the last one.
    pub model: Option<String>,
    /// Tokens in the main agent's context at its latest reply, and the
    /// window it compacts at; `None` keeps the last.
    pub context: Option<(u64, u64)>,
    pub subagent: Option<Subagent>,
    /// A subagent's type, and the call it's starting, from its own events.
    pub helper_kind: Option<String>,
    pub helper_call: Option<String>,
    /// A question or plan the notch can answer.
    pub ask: Option<Ask>,
    /// Background tasks still running, from the events that list them;
    /// `None` keeps the last count.
    pub background: Option<usize>,
    /// For a permission request: what Guard made of it.
    pub guard: Option<GuardNote>,
    /// The idle prompt, sent a minute after a turn ends, and after an
    /// interrupt, which skips `Stop`.
    pub idle_prompt: bool,
    /// You sent a prompt: a new turn, even if the last was interrupted
    /// without a `Stop`.
    pub prompt: bool,
    /// A tool the main agent started, and what on, for the trail.
    pub step: Option<(String, Option<String>)>,
    /// The call the event is about, as Claude Code numbers it.
    pub tool_use: Option<String>,
    /// How the call it ends went.
    pub outcome: Option<(String, StepState)>,
    /// Lines an edit added and removed, a subagent's included.
    pub changed: Option<(usize, usize)>,
    /// Its to-do list or task list, when it changed.
    pub plan: Option<Vec<(String, TodoState)>>,
}

/// How many of a session's calls its trail keeps.
const TRAIL: usize = 5;

#[derive(Debug, Clone, PartialEq)]
struct Step {
    id: Option<String>,
    tool: String,
    argument: Option<String>,
    at: Instant,
    state: StepState,
}

/// A step of the trail, as the panel shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct TrailStep {
    pub tool: String,
    pub argument: Option<String>,
    pub age: Duration,
    pub state: StepState,
}

/// Guard's lane for a request (`None` when it can't tell), what running it
/// would lose, and what Allow does for it.
#[derive(Debug, Clone, PartialEq)]
pub struct GuardNote {
    pub lane: Option<Lane>,
    pub loses: Option<String>,
    pub rule: Rule,
    /// What Allow always would stop asking about, when Claude Code offers it.
    pub always: Option<String>,
}

/// What any event can say about a session, whatever it does to its state.
struct Heard {
    model: Option<String>,
    subagent: Option<Subagent>,
    background: Option<usize>,
    context: Option<(u64, u64)>,
    helper_kind: Option<String>,
    helper_call: Option<String>,
}

/// A running subagent: its type, the call it's on, when it appeared (its
/// place in the list), when its call began, and when it was last heard from.
#[derive(Debug, Clone, PartialEq)]
struct Helper {
    kind: Option<String>,
    call: Option<String>,
    born: Instant,
    started: Instant,
    heard: Instant,
}

/// A helper as its session's row lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct HelperRow {
    pub kind: String,
    pub call: Option<String>,
    /// Since its current call started, or since it started.
    pub age: Duration,
}

impl SessionEvent {
    fn heard(&mut self) -> Heard {
        Heard {
            model: self.model.take(),
            subagent: self.subagent.take(),
            background: self.background.take(),
            context: self.context.take(),
            helper_kind: self.helper_kind.take(),
            helper_call: self.helper_call.take(),
        }
    }

    /// Whether this event means a call the session waits on was answered.
    /// `began` is when the event's own call did. `turn_over` is a turn that
    /// ended by itself: background subagents go on, and so do their waits.
    fn releases(&self, wait: &Wait, began: Instant, turn_over: bool) -> bool {
        let Some(waiting_on) = &wait.call else {
            return true;
        };
        let at_once = began.saturating_duration_since(wait.since) < AT_ONCE;
        match self.hold {
            // An agent asking again has its old answer, unless it made both
            // calls at once; another agent's request waits beside it.
            Hold::Request { .. } => self.call.as_ref().is_none_or(|call| {
                call.agent == waiting_on.agent && (call.same(waiting_on) || !at_once)
            }),
            Hold::Release => !turn_over || waiting_on.agent.is_none(),
            Hold::Reminder => false,
            Hold::ToolStart => self.call.as_ref().is_some_and(|call| {
                call.agent == waiting_on.agent && !call.same(waiting_on) && !at_once
            }),
            Hold::ToolEnd => match (&self.tool_use, &wait.tool_use) {
                (Some(ended), Some(waiting)) => ended == waiting,
                _ => self.call.as_ref().is_some_and(|call| call.same(waiting_on)),
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Session {
    folder: String,
    host: Option<String>,
    in_extension: bool,
    title: Option<String>,
    detail: Option<String>,
    state: SessionState,
    /// When it entered its current state, for "waiting 2 min".
    since: Instant,
    last_event: Instant,
    /// What a waiting session waits on, oldest first. Subagents run in
    /// parallel, so several agents can each wait on a call at once.
    waits: Vec<Wait>,
    model: Option<String>,
    /// Running subagents, by ID.
    subagents: HashMap<String, Helper>,
    /// Background tasks running, as the last `Stop` or `SubagentStop` listed
    /// them.
    background: usize,
    context: Option<(u64, u64)>,
    /// What let it go on without its own click, such as `allowed by npm
    /// test:*`, and when.
    allowed: Option<(String, Instant)>,
    /// The main agent's latest calls, newest first.
    trail: VecDeque<Step>,
    plan: Vec<(String, TodoState)>,
    /// What Guard allowed this turn by itself, oldest first.
    guarded: Vec<(Lane, String)>,
    /// Lines added and removed since your last prompt.
    changed: (usize, usize),
    /// The turn ended because you interrupted it.
    stopped: bool,
    /// Calls started and not yet ended, by every agent.
    open: Vec<Open>,
    /// The main agent's turn is over, and only a background subagent waits.
    turn_over: bool,
}

/// A call between its `PreToolUse` and its `PostToolUse`.
#[derive(Debug, Clone, PartialEq)]
struct Open {
    call: Call,
    id: Option<String>,
    at: Instant,
}

impl Session {
    /// Nothing waits any more: the main agent goes on, or, with its turn
    /// over, only its subagents do.
    fn carry_on(&mut self, now: Instant) {
        self.state = if self.turn_over {
            SessionState::Finished
        } else {
            SessionState::Working
        };
        self.turn_over = false;
        self.since = now;
    }

    /// Follows which calls are running, and which of them each wait is for.
    fn track(&mut self, hold: Hold, call: Option<Call>, id: Option<String>, now: Instant) {
        let Some(call) = call else { return };
        match hold {
            Hold::ToolStart => {
                if let Some(wait) = self.waits.iter_mut().find(|wait| {
                    wait.tool_use.is_none() && wait.call.as_ref().is_some_and(|w| w.same(&call))
                }) {
                    wait.tool_use = id.clone();
                }
                self.open.push(Open { call, id, at: now });
                if self.open.len() > OPEN_CALLS {
                    self.open.remove(0);
                }
            }
            Hold::ToolEnd => {
                let ended = self
                    .open
                    .iter()
                    .position(|open| id.is_some() && open.id == id)
                    .or_else(|| self.open.iter().position(|open| open.call.same(&call)));
                if let Some(at) = ended {
                    self.open.remove(at);
                }
            }
            _ => {}
        }
    }

    /// The running call a new request is for: the latest like it that no
    /// other wait has.
    fn opened(&self, call: &Call) -> Option<&Open> {
        self.open.iter().rev().find(|open| {
            open.call.same(call)
                && !self
                    .waits
                    .iter()
                    .any(|wait| wait.tool_use.is_some() && wait.tool_use == open.id)
        })
    }

    fn hear(&mut self, heard: Heard, now: Instant) {
        self.model = heard.model.or(self.model.take());
        self.background = heard.background.unwrap_or(self.background);
        self.context = heard.context.or(self.context);
        match heard.subagent {
            Some(Subagent::Running(id)) => {
                let helper = self.subagents.entry(id).or_insert(Helper {
                    kind: None,
                    call: None,
                    born: now,
                    started: now,
                    heard: now,
                });
                helper.heard = now;
                if heard.helper_kind.is_some() {
                    helper.kind = heard.helper_kind;
                }
                if heard.helper_call.is_some() {
                    helper.call = heard.helper_call;
                    helper.started = now;
                }
            }
            Some(Subagent::Stopped(id)) => {
                self.subagents.remove(&id);
            }
            None => {}
        }
    }

    /// A finished turn with a background subagent or task still running is
    /// working.
    fn shown_state(&self, now: Instant) -> SessionState {
        match self.state {
            SessionState::Finished if self.subagents(now) > 0 || self.background > 0 => {
                SessionState::Working
            }
            state => state,
        }
    }

    fn stale_after(&self) -> Duration {
        match self.state {
            // A long build sends nothing until it ends.
            SessionState::Working | SessionState::Finished if !self.open.is_empty() => {
                BACKGROUND_STALE
            }
            SessionState::Finished if self.background > 0 => BACKGROUND_STALE,
            state => stale_after(state),
        }
    }

    /// A subagent that crashed never sends SubagentStop; one quiet this long
    /// is assumed gone, as a working session is.
    fn subagents(&self, now: Instant) -> usize {
        self.helpers(now).count()
    }

    fn helpers(&self, now: Instant) -> impl Iterator<Item = &Helper> {
        self.subagents
            .iter()
            .filter(move |(id, helper)| {
                let in_a_call = self
                    .open
                    .iter()
                    .any(|open| open.call.agent.as_ref() == Some(id));
                let limit = if in_a_call {
                    BACKGROUND_STALE
                } else {
                    WORKING_STALE
                };
                now.duration_since(helper.heard) < limit
            })
            .map(|(_, helper)| helper)
    }

    /// The wait the row shows and Allow answers: the oldest the notch can
    /// still answer, else the oldest.
    fn front(&self, now: Instant) -> Option<&Wait> {
        self.waits
            .iter()
            .find(|wait| wait.approval_left(now).is_some())
            .or(self.waits.first())
    }

    fn wait(&self, request: u64) -> Option<&Wait> {
        self.waits.iter().find(|wait| wait.request == request)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Wait {
    call: Option<Call>,
    detail: Option<String>,
    guard: Option<GuardNote>,
    ask: Option<Ask>,
    /// Until when the notch can answer it.
    approval: Option<Instant>,
    /// A new request is a new decision: an answer meant for an old one
    /// mustn't reach it.
    request: u64,
    since: Instant,
    /// The call's `tool_use_id`, from its `PreToolUse`: the request itself
    /// carries none.
    tool_use: Option<String>,
}

impl Wait {
    fn approval_left(&self, now: Instant) -> Option<Duration> {
        self.approval
            .filter(|deadline| *deadline > now)
            .map(|deadline| deadline - now)
    }
}

/// A row in the open panel's Claude tab.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionRow {
    pub id: String,
    pub project: String,
    pub title: Option<String>,
    pub detail: Option<String>,
    pub state: SessionState,
    pub age: Duration,
    pub host: Option<String>,
    pub in_extension: bool,
    pub folder: String,
    /// As the API names it, such as `claude-opus-5-5`.
    pub model: Option<String>,
    pub subagents: usize,
    /// Background tasks, such as a shell command or a monitor, still running.
    pub background: usize,
    /// Tokens in the main agent's context at its latest reply, and the
    /// window it compacts at.
    pub context: Option<(u64, u64)>,
    /// How long Allow and Deny still work from the notch.
    pub approval: Option<Duration>,
    /// The request Allow and Deny would answer.
    pub request: Option<u64>,
    /// Calls waiting, this one included.
    pub waits: usize,
    pub guard: Option<GuardNote>,
    /// The question or plan Allow and Deny would answer.
    pub ask: Option<Ask>,
    /// Other waiting requests in the project that Allow always's rule would
    /// also allow.
    pub covers: usize,
    /// What let this session go on without its own click, lately.
    pub allowed: Option<String>,
    /// The main agent's latest calls, newest first.
    pub trail: Vec<TrailStep>,
    /// Its to-do list, empty when it keeps none.
    pub plan: Vec<(String, TodoState)>,
    /// Started from the notch: the run it is.
    pub run: Option<Run>,
    /// Its running subagents, oldest first.
    pub helpers: Vec<HelperRow>,
    /// The main agent is in a turn: not finished with only background work
    /// left, which `state` still shows as working.
    pub mid_turn: bool,
    /// What Guard allowed this turn by itself, oldest first.
    pub guarded: Vec<(Lane, String)>,
    /// Lines added and removed since your last prompt.
    pub changed: (usize, usize),
    /// You interrupted its last turn.
    pub stopped: bool,
    /// Finished since the panel was last open.
    pub unseen: bool,
    /// Not a session but a terminal command, under `peal run`.
    pub command: bool,
    /// That command's terminal.
    pub tty: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<Duration>,
    /// Where playback was when Spotify last said so.
    pub position: Duration,
    pub playing: bool,
}

impl Track {
    /// Where playback is `since` after `position` was true.
    pub fn play_on(&mut self, since: Duration) {
        if self.playing {
            self.position += since;
            if let Some(duration) = self.duration {
                self.position = self.position.min(duration);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Music {
    track: Track,
    reported_at: Instant,
    art: Option<PathBuf>,
}

impl Music {
    fn visible(&self, now: Instant) -> bool {
        self.track.playing || now.duration_since(self.reported_at) < PAUSED_STALE
    }
}

/// The open panel's Music tab.
#[derive(Debug, Clone, PartialEq)]
pub struct MusicRow {
    pub track: Track,
    pub art: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Left {
    /// Album art, with the meter in the right wing.
    Art(Option<PathBuf>),
    /// Album art with the meter beside it: Claude has the right wing.
    ArtAndMeter {
        art: Option<PathBuf>,
        playing: bool,
    },
    Claude {
        needs_you: bool,
    },
    /// Keep awake's steaming cup, when nothing else has the wings.
    Awake,
    /// A moon in place of Claude's mark while wake me holds everything
    /// else back.
    Asleep,
    /// The shelf's tray and how many items are in transit. The notch adds
    /// it: only it holds the shelf.
    Shelf(usize),
    /// A terminal command under `peal run`.
    Command,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    Meter,
    /// The meter, still: the track is paused.
    Paused,
    Claude(Status),
    /// Keep awake's minutes left; `None` when it has no end.
    Awake(Option<u64>),
    /// Minutes a terminal command has run.
    Command(u64),
    /// Nothing: only the left wing has something to say.
    Empty,
}

/// What Claude's wing counts. `done` is only counted when nothing is waiting
/// or working, since those matter more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    pub waiting: usize,
    pub working: usize,
    pub done: usize,
}

impl Status {
    fn any(self) -> bool {
        self.waiting + self.working + self.done > 0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum NotchModel {
    Idle,
    Wings { left: Left, right: Right },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PanelModel {
    pub sessions: Vec<SessionRow>,
    pub music: Option<MusicRow>,
    pub awake: Option<AwakeRow>,
    pub lid: Lid,
    /// Whether Peal may switch lid-closed sleep without asking.
    pub lid_ready: bool,
    pub power: Power,
    /// Dispatched runs, newest first.
    pub runs: Vec<Run>,
    /// Sessions waiting on the same call, which one Allow can answer.
    pub alike: Option<Alike>,
    /// The account's usage, set by the owner: it runs on the wall clock.
    pub usage: Option<crate::usage::UsageView>,
    /// The session whose news alone comes through, by ID and name, and
    /// how many arrivals have waited meanwhile.
    pub wake: Option<(String, String, usize)>,
}

/// Two or more sessions waiting on the same tool with the same input.
#[derive(Debug, Clone, PartialEq)]
pub struct Alike {
    pub tool: String,
    /// What Allow would approve, as each row shows it.
    pub detail: String,
    /// Each session and the request Allow would answer, in row order.
    pub members: Vec<(String, u64)>,
    /// Each folder they run in, by its project's name, and how many of
    /// them run there, in row order.
    pub folders: Vec<(String, usize)>,
}

/// Whether keep awake holds with the lid closed too. macOS sleeps on a
/// closed lid whatever a power assertion says, so this is `pmset
/// disablesleep`, the setting that outlives Peal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lid {
    #[default]
    Off,
    /// Until the charger comes out, so a laptop closed into a bag still
    /// sleeps.
    Charger,
    Battery,
}

/// The battery as macOS last reported it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Power {
    pub on_battery: bool,
    /// None on a Mac without one.
    pub percent: Option<u8>,
}

/// How long the Mac is kept from sleeping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeepAwake {
    For {
        until: Instant,
        length: Duration,
    },
    /// Until it's switched off.
    Always,
    /// While this session works, waits or has background work.
    Session(String),
    /// While any session does.
    Sessions,
}

/// Keep awake as it's saved, so a restart, an update's included, doesn't
/// end it. Only what doesn't hang on the sessions: they start over empty.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedAwake {
    /// Seconds since 1970; none is until switched off.
    until: Option<u64>,
    length: u64,
    lid: Lid,
}

/// Keep awake as the toolbar shows it.
#[derive(Debug, Clone, PartialEq)]
pub enum AwakeRow {
    Left {
        left: Duration,
        of: Duration,
    },
    Always,
    /// The session's ID, and its name.
    Session(String, String),
    Sessions,
}

#[derive(Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
    /// Sessions that ended, and when.
    ended: HashMap<String, Instant>,
    music: Option<Music>,
    requests: u64,
    /// When the panel was last opened: sessions that finished before then
    /// have been seen, so the wing stops saying "done".
    seen: Option<Instant>,
    /// When the panel last closed.
    left: Option<Instant>,
    awake: Option<KeepAwake>,
    lid: Lid,
    lid_ready: bool,
    power: Power,
    /// Below this, on battery, the lid closing lets the Mac sleep again: a
    /// laptop that dies in a bag loses more than the session it was kept
    /// for. Settings' "Lid sleeps at"; 5% until it's set.
    lid_floor: Option<u8>,
    runs: Vec<Run>,
    /// Wake me: the session whose news alone comes through, and how many
    /// arrivals have been held back meanwhile.
    wake: Option<(String, usize)>,
    /// Commands under `peal run`, oldest first.
    commands: Vec<RunningCommand>,
}

/// A terminal command `peal run` started and is waiting on.
#[derive(Debug, Clone)]
struct RunningCommand {
    id: u64,
    what: CommandStarted,
    since: Instant,
}

impl Store {
    pub fn command_started(&mut self, id: u64, what: CommandStarted, now: Instant) {
        self.commands.push(RunningCommand {
            id,
            what,
            since: now,
        });
    }

    pub fn command_ended(&mut self, id: u64) {
        self.commands.retain(|command| command.id != id);
    }

    /// The new request the notch can answer, if the event made one.
    pub fn apply(&mut self, event: SessionEvent, activity: Activity, now: Instant) -> Option<u64> {
        let id = event.id.clone();
        let step = event.step.clone();
        let tool_use = event.tool_use.clone();
        let outcome = event.outcome.clone();
        let changed = event.changed;
        let prompt = event.prompt;
        let plan = event.plan.clone();
        let (hold, call) = (event.hold, event.call.clone());
        let held = self.apply_state(event, activity, now);
        if let Some(session) = self.sessions.get_mut(&id) {
            // A call that was refused or cut short never reports its end.
            let turn_ends = prompt || matches!(activity, Activity::Finished | Activity::Stopped);
            let subagents = &session.subagents;
            session.open.retain(|open| match &open.call.agent {
                Some(agent) => subagents.contains_key(agent),
                None => !turn_ends,
            });
            session.track(hold, call, tool_use.clone(), now);
            if turn_ends {
                for step in &mut session.trail {
                    if step.state == StepState::Running {
                        step.state = StepState::Done;
                    }
                }
            }
            if prompt {
                session.changed = (0, 0);
            }
            if let Some((added, removed)) = changed {
                session.changed.0 += added;
                session.changed.1 += removed;
            }
            if let Some((ended, state)) = outcome
                && let Some(step) = session
                    .trail
                    .iter_mut()
                    .find(|step| step.id.as_ref() == Some(&ended))
            {
                step.state = state;
            }
            if let Some((tool, argument)) = step {
                session.trail.push_front(Step {
                    id: tool_use,
                    tool,
                    argument,
                    at: now,
                    state: StepState::Running,
                });
                session.trail.truncate(TRAIL);
            }
            if let Some(plan) = plan {
                session.plan = plan;
            }
            // A list that's all done belongs to the work before this prompt.
            if prompt && session.plan.iter().all(|(_, s)| *s == TodoState::Done) {
                session.plan.clear();
            }
        }
        held
    }

    fn apply_state(
        &mut self,
        mut event: SessionEvent,
        activity: Activity,
        now: Instant,
    ) -> Option<u64> {
        if event.id.is_empty() {
            return None;
        }
        let heard = event.heard();
        let state = match activity {
            // A dispatched run ends its session when it's done or stopped;
            // its row stays, finished, with its ways back in.
            Activity::Ended if self.runs.iter().any(|run| run.session == event.id) => {
                if let Some(session) = self.sessions.get_mut(&event.id) {
                    session.state = SessionState::Finished;
                    session.since = now;
                    session.last_event = now;
                    session.waits.clear();
                    session.subagents.clear();
                    session.open.clear();
                    session.background = 0;
                }
                return None;
            }
            Activity::Ended => {
                self.sessions.remove(&event.id);
                self.ended.insert(event.id, now);
                return None;
            }
            // A session that has just started (or resumed, or compacted)
            // isn't doing anything yet: it keeps whatever state it had.
            Activity::Started => {
                self.ended.remove(&event.id);
                if let Some(session) = self.sessions.get_mut(&event.id) {
                    session.last_event = now;
                    session.title = event.title.or(session.title.take());
                    session.hear(heard, now);
                }
                return None;
            }
            _ if self.ended.contains_key(&event.id) => return None,
            Activity::Subagent => {
                if let Some(session) = self.sessions.get_mut(&event.id) {
                    session.last_event = now;
                    // A subagent that has stopped waits on nothing.
                    if let Some(Subagent::Stopped(agent)) = &heard.subagent {
                        let before = session.waits.len();
                        session.waits.retain(|wait| {
                            wait.call.as_ref().and_then(|call| call.agent.as_ref()) != Some(agent)
                        });
                        if session.waits.len() < before && session.waits.is_empty() {
                            session.carry_on(now);
                        }
                    }
                    session.hear(heard, now);
                }
                return None;
            }
            Activity::Working => SessionState::Working,
            Activity::Waiting => SessionState::Waiting,
            Activity::Finished | Activity::Stopped => SessionState::Finished,
        };
        // A background subagent working after its turn ended: the session
        // shows as working while it runs, and finished again once it stops.
        if state == SessionState::Working
            && event.call.as_ref().is_some_and(|call| call.agent.is_some())
            && let Some(finished) = self
                .sessions
                .get_mut(&event.id)
                .filter(|s| s.state == SessionState::Finished)
        {
            finished.last_event = now;
            finished.hear(heard, now);
            return None;
        }
        // The hook of the call you cut short runs in the background, and can
        // land after the interrupt.
        if event.hold == Hold::ToolEnd
            && let Some(stopped) = self.sessions.get_mut(&event.id).filter(|s| s.stopped)
        {
            stopped.hear(heard, now);
            return None;
        }
        let approval = match event.hold {
            Hold::Request { answerable: true } => Some(now + APPROVAL_WAIT),
            _ => None,
        };
        let opened = event
            .call
            .as_ref()
            .and_then(|call| self.sessions.get(&event.id)?.opened(call))
            .map(|open| (open.id.clone(), open.at));
        let (tool_use, began) = opened.unwrap_or((None, now));
        if let Some(waiting) = self.sessions.get_mut(&event.id)
            && waiting.state == SessionState::Waiting
            && waiting.waits.iter().any(|wait| wait.call.is_some())
        {
            // The idle prompt alone ends a turn you interrupted, and its
            // subagents with it; after a Stop it only repeats that.
            let turn_over =
                activity == Activity::Finished && (!event.idle_prompt || waiting.turn_over);
            // Nor does your next prompt answer what a background one asks.
            let spares = turn_over || event.prompt && waiting.turn_over;
            waiting
                .waits
                .retain(|wait| !event.releases(wait, began, spares));
            if !waiting.waits.is_empty() {
                let mut held = None;
                // A question's own PreToolUse can land after its request.
                let repeats = event.hold == Hold::ToolStart
                    && event.call.as_ref().is_some_and(|call| {
                        waiting
                            .waits
                            .iter()
                            .any(|wait| wait.call.as_ref().is_some_and(|w| w.same(call)))
                    });
                if state == SessionState::Waiting && event.call.is_some() && !repeats {
                    self.requests += 1;
                    waiting.waits.push(Wait {
                        call: event.call,
                        detail: event.detail,
                        guard: event.guard,
                        ask: event.ask,
                        approval,
                        request: self.requests,
                        since: now,
                        tool_use,
                    });
                    held = approval.map(|_| self.requests);
                }
                waiting.turn_over = turn_over || waiting.turn_over && !event.prompt;
                waiting.last_event = now;
                waiting.title = event.title.or(waiting.title.take());
                waiting.hear(heard, now);
                return held;
            }
            // Answered in the editor, for a subagent whose session's own
            // turn is over.
            if waiting.turn_over
                && state == SessionState::Working
                && event.call.as_ref().is_some_and(|call| call.agent.is_some())
            {
                waiting.carry_on(now);
                waiting.last_event = now;
                waiting.hear(heard, now);
                return None;
            }
        }
        let mut previous = self.sessions.remove(&event.id);
        // A turn ends with Stop once its foreground subagents are done, so
        // any still running are background ones, and carry on. Only an
        // interrupt takes them with it; one that lives on is counted again
        // at its next call. Claude Code before 2.1.335 doesn't report one:
        // the idle prompt alone ends that turn, as it does one that failed.
        let interrupted = activity == Activity::Stopped
            || state == SessionState::Finished
                && event.idle_prompt
                && previous
                    .as_ref()
                    .is_some_and(|p| p.state != SessionState::Finished);
        let stopped = activity == Activity::Stopped
            || state == SessionState::Finished && previous.as_ref().is_some_and(|p| p.stopped);
        let changed = previous.as_ref().map_or((0, 0), |p| p.changed);
        let open = previous
            .as_mut()
            .map(|p| std::mem::take(&mut p.open))
            .unwrap_or_default();
        // A background subagent asking after its session's turn ended.
        let turn_over = state == SessionState::Waiting
            && event.call.as_ref().is_some_and(|call| call.agent.is_some())
            && previous
                .as_ref()
                .is_some_and(|p| p.turn_over || p.state == SessionState::Finished);
        if interrupted && let Some(previous) = previous.as_mut() {
            previous.subagents.clear();
        }
        let subagents = previous
            .as_mut()
            .map(|p| std::mem::take(&mut p.subagents))
            .unwrap_or_default();
        let model = previous.as_mut().and_then(|p| p.model.take());
        let background = previous.as_ref().map_or(0, |p| p.background);
        let context = previous.as_ref().and_then(|p| p.context);
        let allowed = previous.as_ref().and_then(|p| p.allowed.clone());
        let trail = previous
            .as_mut()
            .map(|p| std::mem::take(&mut p.trail))
            .unwrap_or_default();
        let plan = previous
            .as_mut()
            .map(|p| std::mem::take(&mut p.plan))
            .unwrap_or_default();
        // A turn's trace goes with the turn.
        let guarded = previous
            .as_mut()
            .filter(|_| state != SessionState::Finished && !event.prompt)
            .map(|p| std::mem::take(&mut p.guarded))
            .unwrap_or_default();
        let since = match &previous {
            Some(p) if p.state == state => p.since,
            _ => now,
        };
        self.requests += 1;
        let waits = if state == SessionState::Waiting {
            vec![Wait {
                call: event.call,
                detail: event.detail.clone(),
                guard: event.guard,
                ask: event.ask,
                approval,
                request: self.requests,
                since: now,
                tool_use,
            }]
        } else {
            Vec::new()
        };
        let id = event.id.clone();
        self.sessions.insert(
            event.id,
            Session {
                folder: event.folder,
                host: event
                    .host
                    .or_else(|| previous.as_ref().and_then(|p| p.host.clone())),
                in_extension: event.in_extension
                    || previous.as_ref().is_some_and(|p| p.in_extension),
                title: event.title.or_else(|| previous.and_then(|p| p.title)),
                detail: event.detail,
                state,
                since,
                last_event: now,
                waits,
                model,
                subagents,
                background,
                context,
                allowed,
                trail,
                plan,
                guarded,
                changed,
                stopped,
                open,
                turn_over,
            },
        );
        let session = self.sessions.get_mut(&id).expect("just inserted");
        session.hear(heard, now);
        approval.map(|_| self.requests)
    }

    /// A title worked out after the event that asked for it.
    pub fn set_title(&mut self, id: &str, title: String) {
        if let Some(session) = self.sessions.get_mut(id) {
            session.title = Some(title);
        }
    }

    pub fn state(&self, id: &str, now: Instant) -> Option<(SessionState, Duration)> {
        self.sessions
            .get(id)
            .map(|s| (s.state, now.duration_since(s.since)))
    }

    /// Whether this session's subagent was seen starting or calling a tool.
    pub fn saw_subagent(&self, id: &str, agent: &str) -> bool {
        self.sessions
            .get(id)
            .is_some_and(|s| s.subagents.contains_key(agent))
    }

    /// Guard is about to allow this request by itself: the row can say so.
    pub fn note_guarded(&mut self, id: &str, request: u64) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let Some(wait) = session.wait(request) else {
            return;
        };
        let (Some(lane), Some(call)) = (wait.guard.as_ref().and_then(|g| g.lane), &wait.call)
        else {
            return;
        };
        let what = crate::claude::call_summary(call);
        session.guarded.push((lane, what));
    }

    /// Wake me on this session, or off. Only a session that is working can
    /// be waited on.
    pub fn set_wake(&mut self, id: Option<String>) {
        self.wake = id
            .filter(|id| {
                self.sessions
                    .get(id)
                    .is_some_and(|s| s.state == SessionState::Working)
            })
            .map(|id| (id, 0));
    }

    /// Wake me ends once its session finishes, needs you, or goes. True if
    /// it just ended.
    pub fn wake_over(&mut self, now: Instant) -> bool {
        let over = self.wake.as_ref().is_some_and(|(id, _)| {
            self.live(now)
                .find(|(other, _)| *other == id)
                .is_none_or(|(_, s)| s.state != SessionState::Working)
        });
        if over {
            self.wake = None;
        }
        over
    }

    /// Whether the session's newest request, the one an arrival is for, needs
    /// Touch ID to allow. Its row may still show an older one.
    pub fn needs_touch_id(&self, id: &str, now: Instant) -> bool {
        self.sessions
            .get(id)
            .and_then(|s| s.waits.last())
            .filter(|wait| wait.approval_left(now).is_some())
            .and_then(|wait| wait.guard.as_ref())
            .is_some_and(|guard| guard.rule == Rule::TouchId)
    }

    /// Whether an arrival for this session (or for none) waits, while wake
    /// me is on another. Counted, for the strip.
    pub fn hush(&mut self, session: Option<&str>) -> bool {
        match &mut self.wake {
            Some((id, held)) if session != Some(id.as_str()) => {
                *held += 1;
                true
            }
            _ => false,
        }
    }

    /// The hook holding this request went away, or answering from the notch
    /// was switched off: the editor's prompt is the only way to answer now.
    pub fn let_go(&mut self, id: &str, request: u64) {
        if let Some(wait) = self
            .sessions
            .get_mut(id)
            .and_then(|s| s.waits.iter_mut().find(|wait| wait.request == request))
        {
            wait.approval = None;
        }
    }

    pub fn let_go_all(&mut self) {
        for wait in self.sessions.values_mut().flat_map(|s| s.waits.iter_mut()) {
            wait.approval = None;
        }
    }

    /// What Guard said about a request the notch still holds.
    pub fn guard(&self, id: &str, request: u64) -> Option<&GuardNote> {
        self.sessions.get(id)?.wait(request)?.guard.as_ref()
    }

    /// Whether the notch can still answer this request.
    pub fn holds(&self, id: &str, request: u64, now: Instant) -> bool {
        self.sessions
            .get(id)
            .and_then(|s| s.wait(request))
            .is_some_and(|wait| wait.approval_left(now).is_some())
    }

    /// Allow always is about to answer this request: every other session in
    /// the project whose request the saved rule also covers is marked, so
    /// its row can say what let it go on.
    pub fn note_always(&mut self, id: &str, request: u64, now: Instant) {
        let Some((folder, rule)) = self.sessions.get(id).and_then(|s| {
            let rule = s.wait(request)?.guard.as_ref()?.always.clone()?;
            Some((s.folder.clone(), rule))
        }) else {
            return;
        };
        for (other, session) in self.sessions.iter_mut() {
            let covered = other != id
                && session.folder == folder
                && session
                    .waits
                    .iter()
                    .filter_map(|wait| wait.call.as_ref())
                    .any(|call| rule_covers(&rule, call));
            if covered {
                session.allowed = Some((format!("allowed by {rule}"), now));
            }
        }
    }

    /// Allow all is about to answer these sessions' requests: each row says
    /// it went on with the others.
    pub fn note_alike(&mut self, ids: &[String], now: Instant) {
        let note = match ids.len().saturating_sub(1) {
            1 => "allowed with 1 other".to_string(),
            n => format!("allowed with {n} others"),
        };
        for id in ids {
            if let Some(session) = self.sessions.get_mut(id) {
                session.allowed = Some((note.clone(), now));
            }
        }
    }

    /// Deny was pressed: the call it refuses never runs, and no hook says so.
    pub fn refuse(&mut self, id: &str, request: u64) {
        let Some(session) = self.sessions.get_mut(id) else {
            return;
        };
        let Some(call) = session.wait(request).and_then(|wait| wait.call.clone()) else {
            return;
        };
        if let Some(at) = session.open.iter().position(|open| open.call.same(&call)) {
            session.open.remove(at);
        }
        if call.agent.is_some() {
            return;
        }
        let (tool, argument) = crate::claude::named(&call.tool, &call.input);
        if let Some(step) = session.trail.iter_mut().find(|step| {
            step.state == StepState::Running && step.tool == tool && step.argument == argument
        }) {
            step.state = StepState::Denied;
        }
    }

    /// Allow or Deny was pressed. The session carries on, as it will once
    /// Claude Code reads the answer, unless another agent is still waiting.
    /// False if that request has already gone, even if another has taken its
    /// place.
    pub fn answer(&mut self, id: &str, request: u64, now: Instant) -> bool {
        if !self.holds(id, request, now) {
            return false;
        }
        let session = self.sessions.get_mut(id).expect("held sessions exist");
        // Your own answer, not a rule saved elsewhere, let it go.
        session.allowed = None;
        session.waits.retain(|wait| wait.request != request);
        session.last_event = now;
        if session.waits.is_empty() {
            session.carry_on(now);
        }
        true
    }

    pub fn set_track(&mut self, track: Track, now: Instant) {
        let art = self
            .music
            .take()
            .filter(|m| m.track.id == track.id)
            .and_then(|m| m.art);
        self.music = Some(Music {
            track,
            reported_at: now,
            art,
        });
    }

    /// Claude Code was switched off in settings. Held requests go with their
    /// sessions, which releases their hooks.
    pub fn clear_sessions(&mut self) {
        self.sessions.clear();
    }

    /// Spotify quit: the track leaves at once, paused or not.
    pub fn clear_music(&mut self) {
        self.music = None;
    }

    /// Art arrives after the playback event, from the download thread; it
    /// only applies if that track is still the current one.
    pub fn set_art(&mut self, track_id: &str, art: PathBuf) {
        if let Some(music) = self.music.as_mut().filter(|m| m.track.id == track_id) {
            music.art = Some(art);
        }
    }

    /// Claude has the right wing whenever a session is live, in priority
    /// order: waiting, working, then just finished. Music keeps the left
    /// wing, and its meter moves beside the art while Claude has the right.
    /// The wings, each showing one thing. The left, in order: something
    /// needs you, wake me, music, keep awake, then Claude working (the
    /// notch puts the shelf before that). The right: Claude while a session
    /// is live, else the music's meter, else keep awake's minutes. A command
    /// under `peal run` has both when no session or music does: its minutes
    /// beside keep awake's cup would read as minutes left.
    pub fn model(&self, now: Instant) -> NotchModel {
        let status = self.status(now);
        let music = self.music.as_ref().filter(|m| m.visible(now));
        let awake = self.awake(now);
        if let Some(command) = self.commands.first()
            && !status.any()
            && music.is_none()
        {
            let ran = now.duration_since(command.since);
            return NotchModel::Wings {
                left: Left::Command,
                right: Right::Command(ran.as_secs() / 60),
            };
        }
        let left = if status.waiting > 0 {
            Some(Left::Claude { needs_you: true })
        } else if self.wake.is_some() && status.any() {
            Some(Left::Asleep)
        } else if let Some(music) = music {
            Some(if status.any() {
                Left::ArtAndMeter {
                    art: music.art.clone(),
                    playing: music.track.playing,
                }
            } else {
                Left::Art(music.art.clone())
            })
        } else if awake.is_some() {
            Some(Left::Awake)
        } else if status.any() {
            Some(Left::Claude { needs_you: false })
        } else {
            None
        };
        let right = if status.any() {
            Right::Claude(status)
        } else if let Some(music) = music {
            if music.track.playing {
                Right::Meter
            } else {
                Right::Paused
            }
        } else if let Some(awake) = awake {
            Right::Awake(match awake {
                KeepAwake::For { until, .. } => Some((*until - now).as_secs().div_ceil(60)),
                _ => None,
            })
        } else {
            Right::Empty
        };
        match left {
            Some(left) => NotchModel::Wings { left, right },
            None => NotchModel::Idle,
        }
    }

    fn status(&self, now: Instant) -> Status {
        let count = |state| {
            self.live(now)
                .filter(|(_, session)| session.shown_state(now) == state)
                .count()
        };
        let (waiting, working) = (count(SessionState::Waiting), count(SessionState::Working));
        let done = if waiting + working == 0 {
            self.just_done(now).count()
        } else {
            0
        };
        Status {
            waiting,
            working,
            done,
        }
    }

    /// Finished sessions the wing still announces.
    fn just_done(&self, now: Instant) -> impl Iterator<Item = &Session> {
        self.live(now).map(|(_, s)| s).filter(move |s| {
            s.shown_state(now) == SessionState::Finished
                && now.duration_since(s.since) < DONE_SHOWN
                && !s.stopped
                && self.seen.is_none_or(|seen| s.since > seen)
        })
    }

    pub fn keep_awake(&mut self, awake: Option<KeepAwake>) {
        self.awake = awake;
    }

    /// What to save now: nothing while nothing that outlives a restart is
    /// kept awake. `wall` is the time now in seconds since 1970.
    pub fn saved_awake(&self, now: Instant, wall: u64) -> Option<SavedAwake> {
        let (until, length) = match self.awake(now)? {
            KeepAwake::For { until, length } => (
                Some(wall + until.saturating_duration_since(now).as_secs()),
                length.as_secs(),
            ),
            KeepAwake::Always => (None, 0),
            KeepAwake::Session(_) | KeepAwake::Sessions => return None,
        };
        Some(SavedAwake {
            until,
            length,
            lid: self.lid,
        })
    }

    /// Takes back what was saved, if its time hasn't run out, and says how
    /// the lid was set for it.
    pub fn restore_awake(&mut self, saved: SavedAwake, now: Instant, wall: u64) -> Option<Lid> {
        self.awake = Some(match saved.until {
            None => KeepAwake::Always,
            Some(until) if until > wall => KeepAwake::For {
                until: now + Duration::from_secs(until - wall),
                length: Duration::from_secs(saved.length),
            },
            Some(_) => return None,
        });
        Some(saved.lid)
    }

    /// More time on a set time; anything else has no end to move.
    pub fn add_awake(&mut self, more: Duration) {
        if let Some(KeepAwake::For { until, length }) = &mut self.awake {
            *until += more;
            *length += more;
        }
    }

    pub fn set_lid(&mut self, lid: Lid, ready: bool) {
        self.lid = lid;
        self.lid_ready = ready;
    }

    pub fn set_runs(&mut self, runs: Vec<Run>) {
        self.runs = runs;
    }

    pub fn set_power(&mut self, power: Power) {
        self.power = power;
    }

    pub fn set_lid_floor(&mut self, percent: u8) {
        self.lid_floor = Some(percent);
    }

    /// Whether the lid closing should leave the Mac running now.
    pub fn lid_wanted(&self, now: Instant) -> bool {
        let power = self.power;
        let low = power.on_battery
            && power
                .percent
                .is_some_and(|p| p <= self.lid_floor.unwrap_or(5));
        self.awake(now).is_some()
            && !low
            && match self.lid {
                Lid::Off => false,
                Lid::Charger => !power.on_battery,
                Lid::Battery => true,
            }
    }

    /// Keep awake, while it still holds: until its time, or until its
    /// sessions stop working.
    pub fn awake(&self, now: Instant) -> Option<&KeepAwake> {
        let busy = |id: Option<&str>| {
            self.live(now).any(|(other, s)| {
                id.is_none_or(|id| id == other) && s.shown_state(now) != SessionState::Finished
            })
        };
        self.awake.as_ref().filter(|awake| match awake {
            KeepAwake::For { until, .. } => now < *until,
            KeepAwake::Always => true,
            KeepAwake::Session(id) => busy(Some(id)),
            KeepAwake::Sessions => busy(None),
        })
    }

    /// How many other sessions in the project wait on a request this rule
    /// covers.
    fn covered(&self, id: &str, folder: &str, rule: &str) -> usize {
        self.sessions
            .iter()
            .filter(|(other, s)| {
                *other != id
                    && s.folder == folder
                    && s.state == SessionState::Waiting
                    && s.waits
                        .iter()
                        .filter_map(|wait| wait.call.as_ref())
                        .any(|call| rule_covers(rule, call))
            })
            .count()
    }

    /// The panel was opened: whatever has finished has been seen.
    pub fn saw_panel(&mut self, now: Instant) {
        self.seen = Some(now);
    }

    /// The panel closed: what it showed as finished has been seen.
    pub fn left_panel(&mut self, now: Instant) {
        self.left = Some(now);
    }

    /// Waiting first, oldest at the top so a stale approval stands out; then
    /// working, then finished, most recent first.
    pub fn panel(&self, now: Instant) -> PanelModel {
        let mut sessions: Vec<SessionRow> = self
            .live(now)
            .map(|(id, s)| SessionRow {
                id: id.clone(),
                project: project_name(&s.folder),
                title: s.title.clone(),
                detail: match s.front(now) {
                    Some(wait) => wait.detail.clone(),
                    None => s.detail.clone(),
                },
                state: s.shown_state(now),
                mid_turn: s.state == SessionState::Working,
                age: now.duration_since(s.since),
                host: s.host.clone(),
                in_extension: s.in_extension,
                folder: s.folder.clone(),
                model: s.model.clone(),
                subagents: s.subagents(now),
                background: s.background,
                context: s.context,
                approval: s.front(now).and_then(|wait| wait.approval_left(now)),
                request: s
                    .front(now)
                    .filter(|wait| wait.approval_left(now).is_some())
                    .map(|wait| wait.request),
                waits: s.waits.len(),
                guard: s.front(now).and_then(|wait| wait.guard.clone()),
                ask: s.front(now).and_then(|wait| wait.ask.clone()),
                covers: s
                    .front(now)
                    .and_then(|wait| wait.guard.as_ref()?.always.as_deref())
                    .map_or(0, |rule| self.covered(id, &s.folder, rule)),
                run: self.runs.iter().find(|run| run.session == *id).cloned(),
                allowed: s
                    .allowed
                    .as_ref()
                    .filter(|(_, at)| now.duration_since(*at) < ALLOWED_SHOWN)
                    .filter(|_| s.state != SessionState::Waiting)
                    .map(|(note, _)| note.clone()),
                trail: s
                    .trail
                    .iter()
                    .map(|step| TrailStep {
                        tool: step.tool.clone(),
                        argument: step.argument.clone(),
                        age: now.duration_since(step.at),
                        state: step.state,
                    })
                    .collect(),
                plan: s.plan.clone(),
                helpers: {
                    let mut helpers: Vec<&Helper> = s.helpers(now).collect();
                    helpers.sort_by_key(|helper| helper.born);
                    helpers
                        .into_iter()
                        .map(|helper| HelperRow {
                            kind: helper.kind.clone().unwrap_or_else(|| "helper".into()),
                            call: helper.call.clone(),
                            age: now.duration_since(helper.started),
                        })
                        .collect()
                },
                guarded: s.guarded.clone(),
                changed: s.changed,
                stopped: s.stopped,
                unseen: s.shown_state(now) == SessionState::Finished
                    && self.left.is_none_or(|left| s.since > left),
                command: false,
                tty: None,
            })
            .chain(
                self.commands
                    .iter()
                    .map(|command| command_row(command, now)),
            )
            .collect();
        let rank = |state| match state {
            SessionState::Waiting => 0,
            SessionState::Working => 1,
            SessionState::Finished => 2,
        };
        sessions.sort_by(|a, b| {
            rank(a.state)
                .cmp(&rank(b.state))
                .then_with(|| match a.state {
                    SessionState::Waiting => b.age.cmp(&a.age),
                    _ => a.age.cmp(&b.age),
                })
        });
        let music = self.music.as_ref().filter(|m| m.visible(now)).map(|m| {
            let mut track = m.track.clone();
            track.play_on(now.duration_since(m.reported_at));
            MusicRow {
                track,
                art: m.art.clone(),
            }
        });
        let awake = self.awake(now).map(|awake| match awake {
            KeepAwake::For { until, length } => AwakeRow::Left {
                left: *until - now,
                of: *length,
            },
            KeepAwake::Session(id) => {
                let s = &self.sessions[id];
                AwakeRow::Session(id.clone(), session_name(&s.folder, s.title.as_deref(), id))
            }
            KeepAwake::Sessions => AwakeRow::Sessions,
            KeepAwake::Always => AwakeRow::Always,
        });
        let alike = self.alike(&sessions, now);
        let wake = self.wake.as_ref().and_then(|(id, held)| {
            let s = self.sessions.get(id)?;
            Some((
                id.clone(),
                session_name(&s.folder, s.title.as_deref(), id),
                *held,
            ))
        });
        PanelModel {
            sessions,
            music,
            awake,
            lid: self.lid,
            lid_ready: self.lid_ready,
            power: self.power,
            runs: self.runs.clone(),
            alike,
            usage: None,
            wake,
        }
    }

    /// The largest set of sessions whose answerable request is the same
    /// tool with all the same input, if two or more are. A question or a plan
    /// needs its own answer, and a request Guard wants Touch ID for gets its
    /// own look, so neither joins one.
    fn alike(&self, rows: &[SessionRow], now: Instant) -> Option<Alike> {
        let fronts: Vec<(&SessionRow, &Wait)> = rows
            .iter()
            .filter(|row| row.state == SessionState::Waiting)
            .filter_map(|row| Some((row, self.sessions.get(&row.id)?.front(now)?)))
            .filter(|(_, wait)| {
                wait.approval_left(now).is_some()
                    && wait.ask.is_none()
                    && wait.call.is_some()
                    && wait.guard.as_ref().is_none_or(|g| g.rule != Rule::TouchId)
            })
            .collect();
        let mut best: Option<Vec<&(&SessionRow, &Wait)>> = None;
        for (at, (_, wait)) in fronts.iter().enumerate() {
            let call = wait.call.as_ref()?;
            // Each set is found once, from its first row.
            let earlier = fronts[..at]
                .iter()
                .any(|(_, other)| other.call.as_ref().is_some_and(|c| c.same_request(call)));
            if earlier {
                continue;
            }
            let group: Vec<_> = fronts[at..]
                .iter()
                .filter(|(_, other)| other.call.as_ref().is_some_and(|c| c.same_request(call)))
                .collect();
            if group.len() > best.as_ref().map_or(1, Vec::len) {
                best = Some(group);
            }
        }
        let group = best?;
        let (first, wait) = group[0];
        let mut folders: Vec<(&str, String, usize)> = Vec::new();
        for (row, _) in &group {
            match folders
                .iter_mut()
                .find(|(folder, ..)| *folder == row.folder)
            {
                Some((.., count)) => *count += 1,
                None => folders.push((&row.folder, row.project.clone(), 1)),
            }
        }
        Some(Alike {
            tool: wait.call.as_ref()?.tool.clone(),
            detail: first.detail.clone().unwrap_or_default(),
            members: group
                .iter()
                .map(|(row, wait)| (row.id.clone(), wait.request))
                .collect(),
            folders: folders
                .into_iter()
                .map(|(_, project, count)| (project, count))
                .collect(),
        })
    }

    /// When the model will next change with no new event, so the caller can
    /// wake once for it instead of polling.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        let paused = self
            .music
            .as_ref()
            .filter(|m| !m.track.playing && m.visible(now))
            .map(|m| (m.reported_at + PAUSED_STALE).duration_since(now));
        let approvals = self
            .live(now)
            .flat_map(|(_, s)| s.waits.iter())
            .filter_map(|wait| wait.approval_left(now));
        let done = self
            .just_done(now)
            .map(|s| (s.since + DONE_SHOWN).duration_since(now));
        // A set time ends, and its minutes left change in the wings.
        let awake = match self.awake(now) {
            Some(KeepAwake::For { until, .. }) => {
                let left = *until - now;
                let minute = Duration::from_secs(60);
                let to_next = Duration::from_nanos((left.as_nanos() % minute.as_nanos()) as u64);
                Some(left.min(if to_next.is_zero() { minute } else { to_next }))
            }
            _ => None,
        };
        // Each minute a command has run shows in the wings.
        let commands = self.commands.iter().map(|command| {
            let ran = now.duration_since(command.since);
            Duration::from_secs(60) - Duration::from_nanos((ran.as_nanos() % 60_000_000_000) as u64)
        });
        self.live(now)
            .map(|(_, s)| (s.last_event + s.stale_after()).duration_since(now))
            .chain(commands)
            .chain(paused)
            .chain(approvals)
            .chain(done)
            .chain(awake)
            .min()
    }

    /// A session is working or waiting: using the account's usage.
    pub fn busy(&self, now: Instant) -> bool {
        self.live(now)
            .any(|(_, s)| s.state != SessionState::Finished)
    }

    /// A session is working: one that can renew Claude Code's sign-in.
    pub fn working(&self, now: Instant) -> bool {
        self.live(now)
            .any(|(_, s)| s.state == SessionState::Working)
    }

    fn live(&self, now: Instant) -> impl Iterator<Item = (&String, &Session)> {
        self.sessions
            .iter()
            .filter(move |(_, s)| now.duration_since(s.last_event) < s.stale_after())
    }

    pub fn prune(&mut self, now: Instant) {
        self.sessions
            .retain(|_, s| now.duration_since(s.last_event) < s.stale_after());
        self.ended
            .retain(|_, at| now.duration_since(*at) < ENDED_FOR);
        if self.awake(now).is_none() {
            self.awake = None;
        }
    }
}

/// How long a row says what, other than its own click, let it go on.
const ALLOWED_SHOWN: Duration = Duration::from_secs(60);

/// Whether the rule Allow always saves, as its label names it, covers this
/// call too: `npm test:*` any `npm test` command, `npm test` that command
/// alone, `WebFetch` the whole tool. A folder to trust, or several rules at
/// once, isn't guessed at.
fn rule_covers(rule: &str, call: &Call) -> bool {
    if rule.ends_with('/') || rule.contains(" +") {
        return false;
    }
    let command = call.input["command"].as_str().map(str::trim);
    match (rule.strip_suffix(":*"), command) {
        (Some(prefix), Some(command)) => {
            call.tool == "Bash" && (command == prefix || command.starts_with(&format!("{prefix} ")))
        }
        (None, Some(command)) if call.tool == "Bash" => command == rule,
        _ => call.tool == rule,
    }
}

/// How a session is named in its row and its arrivals. Two untitled
/// sessions in one project still differ by their ID.
pub fn session_name(folder: &str, title: Option<&str>, id: &str) -> String {
    let project = project_name(folder);
    match title {
        Some(title) => format!("{project} · {title}"),
        None if id.is_empty() => project,
        None => format!("{project} · {}", id.chars().take(8).collect::<String>()),
    }
}

fn command_row(command: &RunningCommand, now: Instant) -> SessionRow {
    let folder = command.what.cwd.clone().unwrap_or_default();
    SessionRow {
        id: format!("command-{}", command.id),
        project: if folder.is_empty() {
            "Terminal".into()
        } else {
            project_name(&folder)
        },
        title: Some(crate::banner::first_line(&command.what.command)),
        detail: None,
        state: SessionState::Working,
        age: now.duration_since(command.since),
        host: command.what.host.clone(),
        in_extension: false,
        folder,
        model: None,
        subagents: 0,
        background: 0,
        context: None,
        approval: None,
        request: None,
        waits: 0,
        guard: None,
        ask: None,
        covers: 0,
        allowed: None,
        trail: Vec::new(),
        plan: Vec::new(),
        run: None,
        helpers: Vec::new(),
        mid_turn: false,
        guarded: Vec::new(),
        changed: (0, 0),
        stopped: false,
        unseen: false,
        command: true,
        tty: command.what.tty.clone(),
    }
}

pub fn project_name(folder: &str) -> String {
    folder
        .rsplit('/')
        .find(|part| !part.is_empty())
        .unwrap_or("Claude Code")
        .to_string()
}

fn stale_after(state: SessionState) -> Duration {
    match state {
        SessionState::Working => WORKING_STALE,
        SessionState::Waiting => WAITING_STALE,
        SessionState::Finished => FINISHED_STALE,
    }
}

#[cfg(test)]
mod awake_tests {
    use super::*;

    #[test]
    fn keep_awake_for_a_time_or_for_good_outlives_a_restart() {
        let t0 = Instant::now();
        let mut store = Store::default();
        assert_eq!(store.saved_awake(t0, 1000), None);
        store.keep_awake(Some(KeepAwake::For {
            until: t0 + Duration::from_secs(7200),
            length: Duration::from_secs(7200),
        }));
        store.set_lid(Lid::Battery, true);
        let saved = store
            .saved_awake(t0 + Duration::from_secs(600), 1600)
            .unwrap();

        let later = Instant::now();
        let mut restarted = Store::default();
        assert_eq!(
            restarted.restore_awake(saved.clone(), later, 1700),
            Some(Lid::Battery)
        );
        match restarted.awake(later) {
            Some(KeepAwake::For { until, length }) => {
                assert_eq!(*until - later, Duration::from_secs(6500));
                assert_eq!(*length, Duration::from_secs(7200));
            }
            other => panic!("{other:?}"),
        }
        // Its time ran out while Peal was away.
        assert_eq!(Store::default().restore_awake(saved, later, 9000), None);

        store.keep_awake(Some(KeepAwake::Sessions));
        assert_eq!(store.saved_awake(t0, 1000), None);
        store.keep_awake(Some(KeepAwake::Always));
        let always = store.saved_awake(t0, 1000).unwrap();
        let mut restarted = Store::default();
        restarted.restore_awake(always, later, 99_999);
        assert_eq!(restarted.awake(later), Some(&KeepAwake::Always));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wings(left: Left, right: Right) -> NotchModel {
        NotchModel::Wings { left, right }
    }

    fn claude(waiting: usize, working: usize, done: usize) -> Right {
        Right::Claude(Status {
            waiting,
            working,
            done,
        })
    }

    fn art_and_meter(playing: bool) -> Left {
        Left::ArtAndMeter { art: None, playing }
    }

    fn event(id: &str, folder: &str) -> SessionEvent {
        SessionEvent {
            id: id.into(),
            folder: folder.into(),
            ..Default::default()
        }
    }

    fn track(id: &str, playing: bool) -> Track {
        Track {
            id: id.into(),
            name: "Teardrop".into(),
            playing,
            duration: Some(Duration::from_secs(329)),
            position: Duration::from_secs(10),
            ..Default::default()
        }
    }

    #[test]
    fn nothing_live_is_idle() {
        let store = Store::default();
        assert_eq!(store.model(Instant::now()), NotchModel::Idle);
    }

    #[test]
    fn playing_shows_art_and_the_meter() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", true), now);
        store.set_art("t1", "/a.jpg".into());
        assert_eq!(
            store.model(now),
            wings(Left::Art(Some("/a.jpg".into())), Right::Meter)
        );
    }

    #[test]
    fn paused_music_stays_a_while_then_leaves_the_notch_and_panel() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.set_track(track("t1", true), t0);
        store.set_track(track("t1", false), t0);
        assert_eq!(store.model(t0), wings(Left::Art(None), Right::Paused));
        assert!(store.panel(t0).music.is_some());
        assert_eq!(store.next_expiry(t0), Some(PAUSED_STALE));
        let later = t0 + PAUSED_STALE;
        assert_eq!(store.model(later), NotchModel::Idle);
        assert!(store.panel(later).music.is_none());
    }

    #[test]
    fn paused_music_yields_the_right_wing_to_working_sessions() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", false), now);
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        assert_eq!(
            store.model(now),
            wings(art_and_meter(false), claude(0, 1, 0))
        );
    }

    #[test]
    fn quitting_spotify_clears_the_track_at_once() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", false), now);
        store.clear_music();
        assert_eq!(store.model(now), NotchModel::Idle);
        assert!(store.panel(now).music.is_none());
    }

    #[test]
    fn art_for_an_old_track_is_ignored_and_a_new_track_drops_old_art() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", true), now);
        store.set_art("t1", "/a.jpg".into());
        store.set_track(track("t2", true), now);
        store.set_art("t1", "/late.jpg".into());
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Meter));
    }

    #[test]
    fn an_interrupt_stops_the_session_and_nothing_is_done() {
        let mut store = Store::default();
        let now = Instant::now();
        let a = || event("a", "/p/peal");
        store.apply(a(), Activity::Working, now);
        store.apply(a(), Activity::Stopped, now);
        let row = |store: &Store| store.panel(now).sessions[0].clone();
        assert_eq!(row(&store).state, SessionState::Finished);
        assert!(row(&store).stopped);
        assert_eq!(store.model(now), NotchModel::Idle);

        // The call it cut short reports late, and the idle prompt later still.
        let late = SessionEvent {
            hold: Hold::ToolEnd,
            ..a()
        };
        store.apply(late, Activity::Working, now);
        assert!(row(&store).stopped);
        let idle = SessionEvent {
            idle_prompt: true,
            ..a()
        };
        store.apply(idle, Activity::Finished, now);
        assert!(row(&store).stopped);

        let prompt = SessionEvent {
            prompt: true,
            ..a()
        };
        store.apply(prompt, Activity::Working, now);
        assert!(!row(&store).stopped);
        store.apply(a(), Activity::Finished, now);
        assert!(!row(&store).stopped);
    }

    #[test]
    fn the_trail_says_how_each_call_went() {
        let mut store = Store::default();
        let now = Instant::now();
        let start = |id: &str| SessionEvent {
            step: Some(("Bash".into(), Some(id.into()))),
            tool_use: Some(id.into()),
            hold: Hold::ToolStart,
            ..event("a", "/p/peal")
        };
        let end = |id: &str, state| SessionEvent {
            outcome: Some((id.into(), state)),
            hold: Hold::ToolEnd,
            ..event("a", "/p/peal")
        };
        for id in ["1", "2", "3"] {
            store.apply(start(id), Activity::Working, now);
        }
        store.apply(end("2", StepState::Failed), Activity::Working, now);
        store.apply(end("1", StepState::Done), Activity::Working, now);
        let states = |store: &Store| -> Vec<StepState> {
            let sessions = store.panel(now).sessions;
            sessions[0].trail.iter().map(|step| step.state).collect()
        };
        assert_eq!(
            states(&store),
            [StepState::Running, StepState::Failed, StepState::Done]
        );
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(
            states(&store),
            [StepState::Done, StepState::Failed, StepState::Done]
        );
    }

    #[test]
    fn a_denied_call_is_marked_on_the_trail() {
        let mut store = Store::default();
        let now = Instant::now();
        let input = serde_json::json!({ "command": "npm test" });
        let (tool, argument) = crate::claude::named("Bash", &input);
        let start = SessionEvent {
            step: Some((tool, argument)),
            hold: Hold::ToolStart,
            ..event("a", "/p/peal")
        };
        store.apply(start, Activity::Working, now);
        let ask = SessionEvent {
            hold: Hold::Request { answerable: true },
            call: Some(Call {
                agent: None,
                tool: "Bash".into(),
                input,
            }),
            ..event("a", "/p/peal")
        };
        let request = store.apply(ask, Activity::Waiting, now).unwrap();
        store.refuse("a", request);
        store.answer("a", request, now);
        assert_eq!(
            store.panel(now).sessions[0].trail[0].state,
            StepState::Denied
        );
    }

    #[test]
    fn lines_changed_add_up_until_the_next_prompt() {
        let mut store = Store::default();
        let now = Instant::now();
        let edit = || SessionEvent {
            changed: Some((3, 1)),
            hold: Hold::ToolEnd,
            ..event("a", "/p/peal")
        };
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(edit(), Activity::Working, now);
        store.apply(edit(), Activity::Working, now);
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(store.panel(now).sessions[0].changed, (6, 2));
        let prompt = SessionEvent {
            prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(prompt, Activity::Working, now);
        assert_eq!(store.panel(now).sessions[0].changed, (0, 0));
    }

    #[test]
    fn a_finished_session_is_unseen_until_the_panel_closes() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(1);
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        assert!(!store.panel(t0).sessions[0].unseen);
        store.apply(event("a", "/p/peal"), Activity::Finished, t0);
        store.saw_panel(t1);
        assert!(store.panel(t1).sessions[0].unseen);
        store.left_panel(t1);
        assert!(!store.panel(t1).sessions[0].unseen);
    }

    #[test]
    fn working_sessions_are_counted() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("b", "/p/api"), Activity::Working, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: false }, claude(0, 2, 0))
        );
    }

    #[test]
    fn a_session_that_just_started_is_not_working_yet() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Started, now);
        assert_eq!(store.model(now), NotchModel::Idle);
        assert!(store.panel(now).sessions.is_empty());
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        store.apply(event("a", "/p/peal"), Activity::Started, now);
        assert_eq!(store.panel(now).sessions[0].state, SessionState::Finished);
    }

    #[test]
    fn events_after_the_end_do_not_bring_a_session_back_but_a_resume_does() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(event("a", "/p/peal"), Activity::Ended, t0);
        store.apply(event("a", "/p/peal"), Activity::Finished, t0);
        assert!(store.panel(t0).sessions.is_empty());
        store.apply(event("a", "/p/peal"), Activity::Started, t0);
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        assert_eq!(store.panel(t0).sessions.len(), 1);
    }

    fn subagent(id: &str, change: fn(String) -> Subagent) -> SessionEvent {
        SessionEvent {
            subagent: Some(change(id.into())),
            ..event("a", "/p/peal")
        }
    }

    #[test]
    fn subagents_count_while_running_and_go_once_stopped_or_quiet() {
        let mut store = Store::default();
        let now = Instant::now();
        let count = |store: &Store| store.panel(now).sessions[0].subagents;
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(subagent("x", Subagent::Running), Activity::Subagent, now);
        store.apply(subagent("y", Subagent::Running), Activity::Working, now);
        store.apply(subagent("y", Subagent::Running), Activity::Working, now);
        assert_eq!(count(&store), 2);
        store.apply(subagent("x", Subagent::Stopped), Activity::Subagent, now);
        assert_eq!(count(&store), 1);
        // Still running when the turn ended: a background one.
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(count(&store), 1);
        let later = now + WORKING_STALE;
        store.apply(subagent("z", Subagent::Running), Activity::Working, now);
        store.apply(event("a", "/p/peal"), Activity::Working, later);
        assert_eq!(store.panel(later).sessions[0].subagents, 0);
    }

    #[test]
    fn each_helper_says_its_type_and_the_call_it_is_on() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let t1 = t0 + Duration::from_secs(20);
        let helper = |id: &str, kind: Option<&str>, call: Option<&str>| SessionEvent {
            helper_kind: kind.map(String::from),
            helper_call: call.map(String::from),
            ..subagent(id, Subagent::Running)
        };
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(helper("x", Some("Explore"), None), Activity::Subagent, t0);
        store.apply(
            helper("y", Some("general-purpose"), None),
            Activity::Subagent,
            t1,
        );
        store.apply(
            helper("x", None, Some("Grep: toFixed")),
            Activity::Working,
            t1,
        );
        let row = &store.panel(t1).sessions[0];
        let lines: Vec<(&str, Option<&str>)> = row
            .helpers
            .iter()
            .map(|h| (h.kind.as_str(), h.call.as_deref()))
            .collect();
        assert_eq!(
            lines,
            [
                ("Explore", Some("Grep: toFixed")),
                ("general-purpose", None)
            ],
            "in the order they appeared"
        );
        assert_eq!(row.helpers[0].age, Duration::ZERO, "since its call began");
        store.apply(subagent("y", Subagent::Stopped), Activity::Subagent, t1);
        assert_eq!(store.panel(t1).sessions[0].helpers.len(), 1);
    }

    #[test]
    fn what_guard_allowed_stays_until_the_turn_ends() {
        let mut store = Store::default();
        let now = Instant::now();
        let looks = |command: &str| SessionEvent {
            guard: Some(GuardNote {
                lane: Some(Lane::Looks),
                loses: None,
                rule: Rule::Allow,
                always: None,
            }),
            ..tool("a", Hold::Request { answerable: true }, bash(command, None))
        };
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        for command in ["git status", "ls src"] {
            let request = store.apply(looks(command), Activity::Waiting, now).unwrap();
            store.note_guarded("a", request);
            store.answer("a", request, now);
        }
        let guarded = &store.panel(now).sessions[0].guarded;
        assert_eq!(
            guarded,
            &[
                (Lane::Looks, "git status".to_string()),
                (Lane::Looks, "ls src".to_string())
            ]
        );
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        assert_eq!(store.panel(now).sessions[0].guarded.len(), 2);
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert!(store.panel(now).sessions[0].guarded.is_empty()); // Interrupted with Esc, a turn sends no Stop: the next prompt starts
        // a fresh trace.
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        let request = store.apply(looks("ls"), Activity::Waiting, now).unwrap();
        store.note_guarded("a", request);
        store.answer("a", request, now);
        let prompt = SessionEvent {
            prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(prompt, Activity::Working, now);
        assert!(store.panel(now).sessions[0].guarded.is_empty());
    }

    #[test]
    fn wake_me_holds_back_everything_else_until_its_session_is_done() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("web", "/p/web"), Activity::Working, now);
        store.apply(event("api", "/p/api"), Activity::Finished, now);
        // Only a session that is working can be waited on.
        store.set_wake(Some("api".into()));
        assert!(store.panel(now).wake.is_none());
        store.set_wake(Some("web".into()));
        assert!(store.hush(Some("api")));
        assert!(store.hush(None), "Spotify and scripts wait too");
        assert!(!store.hush(Some("web")));
        assert_eq!(store.panel(now).wake.unwrap().2, 2);
        assert!(matches!(
            store.model(now),
            NotchModel::Wings {
                left: Left::Asleep,
                ..
            }
        ));
        assert!(!store.wake_over(now));
        store.apply(event("web", "/p/web"), Activity::Finished, now);
        assert!(store.wake_over(now));
        assert!(!store.hush(Some("api")));
        // Needing you ends it too.
        store.apply(event("web", "/p/web"), Activity::Working, now);
        store.set_wake(Some("web".into()));
        store.apply(held("web"), Activity::Waiting, now);
        assert!(store.wake_over(now));
        // A turn that ends leaving a dev server running is done, though its
        // row still shows it working; it can't be waited on either.
        store.apply(event("web", "/p/web"), Activity::Working, now);
        store.set_wake(Some("web".into()));
        let stop = SessionEvent {
            background: Some(1),
            ..event("web", "/p/web")
        };
        store.apply(stop, Activity::Finished, now);
        assert!(store.wake_over(now));
        let row = &store.panel(now).sessions[0];
        assert_eq!((row.state, row.mid_turn), (SessionState::Working, false));
        store.set_wake(Some("web".into()));
        assert!(store.panel(now).wake.is_none());
    }

    #[test]
    fn only_a_subagent_seen_running_counts_as_seen() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(subagent("x", Subagent::Running), Activity::Subagent, now);
        assert!(store.saw_subagent("a", "x"));
        assert!(!store.saw_subagent("a", "ghost"));
        assert!(!store.saw_subagent("b", "x"));
    }

    #[test]
    fn a_subagent_event_neither_starts_nor_revives_a_session() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(subagent("x", Subagent::Running), Activity::Subagent, now);
        assert!(store.panel(now).sessions.is_empty());
    }

    #[test]
    fn the_model_is_kept_until_an_event_names_another() {
        let mut store = Store::default();
        let now = Instant::now();
        let with = |model: &str| SessionEvent {
            model: Some(model.into()),
            ..event("a", "/p/peal")
        };
        store.apply(with("claude-sonnet-5-5"), Activity::Started, now);
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        let model = |store: &Store| store.panel(now).sessions[0].model.clone();
        assert_eq!(model(&store), None, "a session starts with its first event");
        store.apply(with("claude-sonnet-5-5"), Activity::Working, now);
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(model(&store).as_deref(), Some("claude-sonnet-5-5"));
        store.apply(with("claude-opus-5-5"), Activity::Working, now);
        assert_eq!(model(&store).as_deref(), Some("claude-opus-5-5"));
    }

    #[test]
    fn events_without_a_session_id_are_ignored() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(held(""), Activity::Waiting, now);
        assert!(store.panel(now).sessions.is_empty());
    }

    #[test]
    fn waiting_and_working_both_count_and_waiting_rings_the_glyph() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("b", "/p/api"), Activity::Waiting, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: true }, claude(1, 1, 0))
        );
    }

    #[test]
    fn music_moves_over_and_claude_keeps_the_right_wing_while_live() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", true), now);
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        assert_eq!(
            store.model(now),
            wings(art_and_meter(true), claude(0, 1, 0))
        );
        // Something that needs you takes the left wing from the music.
        store.apply(event("a", "/p/peal"), Activity::Waiting, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: true }, claude(1, 0, 0))
        );
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(
            store.model(now),
            wings(art_and_meter(true), claude(0, 0, 1))
        );
        let later = now + DONE_SHOWN;
        assert_eq!(store.model(later), wings(Left::Art(None), Right::Meter));
    }

    #[test]
    fn the_left_wing_shows_one_thing_in_order() {
        let mut store = Store::default();
        let now = Instant::now();
        store.keep_awake(Some(KeepAwake::Always));
        assert_eq!(store.model(now), wings(Left::Awake, Right::Awake(None)));
        store.set_track(track("t1", false), now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Paused));
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.set_wake(Some("a".into()));
        assert_eq!(store.model(now), wings(Left::Asleep, claude(0, 1, 0)));
        store.apply(event("a", "/p/peal"), Activity::Waiting, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: true }, claude(1, 0, 0))
        );
    }

    #[test]
    fn a_finished_session_says_done_for_a_while_then_leaves_the_closed_notch() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: false }, claude(0, 0, 1))
        );
        assert_eq!(store.next_expiry(now), Some(DONE_SHOWN));
        assert_eq!(store.model(now + DONE_SHOWN), NotchModel::Idle);
        assert_eq!(store.panel(now + DONE_SHOWN).sessions.len(), 1);
    }

    #[test]
    fn opening_the_panel_sees_what_has_finished() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Finished, t0);
        store.saw_panel(t0 + Duration::from_secs(5));
        assert_eq!(store.model(t0 + Duration::from_secs(5)), NotchModel::Idle);
        let t1 = t0 + Duration::from_secs(10);
        store.apply(event("b", "/p/api"), Activity::Finished, t1);
        assert_eq!(
            store.model(t1),
            wings(Left::Claude { needs_you: false }, claude(0, 0, 1))
        );
    }

    #[test]
    fn done_is_not_counted_while_another_session_works() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        store.apply(event("b", "/p/api"), Activity::Working, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: false }, claude(0, 1, 0))
        );
    }

    #[test]
    fn ended_sessions_leave_the_closed_notch() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("b", "/p/api"), Activity::Waiting, now);
        store.apply(event("b", "/p/api"), Activity::Ended, now);
        assert_eq!(store.model(now), NotchModel::Idle);
    }

    #[test]
    fn quiet_sessions_go_stale_and_report_when() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        assert_eq!(store.next_expiry(t0), Some(WORKING_STALE));
        let later = t0 + WORKING_STALE;
        assert_eq!(store.model(later), NotchModel::Idle);
        store.prune(later);
        assert_eq!(store.next_expiry(later), None);
    }

    #[test]
    fn waiting_outlives_working() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Waiting, t0);
        assert_eq!(
            store.model(t0 + WORKING_STALE + Duration::from_secs(1)),
            wings(Left::Claude { needs_you: true }, claude(1, 0, 0))
        );
    }

    #[test]
    fn panel_orders_waiting_oldest_first_then_working_then_finished() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("done", "/p/api"), Activity::Finished, t0);
        store.apply(event("old-wait", "/p/peal"), Activity::Waiting, t0);
        store.apply(event("busy", "/p/web"), Activity::Working, t0);
        let t1 = t0 + Duration::from_secs(60);
        store.apply(event("new-wait", "/p/dots"), Activity::Waiting, t1);
        let ids: Vec<_> = store.panel(t1).sessions.into_iter().map(|r| r.id).collect();
        assert_eq!(ids, ["old-wait", "new-wait", "busy", "done"]);
    }

    #[test]
    fn age_counts_from_the_state_change_and_title_and_host_stick() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let mut first = event("a", "/p/peal");
        first.title = Some("Notch design".into());
        first.host = Some("com.microsoft.VSCode".into());
        store.apply(first, Activity::Waiting, t0);
        let t1 = t0 + Duration::from_secs(90);
        let mut again = event("a", "/p/peal");
        again.detail = Some("Bash: git push".into());
        store.apply(again, Activity::Waiting, t1);
        let row = &store.panel(t1).sessions[0];
        assert_eq!(row.age, Duration::from_secs(90));
        assert_eq!(row.title.as_deref(), Some("Notch design"));
        assert_eq!(row.host.as_deref(), Some("com.microsoft.VSCode"));
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
        assert_eq!(row.project, "peal");
    }

    fn bash(command: &str, agent: Option<&str>) -> Option<Call> {
        Some(Call {
            agent: agent.map(String::from),
            tool: "Bash".into(),
            input: serde_json::json!({ "command": command }),
        })
    }

    fn tool(id: &str, hold: Hold, call: Option<Call>) -> SessionEvent {
        SessionEvent {
            hold,
            call,
            ..event(id, "/p/peal")
        }
    }

    impl SessionEvent {
        fn with_folder(self, folder: &str) -> Self {
            Self {
                folder: folder.into(),
                ..self
            }
        }
    }

    fn request(id: &str, store: &Store) -> u64 {
        store.sessions[id].waits[0].request
    }

    /// Whether the notch can answer the request the row shows.
    fn holds(store: &Store, id: &str, now: Instant) -> bool {
        store
            .panel(now)
            .sessions
            .iter()
            .any(|row| row.id == id && row.request.is_some())
    }

    fn held(id: &str) -> SessionEvent {
        SessionEvent {
            detail: Some("Bash: git push".into()),
            ..tool(
                id,
                Hold::Request { answerable: true },
                bash("git push", None),
            )
        }
    }

    #[test]
    fn a_held_request_can_be_answered_until_its_deadline() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        assert!(holds(&store, "a", t0));
        assert_eq!(store.panel(t0).sessions[0].approval, Some(APPROVAL_WAIT));
        assert_eq!(store.next_expiry(t0), Some(APPROVAL_WAIT));
        let late = t0 + APPROVAL_WAIT;
        assert!(!holds(&store, "a", late));
        assert_eq!(store.panel(late).sessions[0].approval, None);
        assert!(!store.answer("a", request("a", &store), late));
    }

    #[test]
    fn answering_sets_the_session_working_and_lets_go() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let t1 = t0 + Duration::from_secs(5);
        let first = request("a", &store);
        assert!(store.answer("a", first, t1));
        assert!(!holds(&store, "a", t1));
        let row = &store.panel(t1).sessions[0];
        assert_eq!(row.state, SessionState::Working);
        assert_eq!(row.age, Duration::ZERO);
        assert!(!store.answer("a", first, t1));
    }

    #[test]
    fn an_answer_for_a_replaced_request_is_refused() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let old = request("a", &store);
        store.apply(held("a"), Activity::Waiting, t0);
        assert!(!store.answer("a", old, t0));
        assert!(holds(&store, "a", t0));
        assert!(store.answer("a", request("a", &store), t0));
    }

    #[test]
    fn the_reminder_keeps_the_hold_and_anything_else_releases_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let reminder = tool("a", Hold::Reminder, None);
        store.apply(reminder, Activity::Waiting, t0 + Duration::from_secs(6));
        assert!(holds(&store, "a", t0 + Duration::from_secs(6)));
        let t1 = t0 + Duration::from_secs(20);
        store.apply(event("a", "/p/peal"), Activity::Working, t1);
        assert!(!holds(&store, "a", t1));

        store.apply(held("b"), Activity::Waiting, t1);
        store.apply(event("b", "/p/peal"), Activity::Ended, t1);
        assert!(!holds(&store, "b", t1));
    }

    #[test]
    fn a_late_pre_tool_use_for_the_same_call_does_not_release_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let echo = tool("a", Hold::ToolStart, bash("git push", None));
        let t1 = t0 + Duration::from_secs(3);
        store.apply(echo, Activity::Working, t1);
        assert!(holds(&store, "a", t1));
        let row = &store.panel(t1).sessions[0];
        assert_eq!(row.state, SessionState::Waiting);
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
    }

    #[test]
    fn sibling_tool_events_and_subagents_do_not_release_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let parallel = tool("a", Hold::ToolEnd, bash("ls", None));
        store.apply(parallel, Activity::Working, t0);
        let subagent = tool("a", Hold::ToolStart, bash("cargo test", Some("agent-1")));
        store.apply(subagent, Activity::Working, t0);
        assert!(holds(&store, "a", t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Waiting);
    }

    #[test]
    fn its_own_call_finishing_or_the_agent_moving_on_releases_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let done = tool("a", Hold::ToolEnd, bash("git push", None));
        store.apply(done, Activity::Working, t0);
        assert!(!holds(&store, "a", t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);

        // Denied in the editor: no PostToolUse, the agent just carries on.
        store.apply(held("b"), Activity::Waiting, t0);
        let next = tool("b", Hold::ToolStart, bash("git status", None));
        store.apply(next, Activity::Working, t0 + AT_ONCE);
        assert!(!holds(&store, "b", t0 + AT_ONCE));
    }

    #[test]
    fn a_request_the_notch_cannot_answer_still_waits_on_its_call() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let unheld = SessionEvent {
            hold: Hold::Request { answerable: false },
            ..held("a")
        };
        store.apply(unheld, Activity::Waiting, t0);
        assert!(!holds(&store, "a", t0));
        let echo = tool("a", Hold::ToolStart, bash("git push", None));
        store.apply(echo, Activity::Working, t0);
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Waiting);
    }

    fn held_by(id: &str, command: &str, agent: Option<&str>) -> SessionEvent {
        SessionEvent {
            detail: Some(format!("Bash: {command}")),
            ..tool(id, Hold::Request { answerable: true }, bash(command, agent))
        }
    }

    #[test]
    fn a_subagent_waits_beside_the_main_agent_and_each_is_answered_in_turn() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let main = store.apply(held_by("a", "git push", None), Activity::Waiting, t0);
        let sub = store.apply(held_by("a", "rm x", Some("agent-1")), Activity::Waiting, t0);
        let (main, sub) = (main.unwrap(), sub.unwrap());
        assert!(store.holds("a", main, t0) && store.holds("a", sub, t0));
        let row = &store.panel(t0).sessions[0];
        assert_eq!(row.request, Some(main));
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
        assert_eq!(row.waits, 2);

        assert!(store.answer("a", main, t0));
        let row = &store.panel(t0).sessions[0];
        assert_eq!(row.state, SessionState::Waiting);
        assert_eq!(row.request, Some(sub));
        assert_eq!(row.detail.as_deref(), Some("Bash: rm x"));
        assert!(store.answer("a", sub, t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);
    }

    #[test]
    fn each_agent_is_released_by_its_own_events_and_a_prompt_releases_all() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let main = store
            .apply(held_by("a", "git push", None), Activity::Waiting, t0)
            .unwrap();
        let sub = store
            .apply(held_by("a", "rm x", Some("agent-1")), Activity::Waiting, t0)
            .unwrap();
        // The subagent was denied in the editor and moved on.
        let moved_on = tool("a", Hold::ToolStart, bash("ls", Some("agent-1")));
        let t0 = t0 + AT_ONCE;
        store.apply(moved_on, Activity::Working, t0);
        assert!(!store.holds("a", sub, t0));
        assert!(store.holds("a", main, t0));
        assert_eq!(store.panel(t0).sessions[0].waits, 1);

        let again = store
            .apply(held_by("a", "rm y", Some("agent-1")), Activity::Waiting, t0)
            .unwrap();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        assert!(!store.holds("a", main, t0) && !store.holds("a", again, t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);
    }

    fn started(id: &str, call: Option<Call>, tool_use: &str) -> SessionEvent {
        let running = call
            .as_ref()
            .and_then(|call| call.agent.clone())
            .map(Subagent::Running);
        SessionEvent {
            tool_use: Some(tool_use.into()),
            subagent: running,
            ..tool(id, Hold::ToolStart, call)
        }
    }

    fn ended(id: &str, call: Option<Call>, tool_use: &str) -> SessionEvent {
        SessionEvent {
            tool_use: Some(tool_use.into()),
            ..tool(id, Hold::ToolEnd, call)
        }
    }

    #[test]
    fn calls_one_agent_makes_at_once_wait_beside_each_other() {
        // The order and gaps of a real Claude Code 2.1.352 session.
        let mut store = Store::default();
        let t0 = Instant::now();
        let at = |ms| t0 + Duration::from_millis(ms);
        let ask = |command| held_by("a", command, None);
        store.apply(started("a", bash("one", None), "t1"), Activity::Working, t0);
        let one = store.apply(ask("one"), Activity::Waiting, at(29)).unwrap();
        store.apply(
            started("a", bash("two", None), "t2"),
            Activity::Working,
            at(87),
        );
        let two = store.apply(ask("two"), Activity::Waiting, at(110)).unwrap();
        assert!(store.holds("a", one, at(110)) && store.holds("a", two, at(110)));
        // Its request can come long after its call began: still at once.
        store.apply(
            ended("a", bash("one", None), "t1"),
            Activity::Working,
            at(4000),
        );
        assert!(!store.holds("a", one, at(4000)) && store.holds("a", two, at(4000)));
        // Refused in the editor, and Claude's next call comes later.
        store.apply(
            started("a", bash("three", None), "t3"),
            Activity::Working,
            at(9000),
        );
        assert!(!store.holds("a", two, at(9000)));
        assert_eq!(
            store.panel(at(9000)).sessions[0].state,
            SessionState::Working
        );
    }

    #[test]
    fn a_calls_end_releases_that_call_and_not_the_next_like_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let edit = |text: &str| {
            Some(Call {
                agent: None,
                tool: "Edit".into(),
                input: serde_json::json!({ "file_path": "/p/a.rs", "old_string": text }),
            })
        };
        store.apply(started("a", edit("x"), "t1"), Activity::Working, t0);
        store.apply(started("a", edit("y"), "t2"), Activity::Working, t0);
        let ask = tool("a", Hold::Request { answerable: true }, edit("y"));
        let second = store.apply(ask, Activity::Waiting, t0).unwrap();
        store.apply(ended("a", edit("x"), "t1"), Activity::Working, t0);
        assert!(store.holds("a", second, t0));
        store.apply(ended("a", edit("y"), "t2"), Activity::Working, t0);
        assert!(!store.holds("a", second, t0));
    }

    #[test]
    fn a_turns_end_leaves_a_background_subagents_request_waiting() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let ask = || held_by("a", "npm test", Some("g"));
        let finish = |idle_prompt| SessionEvent {
            idle_prompt,
            ..event("a", "/p/peal")
        };
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(
            started("a", bash("npm test", Some("g")), "t1"),
            Activity::Working,
            t0,
        );
        let main = store.apply(held("a"), Activity::Waiting, t0).unwrap();
        let sub = store.apply(ask(), Activity::Waiting, t0).unwrap();
        store.apply(finish(false), Activity::Finished, t0);
        assert!(!store.holds("a", main, t0) && store.holds("a", sub, t0));
        // The idle prompt a minute later says nothing new.
        store.apply(finish(true), Activity::Finished, t0);
        assert!(store.holds("a", sub, t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Waiting);
        // Answered, only the subagent is left working.
        assert!(store.answer("a", sub, t0));
        let row = &store.panel(t0).sessions[0];
        assert_eq!((row.state, row.mid_turn), (SessionState::Working, false));

        // Asking after the turn ended is the same, and your next prompt
        // isn't an answer to it.
        let again = store.apply(ask(), Activity::Waiting, t0).unwrap();
        let prompt = SessionEvent {
            prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(prompt, Activity::Working, t0);
        assert!(store.holds("a", again, t0));
        assert!(store.answer("a", again, t0));
        assert!(store.panel(t0).sessions[0].mid_turn);
    }

    #[test]
    fn an_interrupt_with_no_stop_takes_every_request_with_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let sub = store
            .apply(held_by("a", "npm test", Some("g")), Activity::Waiting, t0)
            .unwrap();
        let idle = SessionEvent {
            idle_prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(idle, Activity::Finished, t0);
        assert!(!store.holds("a", sub, t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Finished);
    }

    #[test]
    fn a_subagent_that_stops_takes_its_request_with_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        let sub = store
            .apply(held_by("a", "npm test", Some("g")), Activity::Waiting, t0)
            .unwrap();
        store.apply(subagent("g", Subagent::Stopped), Activity::Subagent, t0);
        assert!(!store.holds("a", sub, t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);
    }

    #[test]
    fn a_long_call_keeps_its_session_and_keep_awake() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(
            started("a", bash("cargo build", None), "t1"),
            Activity::Working,
            t0,
        );
        store.keep_awake(Some(KeepAwake::Session("a".into())));
        let later = t0 + WORKING_STALE * 3;
        store.prune(later);
        assert!(store.awake(later).is_some());
        store.apply(
            ended("a", bash("cargo build", None), "t1"),
            Activity::Working,
            later,
        );
        let quiet = later + WORKING_STALE;
        store.prune(quiet);
        assert!(store.awake(quiet).is_none());
        assert!(store.panel(quiet).sessions.is_empty());
    }

    #[test]
    fn a_questions_late_pre_tool_use_is_not_a_second_request() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let question = |extra: serde_json::Value| {
            let mut input = serde_json::json!({ "questions": [{ "question": "Which?" }] });
            input
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            Some(Call {
                agent: None,
                tool: "AskUserQuestion".into(),
                input,
            })
        };
        let none = serde_json::json!({});
        let ask = tool(
            "a",
            Hold::Request { answerable: true },
            question(none.clone()),
        );
        store.apply(ask, Activity::Waiting, t0);
        store.apply(started("a", question(none), "t1"), Activity::Waiting, t0);
        assert_eq!(store.panel(t0).sessions[0].waits, 1);
        // Answered in the editor: the call ends with the answers added.
        let answered = question(serde_json::json!({ "answers": { "Which?": "A" } }));
        store.apply(ended("a", answered, "t1"), Activity::Working, t0);
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);
    }

    #[test]
    fn one_allow_never_covers_what_it_did_not_show() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let write = |id: &str, content: &str, description: &str| {
            let call = Call {
                agent: None,
                tool: "mcp__x__write_file".into(),
                input: serde_json::json!({
                    "path": "README.md", "content": content, "description": description,
                }),
            };
            tool(id, Hold::Request { answerable: true }, Some(call))
        };
        store.apply(write("a", "A", "one"), Activity::Waiting, t0);
        store.apply(write("b", "B", "one"), Activity::Waiting, t0);
        assert_eq!(store.panel(t0).alike, None);
        store.apply(write("c", "A", "in other words"), Activity::Waiting, t0);
        assert_eq!(store.panel(t0).alike.unwrap().members.len(), 2);
    }

    #[test]
    fn a_new_request_behind_an_older_one_still_needs_touch_id() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        assert!(!store.needs_touch_id("a", t0));
        let touch = SessionEvent {
            guard: Some(GuardNote {
                lane: Some(Lane::CantUndo),
                loses: None,
                rule: Rule::TouchId,
                always: None,
            }),
            ..held_by("a", "rm x", Some("g"))
        };
        store.apply(touch, Activity::Waiting, t0);
        assert!(store.needs_touch_id("a", t0));
    }

    #[test]
    fn a_background_subagent_keeps_a_finished_turn_working_until_it_stops() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(subagent("bg", Subagent::Running), Activity::Subagent, t0);
        store.apply(event("a", "/p/peal"), Activity::Finished, t0);
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Working);
        assert_eq!(store.status(t0).working, 1);

        // Its tool calls count it, without reviving the main agent's turn.
        let call = tool("a", Hold::ToolStart, bash("cargo test", Some("bg")));
        store.apply(call, Activity::Working, t0);
        let idle = SessionEvent {
            idle_prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(idle, Activity::Finished, t0);
        assert_eq!(store.panel(t0).sessions[0].subagents, 1);

        store.apply(subagent("bg", Subagent::Stopped), Activity::Subagent, t0);
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Finished);
    }

    #[test]
    fn a_background_task_keeps_a_finished_turn_working_until_a_turn_sees_it_done() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let stop = |running| SessionEvent {
            background: Some(running),
            ..event("a", "/p/peal")
        };
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(stop(1), Activity::Finished, t0);
        let row = &store.panel(t0).sessions[0];
        assert_eq!((row.state, row.background), (SessionState::Working, 1));

        // Nothing is heard while it runs, so it outlasts a finished turn.
        let idle = SessionEvent {
            idle_prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(idle, Activity::Finished, t0);
        let later = t0 + FINISHED_STALE + Duration::from_secs(60);
        store.prune(later);
        assert_eq!(store.panel(later).sessions[0].state, SessionState::Working);
        assert_eq!(store.status(later).working, 1);

        // Its result starts a turn, which ends with nothing left running.
        store.apply(event("a", "/p/peal"), Activity::Working, later);
        store.apply(stop(0), Activity::Finished, later);
        let row = &store.panel(later).sessions[0];
        assert_eq!((row.state, row.background), (SessionState::Finished, 0));
        assert!(store.panel(later + FINISHED_STALE).sessions.is_empty());
    }

    #[test]
    fn keep_awake_lasts_its_time_or_until_its_sessions_stop_working() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let hour = Duration::from_secs(3600);
        store.keep_awake(Some(KeepAwake::For {
            until: t0 + hour,
            length: hour,
        }));
        assert_eq!(
            store.panel(t0).awake,
            Some(AwakeRow::Left {
                left: hour,
                of: hour
            })
        );
        assert_eq!(store.next_expiry(t0), Some(Duration::from_secs(60)));
        assert_eq!(store.model(t0), wings(Left::Awake, Right::Awake(Some(60))));
        store.prune(t0 + hour);
        assert_eq!(store.awake(t0 + hour), None);

        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(event("b", "/p/web"), Activity::Working, t0);
        store.keep_awake(Some(KeepAwake::Session("a".into())));
        assert_eq!(
            store.panel(t0).awake,
            Some(AwakeRow::Session("a".into(), "peal · a".into()))
        );
        store.apply(event("a", "/p/peal"), Activity::Finished, t0);
        assert_eq!(store.awake(t0), None);

        store.keep_awake(Some(KeepAwake::Always));
        assert!(store.awake(t0 + hour * 100).is_some());
        store.keep_awake(Some(KeepAwake::For {
            until: t0 + hour,
            length: hour,
        }));
        store.add_awake(hour);
        assert_eq!(
            store.panel(t0).awake,
            Some(AwakeRow::Left {
                left: 2 * hour,
                of: 2 * hour
            })
        );

        store.keep_awake(Some(KeepAwake::Sessions));
        assert!(store.awake(t0).is_some());
        store.apply(event("b", "/p/web"), Activity::Finished, t0);
        assert_eq!(store.awake(t0), None);
    }

    #[test]
    fn the_lid_holds_only_while_awake_and_as_the_power_allows() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let battery = |percent| Power {
            on_battery: true,
            percent: Some(percent),
        };
        store.set_lid(Lid::Charger, true);
        assert!(!store.lid_wanted(t0));
        store.keep_awake(Some(KeepAwake::Always));
        assert!(store.lid_wanted(t0));
        store.set_power(battery(80));
        assert!(!store.lid_wanted(t0));
        store.set_lid(Lid::Battery, true);
        assert!(store.lid_wanted(t0));
        store.set_power(battery(5));
        assert!(!store.lid_wanted(t0));
        store.set_power(battery(12));
        assert!(store.lid_wanted(t0));
        store.set_lid_floor(15);
        assert!(!store.lid_wanted(t0));
    }

    #[test]
    fn allow_always_names_what_else_it_covers_and_what_it_let_go() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let waiting = |id: &str, command: &str, always: Option<&str>| SessionEvent {
            hold: Hold::Request { answerable: true },
            call: bash(command, None),
            guard: always.map(|rule| GuardNote {
                lane: None,
                loses: None,
                rule: Rule::Ask,
                always: Some(rule.into()),
            }),
            ..event(id, "/p/web")
        };
        store.apply(
            waiting("a", "npm test -- cart", Some("npm test:*")),
            Activity::Waiting,
            t0,
        );
        store.apply(
            waiting("b", "npm test -- auth", None),
            Activity::Waiting,
            t0,
        );
        store.apply(waiting("c", "rm -rf build", None), Activity::Waiting, t0);
        let row = |store: &Store, id: &str| {
            store
                .panel(t0)
                .sessions
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
        };
        assert_eq!(row(&store, "a").covers, 1);

        let request = row(&store, "a").request.unwrap();
        store.note_always("a", request, t0);
        assert!(store.answer("a", request, t0));
        // Still waiting: nothing let it go yet, so the row says nothing.
        assert_eq!(row(&store, "b").allowed, None);
        store.apply(
            tool("b", Hold::ToolEnd, bash("npm test -- auth", None)),
            Activity::Working,
            t0,
        );
        assert_eq!(
            row(&store, "b").allowed.as_deref(),
            Some("allowed by npm test:*")
        );
        assert_eq!(row(&store, "c").allowed, None);

        // c answered by hand afterwards says nothing about the rule.
        let c = row(&store, "c").request.unwrap();
        store.note_always("a", request, t0);
        assert!(store.answer("c", c, t0));
        assert_eq!(row(&store, "c").allowed, None);
    }

    #[test]
    fn the_trail_keeps_the_last_five_calls_and_the_plan_its_latest_list() {
        let mut store = Store::default();
        let t0 = Instant::now();
        for (n, command) in ["a", "b", "c", "d", "e", "f"].into_iter().enumerate() {
            let step = SessionEvent {
                step: Some(("Bash".into(), Some(command.into()))),
                ..tool("a", Hold::ToolStart, bash(command, None))
            };
            store.apply(step, Activity::Working, t0 + Duration::from_secs(n as u64));
        }
        let todos = |states: &[TodoState]| SessionEvent {
            plan: Some(
                states
                    .iter()
                    .enumerate()
                    .map(|(n, state)| (format!("Step {n}"), *state))
                    .collect(),
            ),
            ..event("a", "/p/peal")
        };
        store.apply(
            todos(&[TodoState::Done, TodoState::Doing]),
            Activity::Working,
            t0,
        );
        // A request and its answer replace the session's state, not its trail.
        store.apply(held("a"), Activity::Waiting, t0);
        let now = t0 + Duration::from_secs(10);
        let row = &store.panel(now).sessions[0];
        let commands: Vec<_> = row.trail.iter().map(|s| s.argument.as_deref()).collect();
        assert_eq!(
            commands,
            [Some("f"), Some("e"), Some("d"), Some("c"), Some("b")]
        );
        assert_eq!(row.trail[0].age, Duration::from_secs(5));
        assert_eq!(row.plan.len(), 2);
        // Your next prompt keeps a list with work left, not one that's done.
        let prompt = || SessionEvent {
            prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(prompt(), Activity::Working, now);
        assert_eq!(store.panel(now).sessions[0].plan.len(), 2);
        store.apply(todos(&[TodoState::Done; 2]), Activity::Working, now);
        assert_eq!(store.panel(now).sessions[0].plan.len(), 2);
        store.apply(prompt(), Activity::Working, now);
        assert!(store.panel(now).sessions[0].plan.is_empty());
        store.apply(todos(&[TodoState::Doing]), Activity::Working, now);
        store.apply(todos(&[]), Activity::Working, now);
        assert!(store.panel(now).sessions[0].plan.is_empty());
        store.apply(event("a", "/p/peal"), Activity::Ended, now);
        store.apply(event("a", "/p/peal"), Activity::Started, now);
        assert!(store.panel(now).sessions.is_empty());
    }

    #[test]
    fn sessions_waiting_on_the_same_call_are_alike() {
        let mut store = Store::default();
        let t0 = Instant::now();
        let ask = |id: &str, folder: &str, command: &str, agent: Option<&str>| SessionEvent {
            detail: Some(format!("Bash: {command}")),
            ..tool(id, Hold::Request { answerable: true }, bash(command, agent)).with_folder(folder)
        };
        store.apply(ask("w", "/p/web", "npm test", None), Activity::Waiting, t0);
        assert_eq!(store.panel(t0).alike, None);
        store.apply(
            ask("s", "/p/shop", "npm test", Some("a1")),
            Activity::Waiting,
            t0,
        );
        store.apply(
            ask("l", "/p/web", "npm run lint", None),
            Activity::Waiting,
            t0,
        );
        let touch = SessionEvent {
            guard: Some(GuardNote {
                lane: None,
                loses: None,
                rule: Rule::TouchId,
                always: None,
            }),
            ..ask("t", "/p/docs", "npm test", None)
        };
        store.apply(touch, Activity::Waiting, t0);
        let alike = store.panel(t0).alike.unwrap();
        assert_eq!(alike.tool, "Bash");
        assert_eq!(alike.detail, "Bash: npm test");
        let ids: Vec<&str> = alike.members.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"w") && ids.contains(&"s"));
        assert_eq!(alike.folders.len(), 2);
        assert!(alike.folders.iter().all(|(_, count)| *count == 1));

        for (id, request) in &alike.members {
            assert!(store.answer(id, *request, t0));
        }
        store.note_alike(&["w".into(), "s".into()], t0);
        let row = |id: &str| {
            store
                .panel(t0)
                .sessions
                .into_iter()
                .find(|s| s.id == id)
                .unwrap()
        };
        assert_eq!(row("w").allowed.as_deref(), Some("allowed with 1 other"));
        assert_eq!(store.panel(t0).alike, None);
    }

    #[test]
    fn a_dispatched_run_stays_finished_after_its_session_ends() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.set_runs(vec![Run {
            session: "d".into(),
            project: "/p/web".into(),
            dir: "/p/web".into(),
            branch: None,
            prompt: "Fix it".into(),
            mode: "default".into(),
            started: 0,
            ended: Some(1),
            stopped: true,
        }]);
        store.apply(event("d", "/p/web"), Activity::Working, t0);
        store.apply(event("d", "/p/web"), Activity::Ended, t0);
        let row = &store.panel(t0).sessions[0];
        assert_eq!(row.state, SessionState::Finished);
        assert!(row.run.is_some());

        store.apply(event("e", "/p/web"), Activity::Working, t0);
        store.apply(event("e", "/p/web"), Activity::Ended, t0);
        assert_eq!(store.panel(t0).sessions.len(), 1);
    }

    #[test]
    fn an_interrupt_takes_the_turns_subagents_with_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, t0);
        store.apply(subagent("bg", Subagent::Running), Activity::Subagent, t0);
        let idle = SessionEvent {
            idle_prompt: true,
            ..event("a", "/p/peal")
        };
        store.apply(idle, Activity::Finished, t0);
        let row = &store.panel(t0).sessions[0];
        assert_eq!(row.state, SessionState::Finished);
        assert_eq!(row.subagents, 0);
    }

    #[test]
    fn letting_go_keeps_the_session_waiting() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        store.let_go("a", request("a", &store));
        assert!(!holds(&store, "a", t0));
        assert_eq!(store.panel(t0).sessions[0].state, SessionState::Waiting);
    }

    #[test]
    fn a_command_has_a_row_and_the_wings_until_something_else_needs_them() {
        let t0 = Instant::now();
        let mut store = Store::default();
        store.command_started(
            7,
            CommandStarted {
                command: "cargo build\n--release".into(),
                cwd: Some("/p/peal".into()),
                tty: Some("/dev/ttys004".into()),
                host: Some("com.apple.Terminal".into()),
            },
            t0,
        );
        // Beside keep awake's cup its minutes would read as minutes left.
        store.keep_awake(Some(KeepAwake::Always));
        assert_eq!(store.model(t0), wings(Left::Command, Right::Command(0)));
        assert_eq!(store.next_expiry(t0), Some(Duration::from_secs(60)));
        let later = t0 + Duration::from_secs(150);
        assert_eq!(store.model(later), wings(Left::Command, Right::Command(2)));
        assert_eq!(store.next_expiry(later), Some(Duration::from_secs(30)));

        let panel = store.panel(later);
        let row = &panel.sessions[0];
        assert_eq!((row.project.as_str(), row.command), ("peal", true));
        assert_eq!(row.title.as_deref(), Some("cargo build"));
        assert_eq!(row.tty.as_deref(), Some("/dev/ttys004"));

        store.set_track(track("t", true), later);
        assert_eq!(store.model(later), wings(Left::Art(None), Right::Meter));
        store.command_ended(7);
        assert!(store.panel(later).sessions.is_empty());
        store.clear_music();
        assert_eq!(store.model(later), wings(Left::Awake, Right::Awake(None)));
    }

    #[test]
    fn panel_position_advances_only_while_playing_and_stops_at_the_end() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.set_track(track("t1", true), t0);
        let later = store.panel(t0 + Duration::from_secs(5)).music.unwrap();
        assert_eq!(later.track.position, Duration::from_secs(15));
        let way_later = store.panel(t0 + Duration::from_secs(9999)).music.unwrap();
        assert_eq!(way_later.track.position, Duration::from_secs(329));
        store.set_track(track("t1", false), t0);
        let paused = store.panel(t0 + Duration::from_secs(5)).music.unwrap();
        assert_eq!(paused.track.position, Duration::from_secs(10));
    }
}
