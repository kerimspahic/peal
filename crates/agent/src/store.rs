//! Everything live, reduced to what the notch shows. Pure: no AppKit, and
//! time is passed in, so every state in the brief is a unit test.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::claude::Activity;

/// A working session that has gone quiet this long is assumed dead (a crash
/// skips `SessionEnd`), so it stops counting as working.
const WORKING_STALE: Duration = Duration::from_secs(10 * 60);
/// Waiting stays until answered, but not forever: a session closed while it
/// waited would otherwise hold the clay wing for good.
const WAITING_STALE: Duration = Duration::from_secs(60 * 60);
/// Finished sessions clear themselves after this long.
const FINISHED_STALE: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionState {
    Working,
    Waiting,
    Finished,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    pub project: String,
    pub state: SessionState,
    pub last_event: Instant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Music {
    pub track_id: String,
    pub playing: bool,
    pub art: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Left {
    Art(Option<PathBuf>),
    Claude { needs_you: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    Meter,
    Working(usize),
    Waiting(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum NotchModel {
    Idle,
    Wings { left: Left, right: Right },
}

#[derive(Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
    music: Option<Music>,
}

impl Store {
    pub fn apply(&mut self, session_id: &str, project: &str, activity: Activity, now: Instant) {
        let state = match activity {
            Activity::Ended => {
                self.sessions.remove(session_id);
                return;
            }
            Activity::Started | Activity::Working => SessionState::Working,
            Activity::Waiting => SessionState::Waiting,
            Activity::Finished => SessionState::Finished,
        };
        self.sessions.insert(
            session_id.to_string(),
            Session {
                project: project.to_string(),
                state,
                last_event: now,
            },
        );
    }

    pub fn set_music(&mut self, track_id: &str, playing: bool) {
        let art = self
            .music
            .take()
            .filter(|m| m.track_id == track_id)
            .and_then(|m| m.art);
        self.music = Some(Music {
            track_id: track_id.to_string(),
            playing,
            art,
        });
    }

    /// Art arrives after the playback event, from the download thread; it
    /// only applies if that track is still the current one.
    pub fn set_art(&mut self, track_id: &str, art: PathBuf) {
        if let Some(music) = self.music.as_mut().filter(|m| m.track_id == track_id) {
            music.art = Some(art);
        }
    }

    pub fn model(&self, now: Instant) -> NotchModel {
        let count = |state| {
            self.live(now)
                .filter(|session| session.state == state)
                .count()
        };
        let (waiting, working) = (count(SessionState::Waiting), count(SessionState::Working));
        let playing = self.music.as_ref().filter(|m| m.playing);

        // Music keeps the left wing. Claude takes the right one while it
        // needs you, then hands it back to the meter.
        if let Some(music) = playing {
            let right = if waiting > 0 {
                Right::Waiting(waiting)
            } else {
                Right::Meter
            };
            return NotchModel::Wings {
                left: Left::Art(music.art.clone()),
                right,
            };
        }
        if waiting > 0 {
            NotchModel::Wings {
                left: Left::Claude { needs_you: true },
                right: Right::Waiting(waiting),
            }
        } else if working > 0 {
            NotchModel::Wings {
                left: Left::Claude { needs_you: false },
                right: Right::Working(working),
            }
        } else {
            NotchModel::Idle
        }
    }

    /// When the model will next change with no new event, so the caller can
    /// wake once for it instead of polling.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        self.live(now)
            .map(|session| (session.last_event + stale_after(session.state)).duration_since(now))
            .min()
    }

    /// Drops sessions that have expired, then yields the rest.
    fn live(&self, now: Instant) -> impl Iterator<Item = &Session> {
        self.sessions
            .values()
            .filter(move |s| now.duration_since(s.last_event) < stale_after(s.state))
    }

    pub fn prune(&mut self, now: Instant) {
        self.sessions
            .retain(|_, s| now.duration_since(s.last_event) < stale_after(s.state));
    }
}

fn stale_after(state: SessionState) -> Duration {
    match state {
        SessionState::Working => WORKING_STALE,
        SessionState::Waiting => WAITING_STALE,
        SessionState::Finished => FINISHED_STALE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wings(left: Left, right: Right) -> NotchModel {
        NotchModel::Wings { left, right }
    }

    #[test]
    fn nothing_live_is_idle() {
        let store = Store::default();
        assert_eq!(store.model(Instant::now()), NotchModel::Idle);
    }

    #[test]
    fn playing_shows_art_and_the_meter() {
        let mut store = Store::default();
        store.set_music("t1", true);
        store.set_art("t1", "/a.jpg".into());
        assert_eq!(
            store.model(Instant::now()),
            wings(Left::Art(Some("/a.jpg".into())), Right::Meter)
        );
    }

    #[test]
    fn paused_music_leaves_the_notch() {
        let mut store = Store::default();
        store.set_music("t1", true);
        store.set_music("t1", false);
        assert_eq!(store.model(Instant::now()), NotchModel::Idle);
    }

    #[test]
    fn art_for_an_old_track_is_ignored_and_a_new_track_drops_old_art() {
        let mut store = Store::default();
        store.set_music("t1", true);
        store.set_art("t1", "/a.jpg".into());
        store.set_music("t2", true);
        store.set_art("t1", "/late.jpg".into());
        assert_eq!(
            store.model(Instant::now()),
            wings(Left::Art(None), Right::Meter)
        );
    }

    #[test]
    fn working_sessions_are_counted_in_grey() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply("a", "peal", Activity::Working, now);
        store.apply("b", "api", Activity::Started, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: false }, Right::Working(2))
        );
    }

    #[test]
    fn waiting_beats_working_and_rings_the_glyph() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply("a", "peal", Activity::Working, now);
        store.apply("b", "api", Activity::Waiting, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: true }, Right::Waiting(1))
        );
    }

    #[test]
    fn music_keeps_the_left_wing_while_claude_takes_the_right() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_music("t1", true);
        store.apply("a", "peal", Activity::Working, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Meter));
        store.apply("a", "peal", Activity::Waiting, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Waiting(1)));
        store.apply("a", "peal", Activity::Working, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Meter));
    }

    #[test]
    fn finished_and_ended_sessions_leave_the_closed_notch() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply("a", "peal", Activity::Working, now);
        store.apply("a", "peal", Activity::Finished, now);
        assert_eq!(store.model(now), NotchModel::Idle);
        store.apply("b", "api", Activity::Waiting, now);
        store.apply("b", "api", Activity::Ended, now);
        assert_eq!(store.model(now), NotchModel::Idle);
    }

    #[test]
    fn quiet_sessions_go_stale_and_report_when() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply("a", "peal", Activity::Working, t0);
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
        store.apply("a", "peal", Activity::Waiting, t0);
        assert_eq!(
            store.model(t0 + WORKING_STALE + Duration::from_secs(1)),
            wings(Left::Claude { needs_you: true }, Right::Waiting(1))
        );
    }
}
