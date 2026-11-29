mod banner;
mod claude;
mod login;
mod notch;
mod notifier;
mod socket;
mod spotify;
mod spotify_bridge;
mod store;
mod title;

use std::cell::RefCell;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy,
    NSApplicationDidChangeScreenParametersNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue};
use peal_proto::Message;

use banner::{Banner, Deduper};
use claude::Activity;
use notch::Notch;
use store::Store;

/// Everything the main thread owns. Only touched from the main thread, so a
/// thread-local needs no locking.
struct App {
    store: Store,
    notch: Option<Notch>,
    deduper: Deduper,
    /// Bumped whenever an expiry timer is scheduled; older timers see a
    /// different value and do nothing.
    timer: u64,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

fn with_app(f: impl FnOnce(&mut App)) {
    APP.with_borrow_mut(|app| {
        if let Some(app) = app {
            f(app);
        }
    });
}

fn main() {
    let mtm = MainThreadMarker::new().expect("peal-agent must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    // A hidden app's windows never show, and `open -j` launches hidden.
    app.unhideWithoutActivation();

    APP.set(Some(App {
        store: Store::default(),
        notch: None,
        deduper: Deduper::default(),
        timer: 0,
    }));
    // A window ordered in before the app finishes launching never joins other
    // apps' full-screen Spaces, so the notch is built on the first run-loop turn.
    DispatchQueue::main().exec_async(|| {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        with_app(|app| {
            app.notch = Notch::new(mtm, notch::resources_dir().as_deref());
            if app.notch.is_none() {
                eprintln!("peal-agent: no screen with a notch; banners only");
            }
            refresh(app);
        });
    });
    watch_screens(mtm);

    notifier::start();
    spotify_bridge::start();
    login::register_if_installed();
    if let Err(err) = socket::listen(on_message) {
        eprintln!("peal-agent: {err}");
        std::process::exit(1);
    }
    app.run();
}

/// Displays change (lid closed, monitor plugged in, resolution): rebuild the
/// notch for whatever screen has one now.
fn watch_screens(mtm: MainThreadMarker) {
    let rebuild = RcBlock::new(move |_: NonNull<NSNotification>| {
        with_app(|app| {
            app.notch = None;
            app.notch = Notch::new(mtm, notch::resources_dir().as_deref());
            refresh(app);
        });
    });
    let token = unsafe {
        NSNotificationCenter::defaultCenter().addObserverForName_object_queue_usingBlock(
            Some(NSApplicationDidChangeScreenParametersNotification),
            None,
            Some(&NSOperationQueue::mainQueue()),
            &rebuild,
        )
    };
    // The observer lasts as long as Peal does.
    std::mem::forget(token);
}

/// Re-renders the notch, then wakes once when the next session goes stale,
/// rather than polling.
fn refresh(app: &mut App) {
    let now = Instant::now();
    app.store.prune(now);
    if let Some(notch) = &mut app.notch {
        notch.render(&app.store.model(now));
    }
    let Some(wait) = app.store.next_expiry(now) else {
        return;
    };
    app.timer += 1;
    let timer = app.timer;
    let when =
        DispatchTime::try_from(wait + Duration::from_millis(50)).unwrap_or(DispatchTime::NOW);
    let _ = DispatchQueue::main().after(when, move || {
        with_app(|app| {
            if app.timer == timer {
                refresh(app);
            }
        });
    });
}

pub fn music_changed(track_id: String, playing: bool) {
    with_app(|app| {
        app.store.set_music(&track_id, playing);
        refresh(app);
    });
}

pub fn art_ready(track_id: String, art: PathBuf) {
    with_app(|app| {
        app.store.set_art(&track_id, art);
        refresh(app);
    });
}

/// What one hook event means: a change to the session's state, a banner, or
/// both. Worked out on the connection's thread.
struct Prepared {
    activity: Option<(String, String, Activity)>,
    /// The flag marks a Claude Code banner, which is deduped and only posted
    /// when no screen has a notch (see [`post_if_no_notch`]).
    banner: Option<(Banner, bool)>,
}

/// Claude Code and Spotify are already in the notch, so their banners would be
/// the same news twice. They're the fallback for when no screen has a notch:
/// lid closed, or external displays only.
pub fn post_if_no_notch(banner: Banner) {
    with_app(|app| {
        if app.notch.is_none() {
            notifier::post(&banner);
        }
    });
}

/// Runs on the connection's thread, so reading a long transcript never stalls
/// the main thread. State and dedupe live on the main thread only.
fn on_message(message: Message) {
    let prepared = prepare(message);
    DispatchQueue::main().exec_async(move || {
        with_app(|app| {
            if let Some((session_id, project, activity)) = prepared.activity {
                app.store
                    .apply(&session_id, &project, activity, Instant::now());
                refresh(app);
            }
            if let Some((banner, from_hook)) = prepared.banner
                && (!from_hook
                    || (app.notch.is_none() && app.deduper.admit(&banner.thread, Instant::now())))
            {
                notifier::post(&banner);
            }
        });
    });
}

/// `~/Library/Caches/Peal`, created on first use.
pub fn cache_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/Peal");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn prepare(message: Message) -> Prepared {
    match message {
        Message::Notify(notify) => Prepared {
            activity: None,
            banner: Some((Banner::from_notify(notify), false)),
        },
        Message::Hook { payload, host } => {
            let activity = claude::activity(&payload).map(|activity| {
                let field = |key: &str| {
                    payload
                        .get(key)
                        .and_then(|v| v.as_str())
                        .unwrap_or_default()
                        .to_string()
                };
                let cwd = field("cwd");
                let project = cwd
                    .rsplit('/')
                    .find(|p| !p.is_empty())
                    .unwrap_or("")
                    .to_string();
                (field("session_id"), project, activity)
            });
            let banner = claude::alert(&payload).map(|alert| {
                let session_title = alert
                    .transcript_path
                    .as_deref()
                    .and_then(|path| std::fs::read_to_string(path).ok())
                    .and_then(|transcript| title::session_title(&transcript));
                (Banner::from_alert(alert, session_title, host), true)
            });
            Prepared { activity, banner }
        }
    }
}
