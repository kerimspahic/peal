//! `~/.config/peal/config.json`, and what it decides. The settings panel and
//! the file are two views of this one struct. Every field has a default, so
//! a partial file, or none, works; unknown fields are ignored.

use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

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
    pub sounds: Sounds,
    pub look: Look,
    pub guard: Guard,
    pub usage: UsageConfig,
    pub commands: CommandsConfig,
    pub shortcuts: Shortcuts,
    pub arrivals: Arrivals,
    pub warnings: Warnings,
    pub panel: PanelConfig,
    pub shelf: ShelfConfig,
}

/// How long an arrival stays down, in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Arrivals {
    /// On the notch: anything that may need you.
    pub seconds: f64,
    /// A finished session is news, not a question, so it goes sooner.
    pub finished_seconds: f64,
    /// In the pill on a screen without a notch.
    pub pill_seconds: f64,
}

impl Default for Arrivals {
    fn default() -> Self {
        Self {
            seconds: 4.0,
            finished_seconds: 2.0,
            pill_seconds: 4.0,
        }
    }
}

/// The choices Settings offers for each length; the file takes any.
pub const ARRIVAL_SECONDS: [f64; 4] = [2.0, 4.0, 6.0, 8.0];
pub const FINISHED_SECONDS: [f64; 3] = [1.0, 2.0, 4.0];

impl Arrivals {
    /// An arrival shows for at least half a second and at most a minute,
    /// whatever the file says.
    pub fn time(&self, origin: Origin, pill: bool) -> std::time::Duration {
        let seconds = match origin {
            Origin::Claude(Kind::Finished) => self.finished_seconds,
            _ if pill => self.pill_seconds,
            _ => self.seconds,
        };
        std::time::Duration::from_secs_f64(if seconds.is_finite() {
            seconds.clamp(0.5, 60.0)
        } else {
            4.0
        })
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
    /// A failure always sounds; a pass only with this on.
    pub sound_on_pass: bool,
    /// Programs never reported: they run as long as you use them.
    pub ignore: Vec<String>,
}

impl Default for CommandsConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            after_secs: 30,
            sound_on_pass: true,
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
    /// Before 0.9, the only say over the usage warnings: read once, into
    /// [`Warnings`], and not written back.
    #[serde(skip_serializing)]
    pub session_warning: Option<bool>,
    #[serde(skip_serializing)]
    pub week_warning: Option<bool>,
    /// Ask Anthropic every five minutes while a session runs, with Claude
    /// Code's own sign-in. Off, the numbers are only Claude Code's cache.
    pub fetch: bool,
}

impl Default for UsageConfig {
    fn default() -> Self {
        Self {
            session_warning: None,
            week_warning: None,
            fetch: true,
        }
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
    /// Finished sessions still show, but don't drop down or play a sound.
    pub only_when_needed: bool,
    /// A subagent finishing gets a soft sound and a ripple, never a drop-down.
    pub subagents: bool,
}

impl Default for ClaudeConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            approve_from_notch: true,
            quiet_when_in_front: false,
            only_when_needed: false,
            subagents: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sounds {
    pub approval: String,
    pub question: String,
    pub waiting: String,
    pub finished: String,
    pub subagent: String,
}

impl Default for Sounds {
    fn default() -> Self {
        Self {
            approval: Kind::Approval.sound().into(),
            question: Kind::Question.sound().into(),
            waiting: Kind::Waiting.sound().into(),
            finished: Kind::Finished.sound().into(),
            subagent: Kind::Subagent.sound().into(),
        }
    }
}

impl Sounds {
    pub fn name(&self, kind: Kind) -> &str {
        match kind {
            Kind::Approval => &self.approval,
            Kind::Question => &self.question,
            Kind::Waiting => &self.waiting,
            Kind::Finished => &self.finished,
            Kind::Subagent => &self.subagent,
        }
    }

    fn name_mut(&mut self, kind: Kind) -> &mut String {
        match kind {
            Kind::Approval => &mut self.approval,
            Kind::Question => &mut self.question,
            Kind::Waiting => &mut self.waiting,
            Kind::Finished => &mut self.finished,
            Kind::Subagent => &mut self.subagent,
        }
    }

    /// A name that isn't a system sound falls back to the event's default
    /// rather than going silent.
    pub fn sound(&self, kind: Kind) -> Sound {
        let name = self.name(kind);
        if name == NO_SOUND {
            return Sound::Silent;
        }
        let named = SOUNDS.iter().find(|s| **s == name).copied();
        Sound::Named(named.unwrap_or(kind.sound()))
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
    OnlyWhenNeeded,
    Subagents,
    FollowFocus,
    PaceWarning,
    GuardTrace,
    SlowCommands,
    PassSound,
}

impl Switch {
    pub const ALL: [Switch; 12] = [
        Switch::Spotify,
        Switch::Claude,
        Switch::Scripts,
        Switch::ApproveFromNotch,
        Switch::QuietWhenInFront,
        Switch::OnlyWhenNeeded,
        Switch::Subagents,
        Switch::FollowFocus,
        Switch::PaceWarning,
        Switch::GuardTrace,
        Switch::SlowCommands,
        Switch::PassSound,
    ];

    pub fn get(self, config: &Config) -> bool {
        match self {
            Switch::Spotify => config.spotify.enabled,
            Switch::Claude => config.claude.enabled,
            Switch::Scripts => config.scripts.enabled,
            Switch::ApproveFromNotch => config.claude.approve_from_notch,
            Switch::QuietWhenInFront => config.claude.quiet_when_in_front,
            Switch::OnlyWhenNeeded => config.claude.only_when_needed,
            Switch::Subagents => config.claude.subagents,
            Switch::FollowFocus => config.notch.follow_focus,
            Switch::PaceWarning => config.warnings.pace,
            Switch::GuardTrace => config.guard.trace,
            Switch::SlowCommands => config.commands.enabled,
            Switch::PassSound => config.commands.sound_on_pass,
        }
    }

    fn slot(self, config: &mut Config) -> &mut bool {
        match self {
            Switch::Spotify => &mut config.spotify.enabled,
            Switch::Claude => &mut config.claude.enabled,
            Switch::Scripts => &mut config.scripts.enabled,
            Switch::ApproveFromNotch => &mut config.claude.approve_from_notch,
            Switch::QuietWhenInFront => &mut config.claude.quiet_when_in_front,
            Switch::OnlyWhenNeeded => &mut config.claude.only_when_needed,
            Switch::Subagents => &mut config.claude.subagents,
            Switch::FollowFocus => &mut config.notch.follow_focus,
            Switch::PaceWarning => &mut config.warnings.pace,
            Switch::GuardTrace => &mut config.guard.trace,
            Switch::SlowCommands => &mut config.commands.enabled,
            Switch::PassSound => &mut config.commands.sound_on_pass,
        }
    }
}

/// One edit from the settings panel.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Switch(Switch, bool),
    OpenOn(OpenOn),
    NoNotch(NoNotch),
    Sound(Kind, String),
    Theme(Theme),
    Accent(Accent),
    Guard(Lane, Rule),
    SlowAfter(u64),
    Ignore(Vec<String>),
    Alert(Alert),
}

/// One of the Alerts page's pickers, with what it now holds.
#[derive(Debug, Clone, PartialEq)]
pub enum Alert {
    Seconds(f64),
    FinishedSeconds(f64),
    PillSeconds(f64),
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
            Change::Sound(kind, name) => *self.sounds.name_mut(kind) = name,
            Change::Theme(theme) => self.look.theme = theme,
            Change::Accent(accent) => self.look.accent = accent,
            Change::Guard(lane, rule) => *self.guard.rule_mut(lane) = rule,
            Change::SlowAfter(secs) => self.commands.after_secs = secs,
            Change::Ignore(programs) => self.commands.ignore = programs,
            Change::Alert(alert) => {
                let (a, w) = (&mut self.arrivals, &mut self.warnings);
                match alert {
                    Alert::Seconds(s) => a.seconds = s,
                    Alert::FinishedSeconds(s) => a.finished_seconds = s,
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
            Origin::Command => self.commands.enabled,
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
    /// pill); `in_front` whether the app it would bring forward already is.
    pub fn route(&self, origin: Origin, sound: Sound, drawn: bool, in_front: bool) -> Route {
        if !self.enabled(origin) {
            return Route::Nothing;
        }
        let sound = match origin {
            Origin::Claude(kind) => {
                let news = matches!(kind, Kind::Finished | Kind::Subagent);
                if self.claude.only_when_needed && news {
                    return Route::Nothing;
                }
                if self.claude.quiet_when_in_front && in_front {
                    return Route::Nothing;
                }
                if kind == Kind::Subagent {
                    // A banner is the loud kind of notice, so Focus mode,
                    // which turns arrivals into banners, silences these.
                    return if self.claude.subagents && !self.notch.follow_focus {
                        Route::Ripple(self.sounds.sound(kind))
                    } else {
                        Route::Nothing
                    };
                }
                self.sounds.sound(kind)
            }
            Origin::Spotify | Origin::Script | Origin::Command | Origin::Peal => sound,
        };
        if drawn && !self.notch.follow_focus {
            Route::Arrival(sound)
        } else if !drawn && self.notch.no_notch == NoNotch::Off && !self.notch.follow_focus {
            Route::Nothing
        } else {
            Route::Banner(sound)
        }
    }
}

pub fn path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".config/peal/config.json"))
}

pub fn parse(text: &str) -> serde_json::Result<Config> {
    let mut config: Config = serde_json::from_str(text)?;
    if config.usage.session_warning.take() == Some(false) {
        config.warnings.session.clear();
    }
    if config.usage.week_warning.take() == Some(false) {
        config.warnings.week.clear();
        config.warnings.pace = false;
    }
    Ok(config)
}

/// No file is the defaults. A file that doesn't parse is an error, so the
/// caller can keep what it has rather than reset everything over a typo.
pub fn load(path: &Path) -> io::Result<Config> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(parse(&text)?),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Config::default()),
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
        eprintln!(
            "peal-agent: {} didn't parse; kept as {}",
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
        assert_eq!(config.sounds.approval, "Funk");
        assert_eq!(parse("{}").unwrap(), Config::default());
    }

    #[test]
    fn arrivals_last_as_set_within_bounds() {
        use std::time::Duration;
        let mut arrivals = Arrivals::default();
        let finished = Origin::Claude(Kind::Finished);
        let approval = Origin::Claude(Kind::Approval);
        assert_eq!(arrivals.time(finished, false), Duration::from_secs(2));
        assert_eq!(arrivals.time(approval, false), Duration::from_secs(4));
        assert_eq!(arrivals.time(Origin::Spotify, true), Duration::from_secs(4));
        arrivals.pill_seconds = 8.0;
        arrivals.seconds = 0.0;
        assert_eq!(arrivals.time(approval, true), Duration::from_secs(8));
        assert_eq!(arrivals.time(approval, false), Duration::from_millis(500));
        arrivals.seconds = f64::NAN;
        assert_eq!(arrivals.time(approval, false), Duration::from_secs(4));
    }

    #[test]
    fn the_old_usage_switches_carry_over_into_warnings() {
        let config =
            parse(r#"{ "usage": { "sessionWarning": false, "weekWarning": true } }"#).unwrap();
        assert!(config.warnings.session.is_empty());
        assert_eq!(config.warnings.week, vec![75, 90]);
        assert!(
            !serde_json::to_string(&config)
                .unwrap()
                .contains("sessionWarning")
        );
        let week_off = parse(r#"{ "usage": { "weekWarning": false } }"#).unwrap();
        assert!(week_off.warnings.week.is_empty() && !week_off.warnings.pace);
        assert_eq!(week_off.warnings.session, vec![90]);
    }

    #[test]
    fn off_on_other_screens_announces_nothing_there() {
        let mut config = Config::default();
        config.notch.no_notch = NoNotch::Off;
        let sound = Sound::Default;
        assert_eq!(
            config.route(Origin::Script, sound, false, false),
            Route::Nothing
        );
        assert_eq!(
            config.route(Origin::Script, sound, true, false),
            Route::Arrival(sound)
        );
        assert!(!config.surfaces(false, true).pills);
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
        config.apply(Change::Sound(Kind::Finished, NO_SOUND.into()));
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
    fn sounds_fall_back_to_the_default_or_go_silent() {
        let mut sounds = Sounds::default();
        assert_eq!(sounds.sound(Kind::Approval), Sound::Named("Funk"));
        sounds.approval = "Hero".into();
        assert_eq!(sounds.sound(Kind::Approval), Sound::Named("Hero"));
        sounds.approval = "Kazoo".into();
        assert_eq!(sounds.sound(Kind::Approval), Sound::Named("Funk"));
        sounds.approval = NO_SOUND.into();
        assert_eq!(sounds.sound(Kind::Approval), Sound::Silent);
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
            banners.route(Origin::Script, Sound::Default, nothing_drawn.any(), false),
            Route::Banner(Sound::Default)
        );
    }

    #[test]
    fn routes_follow_the_switches() {
        let config = Config::default();
        let finished = Origin::Claude(Kind::Finished);
        let ding = Sound::Named("Glass");
        assert_eq!(
            config.route(finished, Sound::Default, true, false),
            Route::Arrival(ding)
        );
        assert_eq!(
            config.route(finished, Sound::Default, false, false),
            Route::Banner(ding)
        );
        assert_eq!(
            config.route(Origin::Spotify, Sound::Silent, true, true),
            Route::Arrival(Sound::Silent)
        );

        let mut quiet = config.clone();
        quiet.claude.quiet_when_in_front = true;
        assert_eq!(
            quiet.route(finished, Sound::Default, true, true),
            Route::Nothing
        );
        assert_eq!(
            quiet.route(Origin::Script, Sound::Default, true, true),
            Route::Arrival(Sound::Default)
        );

        let mut needed = config.clone();
        needed.claude.only_when_needed = true;
        assert_eq!(
            needed.route(finished, Sound::Default, true, false),
            Route::Nothing
        );
        assert_eq!(
            needed.route(Origin::Claude(Kind::Approval), Sound::Default, true, false),
            Route::Arrival(Sound::Named("Funk"))
        );

        let mut focus = config.clone();
        focus.notch.follow_focus = true;
        assert_eq!(
            focus.route(finished, Sound::Default, true, false),
            Route::Banner(ding)
        );

        let mut off = config;
        off.scripts.enabled = false;
        assert_eq!(
            off.route(Origin::Script, Sound::Default, true, false),
            Route::Nothing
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
    fn a_subagent_finishing_only_ripples_and_never_becomes_a_banner() {
        let subagent = Origin::Claude(Kind::Subagent);
        let config = Config::default();
        for drawn in [true, false] {
            assert_eq!(
                config.route(subagent, Sound::Default, drawn, false),
                Route::Ripple(Sound::Named("Tink"))
            );
        }
        for quiet in [
            |c: &mut Config| c.claude.subagents = false,
            |c: &mut Config| c.claude.only_when_needed = true,
            |c: &mut Config| c.notch.follow_focus = true,
        ] {
            let mut config = Config::default();
            quiet(&mut config);
            assert_eq!(
                config.route(subagent, Sound::Default, true, false),
                Route::Nothing
            );
        }
        let mut silent = Config::default();
        silent.apply(Change::Sound(Kind::Subagent, NO_SOUND.into()));
        assert_eq!(
            silent.route(subagent, Sound::Default, true, false),
            Route::Ripple(Sound::Silent)
        );
    }
}
