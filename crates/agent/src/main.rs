mod banner;
mod claude;
mod config;
mod hotkey;
mod login;
mod notch;
mod notifier;
mod panel_view;
mod pill;
mod socket;
mod space;
mod spotify;
mod spotify_bridge;
mod store;
mod title;
mod watch;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchQueue, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy,
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue};
use peal_proto::{APPROVAL_WAIT, Decision, Message};

use banner::{Banner, Deduper};
use claude::{Activity, Hold};
use config::{Config, Route};
use notch::Notch;
use store::{SessionEvent, Store, Track};

/// Everything the main thread owns. Only touched from the main thread, so a
/// thread-local needs no locking.
struct App {
    store: Store,
    notch: Option<Notch>,
    /// One per screen without a notch.
    pills: Vec<pill::Pill>,
    deduper: Deduper,
    /// Permission requests the notch can answer, by session: each sender
    /// reaches the connection thread holding that hook open. Dropping one
    /// releases its hook with no decision.
    held: HashMap<String, mpsc::Sender<Decision>>,
    config: Config,
    watch: Option<watch::Watch>,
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
        pills: Vec::new(),
        deduper: Deduper::default(),
        held: HashMap::new(),
        config: load_config().unwrap_or_default(),
        watch: config::path().map(|path| watch::Watch::new(&path, config_changed)),
        timer: 0,
    }));
    // A window ordered in before the app finishes launching never joins other
    // apps' full-screen Spaces, so the notch is built on the first run-loop turn.
    DispatchQueue::main().exec_async(|| {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        with_app(|app| {
            build_surfaces(app, mtm);
            if app.notch.is_none() {
                eprintln!("peal-agent: no screen with a notch");
            }
            refresh(app);
        });
    });
    watch_screens(mtm);
    hotkey::register();

    notifier::start();
    spotify_bridge::start();
    login::register_if_installed();
    if let Err(err) = socket::listen(on_message) {
        eprintln!("peal-agent: {err}");
        std::process::exit(1);
    }
    app.run();
}

fn build_surfaces(app: &mut App, mtm: MainThreadMarker) {
    let resources = notch::resources_dir();
    app.notch = Notch::new(mtm, resources.as_deref());
    if let Some(notch) = &mut app.notch {
        notch.configure(&app.config);
    }
    app.pills = pill::build(mtm, resources.as_deref());
}

/// `None` when the file doesn't parse, so a typo keeps what's running
/// rather than resetting every setting.
fn load_config() -> Option<Config> {
    let path = config::path()?;
    config::load(&path)
        .inspect_err(|err| eprintln!("peal-agent: {} not read: {err}", path.display()))
        .ok()
}

/// The file changed on disk, by Peal or by hand.
fn config_changed() {
    with_app(|app| {
        if let Some(watch) = &mut app.watch {
            watch.rearm();
        }
        if let Some(config) = load_config() {
            set_config(app, config);
        }
    });
}

/// Turning a source off clears what it showed, rather than leaving it to go
/// stale.
fn set_config(app: &mut App, config: Config) {
    if config == app.config {
        return;
    }
    if !config.spotify.enabled {
        app.store.clear_music();
    }
    if !config.claude.enabled {
        app.store.clear_sessions();
    }
    app.config = config;
    if let Some(notch) = &mut app.notch {
        notch.configure(&app.config);
    }
    refresh(app);
}

fn configure(app: &mut App, change: config::Change) {
    let mut config = app.config.clone();
    config.apply(change);
    set_config(app, config);
    save_config(&app.config);
}

fn save_config(config: &Config) {
    let Some(path) = config::path() else {
        return;
    };
    if let Err(err) = config::save(config, &path) {
        eprintln!("peal-agent: {} not saved: {err}", path.display());
    }
}

/// Saved first if it isn't there yet, so there's a file to show.
fn reveal_config(config: &Config) {
    let Some(path) = config::path() else {
        return;
    };
    if !path.exists() {
        save_config(config);
    }
    let _ = std::process::Command::new("/usr/bin/open")
        .arg("-R")
        .arg(&path)
        .status();
}

/// Displays change (lid closed, monitor plugged in, resolution): rebuild the
/// notch for whatever screen has one now, and a pill for every other.
fn watch_screens(mtm: MainThreadMarker) {
    let rebuild = RcBlock::new(move |_: NonNull<NSNotification>| {
        with_app(|app| {
            app.notch = None;
            app.pills.clear();
            build_surfaces(app, mtm);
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
/// rather than polling. While the panel is open it also wakes each half
/// minute, for the "waiting 2 min" ages.
fn refresh(app: &mut App) {
    let now = Instant::now();
    app.store.prune(now);
    // The store decides what is still held; a hook it let go of, answered
    // elsewhere, timed out or ended, is released here and nowhere else.
    app.held.retain(|id, _| app.store.holds(id, now));
    let open = match &mut app.notch {
        Some(notch) => {
            notch.render(&app.store.model(now), &app.store.panel(now));
            notch.is_open()
        }
        None => false,
    };
    let expiry = app.store.next_expiry(now);
    let wait = match (expiry, open) {
        (Some(expiry), true) => Some(expiry.min(Duration::from_secs(30))),
        (None, true) => Some(Duration::from_secs(30)),
        (expiry, false) => expiry,
    };
    let Some(wait) = wait else {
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

/// Hover, clicks, buttons and timers on the notch. Always handled on a later
/// turn of the main queue, so it never runs inside another borrow of the app.
pub fn notch_event(event: notch::Event) {
    DispatchQueue::main().exec_async(move || {
        let mut effect = None;
        with_app(|app| {
            if let Some(notch) = &mut app.notch {
                effect = notch.handle(event);
            }
            // Opening or closing changes whether the ages need ticking.
            refresh(app);
        });
        match effect {
            Some(notch::Effect::Activate { bundle_id, folder }) => {
                notifier::activate(&banner::Activate { bundle_id, folder });
            }
            Some(notch::Effect::Spotify(command)) => spotify_bridge::control(command),
            Some(notch::Effect::Answer { session, decision }) => {
                with_app(|app| answer(app, &session, decision));
            }
            Some(notch::Effect::Configure(change)) => with_app(|app| configure(app, change)),
            Some(notch::Effect::RevealConfig) => with_app(|app| reveal_config(&app.config)),
            None => {}
        }
    });
}

fn answer(app: &mut App, session: &str, decision: Decision) {
    let sender = app.held.remove(session);
    if app.store.answer(session, Instant::now())
        && let Some(sender) = sender
    {
        let _ = sender.send(decision);
    }
    refresh(app);
}

pub fn notch_settled(generation: u64) {
    DispatchQueue::main().exec_async(move || {
        with_app(|app| {
            if let Some(notch) = &mut app.notch {
                notch.settled(generation);
            }
        });
    });
}

pub fn music_stopped() {
    with_app(|app| {
        app.store.clear_music();
        refresh(app);
    });
}

pub fn track_changed(track: Track) {
    with_app(|app| {
        app.store.set_track(track, Instant::now());
        refresh(app);
    });
}

pub fn spotify_enabled() -> bool {
    let mut enabled = false;
    with_app(|app| enabled = app.config.spotify.enabled);
    enabled
}

/// Every banner goes through here. Where Peal draws (the notch, and a pill
/// on each screen without one) that is the only alert: a drop-down and the
/// event's sound, played once, with nothing posted to Notification Center
/// (the user asked for the notch alone). Otherwise it's an ordinary banner.
pub fn announce(banner: Banner) {
    with_app(|app| announce_in(app, banner));
}

fn announce_in(app: &mut App, mut banner: Banner) {
    let in_front = banner.activate.as_ref().is_some_and(|target| {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .and_then(|front| front.bundleIdentifier())
            .is_some_and(|id| id.to_string() == target.bundle_id)
    });
    let surfaces = app
        .config
        .surfaces(app.notch.is_some(), !app.pills.is_empty());
    match app
        .config
        .route(banner.origin, banner.sound, surfaces.any(), in_front)
    {
        Route::Arrival(sound) => {
            notch::play(sound);
            if let Some(notch) = app.notch.as_mut().filter(|_| surfaces.notch) {
                notch.arrive(&banner);
            }
            if surfaces.pills {
                for pill in &mut app.pills {
                    pill.arrive(&banner);
                }
            }
        }
        Route::Banner(sound) => {
            banner.sound = sound;
            notifier::post(&banner);
        }
        Route::Nothing => {}
    }
}

pub fn pill_done(index: usize, arrival: u64) {
    with_app(|app| {
        if let Some(pill) = app.pills.get_mut(index) {
            pill.done(arrival);
        }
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
    session: Option<(SessionEvent, Activity)>,
    banner: Option<(Banner, bool)>,
}

/// Runs on the connection's thread, so reading a long transcript never stalls
/// the main thread. State and dedupe live on the main thread only. A
/// permission request the notch can answer keeps this thread, and its hook,
/// waiting for Allow or Deny; every other connection closes on return.
fn on_message(message: Message, connection: socket::Connection) {
    let prepared = prepare(message);
    let holds = matches!(&prepared.session, Some((event, _)) if event.hold == Hold::Start);
    let (answer, answered) = mpsc::channel();
    DispatchQueue::main().exec_async(move || {
        with_app(|app| {
            if let Some((mut event, activity)) = prepared.session
                && app.config.claude.enabled
            {
                if !app.config.claude.approve_from_notch {
                    event.hold = Hold::Release;
                }
                let id = event.id.clone();
                let holds = event.hold == Hold::Start;
                app.store.apply(event, activity, Instant::now());
                if holds {
                    app.held.insert(id, answer);
                }
                refresh(app);
            }
            if let Some((banner, dedupe)) = prepared.banner
                && (!dedupe || app.deduper.admit(&banner.thread, Instant::now()))
            {
                announce_in(app, banner);
            }
        });
    });
    // A little past the store's deadline, which starts once the main thread
    // has the request, so a last-second Allow still lands.
    if holds && let Ok(decision) = answered.recv_timeout(APPROVAL_WAIT + Duration::from_secs(1)) {
        connection.answer(decision);
    }
}

/// `~/Library/Caches/Peal`, created on first use.
pub fn cache_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/Peal");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn prepare(message: Message) -> Prepared {
    let (payload, host) = match message {
        Message::Notify(notify) => {
            return Prepared {
                session: None,
                banner: Some((Banner::from_notify(notify), false)),
            };
        }
        Message::Hook { payload, host } => (payload, host),
    };
    let field = |key: &str| payload.get(key).and_then(|v| v.as_str());
    let alert = claude::alert(&payload);
    let activity = claude::activity(&payload);

    // Reading the transcript costs a file read, so only the events where the
    // title can be new or a banner needs it pay for it; tool events reuse the
    // last one.
    let wants_title = alert.is_some()
        || matches!(
            field("hook_event_name"),
            Some("SessionStart" | "UserPromptSubmit")
        );
    let title = wants_title
        .then(|| {
            field("session_title").map(String::from).or_else(|| {
                let transcript = std::fs::read_to_string(field("transcript_path")?).ok()?;
                title::session_title(&transcript)
            })
        })
        .flatten();

    let session = activity.map(|activity| {
        let detail = match &alert {
            Some(alert) => alert.detail.clone(),
            None if field("hook_event_name") == Some("PreToolUse") => {
                claude::tool_summary(&payload)
            }
            None => None,
        };
        let event = SessionEvent {
            id: field("session_id").unwrap_or_default().into(),
            cwd: field("cwd").unwrap_or_default().into(),
            host: host.clone(),
            title: title.clone(),
            detail,
            hold: claude::hold(&payload),
        };
        (event, activity)
    });
    let banner = alert.map(|alert| (Banner::from_alert(alert, title, host), true));
    Prepared { session, banner }
}
