mod awake;
mod banner;
mod claude;
mod compact;
mod config;
mod desktop;
mod dispatch;
mod guard;
mod hotkey;
mod lid;
mod login;
mod notch;
mod notifier;
mod panel_view;
#[cfg(test)]
mod perf;
mod pill;
mod power;
mod shelf;
mod socket;
mod space;
mod spotify;
mod spotify_bridge;
mod store;
mod theme;
mod touch_id;
mod transcript;
mod update;
mod usage;
mod vscode;
mod watch;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use block2::RcBlock;
use dispatch2::{DispatchObject, DispatchQueue, DispatchRetained, DispatchSource, DispatchTime};
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy,
    NSApplicationDidChangeScreenParametersNotification, NSWorkspace,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSOperationQueue};
use peal_proto::{APPROVAL_WAIT, CommandDone, CommandStarted, Decision, Message, Notify};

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
    /// reaches the connection thread holding that hook open, numbered so a
    /// late word about a replaced request can't touch its successor.
    /// Dropping one releases its hook with no decision.
    /// Hooks waiting on an answer, by session and store request, with the
    /// connection each came in on.
    held: HashMap<(String, u64), (u64, mpsc::Sender<Decision>)>,
    config: Config,
    watch: Option<watch::Watch>,
    /// Re-armed on every refresh rather than queueing a new wake-up each
    /// time, so a burst of hooks leaves one pending timer, not one per hook.
    expiry: DispatchRetained<DispatchSource>,
    /// A newer release, once announced.
    update: Option<String>,
    /// Held while the store's keep awake does.
    awake: Option<awake::Assertion>,
    /// Whether Peal last switched lid-closed sleep off.
    lid_applied: bool,
    /// The terminal a `peal run` last ended in, and when.
    watched: Option<(String, Instant)>,
    /// Dispatched runs, newest first, as the history file keeps them.
    runs: Vec<dispatch::Run>,
    /// The battery warnings already given this discharge.
    /// The lowest battery warning given this discharge.
    warned_battery: Option<u8>,
    warned_floor: bool,
    /// The account's usage: the newer of Claude Code's cache and Peal's
    /// own fetch.
    usage: Option<usage::Usage>,
    /// Why the last fetch got nothing.
    usage_trouble: Option<usage::Trouble>,
    /// When the next fetch is due, while a session runs.
    usage_due: Instant,
    usage_fetching: bool,
    /// The last fetch asked for, so a click soon after doesn't ask again.
    usage_asked: Option<Instant>,
    usage_watch: Option<watch::Watch>,
    /// A read of the cache is on its way: changes meanwhile wait for it.
    usage_reading: bool,
    usage_warned: usage::Warned,
    sign_in: usage::SignIn,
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
    peal_proto::log!(
        "started {}, pid {}",
        env!("CARGO_PKG_VERSION"),
        std::process::id()
    );
    // Where, not what: a panic's message can quote a prompt or a command.
    std::panic::set_hook(Box::new(|panic| {
        if let Some(at) = panic.location() {
            peal_proto::log!("panicked at {at}");
        }
    }));
    let mtm = MainThreadMarker::new().expect("peal-agent must start on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    if let Some(quit) = peal_proto::quit_marker() {
        let _ = std::fs::remove_file(quit);
    }
    // A hidden app's windows never show, and `open -j` launches hidden.
    app.unhideWithoutActivation();

    APP.set(Some(App {
        store: Store::default(),
        notch: None,
        pills: Vec::new(),
        deduper: Deduper::default(),
        held: HashMap::new(),
        config: launch_config(),
        watch: config::path().map(|path| watch::Watch::new(&path, config_changed)),
        expiry: expiry_timer(),
        update: None,
        awake: None,
        lid_applied: false,
        watched: None,
        // A run still open from before a restart can't be stopped or
        // followed any more: it counts as ended.
        runs: dispatch::history()
            .into_iter()
            .map(|mut run| {
                run.ended = run.ended.or(Some(run.started));
                run
            })
            .collect(),
        warned_battery: None,
        warned_floor: false,
        usage: None,
        usage_watch: usage::path().map(|path| watch::Watch::new(&path, usage_changed)),
        usage_reading: false,
        usage_warned: usage::Warned::default(),
        sign_in: usage::SignIn::default(),
        usage_trouble: None,
        usage_due: Instant::now(),
        usage_fetching: false,
        usage_asked: None,
    }));
    read_usage(Duration::ZERO);
    let mut restored_lid = None;
    with_app(|app| {
        restored_lid = restore_awake(app);
        app.store.set_power(power::read());
        app.store.set_lid_floor(app.config.warnings.lid_floor());
        app.store.set_runs(app.runs.clone());
        dispatch::sweep_logs(&app.runs);
    });
    // A crash or a restart can leave lid-closed sleep off for good; nothing
    // is kept awake yet, so it goes back on. Two runs of sudo: off the main
    // thread, so launch doesn't wait on them.
    // Keep awake carried over from before a restart sets it again on the
    // first refresh after.
    std::thread::spawn(move || {
        let ready = lid::ready();
        if ready {
            let _ = lid::set(false);
        }
        DispatchQueue::main().exec_async(move || {
            with_app(|app| {
                app.store
                    .set_lid(restored_lid.unwrap_or(store::Lid::Off), ready);
                refresh(app);
            });
        });
    });
    power::watch(power_changed);
    // A window ordered in before the app finishes launching never joins other
    // apps' full-screen Spaces, so the notch is built on the first run-loop turn.
    DispatchQueue::main().exec_async(|| {
        let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
        with_app(|app| {
            build_surfaces(app, mtm);
            if app.notch.is_none() {
                peal_proto::log!("no screen with a notch");
            }
            refresh(app);
            note_version(app);
        });
    });
    watch_screens(mtm);
    notch::watch_drags();
    with_app(|app| hotkey::register(&app.config.shortcuts));

    notifier::start();
    spotify_bridge::start();
    login::register_if_installed();
    update::watch(update_found);
    if let Err(err) = socket::listen(on_message) {
        peal_proto::log!("{err}");
        std::process::exit(1);
    }
    app.run();
}

fn build_surfaces(app: &mut App, mtm: MainThreadMarker) {
    let resources = notch::resources_dir();
    app.notch = Notch::new(mtm, resources.as_deref());
    if let Some(notch) = &mut app.notch {
        notch.configure(&app.config);
        if let Some(version) = &app.update {
            notch.offer_update(version.clone());
        }
    }
    app.pills = pill::build(mtm, resources.as_deref());
}

/// Said once per version; the button waits in the settings.
fn update_found(version: String) {
    with_app(|app| {
        if app.update.as_ref() == Some(&version) {
            return;
        }
        app.update = Some(version.clone());
        if let Some(notch) = &mut app.notch {
            notch.offer_update(version.clone());
        }
        announce_in(
            app,
            Banner::from_notify(peal_proto::Notify {
                source: "peal".into(),
                title: format!("Peal {version} is out"),
                subtitle: Some("Update in Settings › About".into()),
                body: None,
            }),
        );
    });
}

fn update_checked() {
    with_app(|app| {
        if let Some(notch) = &mut app.notch {
            notch.update_checked();
        }
    });
}

fn update_failed(reason: String) {
    with_app(|app| {
        if let Some(notch) = &mut app.notch {
            notch.update_failed(reason);
        }
    });
}

/// The Update button quits this Peal and opens the new one, which would
/// otherwise come back without a word: a new version says so once.
fn note_version(app: &mut App) {
    let Some(file) = cache_dir().map(|dir| dir.join("version")) else {
        return;
    };
    let current = env!("CARGO_PKG_VERSION");
    let last = std::fs::read_to_string(&file).ok();
    if last.as_deref().map(str::trim) == Some(current) {
        return;
    }
    let _ = std::fs::write(&file, current);
    // A first install has nothing to compare with.
    if last.is_some() {
        announce_in(
            app,
            Banner::from_notify(peal_proto::Notify {
                source: "peal".into(),
                title: format!("Peal {current} is installed"),
                subtitle: None,
                body: None,
            }),
        );
    }
}

/// `None` when the file doesn't parse, so a typo keeps what's running
/// rather than resetting every setting.
fn load_config() -> Option<Config> {
    let path = config::path()?;
    config::load(&path)
        .inspect_err(|err| peal_proto::log!("{} not read: {err}", path.display()))
        .ok()
}

/// At launch a file that leaves settings out, or still has an older
/// version's keys, is written out whole, so every setting is there to find.
fn launch_config() -> Config {
    let Some(path) = config::path() else {
        return Config::default();
    };
    match config::load_and_check(&path) {
        Ok((config, rewrite)) => {
            if rewrite {
                save_config(&config);
            }
            config
        }
        Err(err) => {
            peal_proto::log!("{} not read: {err}", path.display());
            Config::default()
        }
    }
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
    if !config.claude.approve_from_notch {
        app.store.let_go_all();
    }
    peal_proto::log!("settings changed");
    hotkey::register(&config.shortcuts);
    app.store.set_lid_floor(config.warnings.lid_floor());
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
        peal_proto::log!("{} not saved: {err}", path.display());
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
    reveal(path);
}

/// Off the main thread: `open` can take a while, and the notch must not
/// freeze for it.
fn reveal(path: PathBuf) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg("-R")
            .arg(&path)
            .status();
    });
}

/// Claude Code rewrites its file often while it works, so a change waits a
/// moment for the next before it's read.
fn usage_changed() {
    with_app(|app| {
        if let Some(watch) = &mut app.usage_watch {
            watch.rearm();
        }
    });
    read_usage(Duration::from_secs(2));
}

/// Reads the cache off the main thread, then warns from it if it's new.
fn read_usage(after: Duration) {
    let mut busy = false;
    with_app(|app| {
        busy = app.usage_reading;
        app.usage_reading = true;
    });
    if busy {
        return;
    }
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let usage = usage::read();
        DispatchQueue::main().exec_async(move || {
            with_app(|app| {
                app.usage_reading = false;
                take_usage(app, usage);
                refresh(app);
            });
        });
    });
}

const USAGE_EVERY: Duration = Duration::from_secs(5 * 60);
/// After Anthropic says it's asked too often.
const USAGE_BACKOFF: Duration = Duration::from_secs(15 * 60);
/// A click on the gauge asks again only after this.
const USAGE_CLICK_GAP: Duration = Duration::from_secs(15);

/// Asks Anthropic off the main thread. The next scheduled fetch is five
/// minutes on, or fifteen after a 429.
fn fetch_usage(app: &mut App) {
    if app.usage_fetching {
        return;
    }
    let now = Instant::now();
    app.usage_fetching = true;
    app.usage_asked = Some(now);
    app.usage_due = now + USAGE_EVERY;
    std::thread::spawn(|| {
        let got = usage::fetch(usage::Clock::local().now);
        DispatchQueue::main().exec_async(move || {
            with_app(|app| {
                app.usage_fetching = false;
                let working = app.store.working(Instant::now());
                let ended = app
                    .sign_in
                    .note(got.as_ref().map(|_| ()).map_err(|t| *t), working);
                if ended && app.config.warnings.sign_in {
                    sign_in_ended(app);
                }
                match got {
                    Ok(usage) => {
                        app.usage_trouble = None;
                        take_usage(app, Some(usage));
                    }
                    Err(trouble) => {
                        if trouble == usage::Trouble::Refused(429) {
                            app.usage_due = Instant::now() + USAGE_BACKOFF;
                        }
                        app.usage_trouble = Some(trouble);
                    }
                }
                refresh(app);
            });
        });
    });
}

/// Said once: without it, usage stops updating and a session started from
/// Peal fails, with nothing to say why.
fn sign_in_ended(app: &mut App) {
    if !app.config.claude.enabled {
        return;
    }
    let mut banner = Banner::from_notify(Notify {
        source: "peal".into(),
        title: "Claude Code's sign-in has ended".into(),
        subtitle: None,
        body: Some("Run claude auth login · usage and New session wait until then".into()),
    });
    banner.clay = true;
    announce_in(app, banner);
}

/// Keeps a reading newer than the one held, and warns from it.
fn take_usage(app: &mut App, usage: Option<usage::Usage>) {
    let Some(usage) = usage else {
        return;
    };
    if app
        .usage
        .is_some_and(|held| held.fetched > usage.fetched || held == usage)
    {
        return;
    }
    app.usage = Some(usage);
    if app.config.claude.enabled
        && let Some(warning) = usage::warning(
            &usage,
            usage::Clock::local(),
            &mut app.usage_warned,
            &app.config.warnings,
        )
    {
        let mut banner = Banner::from_notify(Notify {
            source: "claude".into(),
            title: warning.title,
            subtitle: None,
            body: Some(warning.body),
        });
        banner.origin = banner::Origin::Peal;
        banner.image = Some(banner::Image::Glyph(banner::Glyph::Peal));
        banner.clay = true;
        announce_in(app, banner);
    }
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
    app.store.wake_over(now);
    // The store decides what is still held; a hook it let go of, answered
    // elsewhere, timed out or ended, is released here and nowhere else.
    app.held.retain(|(id, request), _| {
        let holds = app.store.holds(id, *request, now);
        if !holds {
            peal_proto::log!(
                "request {request} let go: answered in its session, timed out or ended, session {}",
                short(id)
            );
        }
        holds
    });
    // Keeping awake for a set time is for using the Mac, so the screen stays
    // on; until a session finishes is for leaving it, so only the Mac does.
    let display = app.store.awake(now).map(|awake| {
        matches!(
            awake,
            store::KeepAwake::For { .. } | store::KeepAwake::Always
        )
    });
    if app.awake.as_ref().map(|held| held.display) != display {
        app.awake = None;
        app.awake = display.and_then(awake::Assertion::take);
    }
    let lid = app.store.lid_wanted(now);
    if lid != app.lid_applied && lid::set(lid).is_ok() {
        app.lid_applied = lid;
    }
    let fetching = app.config.claude.enabled && app.config.usage.fetch && app.store.busy(now);
    if fetching && now >= app.usage_due {
        fetch_usage(app);
    }
    let open = match &mut app.notch {
        Some(notch) => {
            let mut panel = app.store.panel(now);
            panel.usage = app
                .usage
                .filter(|_| app.config.claude.enabled)
                .map(|usage| usage::view(&usage, usage::Clock::local(), app.usage_trouble));
            notch.render(&app.store.model(now), &panel);
            notch.shows_ages()
        }
        None => false,
    };
    let expiry = app.store.next_expiry(now);
    // The next fetch wakes the timer only while a session runs.
    let expiry = match (fetching && !app.usage_fetching, expiry) {
        (true, Some(expiry)) => Some(expiry.min(app.usage_due.saturating_duration_since(now))),
        (true, None) => Some(app.usage_due.saturating_duration_since(now)),
        (false, expiry) => expiry,
    };
    let wait = match (expiry, open) {
        (Some(expiry), true) => Some(expiry.min(Duration::from_secs(30))),
        (None, true) => Some(Duration::from_secs(30)),
        (expiry, false) => expiry,
    };
    let when = match wait {
        Some(wait) => {
            DispatchTime::try_from(wait + Duration::from_millis(50)).unwrap_or(DispatchTime::NOW)
        }
        None => DispatchTime::FOREVER,
    };
    app.expiry.set_timer(when, DispatchTime::FOREVER.0, 0);
}

/// A one-shot main-queue timer that refreshes when it fires. It starts
/// disarmed; `refresh` arms it.
fn expiry_timer() -> DispatchRetained<DispatchSource> {
    // SAFETY: the timer type takes no handle or mask, and the main queue
    // outlives the source.
    let source = unsafe {
        DispatchSource::new(
            (&raw const dispatch2::_dispatch_source_type_timer).cast_mut(),
            0,
            0,
            Some(DispatchQueue::main()),
        )
    };
    let fire = RcBlock::new(|| with_app(refresh));
    // SAFETY: dispatch copies the block, and it runs on the main queue, where
    // the app lives.
    unsafe { source.set_event_handler_with_block(RcBlock::as_ptr(&fire)) };
    source.set_timer(DispatchTime::FOREVER, DispatchTime::FOREVER.0, 0);
    source.resume();
    source
}

/// Hover, clicks, buttons and timers on the notch. Always handled on a later
/// turn of the main queue, so it never runs inside another borrow of the app.
pub fn notch_event(event: notch::Event) {
    DispatchQueue::main().exec_async(move || {
        let mut effect = None;
        with_app(|app| {
            if let Some(notch) = &mut app.notch {
                let was_open = notch.is_open();
                effect = notch.handle(event);
                // Opening or closing changes whether the ages need ticking.
                if notch.is_open() != was_open {
                    if notch.is_open() {
                        app.store.saw_panel(Instant::now());
                    } else {
                        app.store.left_panel(Instant::now());
                    }
                    refresh(app);
                }
            }
        });
        match effect {
            Some(notch::Effect::Activate(target)) => {
                notifier::activate(&target);
            }
            Some(notch::Effect::Spotify(command)) => spotify_bridge::control(command),
            Some(notch::Effect::Answer {
                session,
                request,
                decision,
            }) => {
                // macOS words it "Peal is trying to …".
                let mut touch = false;
                with_app(|app| {
                    touch = decision != Decision::Deny
                        && app
                            .store
                            .guard(&session, request)
                            .is_some_and(|note| note.rule == config::Rule::TouchId);
                });
                if touch {
                    touch_id::confirm("allow what Claude Code asked for", move |ok| {
                        if ok {
                            with_app(|app| answer(app, &session, request, decision));
                        } else {
                            peal_proto::log!("request {request}: Touch ID not given");
                        }
                    });
                } else {
                    with_app(|app| answer(app, &session, request, decision));
                }
            }
            Some(notch::Effect::AnswerAll(members)) => with_app(|app| {
                let now = Instant::now();
                let ids: Vec<String> = members.iter().map(|(id, _)| id.clone()).collect();
                for (session, request) in members {
                    answer(app, &session, request, Decision::Allow);
                }
                // After the answers, each of which clears its row's label.
                app.store.note_alike(&ids, now);
                refresh(app);
            }),
            Some(notch::Effect::Configure(change)) => with_app(|app| configure(app, change)),
            Some(notch::Effect::Dispatch {
                folder,
                prompt,
                mode,
                worktree,
            }) => {
                std::thread::spawn(move || {
                    let result = dispatch::start(&folder, &prompt, mode, worktree)
                        .map_err(|err| format!("Couldn't start it: {err}"));
                    DispatchQueue::main().exec_async(move || dispatched(result));
                });
            }
            Some(notch::Effect::Run(session, act)) => with_app(|app| {
                let Some(run) = app.runs.iter_mut().find(|run| run.session == session) else {
                    return;
                };
                match act {
                    notch::RunAct::Stop => {
                        if dispatch::stop(&session) {
                            run.stopped = true;
                        }
                    }
                    notch::RunAct::Terminal => {
                        let _ = dispatch::continue_in_terminal(run);
                    }
                    notch::RunAct::VsCode => notifier::activate(&banner::Activate {
                        bundle_id: "com.microsoft.VSCode".into(),
                        folder: Some(run.dir.clone()),
                        session: Some(run.session.clone()),
                        tty: None,
                    }),
                    notch::RunAct::Reveal => dispatch::reveal(run),
                }
                dispatch::save_history(&app.runs);
                app.store.set_runs(app.runs.clone());
                refresh(app);
            }),
            Some(notch::Effect::AddAwake(more)) => with_app(|app| {
                app.store.add_awake(more);
                save_awake(app);
                refresh(app);
            }),
            Some(notch::Effect::Lid(choice)) => {
                let ready = choice == store::Lid::Off || lid::ready();
                if ready {
                    with_app(|app| {
                        app.store.set_lid(choice, true);
                        save_awake(app);
                        refresh(app);
                    });
                } else {
                    // The password dialog blocks until it's answered.
                    std::thread::spawn(move || {
                        let installed = lid::install();
                        DispatchQueue::main().exec_async(move || {
                            with_app(|app| {
                                match installed {
                                    Ok(()) => {
                                        app.store.set_lid(choice, true);
                                        save_awake(app);
                                    }
                                    Err(_) => announce_in(
                                        app,
                                        Banner::from_notify(Notify {
                                            source: "peal".into(),
                                            title: "Lid closed: not switched on".into(),
                                            subtitle: None,
                                            body: Some(
                                                "macOS needs an administrator's password for it"
                                                    .into(),
                                            ),
                                        }),
                                    ),
                                }
                                refresh(app);
                            });
                        });
                    });
                }
            }
            Some(notch::Effect::KeepAwake(awake)) => with_app(|app| {
                app.store.keep_awake(awake);
                save_awake(app);
                refresh(app);
            }),
            Some(notch::Effect::RevealConfig) => with_app(|app| reveal_config(&app.config)),
            Some(notch::Effect::RevealLog) => {
                if let Some(path) = peal_proto::log::path() {
                    reveal(path);
                }
            }
            Some(notch::Effect::Wake(session)) => with_app(|app| {
                app.store.set_wake(session);
                refresh(app);
            }),
            Some(notch::Effect::FetchUsage) => with_app(|app| {
                let quiet = app
                    .usage_asked
                    .is_some_and(|asked| asked.elapsed() < USAGE_CLICK_GAP);
                if app.config.claude.enabled && app.config.usage.fetch && !quiet {
                    fetch_usage(app);
                }
            }),
            Some(notch::Effect::Update) => update::install(update_failed),
            Some(notch::Effect::ReleaseNotes(version)) => update::open_notes(&version),
            Some(notch::Effect::CheckUpdate) => update::check_now(update_found, update_checked),
            Some(notch::Effect::Quit) => {
                with_app(|app| {
                    // It outlives Peal, and the Mac would never sleep again.
                    if app.lid_applied {
                        let _ = lid::set(false);
                    }
                });
                peal_proto::log!("quit by hand");
                // Hooks start Peal when it isn't running: not after this.
                if let Some(quit) = peal_proto::quit_marker() {
                    let _ = std::fs::write(quit, "");
                }
                let mtm = MainThreadMarker::new().expect("the main queue runs on the main thread");
                NSApplication::sharedApplication(mtm).terminate(None);
            }
            None => {}
        }
    });
}

fn answer(app: &mut App, session: &str, request: u64, decision: Decision) {
    let now = Instant::now();
    // A click on a request answered meanwhile saves no rule.
    if !app.store.holds(session, request, now) {
        peal_proto::log!("request {request}: answered too late");
        return;
    }
    peal_proto::log!(
        "request {request} answered {}, session {}",
        match decision {
            Decision::Allow => "Allow",
            Decision::AllowAlways => "Always",
            Decision::Deny => "Deny",
            Decision::Answer(_) => "a question",
            Decision::AllowAcceptEdits => "Approve, accept edits",
            Decision::KeepPlanning => "Keep planning",
        },
        short(session)
    );
    // Before the answer, which takes the wait the rule is read from.
    if decision == Decision::AllowAlways {
        app.store.note_always(session, request, now);
    }
    if decision == Decision::Deny {
        app.store.refuse(session, request);
    }
    app.store.answer(session, request, now);
    if let Some((_, sender)) = app.held.remove(&(session.to_string(), request)) {
        let _ = sender.send(decision);
    }
    app.deduper.forget(&format!("claude-{session}"));
    refresh(app);
}

/// The charger came or went, or the charge moved. Keep awake on a battery
/// that's running out says so once at each of the battery warnings, and
/// once more at the lid floor, where the lid closing lets the Mac sleep
/// again.
fn power_changed() {
    with_app(|app| {
        let power = power::read();
        app.store.set_power(power);
        let now = Instant::now();
        let draining = power.on_battery && app.store.awake(now).is_some();
        let percent = power.percent.unwrap_or(100);
        let warnings = &app.config.warnings;
        let floor = warnings.lid_floor();
        let highest = warnings
            .battery
            .iter()
            .copied()
            .max()
            .unwrap_or(0)
            .max(floor);
        if !power.on_battery || percent > highest.saturating_add(5) {
            app.warned_battery = None;
            app.warned_floor = false;
        }
        // The lowest threshold reached, if it's lower than any said yet.
        let crossed = warnings
            .battery
            .iter()
            .copied()
            .filter(|at| percent <= *at)
            .min()
            .filter(|at| app.warned_battery.is_none_or(|said| *at < said));
        let warning = if draining && percent <= floor && !app.warned_floor {
            app.warned_floor = true;
            app.warned_battery = crossed.or(app.warned_battery);
            app.lid_applied.then(|| {
                (
                    format!("Battery at {percent}%"),
                    "Keep awake goes on, but a closed lid will sleep again".to_string(),
                )
            })
        } else if let Some(at) = crossed.filter(|_| draining) {
            app.warned_battery = Some(at);
            Some((
                format!("Battery at {percent}%"),
                // Only the closed lid gives way at the floor; the rest
                // stays awake.
                if app.lid_applied {
                    format!("Kept awake on battery · it sleeps at {floor}%")
                } else {
                    "Not enough for a long session: plug in to keep it awake".to_string()
                },
            ))
        } else {
            None
        };
        if let Some((title, body)) = warning {
            let mut banner = Banner::from_notify(Notify {
                source: "peal".into(),
                title,
                subtitle: None,
                body: Some(body),
            });
            banner.clay = true;
            announce_in(app, banner);
        }
        refresh(app);
    });
}

fn dispatched(result: Result<(dispatch::Run, std::process::Child), String>) {
    with_app(|app| {
        let result = result.map(|(run, child)| {
            dispatch::follow(run.session.clone(), child, dispatch_ended);
            app.runs.insert(0, run);
            dispatch::save_history(&app.runs);
            app.store.set_runs(app.runs.clone());
        });
        if let Some(notch) = &mut app.notch {
            notch.dispatched(result);
        }
        refresh(app);
    });
}

/// A dispatched run's process exited, on its own or after Stop.
fn dispatch_ended(session: String) {
    with_app(|app| {
        if let Some(run) = app.runs.iter_mut().find(|run| run.session == session) {
            run.ended = Some(
                std::time::SystemTime::now()
                    .duration_since(std::time::SystemTime::UNIX_EPOCH)
                    .map_or(0, |d| d.as_secs()),
            );
        }
        dispatch::save_history(&app.runs);
        app.store.set_runs(app.runs.clone());
        refresh(app);
    });
}

/// The hook holding a request open went away before an answer.
fn hook_gone(session: String, request: u64) {
    with_app(|app| {
        let gone = app
            .held
            .iter()
            .find(|((id, _), (connection, _))| *id == session && *connection == request)
            .map(|((_, held), _)| *held);
        if let Some(held) = gone {
            peal_proto::log!("request {held}: its hook went away");
            app.store.let_go(&session, held);
            refresh(app);
        }
    });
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
    // Wake me: only its session's news comes through, and a request that
    // needs Touch ID, which would lose work if it sat unseen.
    let session = banner.thread.strip_prefix("claude-");
    let touch_id = banner.origin == banner::Origin::Claude(claude::Kind::Approval)
        && session.is_some_and(|id| app.store.needs_touch_id(id, Instant::now()));
    if app.config.enabled(banner.origin) && !touch_id && app.store.hush(session) {
        peal_proto::log!("alert {:?} held back by wake me", banner.origin);
        refresh(app);
        return;
    }
    let in_front = banner.activate.as_ref().is_some_and(|target| {
        NSWorkspace::sharedWorkspace()
            .frontmostApplication()
            .and_then(|front| front.bundleIdentifier())
            .is_some_and(|id| id.to_string() == target.bundle_id)
    });
    let surfaces = app
        .config
        .surfaces(app.notch.is_some(), !app.pills.is_empty());
    let quiet = app
        .config
        .quiet_hours
        .active(usage::Clock::local().minute_of_day());
    let route = app
        .config
        .route(banner.origin, surfaces.any(), in_front, quiet);
    peal_proto::log!(
        "alert {:?}, session {}: {route:?}{}{}",
        banner.origin,
        session.map_or("none", short),
        if in_front { ", its app in front" } else { "" },
        if quiet { ", quiet hours" } else { "" }
    );
    match route {
        Route::Arrival(sound) => {
            notch::play(sound);
            notch::speak(&banner);
            if let Some(notch) = app.notch.as_mut().filter(|_| surfaces.notch) {
                notch.arrive(&banner);
            }
            if surfaces.pills {
                for pill in &mut app.pills {
                    pill.arrive(&banner, app.config.arrival_time(banner.origin, true));
                }
            }
        }
        Route::Banner(sound) => {
            banner.sound = sound;
            notifier::post(&banner);
        }
        Route::Ripple(sound) => {
            notch::play(sound);
            if let Some(notch) = &app.notch {
                notch.ripple();
            }
        }
        Route::Nothing => {}
    }
}

/// Interrupted with ⌃C: you were there to stop it.
const INTERRUPTED: i32 = 130;

/// How soon the shell hook tells of a `peal run` that has already told.
const TOLD_TWICE: Duration = Duration::from_secs(3);

/// A terminal command ended: one under `peal run`, or a slow one. That is
/// news only when it ran long enough and isn't one you live in (an editor,
/// ssh).
fn command_done(app: &mut App, done: CommandDone) {
    if done.watched {
        app.watched = done.tty.clone().map(|tty| (tty, Instant::now()));
        return command_news(app, done);
    }
    let told = app
        .watched
        .as_ref()
        .is_some_and(|(tty, at)| done.tty.as_ref() == Some(tty) && at.elapsed() < TOLD_TWICE);
    if !told && app.config.commands.reports(&done.command, done.seconds) {
        command_news(app, done);
    }
}

fn command_started(id: u64, what: CommandStarted) {
    with_app(|app| {
        app.store.command_started(id, what, Instant::now());
        refresh(app);
    });
}

/// `None` when `peal run` was ended before its command.
fn command_ended(id: u64, done: Option<CommandDone>) {
    with_app(|app| {
        app.store.command_ended(id);
        if let Some(done) = done {
            command_done(app, done);
        }
        refresh(app);
    });
}

/// Not news while its terminal is in front.
fn command_news(app: &mut App, done: CommandDone) {
    if done.code == INTERRUPTED {
        return;
    }
    let front = NSWorkspace::sharedWorkspace()
        .frontmostApplication()
        .and_then(|front| front.bundleIdentifier())
        .map(|id| id.to_string());
    if done.host.is_some() && front == done.host {
        return;
    }
    let banner = Banner::from_command(done);
    announce_in(app, banner);
}

/// A click on a pill takes you to what it announced. Every other pill goes
/// with it, since they all showed the same news.
pub fn pill_clicked(index: usize) {
    with_app(|app| {
        let Some(target) = app.pills.get_mut(index).and_then(|pill| pill.take_target()) else {
            return;
        };
        for pill in &mut app.pills {
            pill.dismiss();
        }
        notifier::activate(&target);
    });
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
    banner: Option<Pending>,
}

/// A banner whose title may still need the transcript.
struct Pending {
    alert: Option<claude::Alert>,
    notify: Option<Banner>,
    folder: String,
    host: Option<String>,
    in_app: bool,
    /// From the payload, when the user named the session.
    title: Option<String>,
    transcript: Option<String>,
    /// An idle prompt, sent a minute after a turn ends.
    idle: bool,
}

static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// Enough of a session's ID to follow it through the log.
fn short(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn log_hook(message: &Message) {
    let Message::Hook {
        payload,
        host,
        entrypoint,
        ..
    } = message
    else {
        return;
    };
    let field = |key: &str| payload[key].as_str().unwrap_or("-");
    peal_proto::log!(
        "hook {}, session {}, tool {}, from {} in {}",
        field("hook_event_name"),
        short(field("session_id")),
        field("tool_name"),
        entrypoint.as_deref().unwrap_or("-"),
        host.as_deref().unwrap_or("-")
    );
}

/// Runs on the connection's thread. The state change goes to the main
/// thread at once, so a slow transcript read never lets a later event
/// overtake this one; the title follows, then the banner that shows it. A
/// permission request the notch can answer keeps this thread, and its hook,
/// waiting for Allow or Deny; every other connection closes on return.
fn on_message(message: Message, connection: socket::Connection) {
    if let Message::Command(done) = message {
        DispatchQueue::main().exec_async(move || with_app(|app| command_done(app, done)));
        return;
    }
    if let Message::Run(what) = message {
        let id = REQUESTS.fetch_add(1, Ordering::Relaxed);
        DispatchQueue::main().exec_async(move || command_started(id, what));
        let done = match connection.next() {
            Some(Message::Command(done)) => Some(done),
            _ => None,
        };
        DispatchQueue::main().exec_async(move || command_ended(id, done));
        return;
    }
    log_hook(&message);
    let prepared = prepare(message);
    let request = REQUESTS.fetch_add(1, Ordering::Relaxed);
    let session_id = prepared.session.as_ref().map(|(event, _)| event.id.clone());
    let holds = matches!(&prepared.session,
        Some((event, _)) if event.hold == Hold::Request { answerable: true });
    // Set on the main thread before the banner is built there: whether
    // Claude Code is on, and whether this is an idle prompt for a turn whose
    // Finished arrival has already been shown.
    let announce = Arc::new(AtomicBool::new(true));
    let subagent = prepared
        .banner
        .as_ref()
        .and_then(|b| b.alert.as_ref())
        .is_some_and(|alert| alert.kind == claude::Kind::Subagent);
    let (answer, answered) = mpsc::channel();
    {
        let announce = announce.clone();
        let session = prepared.session;
        let idle = prepared.banner.as_ref().is_some_and(|b| b.idle);
        DispatchQueue::main().exec_async(move || {
            with_app(|app| {
                if !app.config.claude.enabled && session.is_some() {
                    announce.store(false, Ordering::Relaxed);
                    return;
                }
                let Some((mut event, activity)) = session else {
                    return;
                };
                let now = Instant::now();
                if idle
                    && matches!(
                        app.store.state(&event.id, now),
                        Some((store::SessionState::Finished, _))
                    )
                {
                    announce.store(false, Ordering::Relaxed);
                }
                // Claude Code's own housekeeping agents end a turn with a
                // SubagentStop of their own. Only one seen running (and not
                // late, after its session ended) is news.
                let seen = match &event.subagent {
                    Some(claude::Subagent::Stopped(agent)) => {
                        app.store.saw_subagent(&event.id, agent)
                    }
                    _ => false,
                };
                if subagent && !seen {
                    announce.store(false, Ordering::Relaxed);
                }
                if !app.config.claude.approve_from_notch
                    && let Hold::Request { answerable } = &mut event.hold
                {
                    *answerable = false;
                }
                if let Some(note) = &mut event.guard {
                    note.rule = app.config.guard.rule(note.lane);
                }
                let allow_now = event
                    .guard
                    .as_ref()
                    .is_some_and(|note| note.rule == config::Rule::Allow);
                let id = event.id.clone();
                if let Some(held) = app.store.apply(event, activity, now) {
                    peal_proto::log!(
                        "request {held} held{}, session {}",
                        if allow_now { ", Guard allows it" } else { "" },
                        short(&id)
                    );
                    app.held.insert((id.clone(), held), (request, answer));
                    // Guard allows this lane unasked: no drop-down, no sound.
                    if allow_now {
                        announce.store(false, Ordering::Relaxed);
                        app.store.note_guarded(&id, held);
                        self::answer(app, &id, held, Decision::Allow);
                    }
                }
                refresh(app);
            });
        });
    }
    if let Some(pending) = prepared.banner {
        // A ripple shows no title.
        let title = pending.title.clone().or_else(|| {
            if subagent {
                return None;
            }
            transcript::title_of(pending.transcript.as_deref()?)
        });
        let session_id = session_id.clone();
        DispatchQueue::main().exec_async(move || {
            with_app(|app| {
                if let (Some(id), Some(title)) = (&session_id, &title) {
                    app.store.set_title(id, title.clone());
                    refresh(app);
                }
                if !announce.load(Ordering::Relaxed) {
                    return;
                }
                let (banner, dedupe, always) = match (pending.notify, pending.alert) {
                    (Some(banner), _) => (banner, false, false),
                    (None, Some(alert)) => {
                        let always = alert.kind == claude::Kind::Approval;
                        // A subagent finishing must not take the window from
                        // the session's own Finished, which often follows it.
                        let dedupe = alert.kind != claude::Kind::Subagent;
                        let banner = Banner::from_alert(
                            alert,
                            &pending.folder,
                            title,
                            pending.host,
                            pending.in_app,
                        );
                        (banner, dedupe, always)
                    }
                    (None, None) => return,
                };
                if !dedupe || app.deduper.admit(&banner.thread, always, Instant::now()) {
                    announce_in(app, banner);
                } else {
                    peal_proto::log!("alert {:?} is a repeat", banner.origin);
                }
            });
        });
    }
    if holds && let Some(session) = session_id {
        wait_for_answer(connection, answered, session, request);
    }
}

/// A little past the store's deadline, which starts once the main thread
/// has the request, so a last-second Allow still lands. Checks every second
/// that the hook is still there to hear it.
fn wait_for_answer(
    connection: socket::Connection,
    answered: mpsc::Receiver<Decision>,
    session: String,
    request: u64,
) {
    let deadline = Instant::now() + APPROVAL_WAIT + Duration::from_secs(1);
    loop {
        match answered.recv_timeout(Duration::from_secs(1)) {
            Ok(decision) => return connection.answer(decision),
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if Instant::now() >= deadline {
                    return;
                }
                if connection.closed() {
                    DispatchQueue::main().exec_async(move || hook_gone(session, request));
                    return;
                }
            }
        }
    }
}

fn awake_path() -> Option<PathBuf> {
    Some(
        PathBuf::from(std::env::var_os("HOME")?)
            .join("Library/Application Support/Peal/keep-awake.json"),
    )
}

fn wall_clock() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Saved on every change, so an update or a crash doesn't end keep awake.
fn save_awake(app: &App) {
    let Some(path) = awake_path() else { return };
    match app.store.saved_awake(Instant::now(), wall_clock()) {
        Some(saved) => {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if let Ok(json) = serde_json::to_vec(&saved) {
                let _ = std::fs::write(path, json);
            }
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn restore_awake(app: &mut App) -> Option<store::Lid> {
    let saved = std::fs::read(awake_path()?).ok()?;
    let saved = serde_json::from_slice(&saved).ok()?;
    let lid = app.store.restore_awake(saved, Instant::now(), wall_clock());
    if lid.is_none() {
        save_awake(app);
    }
    lid
}

/// `~/Library/Caches/Peal`, created on first use.
pub fn cache_dir() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/Peal");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn prepare(message: Message) -> Prepared {
    let (payload, host, project_dir, entrypoint) = match message {
        Message::Notify(notify) => {
            return Prepared {
                session: None,
                banner: Some(Pending {
                    alert: None,
                    notify: Some(Banner::from_notify(notify)),
                    folder: String::new(),
                    host: None,
                    in_app: false,
                    title: None,
                    transcript: None,
                    idle: false,
                }),
            };
        }
        Message::Hook {
            payload,
            host,
            project_dir,
            entrypoint,
        } => (payload, host, project_dir, entrypoint),
        Message::Command(_) | Message::Run(_) => {
            return Prepared {
                session: None,
                banner: None,
            };
        }
    };
    let field = |key: &str| payload.get(key).and_then(|v| v.as_str());
    let folder = claude::session_folder(project_dir.as_deref(), field("cwd").unwrap_or_default());
    let alert = claude::alert(&payload);
    let activity = claude::activity(&payload);
    let id = field("session_id").unwrap_or_default();
    let in_app = matches!(
        entrypoint.as_deref(),
        Some("claude-vscode" | "claude-desktop")
    );

    // Reading the transcript costs a file read, so only the events where the
    // title can be new or a banner needs it pay for it; tool events reuse the
    // last one.
    let wants_title = alert.is_some()
        || matches!(
            field("hook_event_name"),
            Some("SessionStart" | "UserPromptSubmit")
        );

    let session = activity.filter(|_| !id.is_empty()).map(|activity| {
        let ask = (field("hook_event_name") == Some("PermissionRequest"))
            .then(|| claude::ask(&payload))
            .flatten();
        let detail = match &alert {
            // The question itself, or the plan, in place of the tool's input.
            _ if ask.is_some() => match &ask {
                Some(claude::Ask::Questions(questions)) => {
                    questions.first().map(|question| question.question.clone())
                }
                Some(claude::Ask::Plan(plan)) => Some(plan.clone()),
                None => None,
            },
            Some(alert) => alert.detail.clone(),
            None if field("hook_event_name") == Some("PreToolUse") => {
                claude::tool_summary(&payload)
            }
            None => None,
        };
        let reply = field("transcript_path")
            .and_then(|path| std::fs::File::open(path).ok())
            .and_then(transcript::latest);
        let event = SessionEvent {
            id: id.into(),
            folder: folder.clone(),
            host: host.clone(),
            in_app,
            title: field("session_title").map(String::from),
            detail,
            hold: claude::hold(&payload),
            call: claude::call(&payload),
            // The payload's is the model the session started on; the
            // transcript's is the one answering now.
            // Against the window Claude Code compacts this session at.
            context: reply
                .as_ref()
                .and_then(|reply| Some((reply.context?, compact::point(&reply.model, &folder)))),
            model: reply
                .map(|reply| reply.model)
                .or_else(|| field("model").map(String::from)),
            subagent: claude::subagent(&payload),
            helper_kind: claude::helper_kind(&payload),
            helper_call: claude::helper_call(&payload),
            ask,
            background: claude::background(&payload),
            idle_prompt: field("notification_type") == Some("idle_prompt"),
            prompt: field("hook_event_name") == Some("UserPromptSubmit"),
            step: claude::step(&payload),
            tool_use: field("tool_use_id").map(String::from),
            outcome: claude::outcome(&payload),
            changed: claude::lines_changed(&payload),
            plan: claude::plan(&payload).or_else(|| {
                let home = std::env::var_os("HOME")?;
                claude::tasks(&payload, std::path::Path::new(&home))
            }),
            guard: (field("hook_event_name") == Some("PermissionRequest")).then(|| {
                let home = std::env::var("HOME").unwrap_or_default();
                let tool = field("tool_name").unwrap_or_default();
                // The shell keeps its directory between calls: once it has
                // left the project, relative paths aren't the project's.
                let cwd = field("cwd").unwrap_or_default().trim_end_matches('/');
                let inside = cwd == folder || cwd.starts_with(&format!("{folder}/"));
                let project = if inside { folder.as_str() } else { "" };
                let verdict = guard::classify(tool, &payload["tool_input"], project, &home);
                store::GuardNote {
                    lane: verdict.lane,
                    loses: verdict.loses,
                    // Set from the config on the main thread.
                    rule: config::Rule::Ask,
                    always: claude::always_label(&payload),
                }
            }),
        };
        (event, activity)
    });
    let banner = wants_title.then(|| Pending {
        alert,
        notify: None,
        folder,
        host,
        in_app,
        title: field("session_title").map(String::from),
        transcript: field("transcript_path").map(String::from),
        idle: field("notification_type") == Some("idle_prompt"),
    });
    Prepared { session, banner }
}
