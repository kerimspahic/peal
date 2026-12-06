//! Which Spotify playback events deserve a banner, and what they say.

use std::path::PathBuf;

use crate::banner::{Activate, Banner, Image, Origin, Sound};

pub const BUNDLE_ID: &str = "com.spotify.client";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Playing,
    Paused,
    Stopped,
}

impl State {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "Playing" => Some(State::Playing),
            "Paused" => Some(State::Paused),
            "Stopped" => Some(State::Stopped),
            _ => None,
        }
    }
}

/// The fields of `com.spotify.client.PlaybackStateChanged` that Peal uses.
#[derive(Debug, Clone, PartialEq)]
pub struct Playback {
    pub track_id: String,
    pub name: String,
    pub artist: String,
    pub album: String,
    pub state: State,
    pub duration: Option<std::time::Duration>,
    pub position: std::time::Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change {
    NewTrack,
    Resumed,
}

/// Spotify posts the same event for seeks, volume and pause, so a banner
/// needs a real change: another track starting, or the same one resuming.
#[derive(Default)]
pub struct Tracker {
    last: Option<(String, State)>,
}

impl Tracker {
    pub fn update(&mut self, playback: &Playback) -> Option<Change> {
        let previous = self
            .last
            .replace((playback.track_id.clone(), playback.state));
        if playback.state != State::Playing || is_ad(&playback.track_id) {
            return None;
        }
        match previous {
            Some((track, _)) if track != playback.track_id => Some(Change::NewTrack),
            None => Some(Change::NewTrack),
            Some((_, State::Playing)) => None,
            Some(_) => Some(Change::Resumed),
        }
    }
}

fn is_ad(track_id: &str) -> bool {
    track_id.starts_with("spotify:ad:")
}

/// Track first: the art already says "music", so the bold line is the track.
/// A resume is marked quietly in the body, and duration is left out because
/// nobody acts on it from a banner.
pub fn banner(playback: &Playback, change: Change, art: Option<PathBuf>) -> Banner {
    let body = match change {
        Change::NewTrack => playback.album.clone(),
        Change::Resumed => format!("Resumed · {}", playback.album),
    };
    Banner {
        thread: "spotify".into(),
        origin: Origin::Spotify,
        title: playback.name.clone(),
        subtitle: (!playback.artist.is_empty()).then(|| playback.artist.clone()),
        body: (!playback.album.is_empty()).then_some(body),
        sound: Sound::Silent,
        image: art.map(Image::File),
        activate: Some(Activate {
            bundle_id: BUNDLE_ID.into(),
            folder: None,
            session: None,
            tty: None,
        }),
        passive: false,
        clay: false,
    }
}

impl Playback {
    pub fn track(&self) -> crate::store::Track {
        crate::store::Track {
            id: self.track_id.clone(),
            name: self.name.clone(),
            artist: self.artist.clone(),
            album: self.album.clone(),
            duration: self.duration,
            position: self.position,
            playing: self.state == State::Playing,
        }
    }
}

/// Track IDs look like `spotify:track:4uLU6hMCjMI75M1A2tKUQC`; the cache keys
/// on them, so anything but a plain name character becomes `_`.
pub fn art_file_name(track_id: &str) -> String {
    let safe: String = track_id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("{safe}.jpg")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playback(track: &str, state: State) -> Playback {
        Playback {
            track_id: track.into(),
            name: "Teardrop".into(),
            artist: "Massive Attack".into(),
            album: "Mezzanine".into(),
            state,
            duration: None,
            position: std::time::Duration::ZERO,
        }
    }

    #[test]
    fn first_event_while_playing_is_a_new_track() {
        let mut tracker = Tracker::default();
        assert_eq!(
            tracker.update(&playback("spotify:track:a", State::Playing)),
            Some(Change::NewTrack)
        );
    }

    #[test]
    fn repeated_events_for_the_same_playing_track_are_silent() {
        let mut tracker = Tracker::default();
        tracker.update(&playback("spotify:track:a", State::Playing));
        assert_eq!(
            tracker.update(&playback("spotify:track:a", State::Playing)),
            None
        );
    }

    #[test]
    fn pause_is_silent_and_resume_is_marked() {
        let mut tracker = Tracker::default();
        tracker.update(&playback("spotify:track:a", State::Playing));
        assert_eq!(
            tracker.update(&playback("spotify:track:a", State::Paused)),
            None
        );
        assert_eq!(
            tracker.update(&playback("spotify:track:a", State::Playing)),
            Some(Change::Resumed)
        );
    }

    #[test]
    fn a_different_track_is_new_even_after_a_pause() {
        let mut tracker = Tracker::default();
        tracker.update(&playback("spotify:track:a", State::Playing));
        tracker.update(&playback("spotify:track:a", State::Paused));
        assert_eq!(
            tracker.update(&playback("spotify:track:b", State::Playing)),
            Some(Change::NewTrack)
        );
    }

    #[test]
    fn ads_never_get_a_banner_but_still_count_as_the_last_track() {
        let mut tracker = Tracker::default();
        tracker.update(&playback("spotify:track:a", State::Playing));
        assert_eq!(
            tracker.update(&playback("spotify:ad:x", State::Playing)),
            None
        );
        assert_eq!(
            tracker.update(&playback("spotify:track:a", State::Playing)),
            Some(Change::NewTrack)
        );
    }

    #[test]
    fn banner_puts_the_track_first() {
        let b = banner(
            &playback("spotify:track:a", State::Playing),
            Change::NewTrack,
            Some("/tmp/a.jpg".into()),
        );
        assert_eq!(b.title, "Teardrop");
        assert_eq!(b.subtitle.as_deref(), Some("Massive Attack"));
        assert_eq!(b.body.as_deref(), Some("Mezzanine"));
        assert_eq!(b.sound, Sound::Silent);
        assert_eq!(b.image, Some(Image::File("/tmp/a.jpg".into())));
        assert_eq!(b.thread, "spotify");
    }

    #[test]
    fn resumed_banner_marks_it_in_the_body() {
        let b = banner(
            &playback("spotify:track:a", State::Playing),
            Change::Resumed,
            None,
        );
        assert_eq!(b.body.as_deref(), Some("Resumed · Mezzanine"));
        assert_eq!(b.image, None);
    }

    #[test]
    fn art_file_names_are_safe() {
        assert_eq!(
            art_file_name("spotify:track:4uLU6hMC"),
            "spotify_track_4uLU6hMC.jpg"
        );
        assert_eq!(art_file_name("../../etc"), "______etc.jpg");
    }
}
