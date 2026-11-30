//! The open panel as text: what each row and the player say. Pure, so the
//! wording is tested, and so the views only rebuild when what you'd read
//! changes, not every time an age ticks over by a second.

use std::path::PathBuf;
use std::time::Duration;

use peal_proto::APPROVAL_WAIT;

use crate::store::{MusicRow, PanelModel, SessionRow, SessionState};

/// More rows than this and the panel stops growing; the rest are counted.
pub const MAX_ROWS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Claude,
    Music,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Clay,
    Grey,
    Green,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowView {
    /// The session's ID, so a row that's new since the last build can slide in.
    pub id: String,
    pub title: String,
    pub status: String,
    pub tone: Tone,
    /// The command or question a waiting session needs you for.
    pub detail: Option<String>,
    pub open_label: Option<&'static str>,
    pub approval: Option<ApprovalView>,
    /// The request Allow and Deny answer, so a click or Return lands on the
    /// one that was on screen.
    pub request: Option<u64>,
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
}

/// The keyboard follows a session, not a row: rows reorder and leave as
/// requests are answered elsewhere, and Return must never land on a
/// request you didn't pick.
pub fn view(model: &PanelModel, tab: Tab, selected: Option<&str>) -> PanelView {
    let rows: Vec<RowView> = model.sessions.iter().take(MAX_ROWS).map(row).collect();
    PanelView {
        tab,
        selected: selected
            .filter(|_| tab == Tab::Claude)
            .and_then(|id| rows.iter().position(|row| row.id == id)),
        rows,
        more: model.sessions.len().saturating_sub(MAX_ROWS),
        music: model.music.as_ref().map(music),
    }
}

/// Where the keyboard lands: the oldest request the notch can answer, which
/// sorts first, or else the top row.
pub fn first_selection(model: &PanelModel) -> Option<String> {
    let shown = &model.sessions[..model.sessions.len().min(MAX_ROWS)];
    shown
        .iter()
        .find(|s| s.approval.is_some())
        .or(shown.first())
        .map(|s| s.id.clone())
}

/// One row up or down from the selected session. If it has gone, the
/// keyboard starts again where it would on opening.
pub fn step(model: &PanelModel, selected: &str, up: bool) -> Option<String> {
    let shown = &model.sessions[..model.sessions.len().min(MAX_ROWS)];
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
    let title = crate::store::session_name(&session.folder, session.title.as_deref(), &session.id);
    let age = age(session.age);
    let (status, tone, detail) = match session.state {
        SessionState::Waiting => (
            format!("Needs you · waiting {age}"),
            Tone::Clay,
            session.detail.clone(),
        ),
        SessionState::Working => (
            match &session.detail {
                // The age goes first: the command can be long, and the line
                // is truncated at its end.
                Some(detail) => format!("Working · {age} · {detail}"),
                None => format!("Working · {age}"),
            },
            Tone::Green,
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
        title,
        status,
        tone,
        detail,
        open_label: session.host.as_deref().map(open_label),
        request: session.request,
        approval: session.approval.map(|left| ApprovalView {
            left: if left.as_secs() < 60 {
                "under a minute left".into()
            } else {
                format!("{} min left", left.as_secs().div_ceil(60))
            },
            fraction: (left.as_secs_f64() / APPROVAL_WAIT.as_secs_f64()).clamp(0.0, 1.0),
            seconds: left.as_secs_f64(),
        }),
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

#[cfg(test)]
mod tests {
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
            approval: None,
            request: None,
        }
    }

    #[test]
    fn waiting_row_is_clay_and_shows_what_it_waits_on() {
        let row = row(&session(SessionState::Waiting, 130));
        assert_eq!(row.title, "peal · Notch design");
        assert_eq!(row.status, "Needs you · waiting 2 min");
        assert_eq!(row.tone, Tone::Clay);
        assert_eq!(row.detail.as_deref(), Some("Bash: git push"));
        assert_eq!(row.open_label, Some("Open in VS Code"));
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
        assert_eq!(row.title, "peal · a");
        assert_eq!(row.open_label, Some("Open"));
    }

    #[test]
    fn rows_stop_at_the_limit_and_count_the_rest() {
        let model = PanelModel {
            sessions: vec![session(SessionState::Working, 0); MAX_ROWS + 2],
            music: None,
        };
        let v = view(&model, Tab::Claude, None);
        assert_eq!(v.rows.len(), MAX_ROWS);
        assert_eq!(v.more, 2);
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
        };
        assert_eq!(first_selection(&model).as_deref(), Some("held"));
        assert_eq!(view(&model, Tab::Claude, Some("held")).selected, Some(1));
        assert_eq!(view(&model, Tab::Music, Some("held")).selected, None);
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
        };
        assert_eq!(view(&both, Tab::Claude, Some("ls")).selected, Some(0));
        // `ls` was answered in the terminal: nothing is selected, rather
        // than `rm` sliding up under the keyboard.
        let only_rm = PanelModel {
            sessions: vec![rm],
            music: None,
        };
        assert_eq!(view(&only_rm, Tab::Claude, Some("ls")).selected, None);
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
    fn ages_round_to_minutes_then_hours() {
        assert_eq!(age(Duration::from_secs(59)), "just now");
        assert_eq!(age(Duration::from_secs(60)), "1 min");
        assert_eq!(age(Duration::from_secs(3599)), "59 min");
        assert_eq!(age(Duration::from_secs(7300)), "2 h");
    }
}
