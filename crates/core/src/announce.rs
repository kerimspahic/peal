//! How an event is announced: where it came from and which sound it carries.
//! Drawing the announcement is each app's own business (Peal's banner, Carillon's toast).

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::claude::Kind;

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
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
