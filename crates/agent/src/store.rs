//! Everything live, reduced to what the notch shows. Pure: no AppKit, and
//! time is passed in, so every state in the brief is a unit test.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use peal_proto::APPROVAL_WAIT;

use crate::claude::{Activity, Hold};

/// A working session that has gone quiet this long is assumed dead (a crash
/// skips `SessionEnd`), so it stops counting as working.
const WORKING_STALE: Duration = Duration::from_secs(10 * 60);
/// Waiting stays until answered, but not forever: a session closed while it
/// waited would otherwise hold the clay wing for good.
const WAITING_STALE: Duration = Duration::from_secs(60 * 60);
/// Finished sessions clear themselves after this long.
const FINISHED_STALE: Duration = Duration::from_secs(10 * 60);
/// A paused track stays in the notch this long, then leaves it and the panel.
const PAUSED_STALE: Duration = Duration::from_secs(5 * 60);
/// `PreToolUse` runs async, so it can land just after the `PermissionRequest`
/// for the same call. Within this window it's that echo, not new work.
const ECHO: Duration = Duration::from_secs(2);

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
    pub cwd: String,
    pub host: Option<String>,
    /// Only worked out for the events where it can change; `None` keeps the
    /// last one.
    pub title: Option<String>,
    /// What it's doing or waiting on, such as `Bash: npm test`.
    pub detail: Option<String>,
    pub hold: Hold,
}

#[derive(Debug, Clone, PartialEq)]
struct Session {
    cwd: String,
    host: Option<String>,
    title: Option<String>,
    detail: Option<String>,
    state: SessionState,
    /// When it entered its current state, for "waiting 2 min".
    since: Instant,
    last_event: Instant,
    /// Until when the notch can answer its permission request.
    approval: Option<Instant>,
}

impl Session {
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
    pub cwd: String,
    /// How long Allow and Deny still work from the notch.
    pub approval: Option<Duration>,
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
    Art(Option<PathBuf>),
    Claude { needs_you: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Right {
    Meter,
    /// The meter, still: the track is paused.
    Paused,
    Working(usize),
    Waiting(usize),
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
}

#[derive(Default)]
pub struct Store {
    sessions: HashMap<String, Session>,
    music: Option<Music>,
}

impl Store {
    pub fn apply(&mut self, event: SessionEvent, activity: Activity, now: Instant) {
        let state = match activity {
            Activity::Ended => {
                self.sessions.remove(&event.id);
                return;
            }
            Activity::Started | Activity::Working => SessionState::Working,
            Activity::Waiting => SessionState::Waiting,
            Activity::Finished => SessionState::Finished,
        };
        if let Some(waiting) = self.sessions.get_mut(&event.id)
            && waiting.state == SessionState::Waiting
            && state == SessionState::Working
            && event.detail.is_some()
            && event.detail == waiting.detail
            && now.duration_since(waiting.since) < ECHO
        {
            waiting.last_event = now;
            return;
        }
        let previous = self.sessions.remove(&event.id);
        let since = match &previous {
            Some(p) if p.state == state => p.since,
            _ => now,
        };
        let approval = match event.hold {
            Hold::Start => Some(now + APPROVAL_WAIT),
            Hold::Keep => previous.as_ref().and_then(|p| p.approval),
            Hold::Release => None,
        };
        self.sessions.insert(
            event.id,
            Session {
                cwd: event.cwd,
                host: event
                    .host
                    .or_else(|| previous.as_ref().and_then(|p| p.host.clone())),
                title: event.title.or_else(|| previous.and_then(|p| p.title)),
                detail: event.detail,
                state,
                since,
                last_event: now,
                approval,
            },
        );
    }

    /// Whether the notch can still answer this session's permission request.
    pub fn holds(&self, id: &str, now: Instant) -> bool {
        self.sessions
            .get(id)
            .is_some_and(|s| s.approval_left(now).is_some())
    }

    /// Allow or Deny was pressed: the session carries on, as it will once
    /// Claude Code reads the answer. False if the request has already gone.
    pub fn answer(&mut self, id: &str, now: Instant) -> bool {
        if !self.holds(id, now) {
            return false;
        }
        let session = self.sessions.get_mut(id).expect("held sessions exist");
        session.approval = None;
        session.state = SessionState::Working;
        session.since = now;
        session.last_event = now;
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

    pub fn model(&self, now: Instant) -> NotchModel {
        let count = |state| {
            self.live(now)
                .filter(|(_, session)| session.state == state)
                .count()
        };
        let (waiting, working) = (count(SessionState::Waiting), count(SessionState::Working));
        let music = self.music.as_ref().filter(|m| m.visible(now));

        // Music keeps the left wing. Claude takes the right one while it
        // needs you, then hands it back to the meter. A paused track shows a
        // still meter, unless a session is working.
        if let Some(music) = music {
            let right = if waiting > 0 {
                Right::Waiting(waiting)
            } else if music.track.playing {
                Right::Meter
            } else if working > 0 {
                Right::Working(working)
            } else {
                Right::Paused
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

    /// Waiting first, oldest at the top so a stale approval stands out; then
    /// working, then finished, most recent first.
    pub fn panel(&self, now: Instant) -> PanelModel {
        let mut sessions: Vec<SessionRow> = self
            .live(now)
            .map(|(id, s)| SessionRow {
                id: id.clone(),
                project: project_name(&s.cwd),
                title: s.title.clone(),
                detail: s.detail.clone(),
                state: s.state,
                age: now.duration_since(s.since),
                host: s.host.clone(),
                cwd: s.cwd.clone(),
                approval: s.approval_left(now),
            })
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
            if track.playing {
                track.position += now.duration_since(m.reported_at);
                if let Some(duration) = track.duration {
                    track.position = track.position.min(duration);
                }
            }
            MusicRow {
                track,
                art: m.art.clone(),
            }
        });
        PanelModel { sessions, music }
    }

    /// When the model will next change with no new event, so the caller can
    /// wake once for it instead of polling.
    pub fn next_expiry(&self, now: Instant) -> Option<Duration> {
        let paused = self
            .music
            .as_ref()
            .filter(|m| !m.track.playing && m.visible(now))
            .map(|m| (m.reported_at + PAUSED_STALE).duration_since(now));
        let approvals = self.live(now).filter_map(|(_, s)| s.approval_left(now));
        self.live(now)
            .map(|(_, s)| (s.last_event + stale_after(s.state)).duration_since(now))
            .chain(paused)
            .chain(approvals)
            .min()
    }

    fn live(&self, now: Instant) -> impl Iterator<Item = (&String, &Session)> {
        self.sessions
            .iter()
            .filter(move |(_, s)| now.duration_since(s.last_event) < stale_after(s.state))
    }

    pub fn prune(&mut self, now: Instant) {
        self.sessions
            .retain(|_, s| now.duration_since(s.last_event) < stale_after(s.state));
    }
}

pub fn project_name(cwd: &str) -> String {
    cwd.rsplit('/')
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
mod tests {
    use super::*;

    fn wings(left: Left, right: Right) -> NotchModel {
        NotchModel::Wings { left, right }
    }

    fn event(id: &str, cwd: &str) -> SessionEvent {
        SessionEvent {
            id: id.into(),
            cwd: cwd.into(),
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
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Working(1)));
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
    fn working_sessions_are_counted() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("b", "/p/api"), Activity::Started, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: false }, Right::Working(2))
        );
    }

    #[test]
    fn waiting_beats_working_and_rings_the_glyph() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("b", "/p/api"), Activity::Waiting, now);
        assert_eq!(
            store.model(now),
            wings(Left::Claude { needs_you: true }, Right::Waiting(1))
        );
    }

    #[test]
    fn music_keeps_the_left_wing_while_claude_takes_the_right() {
        let mut store = Store::default();
        let now = Instant::now();
        store.set_track(track("t1", true), now);
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Meter));
        store.apply(event("a", "/p/peal"), Activity::Waiting, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Waiting(1)));
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        assert_eq!(store.model(now), wings(Left::Art(None), Right::Meter));
    }

    #[test]
    fn finished_and_ended_sessions_leave_the_closed_notch() {
        let mut store = Store::default();
        let now = Instant::now();
        store.apply(event("a", "/p/peal"), Activity::Working, now);
        store.apply(event("a", "/p/peal"), Activity::Finished, now);
        assert_eq!(store.model(now), NotchModel::Idle);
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
            wings(Left::Claude { needs_you: true }, Right::Waiting(1))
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

    fn held(id: &str) -> SessionEvent {
        SessionEvent {
            detail: Some("Bash: git push".into()),
            hold: Hold::Start,
            ..event(id, "/p/peal")
        }
    }

    #[test]
    fn a_held_request_can_be_answered_until_its_deadline() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        assert!(store.holds("a", t0));
        assert_eq!(store.panel(t0).sessions[0].approval, Some(APPROVAL_WAIT));
        assert_eq!(store.next_expiry(t0), Some(APPROVAL_WAIT));
        let late = t0 + APPROVAL_WAIT;
        assert!(!store.holds("a", late));
        assert_eq!(store.panel(late).sessions[0].approval, None);
        assert!(!store.answer("a", late));
    }

    #[test]
    fn answering_sets_the_session_working_and_lets_go() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let t1 = t0 + Duration::from_secs(5);
        assert!(store.answer("a", t1));
        assert!(!store.holds("a", t1));
        let row = &store.panel(t1).sessions[0];
        assert_eq!(row.state, SessionState::Working);
        assert_eq!(row.age, Duration::ZERO);
        assert!(!store.answer("a", t1));
    }

    #[test]
    fn the_reminder_keeps_the_hold_and_anything_else_releases_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let reminder = SessionEvent {
            hold: Hold::Keep,
            ..event("a", "/p/peal")
        };
        store.apply(reminder, Activity::Waiting, t0 + Duration::from_secs(6));
        assert!(store.holds("a", t0 + Duration::from_secs(6)));
        let t1 = t0 + Duration::from_secs(20);
        store.apply(event("a", "/p/peal"), Activity::Working, t1);
        assert!(!store.holds("a", t1));

        store.apply(held("b"), Activity::Waiting, t1);
        store.apply(event("b", "/p/peal"), Activity::Ended, t1);
        assert!(!store.holds("b", t1));
    }

    #[test]
    fn a_late_pre_tool_use_for_the_same_call_does_not_release_it() {
        let mut store = Store::default();
        let t0 = Instant::now();
        store.apply(held("a"), Activity::Waiting, t0);
        let echo = SessionEvent {
            detail: Some("Bash: git push".into()),
            ..event("a", "/p/peal")
        };
        let t1 = t0 + Duration::from_millis(300);
        store.apply(echo.clone(), Activity::Working, t1);
        assert!(store.holds("a", t1));
        assert_eq!(store.panel(t1).sessions[0].state, SessionState::Waiting);
        let t2 = t0 + ECHO;
        store.apply(echo, Activity::Working, t2);
        assert!(!store.holds("a", t2));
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
