//! What a system banner says, independent of how it's posted.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use peal_proto::{CommandDone, Notify};

use crate::claude::{Alert, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Claude,
    /// A terminal: commands and `peal notify`.
    Default,
    /// Peal's own news: usage, updates, the battery.
    Peal,
}

impl Glyph {
    pub fn file_name(self) -> &'static str {
        match self {
            Glyph::Claude => "claude.png",
            Glyph::Default => "default.png",
            Glyph::Peal => "peal.png",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Image {
    Glyph(Glyph),
    /// A file Peal owns, such as cached album art.
    File(PathBuf),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    Default,
    /// A system sound, by name.
    Named(&'static str),
    Silent,
}

/// Where an event came from, which decides whether and how it's announced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Claude(Kind),
    Spotify,
    /// `peal notify`.
    Script,
    /// A terminal command that ended: a slow one, or `watched` by `peal run`.
    Command {
        passed: bool,
        watched: bool,
    },
    /// Peal's own word about the account, such as usage near a limit: its
    /// own switches decide it, not a source's.
    Peal,
}

#[derive(Debug, PartialEq)]
pub struct Banner {
    /// Notification Center stacks banners by thread: one stack per session.
    pub thread: String,
    pub origin: Origin,
    pub title: String,
    pub subtitle: Option<String>,
    pub body: Option<String>,
    pub sound: Sound,
    pub image: Option<Image>,
    /// What a click brings to the front.
    pub activate: Option<Activate>,
    /// Filed in Notification Center without a banner or sound, for events the
    /// notch already announced.
    pub passive: bool,
    /// A command that failed, or a limit near: its title goes clay, like
    /// a request's.
    pub clay: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activate {
    pub bundle_id: String,
    pub folder: Option<String>,
    /// A session in the VS Code extension's own panel or the Claude desktop
    /// app, which can be brought up by ID.
    pub session: Option<String>,
    /// A terminal's device: the tab in Terminal or iTerm that runs it.
    pub tty: Option<String>,
}

impl Banner {
    pub fn from_notify(notify: Notify) -> Self {
        Self {
            thread: format!("source-{}", notify.source),
            origin: if notify.source == "peal" {
                Origin::Peal
            } else {
                Origin::Script
            },
            image: Some(Image::Glyph(match notify.source.as_str() {
                "claude" => Glyph::Claude,
                "peal" => Glyph::Peal,
                _ => Glyph::Default,
            })),
            title: notify.title,
            subtitle: notify.subtitle,
            body: notify.body,
            sound: Sound::Default,
            activate: None,
            passive: false,
            clay: false,
        }
    }

    /// The second line of an arrival in the notch or the pill, which has room
    /// for one line under the title. Line breaks show as ↵ rather than
    /// hiding everything after the first.
    /// Something needs you, or failed: the only arrivals whose title is
    /// clay.
    pub fn urgent(&self) -> bool {
        self.clay
            || matches!(
                self.origin,
                Origin::Claude(Kind::Approval | Kind::Question | Kind::Waiting)
            )
    }

    pub fn line(&self) -> String {
        [self.subtitle.as_deref(), self.body.as_deref()]
            .into_iter()
            .flatten()
            .map(|part| {
                part.lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ↵ ")
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Session first: the bold line says which session, in the same words
    /// as its row in the panel; the sound has already said what happened.
    pub fn from_alert(
        alert: Alert,
        folder: &str,
        session_title: Option<String>,
        host: Option<String>,
        in_app: bool,
    ) -> Self {
        let title = crate::store::session_name(folder, session_title.as_deref(), &alert.session_id);
        Self {
            thread: format!("claude-{}", alert.session_id),
            origin: Origin::Claude(alert.kind),
            title,
            subtitle: Some(alert.kind.label().into()),
            body: alert.detail,
            sound: Sound::Named(alert.kind.sound()),
            image: Some(Image::Glyph(Glyph::Claude)),
            activate: host.map(|bundle_id| Activate {
                bundle_id,
                folder: (!folder.is_empty()).then(|| folder.to_string()),
                session: in_app.then(|| alert.session_id.clone()),
                tty: None,
            }),
            passive: false,
            clay: false,
        }
    }
}

impl Banner {
    /// A slow command that ended: the command, whether it passed and how
    /// long it took, and the project it ran in. A click brings its
    /// terminal tab back. Its sound is its rule's.
    pub fn from_command(done: CommandDone) -> Self {
        let passed = done.code == 0;
        let length = length(Duration::try_from_secs_f64(done.seconds).unwrap_or_default());
        let command = first_line(&done.command);
        Self {
            thread: "command".into(),
            origin: Origin::Command {
                passed,
                watched: done.watched,
            },
            title: command,
            subtitle: Some(if passed {
                format!("Passed · {length}")
            } else {
                format!("Failed · exit {} · {length}", done.code)
            }),
            body: done.cwd.as_deref().map(crate::store::project_name),
            sound: Sound::Default,
            image: Some(Image::Glyph(Glyph::Default)),
            clay: !passed,
            activate: done.host.map(|bundle_id| Activate {
                bundle_id,
                folder: done.cwd,
                session: None,
                tty: done.tty,
            }),
            passive: false,
        }
    }
}

pub fn first_line(command: &str) -> String {
    command
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .to_string()
}

/// `45 s`, `2 min 14 s`, `1 h 3 min`.
fn length(time: Duration) -> String {
    let secs = time.as_secs();
    match secs {
        0..60 => format!("{secs} s"),
        60..3600 if secs.is_multiple_of(60) => format!("{} min", secs / 60),
        60..3600 => format!("{} min {} s", secs / 60, secs % 60),
        _ => format!("{} h {} min", secs / 3600, secs % 3600 / 60),
    }
}

/// Several hooks describe the same moment (a question fires PreToolUse and
/// then a Notification). The first banner for a session wins; anything else
/// for it within the window is dropped, so you get one banner and one sound.
/// An approval always gets through: it's a new decision, not an echo.
#[derive(Default)]
pub struct Deduper {
    last: HashMap<String, Instant>,
}

const WINDOW: Duration = Duration::from_secs(3);

impl Deduper {
    pub fn admit(&mut self, thread: &str, always: bool, now: Instant) -> bool {
        self.last.retain(|_, at| now.duration_since(*at) < WINDOW);
        if !always && self.last.contains_key(thread) {
            return false;
        }
        self.last.insert(thread.to_string(), now);
        true
    }

    /// You answered: whatever the thread says next is news.
    pub fn forget(&mut self, thread: &str) {
        self.last.remove(thread);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::Kind;

    fn alert(kind: Kind) -> Alert {
        Alert {
            kind,
            session_id: "7cfc47ba-417f-41d6".into(),
            transcript_path: None,
            detail: Some("Bash: git push".into()),
        }
    }

    #[test]
    fn a_slow_command_says_how_it_went_and_brings_its_tab_back() {
        let done = |code| CommandDone {
            command: "cargo build --release\n".into(),
            code,
            seconds: 134.6,
            cwd: Some("/Users/me/Projects/web".into()),
            tty: Some("/dev/ttys004".into()),
            host: Some("com.apple.Terminal".into()),
            watched: false,
        };
        let passed = Banner::from_command(done(0));
        assert_eq!(passed.title, "cargo build --release");
        assert_eq!(passed.line(), "Passed · 2 min 14 s · web");
        assert_eq!(
            passed.origin,
            Origin::Command {
                passed: true,
                watched: false
            }
        );
        assert_eq!(
            passed.activate.and_then(|a| a.tty).as_deref(),
            Some("/dev/ttys004")
        );
        let failed = Banner::from_command(done(2));
        assert_eq!(failed.line(), "Failed · exit 2 · 2 min 14 s · web");
        assert_eq!(
            failed.origin,
            Origin::Command {
                passed: false,
                watched: false
            }
        );
        assert!(failed.urgent());
        assert_eq!(length(Duration::from_secs(45)), "45 s");
        assert_eq!(length(Duration::from_secs(300)), "5 min");
        assert_eq!(length(Duration::from_secs(3780)), "1 h 3 min");
        // Past what a Duration holds, from a garbled message: no panic.
        let absurd = CommandDone {
            seconds: 1e300,
            ..done(1)
        };
        assert_eq!(Banner::from_command(absurd).title, "cargo build --release");
    }

    #[test]
    fn claude_banner_puts_the_session_first() {
        let banner = Banner::from_alert(
            alert(Kind::Approval),
            "/Users/me/Projects/peal",
            Some("Notch design".into()),
            Some("com.microsoft.VSCode".into()),
            false,
        );
        assert_eq!(banner.title, "peal · Notch design");
        assert_eq!(banner.line(), "Approval needed · Bash: git push");
        assert_eq!(banner.subtitle.as_deref(), Some("Approval needed"));
        assert_eq!(banner.body.as_deref(), Some("Bash: git push"));
        assert_eq!(banner.sound, Sound::Named("Funk"));
        assert_eq!(banner.thread, "claude-7cfc47ba-417f-41d6");
        assert_eq!(
            banner.activate,
            Some(Activate {
                bundle_id: "com.microsoft.VSCode".into(),
                folder: Some("/Users/me/Projects/peal".into()),
                session: None,
                tty: None,
            })
        );
    }

    #[test]
    fn a_session_in_the_extension_carries_its_id_to_the_click() {
        let alert = alert(Kind::Finished);
        let id = alert.session_id.clone();
        let banner = Banner::from_alert(
            alert,
            "/Users/me/Projects/peal",
            None,
            Some("com.microsoft.VSCode".into()),
            true,
        );
        assert_eq!(banner.activate.unwrap().session, Some(id));
    }

    #[test]
    fn untitled_session_is_named_by_its_project_and_short_id() {
        let banner = Banner::from_alert(alert(Kind::Finished), "/Users/me/api/", None, None, false);
        assert_eq!(banner.title, "api · 7cfc47ba");
        assert_eq!(banner.activate, None);
    }

    #[test]
    fn the_arrival_line_keeps_every_line() {
        let banner = Banner::from_notify(Notify {
            source: "backup".into(),
            title: "Backup".into(),
            subtitle: None,
            body: Some("copied 3 files\n\n  2 skipped\n".into()),
        });
        assert_eq!(banner.line(), "copied 3 files ↵ 2 skipped");
    }

    #[test]
    fn notify_uses_the_source_for_glyph_and_thread() {
        let banner = Banner::from_notify(Notify {
            source: "backup".into(),
            title: "Backup finished".into(),
            subtitle: None,
            body: Some("nightly".into()),
        });
        assert_eq!(banner.thread, "source-backup");
        assert_eq!(banner.image, Some(Image::Glyph(Glyph::Default)));
        assert_eq!(banner.sound, Sound::Default);
    }

    #[test]
    fn deduper_keeps_the_first_banner_per_session() {
        let mut dedupe = Deduper::default();
        let t0 = Instant::now();
        assert!(dedupe.admit("claude-a", false, t0));
        assert!(!dedupe.admit("claude-a", false, t0 + Duration::from_secs(1)));
        assert!(dedupe.admit("claude-b", false, t0 + Duration::from_secs(1)));
        assert!(dedupe.admit("claude-a", false, t0 + Duration::from_secs(4)));
        assert!(dedupe.admit("claude-a", true, t0 + Duration::from_secs(5)));
        assert!(!dedupe.admit("claude-a", false, t0 + Duration::from_secs(6)));
        dedupe.forget("claude-a");
        assert!(dedupe.admit("claude-a", false, t0 + Duration::from_secs(6)));
    }
}
