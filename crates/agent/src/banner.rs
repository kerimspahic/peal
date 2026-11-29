//! What a system banner says, independent of how it's posted.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use peal_proto::Notify;

use crate::claude::{Alert, Kind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Claude,
    Default,
}

impl Glyph {
    pub fn file_name(self) -> &'static str {
        match self {
            Glyph::Claude => "claude.png",
            Glyph::Default => "default.png",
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
}

#[derive(Debug, Clone, PartialEq)]
pub struct Activate {
    pub bundle_id: String,
    pub folder: Option<String>,
}

impl Banner {
    pub fn from_notify(notify: Notify) -> Self {
        Self {
            thread: format!("source-{}", notify.source),
            origin: Origin::Script,
            image: Some(Image::Glyph(if notify.source == "claude" {
                Glyph::Claude
            } else {
                Glyph::Default
            })),
            title: notify.title,
            subtitle: notify.subtitle,
            body: notify.body,
            sound: Sound::Default,
            activate: None,
            passive: false,
        }
    }

    /// The second line of an arrival in the notch or the pill, which has room
    /// for one line under the title.
    pub fn line(&self) -> String {
        [self.subtitle.as_deref(), self.body.as_deref()]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// Session first: the bold line says which session; the sound has already
    /// said what happened.
    pub fn from_alert(alert: Alert, session_title: Option<String>, host: Option<String>) -> Self {
        let project = alert
            .cwd
            .rsplit('/')
            .find(|part| !part.is_empty())
            .unwrap_or("Claude Code");
        let name = session_title.or_else(|| {
            (!alert.session_id.is_empty()).then(|| alert.session_id.chars().take(8).collect())
        });
        let title = match name {
            Some(name) => format!("{project} · {name}"),
            None => project.to_string(),
        };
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
                folder: (!alert.cwd.is_empty()).then_some(alert.cwd),
            }),
            passive: false,
        }
    }
}

/// Several hooks describe the same moment (a question fires PreToolUse and
/// then a Notification). The first banner for a session wins; anything else
/// for it within the window is dropped, so you get one banner and one sound.
#[derive(Default)]
pub struct Deduper {
    last: HashMap<String, Instant>,
}

const WINDOW: Duration = Duration::from_secs(3);

impl Deduper {
    pub fn admit(&mut self, thread: &str, now: Instant) -> bool {
        self.last.retain(|_, at| now.duration_since(*at) < WINDOW);
        if self.last.contains_key(thread) {
            return false;
        }
        self.last.insert(thread.to_string(), now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::claude::Kind;

    fn alert(kind: Kind, cwd: &str) -> Alert {
        Alert {
            kind,
            session_id: "7cfc47ba-417f-41d6".into(),
            cwd: cwd.into(),
            transcript_path: None,
            detail: Some("Bash: git push".into()),
        }
    }

    #[test]
    fn claude_banner_puts_the_session_first() {
        let banner = Banner::from_alert(
            alert(Kind::Approval, "/Users/me/Projects/peal"),
            Some("Notch design".into()),
            Some("com.microsoft.VSCode".into()),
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
            })
        );
    }

    #[test]
    fn untitled_session_falls_back_to_its_id_prefix() {
        let banner = Banner::from_alert(alert(Kind::Finished, "/Users/me/api/"), None, None);
        assert_eq!(banner.title, "api · 7cfc47ba");
        assert_eq!(banner.activate, None);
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
        assert!(dedupe.admit("claude-a", t0));
        assert!(!dedupe.admit("claude-a", t0 + Duration::from_secs(1)));
        assert!(dedupe.admit("claude-b", t0 + Duration::from_secs(1)));
        assert!(dedupe.admit("claude-a", t0 + Duration::from_secs(4)));
    }
}
