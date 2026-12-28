//! `~/.config/peal/config.json`, and what it decides. The settings panel and
//! the file are two views of this one struct. Every field has a default, so
//! a partial file, or none, works; unknown fields are ignored.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::banner::{Origin, Sound};
use crate::claude::Kind;
use crate::guard::Lane;

/// The system's alert sounds, in `/System/Library/Sounds`.
pub const SOUNDS: &[&str] = &[
    "Basso",
    "Blow",
    "Bottle",
    "Frog",
    "Funk",
    "Glass",
    "Hero",
    "Morse",
    "Ping",
    "Pop",
    "Purr",
    "Sosumi",
    "Submarine",
    "Tink",
];
pub const NO_SOUND: &str = "None";

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub notch: NotchConfig,
    pub spotify: SourceConfig,
    pub claude: ClaudeConfig,
    /// Anything that runs `peal notify`.
    pub scripts: SourceConfig,
    pub look: Look,
    pub guard: Guard,
    pub usage: UsageConfig,
    pub commands: CommandsConfig,
    pub shortcuts: Shortcuts,
    pub rules: Rules,
    pub quiet_hours: QuietHours,
    pub arrivals: Arrivals,
    pub warnings: Warnings,
    pub panel: PanelConfig,
    pub shelf: ShelfConfig,
}

/// Each kind of event Peal announces, one row of the Alerts table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Approval,
    Question,
    Waiting,
    Finished,
    Helper,
    Track,
    CommandPassed,
    CommandFailed,
    Notify,
    Peal,
}

impl Event {
    pub const ALL: [Event; 10] = [
        Event::Approval,
        Event::Question,
        Event::Waiting,
        Event::Finished,
        Event::Helper,
        Event::Track,
        Event::CommandPassed,
        Event::CommandFailed,
        Event::Notify,
        Event::Peal,
    ];

    pub fn of(origin: Origin) -> Self {
        match origin {
            Origin::Claude(Kind::Approval) => Event::Approval,
            Origin::Claude(Kind::Question) => Event::Question,
            Origin::Claude(Kind::Waiting) => Event::Waiting,
            Origin::Claude(Kind::Finished) => Event::Finished,
            Origin::Claude(Kind::Subagent) => Event::Helper,
            Origin::Spotify => Event::Track,
            Origin::Command { passed: true, .. } => Event::CommandPassed,
            Origin::Command { passed: false, .. } => Event::CommandFailed,
            Origin::Script => Event::Notify,
            Origin::Peal => Event::Peal,
        }
    }

    /// Its key under `rules` in config.json.
    pub fn key(self) -> &'static str {
        match self {
            Event::Approval => "approval",
            Event::Question => "question",
            Event::Waiting => "waiting",
            Event::Finished => "finished",
            Event::Helper => "helper",
            Event::Track => "track",
            Event::CommandPassed => "commandPassed",
            Event::CommandFailed => "commandFailed",
            Event::Notify => "notify",
            Event::Peal => "peal",
        }
    }

    pub fn default_rule(self) -> EventRule {
        let (seconds, sound, through) = match self {
            Event::Approval => (4.0, "Funk", true),
            Event::Question => (4.0, "Submarine", true),
            Event::Waiting => (4.0, "Ping", false),
            // News, not a question, so it goes sooner.
            Event::Finished => (2.0, "Glass", false),
            Event::Helper => (2.0, "Tink", false),
            Event::Track => (4.0, NO_SOUND, false),
            Event::CommandPassed => (4.0, "Glass", false),
            Event::CommandFailed => (4.0, "Basso", false),
            Event::Notify => (4.0, "Tink", false),
            // A battery running down at night is why the Mac was kept awake.
            Event::Peal => (4.0, "Tink", true),
        };
        EventRule {
            show: Some(Show::DropDown),
            seconds: Some(seconds),
            sound: Some(sound.into()),
            through_quiet_hours: Some(through),
            seconds_to_answer: match self {
                Event::Approval => Some(10.0),
                // More to read, and choices to weigh.
                Event::Question => Some(15.0),
                _ => None,
            },
        }
    }
}

/// How an event shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Show {
    /// From the notch, and a pill on each screen without one. A helper
    /// finishing ripples instead.
    #[default]
    DropDown,
    /// Notification Center, even where there's a notch.
    Banner,
    /// No drop-down, no sound: the panel and the wings still show it.
    Quiet,
}

/// One row of the table. A field the file leaves out is the event's
/// default, filled in when the file is read.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EventRule {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show: Option<Show>,
    /// How long a drop-down stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// How long it stays when the notch can answer it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_to_answer: Option<f64>,
    /// A system sound by name, or "None".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sound: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub through_quiet_hours: Option<bool>,
}

impl EventRule {
    fn fill(&mut self, from: EventRule) {
        self.show = self.show.or(from.show);
        self.seconds = self.seconds.or(from.seconds);
        self.seconds_to_answer = self.seconds_to_answer.or(from.seconds_to_answer);
        self.through_quiet_hours = self.through_quiet_hours.or(from.through_quiet_hours);
        if self.sound.is_none() {
            self.sound = from.sound;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rules {
    pub approval: EventRule,
    pub question: EventRule,
    pub waiting: EventRule,
    pub finished: EventRule,
    pub helper: EventRule,
    pub track: EventRule,
    pub command_passed: EventRule,
    pub command_failed: EventRule,
    pub notify: EventRule,
    pub peal: EventRule,
}

impl Default for Rules {
    fn default() -> Self {
        Self {
            approval: Event::Approval.default_rule(),
            question: Event::Question.default_rule(),
            waiting: Event::Waiting.default_rule(),
            finished: Event::Finished.default_rule(),
            helper: Event::Helper.default_rule(),
            track: Event::Track.default_rule(),
            command_passed: Event::CommandPassed.default_rule(),
            command_failed: Event::CommandFailed.default_rule(),
            notify: Event::Notify.default_rule(),
            peal: Event::Peal.default_rule(),
        }
    }
}

/// The lengths Settings offers; the file takes any.
pub const RULE_SECONDS: [f64; 5] = [1.0, 2.0, 4.0, 6.0, 8.0];
/// The same, for a request with its buttons: time to read it first.
pub const ANSWER_SECONDS: [f64; 6] = [5.0, 8.0, 10.0, 15.0, 20.0, 30.0];

impl Rules {
    pub fn get(&self, event: Event) -> &EventRule {
        match event {
            Event::Approval => &self.approval,
            Event::Question => &self.question,
            Event::Waiting => &self.waiting,
            Event::Finished => &self.finished,
            Event::Helper => &self.helper,
            Event::Track => &self.track,
            Event::CommandPassed => &self.command_passed,
            Event::CommandFailed => &self.command_failed,
            Event::Notify => &self.notify,
            Event::Peal => &self.peal,
        }
    }

    fn get_mut(&mut self, event: Event) -> &mut EventRule {
        match event {
            Event::Approval => &mut self.approval,
            Event::Question => &mut self.question,
            Event::Waiting => &mut self.waiting,
            Event::Finished => &mut self.finished,
            Event::Helper => &mut self.helper,
            Event::Track => &mut self.track,
            Event::CommandPassed => &mut self.command_passed,
            Event::CommandFailed => &mut self.command_failed,
            Event::Notify => &mut self.notify,
            Event::Peal => &mut self.peal,
        }
    }

    fn fill(&mut self) {
        for event in Event::ALL {
            self.get_mut(event).fill(event.default_rule());
        }
    }

    pub fn show(&self, event: Event) -> Show {
        self.get(event).show.unwrap_or_default()
    }

    /// At least half a second and at most a minute, whatever the file says.
    pub fn seconds(&self, event: Event) -> f64 {
        clamp_seconds(self.get(event).seconds)
            .or(event.default_rule().seconds)
            .unwrap_or(4.0)
    }

    /// `seconds`, for a request with its buttons.
    pub fn seconds_to_answer(&self, event: Event) -> f64 {
        clamp_seconds(self.get(event).seconds_to_answer)
            .or(event.default_rule().seconds_to_answer)
            .unwrap_or(10.0)
    }

    pub fn sound_name(&self, event: Event) -> String {
        self.get(event)
            .sound
            .clone()
            .or(event.default_rule().sound)
            .unwrap_or_default()
    }

    /// A name that isn't a system sound falls back to the event's own
    /// rather than going silent.
    pub fn sound(&self, event: Event) -> Sound {
        let name = self.sound_name(event);
        if name == NO_SOUND {
            return Sound::Silent;
        }
        let fallback = event.default_rule().sound.unwrap_or_default();
        SOUNDS
            .iter()
            .find(|s| **s == name)
            .or_else(|| SOUNDS.iter().find(|s| **s == fallback))
            .map_or(Sound::Silent, |s| Sound::Named(s))
    }

    pub fn through_quiet_hours(&self, event: Event) -> bool {
        self.get(event)
            .through_quiet_hours
            .or(event.default_rule().through_quiet_hours)
            .unwrap_or(false)
    }
}

fn clamp_seconds(seconds: Option<f64>) -> Option<f64> {
    seconds
        .filter(|s| s.is_finite())
        .map(|s| s.clamp(0.5, 60.0))
}

/// A stretch of the day when only the events ticked for it drop down or
/// sound. Times are `HH:MM`, local; past midnight is fine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct QuietHours {
    pub enabled: bool,
    pub from: String,
    pub to: String,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            from: "22:00".into(),
            to: "08:00".into(),
        }
    }
}

/// Minutes into the day, from `HH:MM`.
pub fn minutes(time: &str) -> Option<u32> {
    let (h, m) = time.trim().split_once(':')?;
    let (h, m) = (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

impl QuietHours {
    /// A time the file got wrong keeps quiet hours off rather than guessing.
    pub fn active(&self, minute_of_day: u32) -> bool {
        let (Some(from), Some(to)) = (minutes(&self.from), minutes(&self.to)) else {
            return false;
        };
        self.enabled
            && match from.cmp(&to) {
                std::cmp::Ordering::Less => (from..to).contains(&minute_of_day),
                std::cmp::Ordering::Greater => minute_of_day >= from || minute_of_day < to,
                std::cmp::Ordering::Equal => false,
            }
    }
}

/// The pill on a screen without a notch.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Arrivals {
    /// How long it stays; none is as long as the event stays on the notch.
    pub pill_seconds: Option<f64>,
}

/// The pill lengths Settings offers besides "Same".
pub const PILL_SECONDS: [f64; 3] = [4.0, 6.0, 8.0];

impl Config {
    pub fn arrival_time(&self, origin: Origin, pill: bool) -> std::time::Duration {
        let event = Event::of(origin);
        let seconds = clamp_seconds(self.arrivals.pill_seconds.filter(|_| pill))
            .unwrap_or_else(|| self.rules.seconds(event));
        std::time::Duration::from_secs_f64(seconds)
    }

    /// Whether an event drops down with its buttons, where there's a notch.
    pub fn answers(&self, event: Event) -> bool {
        matches!(event, Event::Approval | Event::Question) && self.claude.approve_from_notch
    }
}

/// When Peal speaks up on its own: the account's usage, the battery while
/// kept awake, and where the rings turn clay. Percentages; an empty list
/// turns that warning off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Warnings {
    /// Of the five-hour session, each once per window.
    pub session: Vec<u8>,
    /// Of the week, each once per week.
    pub week: Vec<u8>,
    /// The week would run out well before it resets.
    pub pace: bool,
    /// The pace counts only past this much of the week used, so a busy
    /// Monday doesn't sound like the week running out.
    pub pace_from: u8,
    /// And only when it would run out this many hours before the reset.
    pub pace_hours_early: u32,
    /// On battery while kept awake, each once per discharge.
    pub battery: Vec<u8>,
    /// Below this, on battery, a closed lid sleeps again.
    pub lid_sleeps_at: u8,
    /// The context and session rings turn clay here.
    pub clay_at: u8,
    /// Claude Code's sign-in has ended: Anthropic refuses it, or it stays
    /// expired while a session works.
    pub sign_in: bool,
}

impl Default for Warnings {
    fn default() -> Self {
        Self {
            session: vec![90],
            week: vec![75, 90],
            pace: true,
            pace_from: 50,
            pace_hours_early: 12,
            battery: vec![10],
            lid_sleeps_at: 5,
            clay_at: 80,
            sign_in: true,
        }
    }
}

/// The choices Settings offers; the file takes any percentage.
pub const SESSION_AT: [u8; 3] = [75, 90, 95];
pub const WEEK_AT: [u8; 4] = [50, 75, 90, 95];
pub const BATTERY_AT: [u8; 3] = [20, 15, 10];
pub const LID_AT: [u8; 3] = [3, 5, 10];
pub const CLAY_AT: [u8; 3] = [70, 80, 90];

impl Warnings {
    /// The lid floor, kept where a dead battery can't be the price of it.
    pub fn lid_floor(&self) -> u8 {
        self.lid_sleeps_at.clamp(1, 50)
    }

    pub fn clay(&self) -> f64 {
        f64::from(self.clay_at.clamp(1, 100)) / 100.0
    }
}

/// How much the session list shows before "+N more".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct PanelConfig {
    /// Working sessions with a full row.
    pub rows: usize,
    /// Finished sessions, one line each.
    pub finished_rows: usize,
}

impl Default for PanelConfig {
    fn default() -> Self {
        Self {
            rows: 4,
            finished_rows: 3,
        }
    }
}

/// How many files the shelf holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShelfConfig {
    pub in_transit: usize,
    pub pinned: usize,
}

impl Default for ShelfConfig {
    fn default() -> Self {
        Self {
            in_transit: 4,
            pinned: 8,
        }
    }
}

/// The global shortcuts, written like `ctrl+opt+p`; empty turns one off.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shortcuts {
    pub open: String,
    pub new_session: String,
    pub wake: String,
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self {
            // Not ctrl+opt+space: that switches keyboard layouts once there
            // are two.
            open: "ctrl+opt+p".into(),
            new_session: "ctrl+opt+n".into(),
            wake: "ctrl+opt+w".into(),
        }
    }
}

/// Slow commands: a terminal command that ran long and ended while its
/// terminal wasn't in front arrives, passed or failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CommandsConfig {
    pub enabled: bool,
    /// Only commands that ran at least this long.
    pub after_secs: u64,
    /// Programs never reported: they run as long as you use them.
    pub ignore: Vec<String>,
}

impl Default for CommandsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            after_secs: 30,
            ignore: [
                "vim", "nvim", "vi", "nano", "emacs", "ssh", "less", "more", "man", "top", "htop",
                "btop", "watch", "tail", "claude", "tmux", "screen",
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

/// The lengths a slow command can be set to, in seconds.
pub const SLOW_AFTER: [u64; 3] = [30, 60, 300];

impl CommandsConfig {
    /// Whether a command that ran this long, and ended unseen, is news.
    pub fn reports(&self, command: &str, seconds: f64) -> bool {
        self.enabled && seconds >= self.after_secs as f64 && !self.ignored(command)
    }

    /// Any program in it is one you live in: `cd app && vim` and
    /// `git log | less` run as long as you use them too.
    fn ignored(&self, command: &str) -> bool {
        command
            .split(['\n', ';', '|', '&'])
            .filter_map(program)
            .any(|program| self.ignore.iter().any(|ignored| ignored == program))
    }
}

/// The program a simple command runs: past variables set before it, and
/// past `sudo`, `env`, `time` and the like with their options.
fn program(command: &str) -> Option<&str> {
    let mut words = command.split_whitespace();
    let mut wrapped = false;
    while let Some(word) = words.next() {
        if matches!(
            word,
            "sudo" | "env" | "time" | "exec" | "nohup" | "command" | "builtin" | "noglob"
        ) {
            wrapped = true;
        } else if word.contains('=') {
        } else if wrapped && word.starts_with('-') {
            // `sudo -u me vim`: the option's value isn't the program.
            if matches!(word, "-u" | "-g" | "-C") {
                words.next();
            }
        } else {
            return Some(word.rsplit('/').next().unwrap_or(word));
        }
    }
    None
}

/// Where the usage numbers come from. When they warn is in [`Warnings`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct UsageConfig {
    /// Ask Anthropic every five minutes while a session runs, with Claude
    /// Code's own sign-in. Off, the numbers are only Claude Code's cache.
    pub fetch: bool,
}

impl Default for UsageConfig {
    fn default() -> Self {
        Self { fetch: true }
    }
}

/// What Allow does for each of Guard's lanes. A request Guard can't place
/// always asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Guard {
    pub looks: Rule,
    pub builds: Rule,
    pub reaches_out: Rule,
    pub cant_undo: Rule,
    /// A line in the row says what a lane set to Allow let through.
    pub trace: bool,
}

impl Default for Guard {
    fn default() -> Self {
        Self {
            looks: Rule::Ask,
            builds: Rule::Ask,
            reaches_out: Rule::Ask,
            cant_undo: Rule::TouchId,
            trace: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Rule {
    /// Answered from the notch at once, without asking.
    Allow,
    Ask,
    /// Asks, and Allow from the notch needs Touch ID.
    TouchId,
}

impl Guard {
    /// What can't be undone is never allowed unasked, whatever the file says.
    pub fn rule(&self, lane: Option<Lane>) -> Rule {
        match lane {
            None => Rule::Ask,
            Some(Lane::Looks) => self.looks,
            Some(Lane::Builds) => self.builds,
            Some(Lane::ReachesOut) => self.reaches_out,
            Some(Lane::CantUndo) => match self.cant_undo {
                Rule::Allow => Rule::Ask,
                rule => rule,
            },
        }
    }

    fn rule_mut(&mut self, lane: Lane) -> &mut Rule {
        match lane {
            Lane::Looks => &mut self.looks,
            Lane::Builds => &mut self.builds,
            Lane::ReachesOut => &mut self.reaches_out,
            Lane::CantUndo => &mut self.cant_undo,
        }
    }
}

/// How the notch looks inside. The closed shape is black in every theme: it
/// has to read as the hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Look {
    pub theme: Theme,
    pub accent: Accent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Hardware,
    System,
    Mono,
    Terminal,
    /// Liquid Glass below the camera line on macOS 26; Hardware before it.
    Glass,
}

impl Theme {
    pub const ALL: [Theme; 5] = [
        Theme::Hardware,
        Theme::System,
        Theme::Mono,
        Theme::Terminal,
        Theme::Glass,
    ];
}

/// Allow: the theme's own colour, or the accent colour
/// set in System Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Accent {
    #[default]
    Theme,
    System,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct NotchConfig {
    pub open_on: OpenOn,
    pub no_notch: NoNotch,
    /// `INFocusStatusCenter` needs an entitlement ad-hoc signing can't grant,
    /// so following Focus means arrivals become banners, which Focus filters.
    pub follow_focus: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OpenOn {
    #[default]
    Hover,
    Click,
    /// Only the shortcut, which opens the notch whatever this says.
    Shortcut,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoNotch {
    #[default]
    Pill,
    Banners,
    /// Nothing on screens without a notch.
    Off,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct SourceConfig {
    pub enabled: bool,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self { enabled: true }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ClaudeConfig {
    pub enabled: bool,
    pub approve_from_notch: bool,
    /// No arrival while the session's app is the front app. Matching the
    /// window itself would need Screen Recording.
    pub quiet_when_in_front: bool,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            approve_from_notch: true,
            quiet_when_in_front: false,
        }
    }
}

/// Every on/off switch on the settings board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Switch {
    Spotify,
    Claude,
    Scripts,
    ApproveFromNotch,
    QuietWhenInFront,
    FollowFocus,
    PaceWarning,
    SignInWarning,
    GuardTrace,
    SlowCommands,
    QuietHours,
}

impl Switch {
    pub const ALL: [Switch; 11] = [
        Switch::Spotify,
        Switch::Claude,
        Switch::Scripts,
        Switch::ApproveFromNotch,
        Switch::QuietWhenInFront,
        Switch::FollowFocus,
        Switch::PaceWarning,
        Switch::SignInWarning,
        Switch::GuardTrace,
        Switch::SlowCommands,
        Switch::QuietHours,
    ];

    pub fn get(self, config: &Config) -> bool {
        match self {
            Switch::Spotify => config.spotify.enabled,
            Switch::Claude => config.claude.enabled,
            Switch::Scripts => config.scripts.enabled,
            Switch::ApproveFromNotch => config.claude.approve_from_notch,
            Switch::QuietWhenInFront => config.claude.quiet_when_in_front,
            Switch::FollowFocus => config.notch.follow_focus,
            Switch::PaceWarning => config.warnings.pace,
            Switch::SignInWarning => config.warnings.sign_in,
            Switch::GuardTrace => config.guard.trace,
            Switch::SlowCommands => config.commands.enabled,
            Switch::QuietHours => config.quiet_hours.enabled,
        }
    }

    fn slot(self, config: &mut Config) -> &mut bool {
        match self {
            Switch::Spotify => &mut config.spotify.enabled,
            Switch::Claude => &mut config.claude.enabled,
            Switch::Scripts => &mut config.scripts.enabled,
            Switch::ApproveFromNotch => &mut config.claude.approve_from_notch,
            Switch::QuietWhenInFront => &mut config.claude.quiet_when_in_front,
            Switch::FollowFocus => &mut config.notch.follow_focus,
            Switch::PaceWarning => &mut config.warnings.pace,
            Switch::SignInWarning => &mut config.warnings.sign_in,
            Switch::GuardTrace => &mut config.guard.trace,
            Switch::SlowCommands => &mut config.commands.enabled,
            Switch::QuietHours => &mut config.quiet_hours.enabled,
        }
    }
}

/// One edit from the settings panel.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Switch(Switch, bool),
    OpenOn(OpenOn),
    NoNotch(NoNotch),
    Rule(Event, RuleChange),
    QuietFrom(String),
    QuietTo(String),
    Theme(Theme),
    Accent(Accent),
    Guard(Lane, Rule),
    SlowAfter(u64),
    Ignore(Vec<String>),
    Alert(Alert),
}

/// One cell of the Alerts table.
#[derive(Debug, Clone, PartialEq)]
pub enum RuleChange {
    Show(Show),
    Seconds(f64),
    SecondsToAnswer(f64),
    Sound(String),
    ThroughQuietHours(bool),
}

/// One of the threshold pickers, with what it now holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Alert {
    PillSeconds(Option<f64>),
    Session(Vec<u8>),
    Week(Vec<u8>),
    Battery(Vec<u8>),
    LidSleepsAt(u8),
    ClayAt(u8),
}

/// Which of Peal's own surfaces show an arrival.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Surfaces {
    pub notch: bool,
    pub pills: bool,
}

impl Surfaces {
    pub fn any(self) -> bool {
        self.notch || self.pills
    }
}

/// Where an event is announced, and with what sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// Drop down from the notch (or the pill), playing the sound itself.
    Arrival(Sound),
    Banner(Sound),
    /// The sound and a ripple in the wing: no drop-down, no banner.
    Ripple(Sound),
    Nothing,
}

impl Config {
    pub fn apply(&mut self, change: Change) {
        match change {
            Change::Switch(switch, on) => *switch.slot(self) = on,
            Change::OpenOn(open_on) => self.notch.open_on = open_on,
            Change::NoNotch(no_notch) => self.notch.no_notch = no_notch,
            Change::Rule(event, cell) => {
                let rule = self.rules.get_mut(event);
                match cell {
                    RuleChange::Show(show) => rule.show = Some(show),
                    RuleChange::Seconds(s) => rule.seconds = Some(s),
                    RuleChange::SecondsToAnswer(s) => rule.seconds_to_answer = Some(s),
                    RuleChange::Sound(name) => rule.sound = Some(name),
                    RuleChange::ThroughQuietHours(on) => rule.through_quiet_hours = Some(on),
                }
            }
            Change::QuietFrom(time) => self.quiet_hours.from = time,
            Change::QuietTo(time) => self.quiet_hours.to = time,
            Change::Theme(theme) => self.look.theme = theme,
            Change::Accent(accent) => self.look.accent = accent,
            Change::Guard(lane, rule) => *self.guard.rule_mut(lane) = rule,
            Change::SlowAfter(secs) => self.commands.after_secs = secs,
            Change::Ignore(programs) => self.commands.ignore = programs,
            Change::Alert(alert) => {
                let (a, w) = (&mut self.arrivals, &mut self.warnings);
                match alert {
                    Alert::PillSeconds(s) => a.pill_seconds = s,
                    Alert::Session(at) => w.session = at,
                    Alert::Week(at) => w.week = at,
                    Alert::Battery(at) => w.battery = at,
                    Alert::LidSleepsAt(at) => w.lid_sleeps_at = at,
                    Alert::ClayAt(at) => w.clay_at = at,
                }
            }
        }
    }

    pub fn enabled(&self, origin: Origin) -> bool {
        match origin {
            Origin::Claude(_) => self.claude.enabled,
            Origin::Spotify => self.spotify.enabled,
            Origin::Script => self.scripts.enabled,
            // Asked for by name, `peal run` isn't one of the slow commands.
            Origin::Command { watched, .. } => watched || self.commands.enabled,
            Origin::Peal => true,
        }
    }

    /// The notch where there is one, and a pill on every other screen unless
    /// those are set to banners. "Banners only" never adds a banner while
    /// the notch is showing the same arrival.
    pub fn surfaces(&self, notch: bool, other_screens: bool) -> Surfaces {
        Surfaces {
            notch,
            pills: other_screens && self.notch.no_notch == NoNotch::Pill,
        }
    }

    /// `drawn` is whether Peal draws the arrival itself (the notch, or the
    /// pill); `in_front` whether the app it would bring forward already is;
    /// `quiet` whether it's quiet hours now.
    pub fn route(&self, origin: Origin, drawn: bool, in_front: bool, quiet: bool) -> Route {
        if !self.enabled(origin) {
            return Route::Nothing;
        }
        if matches!(origin, Origin::Claude(_)) && self.claude.quiet_when_in_front && in_front {
            return Route::Nothing;
        }
        let event = Event::of(origin);
        if quiet && !self.rules.through_quiet_hours(event) {
            return Route::Nothing;
        }
        let sound = self.rules.sound(event);
        let show = self.rules.show(event);
        if event == Event::Helper {
            // A banner is the loud kind of notice, so Focus mode, which
            // turns arrivals into banners, silences these.
            return if show == Show::Quiet || self.notch.follow_focus {
                Route::Nothing
            } else {
                Route::Ripple(sound)
            };
        }
        match show {
            Show::Quiet => Route::Nothing,
            Show::Banner => Route::Banner(sound),
            Show::DropDown if drawn && !self.notch.follow_focus => Route::Arrival(sound),
            Show::DropDown
                if !drawn && self.notch.no_notch == NoNotch::Off && !self.notch.follow_focus =>
            {
                Route::Nothing
            }
            Show::DropDown => Route::Banner(sound),
        }
    }
}

pub fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/peal/config.json"))
}

pub fn parse(text: &str) -> serde_json::Result<Config> {
    let mut value: Value = serde_json::from_str(text)?;
    migrate(&mut value);
    let mut config: Config = serde_json::from_value(value)?;
    config.rules.fill();
    Ok(config)
}

/// Keys older versions wrote, moved to where they live now, when the file
/// doesn't already say it there, and taken out.
fn migrate(file: &mut Value) {
    let Some(root) = file.as_object_mut() else {
        return;
    };
    let set = |root: &mut Map<String, Value>, path: &[&str], value: Value| {
        let (last, parents) = path.split_last().expect("a path has a key");
        let mut at = root;
        for key in parents {
            let next = at
                .entry(key.to_string())
                .or_insert_with(|| Value::Object(Map::new()));
            if !next.is_object() {
                return;
            }
            at = next.as_object_mut().expect("checked above");
        }
        at.entry(last.to_string()).or_insert(value);
    };
    let take = |root: &mut Map<String, Value>, section: &str, key: &str| {
        let taken = root
            .get_mut(section)
            .and_then(Value::as_object_mut)
            .and_then(|s| s.remove(key));
        if root
            .get(section)
            .and_then(Value::as_object)
            .is_some_and(Map::is_empty)
        {
            root.remove(section);
        }
        taken
    };

    if take(root, "usage", "sessionWarning") == Some(Value::Bool(false)) {
        set(root, &["warnings", "session"], Value::Array(vec![]));
    }
    if take(root, "usage", "weekWarning") == Some(Value::Bool(false)) {
        set(root, &["warnings", "week"], Value::Array(vec![]));
        set(root, &["warnings", "pace"], Value::Bool(false));
    }
    for (old, event) in [
        ("approval", "approval"),
        ("question", "question"),
        ("waiting", "waiting"),
        ("finished", "finished"),
        ("subagent", "helper"),
    ] {
        if let Some(sound) = take(root, "sounds", old) {
            set(root, &["rules", event, "sound"], sound);
        }
    }
    root.remove("sounds");
    let quiet = || Value::String("quiet".into());
    if take(root, "claude", "onlyWhenNeeded") == Some(Value::Bool(true)) {
        set(root, &["rules", "finished", "show"], quiet());
        set(root, &["rules", "helper", "show"], quiet());
    }
    if take(root, "claude", "subagents") == Some(Value::Bool(false)) {
        set(root, &["rules", "helper", "show"], quiet());
    }
    if take(root, "commands", "soundOnPass") == Some(Value::Bool(false)) {
        set(root, &["rules", "commandPassed", "sound"], NO_SOUND.into());
    }
    // 0.9 wrote its pill default, 4 s, into every file it saved. "Same"
    // gives the same lengths now, finished sessions' 2 s included.
    if root
        .get("arrivals")
        .is_some_and(|a| a.get("seconds").is_some() && a.get("pillSeconds") == Some(&4.0.into()))
    {
        take(root, "arrivals", "pillSeconds");
    }
    if let Some(seconds) = take(root, "arrivals", "seconds") {
        for event in Event::ALL {
            if !matches!(event, Event::Finished | Event::Helper) {
                set(root, &["rules", event.key(), "seconds"], seconds.clone());
            }
        }
    }
    if let Some(seconds) = take(root, "arrivals", "finishedSeconds") {
        set(root, &["rules", "finished", "seconds"], seconds);
    }
}

/// No file is the defaults. A file that doesn't parse is an error, so the
/// caller can keep what it has rather than reset everything over a typo.
pub fn load(path: &Path) -> io::Result<Config> {
    load_and_check(path).map(|(config, _)| config)
}

/// Also whether the file should be written out again: it's missing, leaves
/// settings out, or still has keys an older version wrote. Written whole,
/// every setting can be found in it.
pub fn load_and_check(path: &Path) -> io::Result<(Config, bool)> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let config = parse(&text)?;
            let file: Value = serde_json::from_str(&text)?;
            let whole = serde_json::to_value(&config)?;
            Ok((config, file != whole))
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok((Config::default(), true)),
        Err(err) => Err(err),
    }
}

/// Written whole and renamed into place, so a reader never sees half a file.
/// A symlink (a config kept in dotfiles) is written through, not replaced,
/// and a file that doesn't parse is kept beside the new one as
/// `.invalid`, since the settings it held can't be carried over.
/// Where a write to `path` should land: through a symlink, even one whose
/// target doesn't exist yet.
fn target(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    match std::fs::read_link(path) {
        Ok(link) => path.parent().map_or(link.clone(), |dir| dir.join(&link)),
        Err(_) => path.to_path_buf(),
    }
}

pub fn save(config: &Config, path: &Path) -> io::Result<()> {
    let path = target(path);
    std::fs::create_dir_all(path.parent().expect("the config path has a parent"))?;
    if let Ok(bytes) = std::fs::read(&path)
        && std::str::from_utf8(&bytes).map_or(true, |text| parse(text).is_err())
    {
        let kept = path.with_extension("json.invalid");
        std::fs::copy(&path, &kept)?;
        peal_proto::log!(
            "{} didn't parse; kept as {}",
            path.display(),
            kept.display()
        );
    }
    let temp = path.with_extension("json.tmp");
    std::fs::write(&temp, serde_json::to_string_pretty(config)? + "\n")?;
    std::fs::rename(&temp, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_readme_example_parses_and_the_rest_defaults() {
        let config = parse(
            r#"{
              "notch":   { "openOn": "click", "noNotch": "banners" },
              "spotify": { "enabled": false },
              "claude":  { "enabled": true, "approveFromNotch": false },
              "somethingNew": 1
            }"#,
        )
        .unwrap();
        assert_eq!(config.notch.open_on, OpenOn::Click);
        assert_eq!(config.notch.no_notch, NoNotch::Banners);
        assert!(!config.spotify.enabled);
        assert!(!config.claude.approve_from_notch);
        assert!(config.scripts.enabled);
        assert_eq!(config.rules.sound(Event::Approval), Sound::Named("Funk"));
        assert_eq!(parse("{}").unwrap(), Config::default());
    }

    #[test]
    fn the_look_parses_and_unknown_themes_are_an_error() {
        let config = parse(r#"{ "look": { "theme": "terminal", "accent": "system" } }"#).unwrap();
        assert_eq!(
            config.look,
            Look {
                theme: Theme::Terminal,
                accent: Accent::System,
            }
        );
        assert_eq!(parse("{}").unwrap().look.theme, Theme::Hardware);
        assert!(parse(r#"{ "look": { "theme": "neon" } }"#).is_err());
        let mut config = Config::default();
        config.apply(Change::Theme(Theme::Glass));
        config.apply(Change::Accent(Accent::System));
        assert_eq!(config.look.theme, Theme::Glass);
        assert_eq!(config.look.accent, Accent::System);
    }

    #[test]
    fn a_bad_file_is_an_error_not_the_defaults() {
        assert!(parse(r#"{"notch": {"openOn": "wave"}}"#).is_err());
        assert!(parse("{").is_err());
    }

    #[test]
    fn saves_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("peal-config-{}", std::process::id()));
        let path = dir.join("config.json");
        assert_eq!(load(&path).unwrap(), Config::default());
        let mut config = Config::default();
        config.apply(Change::Switch(Switch::FollowFocus, true));
        config.apply(Change::Rule(
            Event::Finished,
            RuleChange::Sound(NO_SOUND.into()),
        ));
        save(&config, &path).unwrap();
        assert_eq!(load(&path).unwrap(), config);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_writes_through_a_symlink_and_keeps_a_file_that_did_not_parse() {
        let dir = std::env::temp_dir().join(format!("peal-config-link-{}", std::process::id()));
        let dotfiles = dir.join("dotfiles");
        std::fs::create_dir_all(&dotfiles).unwrap();
        let real = dotfiles.join("peal.json");
        std::fs::write(&real, b"{ \"oops\": \xe9 }").unwrap();
        let link = dir.join("config.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();

        save(&Config::default(), &link).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(load(&real).unwrap(), Config::default());
        assert_eq!(
            std::fs::read(dotfiles.join("peal.json.invalid")).unwrap(),
            b"{ \"oops\": \xe9 }"
        );

        let dangling = dir.join("dangling.json");
        std::os::unix::fs::symlink(dotfiles.join("new.json"), &dangling).unwrap();
        save(&Config::default(), &dangling).unwrap();
        assert!(
            std::fs::symlink_metadata(&dangling)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(load(&dotfiles.join("new.json")).unwrap(), Config::default());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn every_switch_flips_its_own_field() {
        for switch in Switch::ALL {
            let mut config = Config::default();
            let before = switch.get(&config);
            config.apply(Change::Switch(switch, !before));
            assert_eq!(switch.get(&config), !before);
            for other in Switch::ALL.into_iter().filter(|s| *s != switch) {
                assert_eq!(other.get(&config), other.get(&Config::default()));
            }
        }
    }

    #[test]
    fn other_screens_get_the_pill_unless_set_to_banners() {
        let pill = Config::default();
        let both = pill.surfaces(true, true);
        assert!(both.notch && both.pills);
        let lid_closed = pill.surfaces(false, true);
        assert!(!lid_closed.notch && lid_closed.pills);
        assert!(!pill.surfaces(true, false).pills);

        let mut banners = Config::default();
        banners.notch.no_notch = NoNotch::Banners;
        assert_eq!(
            banners.surfaces(true, true),
            Surfaces {
                notch: true,
                pills: false
            }
        );
        let nothing_drawn = banners.surfaces(false, true);
        assert!(!nothing_drawn.any());
        assert_eq!(
            banners.route(Origin::Script, nothing_drawn.any(), false, false),
            Route::Banner(Sound::Named("Tink"))
        );
    }

    #[test]
    fn a_slow_command_is_news_unless_short_or_one_you_live_in() {
        let commands = CommandsConfig::default();
        assert!(commands.reports("cargo build --release", 45.0));
        assert!(!commands.reports("cargo build --release", 12.0));
        assert!(!commands.reports("vim notes.md", 900.0));
        assert!(!commands.reports("sudo /usr/bin/ssh host", 900.0));
        assert!(!commands.reports("RUST_LOG=debug tail -f log", 900.0));
        assert!(commands.reports("make test", 30.0));
        assert!(!commands.reports("cd notes && vim today.md", 900.0));
        assert!(!commands.reports("git log --stat | less", 900.0));
        assert!(!commands.reports("sudo -u deploy ssh box", 900.0));
        assert!(!commands.reports("env TERM=xterm htop", 900.0));
        assert!(commands.reports("npm test && npm run build", 90.0));
        let off = CommandsConfig {
            enabled: false,
            ..CommandsConfig::default()
        };
        assert!(!off.reports("make test", 300.0));
    }

    #[test]
    fn guard_asks_by_default_and_never_allows_what_cannot_be_undone() {
        let config = parse(r#"{ "guard": { "looks": "allow", "cantUndo": "allow" } }"#).unwrap();
        assert_eq!(config.guard.rule(Some(Lane::Looks)), Rule::Allow);
        assert_eq!(config.guard.rule(Some(Lane::Builds)), Rule::Ask);
        assert_eq!(config.guard.rule(Some(Lane::CantUndo)), Rule::Ask);
        assert_eq!(config.guard.rule(None), Rule::Ask);
        let defaults = Guard::default();
        assert_eq!(defaults.rule(Some(Lane::CantUndo)), Rule::TouchId);
        assert_eq!(defaults.rule(Some(Lane::Looks)), Rule::Ask);
        assert!(parse(r#"{ "guard": { "looks": "sometimes" } }"#).is_err());
    }

    #[test]
    fn every_event_has_its_own_rule_and_a_partial_one_keeps_its_defaults() {
        let config = parse(
            r#"{ "rules": {
                "approval": { "sound": "Hero" },
                "finished": { "show": "banner", "seconds": 0 },
                "track": { "sound": "Kazoo", "seconds": 1e9 }
            } }"#,
        )
        .unwrap();
        let rules = &config.rules;
        assert_eq!(rules.sound(Event::Approval), Sound::Named("Hero"));
        assert_eq!(rules.seconds(Event::Approval), 4.0);
        // A file from before requests came with their buttons.
        assert_eq!(rules.seconds_to_answer(Event::Approval), 10.0);
        assert_eq!(config.rules.approval.seconds_to_answer, Some(10.0));
        assert_eq!(config.rules.finished.seconds_to_answer, None);
        assert!(rules.through_quiet_hours(Event::Approval));
        assert_eq!(rules.show(Event::Finished), Show::Banner);
        assert_eq!(rules.seconds(Event::Finished), 0.5);
        // An unknown sound is the event's own, here none.
        assert_eq!(rules.sound(Event::Track), Sound::Silent);
        assert_eq!(rules.seconds(Event::Track), 60.0);
        assert_eq!(rules.sound(Event::CommandFailed), Sound::Named("Basso"));
        // Read, every field is there to write back.
        assert_eq!(config.rules.finished.sound.as_deref(), Some("Glass"));
        for event in Event::ALL {
            let rule = config.rules.get(event);
            assert!(rule.show.is_some() && rule.seconds.is_some() && rule.sound.is_some());
        }
    }

    #[test]
    fn arrivals_last_their_event_s_length_and_the_pill_its_own_if_set() {
        use std::time::Duration;
        let mut config = Config::default();
        let finished = Origin::Claude(Kind::Finished);
        let approval = Origin::Claude(Kind::Approval);
        assert_eq!(config.arrival_time(finished, false), Duration::from_secs(2));
        assert_eq!(config.arrival_time(finished, true), Duration::from_secs(2));
        assert_eq!(config.arrival_time(approval, false), Duration::from_secs(4));
        config.arrivals.pill_seconds = Some(8.0);
        assert_eq!(config.arrival_time(finished, true), Duration::from_secs(8));
        assert_eq!(config.arrival_time(finished, false), Duration::from_secs(2));
        config.apply(Change::Rule(Event::Approval, RuleChange::Seconds(f64::NAN)));
        assert_eq!(config.arrival_time(approval, false), Duration::from_secs(4));
    }

    #[test]
    fn routes_follow_each_event_s_rule() {
        let config = Config::default();
        let finished = Origin::Claude(Kind::Finished);
        let glass = Sound::Named("Glass");
        assert_eq!(
            config.route(finished, true, false, false),
            Route::Arrival(glass)
        );
        assert_eq!(
            config.route(finished, false, false, false),
            Route::Banner(glass)
        );
        assert_eq!(
            config.route(Origin::Spotify, true, true, false),
            Route::Arrival(Sound::Silent)
        );
        assert_eq!(
            config.route(
                Origin::Command {
                    passed: false,
                    watched: false
                },
                true,
                false,
                false
            ),
            Route::Arrival(Sound::Named("Basso"))
        );

        let mut quiet = config.clone();
        quiet.claude.quiet_when_in_front = true;
        assert_eq!(quiet.route(finished, true, true, false), Route::Nothing);
        assert_eq!(
            quiet.route(Origin::Script, true, true, false),
            Route::Arrival(Sound::Named("Tink"))
        );

        let mut ruled = config.clone();
        ruled.apply(Change::Rule(Event::Finished, RuleChange::Show(Show::Quiet)));
        ruled.apply(Change::Rule(
            Event::CommandPassed,
            RuleChange::Show(Show::Banner),
        ));
        assert_eq!(ruled.route(finished, true, false, false), Route::Nothing);
        assert_eq!(
            ruled.route(
                Origin::Command {
                    passed: true,
                    watched: false
                },
                true,
                false,
                false
            ),
            Route::Banner(glass)
        );

        let mut focus = config.clone();
        focus.notch.follow_focus = true;
        assert_eq!(
            focus.route(finished, true, false, false),
            Route::Banner(glass)
        );

        let mut off = config.clone();
        off.scripts.enabled = false;
        assert_eq!(
            off.route(Origin::Script, true, false, false),
            Route::Nothing
        );

        let mut no_notch = config;
        no_notch.notch.no_notch = NoNotch::Off;
        assert_eq!(
            no_notch.route(Origin::Script, false, false, false),
            Route::Nothing
        );
        assert_eq!(
            no_notch.route(Origin::Script, true, false, false),
            Route::Arrival(Sound::Named("Tink"))
        );
        assert!(!no_notch.surfaces(false, true).pills);
    }

    #[test]
    fn quiet_hours_let_through_only_what_is_ticked() {
        let mut config = Config::default();
        config.quiet_hours.enabled = true;
        let approval = Origin::Claude(Kind::Approval);
        let finished = Origin::Claude(Kind::Finished);
        assert_eq!(
            config.route(approval, true, false, true),
            Route::Arrival(Sound::Named("Funk"))
        );
        assert_eq!(config.route(finished, true, false, true), Route::Nothing);
        assert_eq!(
            config.route(Origin::Peal, true, false, true),
            Route::Arrival(Sound::Named("Tink"))
        );
        config.apply(Change::Rule(
            Event::Finished,
            RuleChange::ThroughQuietHours(true),
        ));
        assert_eq!(
            config.route(finished, true, false, true),
            Route::Arrival(Sound::Named("Glass"))
        );

        let at = |h: u32, m: u32| h * 60 + m;
        let hours = &config.quiet_hours;
        assert!(hours.active(at(23, 10)) && hours.active(at(2, 0)));
        assert!(!hours.active(at(8, 0)) && !hours.active(at(14, 20)));
        let day = QuietHours {
            enabled: true,
            from: "12:30".into(),
            to: "13:00".into(),
        };
        assert!(day.active(at(12, 45)) && !day.active(at(13, 0)));
        let broken = QuietHours {
            from: "25:00".into(),
            ..day.clone()
        };
        assert!(!broken.active(at(12, 45)));
        let off = QuietHours {
            enabled: false,
            ..day
        };
        assert!(!off.active(at(12, 45)));
    }

    #[test]
    fn a_helper_finishing_ripples_or_says_nothing() {
        let helper = Origin::Claude(Kind::Subagent);
        let config = Config::default();
        for drawn in [true, false] {
            assert_eq!(
                config.route(helper, drawn, false, false),
                Route::Ripple(Sound::Named("Tink"))
            );
        }
        let mut focus = Config::default();
        focus.notch.follow_focus = true;
        assert_eq!(focus.route(helper, true, false, false), Route::Nothing);
        let mut quiet = Config::default();
        quiet.apply(Change::Rule(Event::Helper, RuleChange::Show(Show::Quiet)));
        assert_eq!(quiet.route(helper, true, false, false), Route::Nothing);
        let mut silent = Config::default();
        silent.apply(Change::Rule(
            Event::Helper,
            RuleChange::Sound(NO_SOUND.into()),
        ));
        assert_eq!(
            silent.route(helper, true, false, false),
            Route::Ripple(Sound::Silent)
        );
    }

    #[test]
    fn older_keys_move_into_rules_and_warnings_and_leave_the_file() {
        let nine =
            r#"{ "arrivals": { "seconds": 4.0, "finishedSeconds": 2.0, "pillSeconds": 4.0 } }"#;
        assert_eq!(parse(nine).unwrap().arrivals.pill_seconds, None);
        let old = r#"{
            "claude": { "enabled": true, "onlyWhenNeeded": true, "subagents": true },
            "sounds": { "approval": "Hero", "subagent": "Pop" },
            "commands": { "afterSecs": 60, "soundOnPass": false },
            "usage": { "sessionWarning": false, "weekWarning": true, "fetch": true },
            "arrivals": { "seconds": 6, "finishedSeconds": 1, "pillSeconds": 8 }
        }"#;
        let config = parse(old).unwrap();
        let rules = &config.rules;
        assert_eq!(rules.sound(Event::Approval), Sound::Named("Hero"));
        assert_eq!(rules.sound(Event::Helper), Sound::Named("Pop"));
        assert_eq!(rules.show(Event::Finished), Show::Quiet);
        assert_eq!(rules.show(Event::Helper), Show::Quiet);
        assert_eq!(rules.show(Event::Approval), Show::DropDown);
        assert_eq!(rules.sound(Event::CommandPassed), Sound::Silent);
        assert_eq!(rules.seconds(Event::Approval), 6.0);
        assert_eq!(rules.seconds(Event::Finished), 1.0);
        assert_eq!(config.arrivals.pill_seconds, Some(8.0));
        assert_eq!(config.commands.after_secs, 60);
        assert!(config.warnings.session.is_empty());
        assert_eq!(config.warnings.week, vec![75, 90]);

        let written = serde_json::to_string(&config).unwrap();
        for gone in [
            "onlyWhenNeeded",
            "subagents",
            "\"sounds\"",
            "soundOnPass",
            "sessionWarning",
            "finishedSeconds",
        ] {
            assert!(!written.contains(gone), "{gone} is still written");
        }
        assert_eq!(parse(&written).unwrap(), config);

        // What the file says in its new place wins over an old key.
        let both = parse(
            r#"{ "sounds": { "approval": "Hero" },
                              "rules": { "approval": { "sound": "Pop" } } }"#,
        )
        .unwrap();
        assert_eq!(both.rules.sound(Event::Approval), Sound::Named("Pop"));
        let week_off = parse(r#"{ "usage": { "weekWarning": false } }"#).unwrap();
        assert!(week_off.warnings.week.is_empty() && !week_off.warnings.pace);
    }

    #[test]
    fn a_file_missing_settings_is_written_out_once_and_then_left_alone() {
        let dir = std::env::temp_dir().join(format!("peal-config-tidy-{}", std::process::id()));
        let path = dir.join("config.json");
        let (config, rewrite) = load_and_check(&path).unwrap();
        assert!(rewrite);
        save(&config, &path).unwrap();
        assert!(!load_and_check(&path).unwrap().1);
        std::fs::write(&path, r#"{ "sounds": { "finished": "Hero" } }"#).unwrap();
        let (config, rewrite) = load_and_check(&path).unwrap();
        assert!(rewrite);
        save(&config, &path).unwrap();
        let (again, rewrite) = load_and_check(&path).unwrap();
        assert!(!rewrite);
        assert_eq!(again.rules.sound(Event::Finished), Sound::Named("Hero"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
