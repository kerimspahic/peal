//! Spotify's playback event in, banners with album art out.

use std::cell::RefCell;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::NonNull;
use std::thread;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol};
use objc2::{AnyThread, define_class, msg_send, sel};
use objc2_app_kit::{
    NSRunningApplication, NSWorkspace, NSWorkspaceApplicationKey,
    NSWorkspaceDidTerminateApplicationNotification,
};
use objc2_foundation::{
    NSData, NSDictionary, NSDistributedNotificationCenter, NSNotification,
    NSNotificationSuspensionBehavior, NSNumber, NSOperationQueue, NSString, NSURL,
};

use crate::notifier::string_for;
use crate::spotify::{self, Playback, State, Tracker};

const PLAYBACK_CHANGED: &str = "com.spotify.client.PlaybackStateChanged";

/// Long enough for the first-run Automation prompt to be answered; a
/// lookup that takes longer posts the banner without art.
const ART_TIMEOUT: Duration = Duration::from_secs(30);

thread_local! {
    static TRACKER: RefCell<Tracker> = RefCell::default();
}

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "PealSpotifyObserver"]
    struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    impl Observer {
        #[unsafe(method(playbackChanged:))]
        fn playback_changed(&self, notification: &NSNotification) {
            if let Some(playback) = parse(notification) {
                on_playback(playback);
            }
        }
    }
);

/// Delivered immediately rather than queued: Peal is an accessory app and is
/// never the active one, so a suspended observer would hear nothing.
pub fn start() {
    let observer: Retained<Observer> = unsafe { msg_send![Observer::alloc(), init] };
    unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .addObserver_selector_name_object_suspensionBehavior(
                &observer,
                sel!(playbackChanged:),
                Some(&NSString::from_str(PLAYBACK_CHANGED)),
                None,
                NSNotificationSuspensionBehavior::DeliverImmediately,
            );
    }
    // Observers aren't retained by the center; this one lives as long as Peal.
    std::mem::forget(observer);
    watch_quit();
}

/// Spotify posts Stopped when it quits normally, but nothing when it crashes
/// or is force-quit; the workspace says so either way.
fn watch_quit() {
    let quit = RcBlock::new(|notification: NonNull<NSNotification>| {
        let notification = unsafe { notification.as_ref() };
        let bundle_id = notification.userInfo().and_then(|info| {
            let key: &AnyObject = unsafe { NSWorkspaceApplicationKey };
            let app = info.objectForKey(key)?;
            app.downcast::<NSRunningApplication>()
                .ok()?
                .bundleIdentifier()
        });
        if bundle_id.is_some_and(|id| id.to_string() == spotify::BUNDLE_ID) {
            crate::music_stopped();
        }
    });
    let token = unsafe {
        NSWorkspace::sharedWorkspace()
            .notificationCenter()
            .addObserverForName_object_queue_usingBlock(
                Some(NSWorkspaceDidTerminateApplicationNotification),
                None,
                Some(&NSOperationQueue::mainQueue()),
                &quit,
            )
    };
    std::mem::forget(token);
}

fn parse(notification: &NSNotification) -> Option<Playback> {
    let info = notification.userInfo()?;
    let field = |key| string_for(&info, key);
    Some(Playback {
        track_id: field("Track ID")?,
        name: field("Name").unwrap_or_default(),
        artist: field("Artist").unwrap_or_default(),
        album: field("Album").unwrap_or_default(),
        state: State::parse(&field("Player State")?)?,
        // Spotify sends the duration in milliseconds and the position in
        // seconds. Any process can post this event, so a value no Duration
        // can hold (infinite, NaN, huge) is dropped rather than trusted.
        duration: number_for(&info, "Duration")
            .filter(|ms| *ms > 0.0)
            .and_then(|ms| Duration::try_from_secs_f64(ms / 1000.0).ok()),
        position: number_for(&info, "Playback Position")
            .and_then(|s| Duration::try_from_secs_f64(s).ok())
            .unwrap_or_default(),
    })
}

fn number_for(info: &NSDictionary, key: &str) -> Option<f64> {
    let key = NSString::from_str(key);
    let key: &AnyObject = &key;
    Some(
        info.objectForKey(key)?
            .downcast::<NSNumber>()
            .ok()?
            .as_f64(),
    )
}

/// Runs on the main thread, where the notification arrives. The art lookup
/// and download run on a thread of their own: the first lookup waits on the
/// Automation prompt, and a hung Spotify must never freeze Peal's UI.
fn on_playback(playback: Playback) {
    // Off in settings: no state, no banner, and no AppleScript for the art.
    if !crate::spotify_enabled() {
        return;
    }
    if playback.state == State::Stopped {
        crate::music_stopped();
    } else {
        crate::track_changed(playback.track());
    }
    let Some(change) = TRACKER.with_borrow_mut(|tracker| tracker.update(&playback)) else {
        return;
    };
    let spotify_running = !NSRunningApplication::runningApplicationsWithBundleIdentifier(
        &NSString::from_str(spotify::BUNDLE_ID),
    )
    .is_empty();
    thread::spawn(move || {
        let art = spotify_running
            .then(|| artwork_url(&playback.track_id))
            .flatten()
            .and_then(|url| cached_art(&playback.track_id, &url));
        if let Some(art) = art.clone() {
            let track_id = playback.track_id.clone();
            DispatchQueue::main().exec_async(move || crate::art_ready(track_id, art));
        }
        let banner = spotify::banner(&playback, change, art);
        DispatchQueue::main().exec_async(move || crate::announce(banner));
    });
}

/// Spotify's event carries no artwork URL, so this is the one AppleScript call
/// per track change, and the only reason Peal needs Automation permission.
/// It runs as `osascript` rather than NSAppleScript, which is main-thread
/// only. It's skipped when Spotify isn't running, because `tell` would launch
/// it; the script checks again, since Spotify can quit after that check. By
/// the time it answers another track may be playing, whose art isn't this
/// one's.
fn artwork_url(track_id: &str) -> Option<String> {
    let id = spotify::BUNDLE_ID;
    let mut child = Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!("if application id \"{id}\" is running then"),
            "-e",
            &format!(
                "tell application id \"{id}\" to (id of current track) & linefeed & (artwork url of current track)"
            ),
            "-e",
            "end if",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let started = Instant::now();
    loop {
        match child.try_wait().ok()? {
            Some(status) if status.success() => break,
            Some(_) => return None,
            None if started.elapsed() > ART_TIMEOUT => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    }
    let mut said = String::new();
    child.stdout?.read_to_string(&mut said).ok()?;
    artwork_of(track_id, &said)
}

fn artwork_of(track_id: &str, said: &str) -> Option<String> {
    let (playing, url) = said.trim().split_once('\n')?;
    (playing == track_id && !url.is_empty()).then(|| url.to_string())
}

/// Play/pause, next and previous from the open player, through the same
/// Automation permission as the art. Spotify answers with a playback event,
/// which updates the notch.
pub fn control(command: &'static str) {
    thread::spawn(move || {
        let _ = Command::new("/usr/bin/osascript")
            .args([
                "-e",
                &format!(
                    "tell application id \"{}\" to {command}",
                    spotify::BUNDLE_ID
                ),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}

fn cached_art(track_id: &str, url: &str) -> Option<PathBuf> {
    let dir = crate::cache_dir()?.join("art");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(spotify::art_file_name(track_id));
    if path.exists() {
        return Some(path);
    }
    let url = NSURL::URLWithString(&NSString::from_str(url))?;
    let data = NSData::dataWithContentsOfURL(&url)?;
    std::fs::write(&path, data.to_vec()).ok()?;
    prune_art(&dir);
    Some(path)
}

/// Covers kept, newest first: one for every track ever played adds up.
const ART_KEPT: usize = 200;

fn prune_art(dir: &Path) {
    let mut covers: Vec<_> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|cover| Some((cover.metadata().ok()?.modified().ok()?, cover.path())))
        .collect();
    covers.sort_unstable_by(|a, b| b.cmp(a));
    for (_, cover) in covers.into_iter().skip(ART_KEPT) {
        let _ = std::fs::remove_file(cover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_track_asked_for_gets_the_art() {
        let said = "spotify:track:1\nhttps://i.scdn.co/image/a\n";
        assert_eq!(
            artwork_of("spotify:track:1", said).as_deref(),
            Some("https://i.scdn.co/image/a")
        );
        assert_eq!(artwork_of("spotify:track:2", said), None);
        assert_eq!(artwork_of("spotify:track:1", "spotify:track:1\n"), None);
        assert_eq!(artwork_of("spotify:track:1", ""), None);
    }
}
